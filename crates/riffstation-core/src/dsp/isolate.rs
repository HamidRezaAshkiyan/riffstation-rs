use std::sync::Arc;

use rustfft::{num_complex::Complex, Fft, FftPlanner};

use crate::audio::decoder::AZIMUTH_BINS;
use crate::models::{IsolateMode, IsolateParams};

const FFT_SIZE: usize = 2048;
const HOP_SIZE: usize = 512; // 4x overlap -> exact COLA with periodic sqrt-Hann

/// Real-time & offline 2048-point 4x overlap-add STFT Stereo-Azimuth + Bandpass Isolate/Mute processor.
pub struct IsolateProcessor {
    sample_rate: f32,
    fft_fwd: Arc<dyn Fft<f32>>,
    fft_inv: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    in_fifo_l: Vec<f32>,
    in_fifo_r: Vec<f32>,
    in_write: usize,
    out_accum_l: Vec<f32>,
    out_accum_r: Vec<f32>,
    out_ready_l: Vec<f32>,
    out_ready_r: Vec<f32>,
    out_read: usize,
    buf_l: Vec<Complex<f32>>,
    buf_r: Vec<Complex<f32>>,
    raw_mask: Vec<f32>,
    smooth_mask: Vec<f32>,
    live_azimuth: [f32; AZIMUTH_BINS],
}

impl IsolateProcessor {
    pub fn new(sample_rate: u32) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft_fwd = planner.plan_fft_forward(FFT_SIZE);
        let fft_inv = planner.plan_fft_inverse(FFT_SIZE);

        // Periodic sqrt-Hann window: w^2 summed across 4 quarter-shifted hops == 2.0 everywhere
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|n| {
                let h = 0.5 * (1.0 - (std::f32::consts::TAU * n as f32 / FFT_SIZE as f32).cos());
                h.max(0.0).sqrt()
            })
            .collect();

        Self {
            sample_rate: sample_rate.max(8000) as f32,
            fft_fwd,
            fft_inv,
            window,
            in_fifo_l: vec![0.0; FFT_SIZE],
            in_fifo_r: vec![0.0; FFT_SIZE],
            in_write: FFT_SIZE - HOP_SIZE,
            out_accum_l: vec![0.0; FFT_SIZE],
            out_accum_r: vec![0.0; FFT_SIZE],
            out_ready_l: vec![0.0; HOP_SIZE],
            out_ready_r: vec![0.0; HOP_SIZE],
            out_read: HOP_SIZE,
            buf_l: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            buf_r: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            raw_mask: vec![1.0; FFT_SIZE / 2 + 1],
            smooth_mask: vec![1.0; FFT_SIZE / 2 + 1],
            live_azimuth: [0.0; AZIMUTH_BINS],
        }
    }

    pub fn reset(&mut self) {
        self.in_fifo_l.fill(0.0);
        self.in_fifo_r.fill(0.0);
        self.in_write = FFT_SIZE - HOP_SIZE;
        self.out_accum_l.fill(0.0);
        self.out_accum_r.fill(0.0);
        self.out_ready_l.fill(0.0);
        self.out_ready_r.fill(0.0);
        self.out_read = HOP_SIZE;
    }

    pub fn live_azimuth_bins(&self) -> Vec<f32> {
        self.live_azimuth.to_vec()
    }

    /// Processes stereo audio in-place while updating the live stereo azimuth radar histogram.
    pub fn process_in_place(&mut self, left: &mut [f32], right: &mut [f32], params: &IsolateParams) {
        let frames = left.len().min(right.len());
        if params.mode == IsolateMode::Bypass {
            // Still update live azimuth radar lightly without introducing STFT latency
            self.update_radar_time_domain(&left[..frames], &right[..frames]);
            return;
        }

        for i in 0..frames {
            self.in_fifo_l[self.in_write] = left[i];
            self.in_fifo_r[self.in_write] = right[i];
            self.in_write += 1;

            if self.out_read < HOP_SIZE {
                left[i] = self.out_ready_l[self.out_read];
                right[i] = self.out_ready_r[self.out_read];
                self.out_read += 1;
            } else {
                left[i] = 0.0;
                right[i] = 0.0;
            }

            if self.in_write == FFT_SIZE {
                self.process_stft_frame(params);
                // Shift input FIFO left by HOP_SIZE
                self.in_fifo_l.copy_within(HOP_SIZE..FFT_SIZE, 0);
                self.in_fifo_r.copy_within(HOP_SIZE..FFT_SIZE, 0);
                self.in_write = FFT_SIZE - HOP_SIZE;
            }
        }
    }

    fn process_stft_frame(&mut self, params: &IsolateParams) {
        for n in 0..FFT_SIZE {
            let w = self.window[n];
            self.buf_l[n] = Complex::new(self.in_fifo_l[n] * w, 0.0);
            self.buf_r[n] = Complex::new(self.in_fifo_r[n] * w, 0.0);
        }

        self.fft_fwd.process(&mut self.buf_l);
        self.fft_fwd.process(&mut self.buf_r);

        let nyquist = FFT_SIZE / 2;
        let bin_hz = self.sample_rate / FFT_SIZE as f32;
        let low_hz = params.low_hz.clamp(20.0, 12_000.0);
        let high_hz = params.high_hz.clamp(low_hz + 80.0, 22_000.0);
        let target_pan = params.pan_position.clamp(-1.0, 1.0);
        // Width maps [0.05..1.0] -> Gaussian sigma [0.055..0.58]
        let sigma = (0.045 + 0.52 * params.width.clamp(0.05, 1.0)).max(0.04);
        let inv_two_sigma_sq = 1.0 / (2.0 * sigma * sigma);
        let sep = params.separation.clamp(0.0, 1.0);
        let isolate_floor = (1.0 - sep).powi(2);

        let mut frame_az = [0.0_f32; AZIMUTH_BINS];

        for k in 0..=nyquist {
            let l = self.buf_l[k];
            let r = self.buf_r[k];
            let mag_l = l.norm();
            let mag_r = r.norm();
            let mag_sum = mag_l + mag_r;

            // Recover exact constant-power pan coordinate in [-1.0, +1.0]
            let pan = if mag_sum > 1e-6 {
                ((4.0 / std::f32::consts::PI) * mag_r.atan2(mag_l) - 1.0).clamp(-1.0, 1.0)
            } else {
                0.0
            };

            let freq = k as f32 * bin_hz;
            if freq >= 80.0 && freq <= 8000.0 && mag_sum > 1e-4 {
                let b_idx = (((pan + 1.0) * 0.5) * (AZIMUTH_BINS - 1) as f32).round() as usize;
                frame_az[b_idx.min(AZIMUTH_BINS - 1)] += mag_sum;
            }

            // Smooth raised-cosine bandpass mask over [low_hz, high_hz]
            let low_mask = smooth_step(low_hz * 0.78, low_hz * 1.18, freq);
            let high_mask = 1.0 - smooth_step(high_hz * 0.85, high_hz * 1.18, freq);
            let band_mask = (low_mask * high_mask).clamp(0.0, 1.0);

            // Spatial Gaussian azimuth mask
            let d_pan = pan - target_pan;
            let pan_mask = (-d_pan * d_pan * inv_two_sigma_sq).exp();

            // Phase coherence boost so panned direct instruments cleanly beat diffuse reverb
            let dot_re = l.re * r.re + l.im * r.im;
            let coherence = if mag_l * mag_r > 1e-9 {
                (dot_re / (mag_l * mag_r)).clamp(-1.0, 1.0)
            } else {
                1.0
            };
            let coh_weight = 0.65 + 0.35 * coherence.max(0.0);

            let target_match = (pan_mask * band_mask * coh_weight).clamp(0.0, 1.0);
            self.raw_mask[k] = match params.mode {
                IsolateMode::Bypass => 1.0,
                IsolateMode::Isolate => isolate_floor + (1.0 - isolate_floor) * target_match,
                IsolateMode::Mute => (1.0 - sep * pan_mask * band_mask).clamp(0.0, 1.0),
            };
        }

        // Smooth spectral gains across 3 bins to eliminate musical noise
        self.smooth_mask[0] = self.raw_mask[0];
        self.smooth_mask[nyquist] = self.raw_mask[nyquist];
        for k in 1..nyquist {
            self.smooth_mask[k] =
                0.25 * self.raw_mask[k - 1] + 0.50 * self.raw_mask[k] + 0.25 * self.raw_mask[k + 1];
        }

        // Apply conjugate-symmetric real gain to both channels (preserves natural stereo phase)
        self.buf_l[0] *= self.smooth_mask[0];
        self.buf_r[0] *= self.smooth_mask[0];
        self.buf_l[nyquist] *= self.smooth_mask[nyquist];
        self.buf_r[nyquist] *= self.smooth_mask[nyquist];
        for k in 1..nyquist {
            let g = self.smooth_mask[k];
            self.buf_l[k] *= g;
            self.buf_r[k] *= g;
            self.buf_l[FFT_SIZE - k] = self.buf_l[k].conj();
            self.buf_r[FFT_SIZE - k] = self.buf_r[k].conj();
        }

        self.fft_inv.process(&mut self.buf_l);
        self.fft_inv.process(&mut self.buf_r);

        // COLA normalization: 4x overlap of w^2 sums to 2.0, and rustfft inverse scales by FFT_SIZE
        let norm = 1.0 / (2.0 * FFT_SIZE as f32);
        for n in 0..FFT_SIZE {
            let w = self.window[n] * norm;
            self.out_accum_l[n] += self.buf_l[n].re * w;
            self.out_accum_r[n] += self.buf_r[n].re * w;
        }

        // Emit HOP_SIZE ready samples and shift output accumulator
        self.out_ready_l.copy_from_slice(&self.out_accum_l[..HOP_SIZE]);
        self.out_ready_r.copy_from_slice(&self.out_accum_r[..HOP_SIZE]);
        self.out_accum_l.copy_within(HOP_SIZE..FFT_SIZE, 0);
        self.out_accum_r.copy_within(HOP_SIZE..FFT_SIZE, 0);
        self.out_accum_l[FFT_SIZE - HOP_SIZE..].fill(0.0);
        self.out_accum_r[FFT_SIZE - HOP_SIZE..].fill(0.0);
        self.out_read = 0;

        // Exponentially smooth live azimuth radar
        let max_az = frame_az.iter().copied().fold(0.0_f32, f32::max);
        for b in 0..AZIMUTH_BINS {
            let v = if max_az > 1e-5 {
                frame_az[b] / max_az
            } else {
                0.0
            };
            self.live_azimuth[b] = 0.72 * self.live_azimuth[b] + 0.28 * v;
        }
    }

    fn update_radar_time_domain(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let mut el = 0.0_f32;
        let mut er = 0.0_f32;
        for i in 0..n {
            el += left[i].abs();
            er += right[i].abs();
        }
        for v in &mut self.live_azimuth {
            *v *= 0.90;
        }
        let sum = el + er;
        if sum > 1e-4 {
            let pan = ((4.0 / std::f32::consts::PI) * er.atan2(el) - 1.0).clamp(-1.0, 1.0);
            let center = (((pan + 1.0) * 0.5) * (AZIMUTH_BINS - 1) as f32).round() as isize;
            for d in -2..=2_isize {
                let idx = center + d;
                if idx >= 0 && (idx as usize) < AZIMUTH_BINS {
                    let w = 1.0 - (d.abs() as f32 * 0.3);
                    self.live_azimuth[idx as usize] =
                        (self.live_azimuth[idx as usize] + 0.25 * w).min(1.0);
                }
            }
        }
    }
}

/// Offline helper that compensates for the exact `(FFT_SIZE - HOP_SIZE)` STFT lookahead delay.
pub fn process_buffer_offline(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    params: &IsolateParams,
) -> (Vec<f32>, Vec<f32>) {
    if params.mode == IsolateMode::Bypass {
        return (left.to_vec(), right.to_vec());
    }
    let n = left.len().min(right.len());
    let latency = FFT_SIZE - HOP_SIZE;
    let mut proc = IsolateProcessor::new(sample_rate);

    let mut work_l = Vec::with_capacity(n + latency);
    let mut work_r = Vec::with_capacity(n + latency);
    work_l.extend_from_slice(&left[..n]);
    work_l.resize(n + latency, 0.0);
    work_r.extend_from_slice(&right[..n]);
    work_r.resize(n + latency, 0.0);

    proc.process_in_place(&mut work_l, &mut work_r, params);
    (work_l[latency..latency + n].to_vec(), work_r[latency..latency + n].to_vec())
}

#[inline]
fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return if x >= edge0 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
