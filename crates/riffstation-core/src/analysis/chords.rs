use rustfft::{num_complex::Complex, FftPlanner};

use crate::models::{BeatMarker, ChordEvent, ChordQuality, SongKey};

const CANDIDATE_QUALITIES: [ChordQuality; 10] = [
    ChordQuality::Maj,
    ChordQuality::Min,
    ChordQuality::Dom7,
    ChordQuality::Maj7,
    ChordQuality::Min7,
    ChordQuality::Power5,
    ChordQuality::Sus2,
    ChordQuality::Sus4,
    ChordQuality::Dim,
    ChordQuality::Aug,
];

const NUM_TONAL_STATES: usize = 120;
const NO_CHORD_STATE: usize = 120;
const NUM_STATES: usize = 121;

/// Log-frequency grid: MIDI 28 (E1, 41.2 Hz) through MIDI 95 (B6, 1975.5 Hz) at 3 bins/semitone.
const MIN_MIDI: usize = 28;
const NUM_NOTES: usize = 68; // MIDI 28..=95
const BINS_PER_SEMITONE: usize = 3;
const LOG_BINS: usize = NUM_NOTES * BINS_PER_SEMITONE; // 204 bins
const CROSSOVER_MIDI: usize = 60; // C4 (~261.6 Hz): low-band below, high-band at/above

/// Temperley (2001) Major & Minor key pitch-class profiles (strong pop/rock performance).
const TEMP_MAJOR: [f32; 12] = [
    5.0, 2.0, 3.5, 2.0, 4.5, 4.0, 2.0, 4.5, 2.0, 3.5, 1.5, 4.0,
];
const TEMP_MINOR: [f32; 12] = [
    5.0, 2.0, 3.5, 4.5, 2.0, 4.0, 2.0, 4.5, 3.5, 2.0, 1.5, 4.0,
];

#[derive(Clone, Copy)]
struct ChromaFrame {
    time_sec: f64,
    full: [f32; 12],
    bass: [f32; 12],
    harmonic_energy: f32,
    bass_energy: f32,
}

#[derive(Clone, Copy)]
struct AnalysisWindow {
    start_sec: f64,
    end_sec: f64,
    beat_index: usize,
    is_downbeat: bool,
    is_mid_bar: bool,
    is_half_beat: bool,
}

#[derive(Clone, Copy)]
struct WindowObservation {
    full: [f32; 12],
    bass: [f32; 12],
    rel_energy: f32,
    bass_presence: f32,
    hcdf: f32,
}

struct LogBinFilter {
    use_low_band: bool,
    weights: Vec<(usize, f32)>,
}

struct ChordTemplate {
    weights: [f32; 12],
    in_mask: [bool; 12],
    essential_pcs: Vec<usize>,
    third_pc: Option<usize>,
    inversion_pcs: Vec<usize>,
    chord_tone_pcs: Vec<usize>,
}

/// Detects beat-synchronized chords and global SongKey from mono audio.
pub fn detect_chords_and_key(
    mono: &[f32],
    sample_rate: u32,
    beats: &[BeatMarker],
    duration_sec: f64,
    tuning_cents: f32,
) -> (Vec<ChordEvent>, SongKey) {
    detect_chords_and_key_stereo(mono, mono, sample_rate, beats, duration_sec, tuning_cents)
}

/// Detects beat-synchronized chords and global SongKey using stereo power-spectrum fusion,
/// dual-resolution log-frequency spectrogram, 2D median-filter HPSS, NNLS harmonic deconvolution,
/// and a joint key-conditioned music-theoretic Viterbi HMM.
pub fn detect_chords_and_key_stereo(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    beats: &[BeatMarker],
    duration_sec: f64,
    tuning_cents: f32,
) -> (Vec<ChordEvent>, SongKey) {
    let n = left.len().min(right.len());
    if n == 0 || sample_rate == 0 || duration_sec <= 0.0 {
        return (
            Vec::new(),
            SongKey {
                root: 0,
                is_minor: false,
                confidence: 0.0,
            },
        );
    }

    let frames = compute_nnls_chroma_frames(&left[..n], &right[..n], sample_rate, tuning_cents);
    if frames.is_empty() {
        return (
            Vec::new(),
            SongKey {
                root: 0,
                is_minor: false,
                confidence: 0.0,
            },
        );
    }

    let candidate_keys = estimate_candidate_keys(&frames);
    let windows = build_analysis_windows(beats, duration_sec);
    if windows.is_empty() {
        return (Vec::new(), candidate_keys[0].clone());
    }

    let win_obs = aggregate_window_observations(&frames, &windows);
    let templates = build_chord_templates();
    let base_emissions = compute_base_emissions(&win_obs, &templates);

    // Joint key-conditioned Viterbi decoding: evaluate top candidate keys and pick highest-likelihood path
    let mut best_key = candidate_keys[0].clone();
    let mut best_total_score = f32::NEG_INFINITY;
    let mut best_path = vec![NO_CHORD_STATE; windows.len()];
    let mut best_emissions = base_emissions.clone();

    for cand_key in &candidate_keys {
        let mut keyed_emissions = base_emissions.clone();
        for t in 0..windows.len() {
            if win_obs[t].rel_energy >= 0.02 {
                for s in 0..NUM_TONAL_STATES {
                    let root = (s / 10) as u8;
                    let qual = CANDIDATE_QUALITIES[s % 10];
                    keyed_emissions[t][s] +=
                        diatonic_chord_prior(root, qual, cand_key.root, cand_key.is_minor);
                }
            }
        }

        let (path, total_score) =
            decode_chord_path(&keyed_emissions, &windows, &win_obs, DEFAULT_DECODE_MODE);
        // Combine Viterbi harmonic fit with a gentle global key-profile prior
        let joint_score = total_score + 0.15 * cand_key.confidence * (windows.len() as f32).sqrt();
        if joint_score > best_total_score {
            best_total_score = joint_score;
            best_key = cand_key.clone();
            best_path = path;
            best_emissions = keyed_emissions;
        }
    }

    let events = absorb_short_chord_events(build_chord_events(
        &best_path,
        &windows,
        &win_obs,
        &best_emissions,
        &templates,
    ));
    (events, best_key)
}

/// 15-tap Hann-windowed low-pass FIR decimation by 2x (cutoff ~0.42 Nyquist).
fn decimate_2x(sig: &[f32]) -> Vec<f32> {
    if sig.len() < 4 {
        return sig.to_vec();
    }
    const TAPS: usize = 15;
    const HALF: usize = TAPS / 2;
    let mut kernel = [0.0_f32; TAPS];
    let fc = 0.21_f32; // cycles per sample
    let mut sum = 0.0_f32;
    for i in 0..TAPS {
        let m = i as f32 - HALF as f32;
        let sinc = if m.abs() < 1e-6 {
            2.0 * fc
        } else {
            (std::f32::consts::TAU * fc * m).sin() / (std::f32::consts::PI * m)
        };
        let win = 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (TAPS - 1) as f32).cos());
        kernel[i] = sinc * win;
        sum += kernel[i];
    }
    for k in &mut kernel {
        *k /= sum;
    }

    let out_len = sig.len() / 2;
    let mut out = Vec::with_capacity(out_len);
    for o in 0..out_len {
        let center = o * 2;
        let mut acc = 0.0_f32;
        for (ti, &w) in kernel.iter().enumerate() {
            let idx = (center as isize + ti as isize - HALF as isize)
                .clamp(0, (sig.len() - 1) as isize) as usize;
            acc += sig[idx] * w;
        }
        out.push(acc);
    }
    out
}

fn build_hann_window(len: usize) -> (Vec<f32>, f32) {
    let mut w = Vec::with_capacity(len);
    let mut sum = 0.0_f32;
    for i in 0..len {
        let v = 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (len - 1) as f32).cos());
        sum += v;
        w.push(v);
    }
    (w, sum.max(1e-6))
}

fn fill_centered_windowed_fft_buf(
    sig: &[f32],
    center: usize,
    win: &[f32],
    win_inv_sum: f32,
    buf: &mut [Complex<f32>],
) {
    let win_len = win.len();
    let half_w = win_len / 2;
    let n = sig.len();
    for i in 0..win_len {
        let idx = center as isize + i as isize - half_w as isize;
        let s = if idx >= 0 && (idx as usize) < n {
            sig[idx as usize]
        } else {
            0.0
        };
        buf[i] = Complex::new(s * win[i] * win_inv_sum, 0.0);
    }
    for slot in &mut buf[win_len..] {
        *slot = Complex::new(0.0, 0.0);
    }
}

fn build_log_frequency_filterbank(
    sr_low: f32,
    low_fft_size: usize,
    sr_high: f32,
    high_fft_size: usize,
    tuning_cents: f32,
) -> Vec<LogBinFilter> {
    let a4_hz = 440.0_f32 * 2.0_f32.powf(tuning_cents / 1200.0);
    let crossover_bin = (CROSSOVER_MIDI - MIN_MIDI) * BINS_PER_SEMITONE;

    let mut filters = Vec::with_capacity(LOG_BINS);
    for b in 0..LOG_BINS {
        let use_low_band = b < crossover_bin;
        let (sr, fft_size) = if use_low_band {
            (sr_low, low_fft_size)
        } else {
            (sr_high, high_fft_size)
        };
        let nyq_bin = fft_size / 2;

        let midi_center = MIN_MIDI as f32 + b as f32 / BINS_PER_SEMITONE as f32;
        let midi_lo = midi_center - 1.0 / BINS_PER_SEMITONE as f32;
        let midi_hi = midi_center + 1.0 / BINS_PER_SEMITONE as f32;

        let f_c = a4_hz * 2.0_f32.powf((midi_center - 69.0) / 12.0);
        let f_lo = a4_hz * 2.0_f32.powf((midi_lo - 69.0) / 12.0);
        let f_hi = a4_hz * 2.0_f32.powf((midi_hi - 69.0) / 12.0);

        let bin_c = f_c * fft_size as f32 / sr;
        let bin_lo = f_lo * fft_size as f32 / sr;
        let bin_hi = f_hi * fft_size as f32 / sr;

        let k_start = (bin_lo.floor() as isize).clamp(1, (nyq_bin - 1) as isize) as usize;
        let k_end = (bin_hi.ceil() as isize).clamp(1, (nyq_bin - 1) as isize) as usize;

        let mut weights = Vec::new();
        let mut w_sum = 0.0_f32;
        for k in k_start..=k_end {
            let kf = k as f32;
            let w = if kf <= bin_c {
                ((kf - bin_lo) / (bin_c - bin_lo).max(1e-6)).clamp(0.0, 1.0)
            } else {
                ((bin_hi - kf) / (bin_hi - bin_c).max(1e-6)).clamp(0.0, 1.0)
            };
            if w > 1e-4 {
                weights.push((k, w));
                w_sum += w;
            }
        }

        // If filter is narrower than 1 FFT bin, linearly interpolate between the 2 bracketing bins
        if w_sum < 1e-4 {
            let k0 = (bin_c.floor() as isize).clamp(1, (nyq_bin - 2) as isize) as usize;
            let frac = (bin_c - k0 as f32).clamp(0.0, 1.0);
            weights.clear();
            weights.push((k0, 1.0 - frac));
            weights.push((k0 + 1, frac));
            w_sum = 1.0;
        }

        for (_, w) in &mut weights {
            *w /= w_sum;
        }

        filters.push(LogBinFilter {
            use_low_band,
            weights,
        });
    }
    filters
}

/// Builds sparse NNLS harmonic dictionary E (204 log-bins x 68 MIDI notes).
/// Each column models harmonics h = 1..=6 with decay 0.6^(h-1), L2-normalized.
fn build_harmonic_dictionary() -> Vec<Vec<(usize, f32)>> {
    let mut dict = Vec::with_capacity(NUM_NOTES);
    let decay = 0.60_f32;

    for n in 0..NUM_NOTES {
        let mut col = [0.0_f32; LOG_BINS];
        let base_bin = (n * BINS_PER_SEMITONE) as f32;

        for h in 1..=6_u32 {
            let amp = decay.powi((h - 1) as i32);
            let offset_bins = 12.0 * BINS_PER_SEMITONE as f32 * (h as f32).log2();
            let center = base_bin + offset_bins;
            if center >= (LOG_BINS as f32 + 1.5) {
                break;
            }
            let b_lo = ((center - 1.5).floor() as isize).max(0) as usize;
            let b_hi = ((center + 1.5).ceil() as isize).min((LOG_BINS - 1) as isize) as usize;
            for b in b_lo..=b_hi {
                let d = b as f32 - center;
                let w = (-0.5 * (d / 0.65).powi(2)).exp();
                col[b] += amp * w;
            }
        }

        let norm = col.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        let sparse: Vec<(usize, f32)> = col
            .iter()
            .enumerate()
            .filter(|&(_, &v)| v > 1e-4)
            .map(|(b, &v)| (b, v / norm))
            .collect();
        dict.push(sparse);
    }

    dict
}

fn median_in_place(buf: &mut [f32]) -> f32 {
    let mid = buf.len() / 2;
    let (_, med, _) = buf.select_nth_unstable_by(mid, |a, b| {
        a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)
    });
    *med
}

/// Applies 2D Median-Filter HPSS with a soft Wiener harmonic mask on the log-frequency spectrogram.
fn apply_hpss_harmonic_mask(spec: &mut [Vec<f32>]) {
    let num_frames = spec.len();
    if num_frames < 3 {
        return;
    }

    const TIME_HALF: usize = 8; // 17 frames (~0.79s)
    const FREQ_HALF: usize = 7; // 15 bins (5 semitones)

    let mut harm = vec![vec![0.0_f32; LOG_BINS]; num_frames];
    let mut perc = vec![vec![0.0_f32; LOG_BINS]; num_frames];

    // Horizontal (time) median filter -> sustained harmonic component
    let mut t_buf = [0.0_f32; TIME_HALF * 2 + 1];
    for b in 0..LOG_BINS {
        for t in 0..num_frames {
            let t0 = t.saturating_sub(TIME_HALF);
            let t1 = (t + TIME_HALF + 1).min(num_frames);
            let len = t1 - t0;
            for (i, ti) in (t0..t1).enumerate() {
                t_buf[i] = spec[ti][b];
            }
            harm[t][b] = median_in_place(&mut t_buf[..len]);
        }
    }

    // Vertical (frequency) median filter -> broadband percussive component
    let mut f_buf = [0.0_f32; FREQ_HALF * 2 + 1];
    for t in 0..num_frames {
        let row = &spec[t];
        for b in 0..LOG_BINS {
            let b0 = b.saturating_sub(FREQ_HALF);
            let b1 = (b + FREQ_HALF + 1).min(LOG_BINS);
            let len = b1 - b0;
            f_buf[..len].copy_from_slice(&row[b0..b1]);
            perc[t][b] = median_in_place(&mut f_buf[..len]);
        }
    }

    // Soft Wiener harmonic mask
    for t in 0..num_frames {
        for b in 0..LOG_BINS {
            let h2 = harm[t][b] * harm[t][b];
            let p2 = perc[t][b] * perc[t][b];
            let mask = h2 / (h2 + p2 + 1e-12);
            spec[t][b] *= mask;
        }
    }
}

/// Core front-end: stereo power-spectrum fusion -> dual-resolution log-frequency spectrogram
/// -> 2D median HPSS -> local spectral whitening -> NNLS harmonic deconvolution -> bass + harmonic chroma.
fn compute_nnls_chroma_frames(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    tuning_cents: f32,
) -> Vec<ChromaFrame> {
    let n = left.len().min(right.len());
    if n == 0 || sample_rate == 0 {
        return Vec::new();
    }

    let is_mono_identical = std::ptr::eq(left.as_ptr(), right.as_ptr()) && left.len() == right.len();

    let (high_decim, low_decim) = if sample_rate >= 32_000 {
        (2_usize, 4_usize)
    } else if sample_rate >= 16_000 {
        (1_usize, 2_usize)
    } else {
        (1_usize, 1_usize)
    };

    // Prepare decimated buffers for L (and R if stereo)
    let left_high: Vec<f32> = if high_decim == 2 {
        decimate_2x(&left[..n])
    } else {
        left[..n].to_vec()
    };
    let left_low: Vec<f32> = if low_decim == high_decim * 2 {
        decimate_2x(&left_high)
    } else {
        left_high.clone()
    };

    let (right_high, right_low) = if is_mono_identical {
        (Vec::new(), Vec::new())
    } else {
        let rh = if high_decim == 2 {
            decimate_2x(&right[..n])
        } else {
            right[..n].to_vec()
        };
        let rl = if low_decim == high_decim * 2 {
            decimate_2x(&rh)
        } else {
            rh.clone()
        };
        (rh, rl)
    };

    let sr_high = sample_rate as f32 / high_decim as f32;
    let sr_low = sample_rate as f32 / low_decim as f32;

    // Unified hop (~46.4 ms, multiple of low_decim)
    let raw_hop = ((sample_rate as f64 * 0.0464399).round() as usize).max(low_decim * 16);
    let hop_orig = ((raw_hop + low_decim / 2) / low_decim) * low_decim;
    let num_frames = ((n + hop_orig - 1) / hop_orig).max(1);

    let low_win_len = 4096_usize;
    let low_fft_size = 8192_usize; // 2x zero-padded -> ~1.35 Hz/bin at 11.025 kHz!
    let high_win_len = 4096_usize;
    let high_fft_size = 4096_usize; // ~5.38 Hz/bin at 22.05 kHz, 186 ms window

    let (low_win, low_win_sum) = build_hann_window(low_win_len);
    let (high_win, high_win_sum) = build_hann_window(high_win_len);
    let low_inv_sum = 1.0 / low_win_sum;
    let high_inv_sum = 1.0 / high_win_sum;

    let mut planner = FftPlanner::<f32>::new();
    let fft_low = planner.plan_fft_forward(low_fft_size);
    let fft_high = planner.plan_fft_forward(high_fft_size);

    let filters = build_log_frequency_filterbank(
        sr_low,
        low_fft_size,
        sr_high,
        high_fft_size,
        tuning_cents,
    );

    let mut low_buf = vec![Complex::new(0.0_f32, 0.0_f32); low_fft_size];
    let mut high_buf = vec![Complex::new(0.0_f32, 0.0_f32); high_fft_size];
    let mut low_pow = vec![0.0_f32; low_fft_size / 2 + 1];
    let mut high_pow = vec![0.0_f32; high_fft_size / 2 + 1];

    let mut log_spec = Vec::with_capacity(num_frames);
    let mut frame_times = Vec::with_capacity(num_frames);

    for f in 0..num_frames {
        let center_orig = (f * hop_orig + hop_orig / 2).min(n - 1);
        let center_low = (center_orig / low_decim).min(left_low.len().saturating_sub(1));
        let center_high = (center_orig / high_decim).min(left_high.len().saturating_sub(1));

        // Low-band power spectrum (L + R power fusion)
        fill_centered_windowed_fft_buf(&left_low, center_low, &low_win, low_inv_sum, &mut low_buf);
        fft_low.process(&mut low_buf);
        for k in 0..=low_fft_size / 2 {
            low_pow[k] = low_buf[k].norm_sqr();
        }
        if !is_mono_identical {
            fill_centered_windowed_fft_buf(
                &right_low,
                center_low,
                &low_win,
                low_inv_sum,
                &mut low_buf,
            );
            fft_low.process(&mut low_buf);
            for k in 0..=low_fft_size / 2 {
                low_pow[k] = 0.5 * (low_pow[k] + low_buf[k].norm_sqr());
            }
        }

        // Mid/High-band power spectrum (L + R power fusion)
        fill_centered_windowed_fft_buf(
            &left_high,
            center_high,
            &high_win,
            high_inv_sum,
            &mut high_buf,
        );
        fft_high.process(&mut high_buf);
        for k in 0..=high_fft_size / 2 {
            high_pow[k] = high_buf[k].norm_sqr();
        }
        if !is_mono_identical {
            fill_centered_windowed_fft_buf(
                &right_high,
                center_high,
                &high_win,
                high_inv_sum,
                &mut high_buf,
            );
            fft_high.process(&mut high_buf);
            for k in 0..=high_fft_size / 2 {
                high_pow[k] = 0.5 * (high_pow[k] + high_buf[k].norm_sqr());
            }
        }

        // Project onto 204-bin log-frequency magnitude spectrum
        let mut row = vec![0.0_f32; LOG_BINS];
        for (b, flt) in filters.iter().enumerate() {
            let pow_src = if flt.use_low_band {
                &low_pow
            } else {
                &high_pow
            };
            let mut p_acc = 0.0_f32;
            for &(k, w) in &flt.weights {
                p_acc += w * pow_src[k];
            }
            row[b] = p_acc.sqrt();
        }

        log_spec.push(row);
        frame_times.push(center_orig as f64 / sample_rate as f64);
    }

    // 2D Median-Filter HPSS: suppress drums, cymbals, and pick transients
    apply_hpss_harmonic_mask(&mut log_spec);

    // Compute loudness-invariant global reference scale for log compression
    let mut sum_mag = 0.0_f64;
    let mut count_mag = 0_usize;
    for row in &log_spec {
        for &v in row {
            if v > 1e-7 {
                sum_mag += v as f64;
                count_mag += 1;
            }
        }
    }
    let ref_level = if count_mag > 0 {
        ((sum_mag / count_mag as f64) as f32).max(1e-6)
    } else {
        1e-6
    };

    // Build sparse NNLS harmonic dictionary (204 bins x 68 notes)
    let dict = build_harmonic_dictionary();

    // Register folding weights for bass (MIDI 28..56) and harmonic/treble (MIDI 40..88)
    let mut bass_weights = [0.0_f32; NUM_NOTES];
    let mut harm_weights = [0.0_f32; NUM_NOTES];
    for n_idx in 0..NUM_NOTES {
        let midi = MIN_MIDI + n_idx;
        bass_weights[n_idx] = if midi <= 48 {
            1.0
        } else if midi < 56 {
            (56.0 - midi as f32) / 8.0
        } else {
            0.0
        };
        harm_weights[n_idx] = if midi < 40 {
            0.0
        } else if midi < 48 {
            0.25 + 0.75 * ((midi - 40) as f32 / 8.0)
        } else if midi <= 76 {
            1.0
        } else if midi <= 88 {
            1.0 - 0.80 * ((midi - 76) as f32 / 12.0)
        } else {
            0.15
        };
    }

    let mut out = Vec::with_capacity(num_frames);
    let mut prefix = [0.0_f32; LOG_BINS + 1];
    let mut y = [0.0_f32; LOG_BINS];
    let mut x = [0.0_f32; NUM_NOTES];
    let mut num = [0.0_f32; NUM_NOTES];
    let mut recon = [0.0_f32; LOG_BINS];

    const WHITEN_HALF: usize = 18; // ±6 semitones local spectral mean
    const NNLS_ITERS: usize = 14;

    for (t, row) in log_spec.iter().enumerate() {
        // Local spectral whitening + log compression
        prefix[0] = 0.0;
        for b in 0..LOG_BINS {
            prefix[b + 1] = prefix[b] + row[b];
        }
        let mut y_sum = 0.0_f32;
        for b in 0..LOG_BINS {
            let lo = b.saturating_sub(WHITEN_HALF);
            let hi = (b + WHITEN_HALF + 1).min(LOG_BINS);
            let local_mean = (prefix[hi] - prefix[lo]) / (hi - lo) as f32;
            let whitened = (row[b] - 0.80 * local_mean).max(0.0);
            let val = (1.0 + 12.0 * (whitened / ref_level)).ln();
            y[b] = val;
            y_sum += val;
        }

        if y_sum < 1e-5 {
            out.push(ChromaFrame {
                time_sec: frame_times[t],
                full: [0.0; 12],
                bass: [0.0; 12],
                harmonic_energy: 0.0,
                bass_energy: 0.0,
            });
            continue;
        }

        // Precompute E^T * y and initialize x >= 0
        for n_idx in 0..NUM_NOTES {
            let mut dot = 0.0_f32;
            for &(b, w) in &dict[n_idx] {
                dot += w * y[b];
            }
            num[n_idx] = dot;
            x[n_idx] = dot.max(1e-5);
        }

        // Lee-Seung multiplicative NNLS updates: min_{x >= 0} || E x - y ||^2
        for _ in 0..NNLS_ITERS {
            recon.fill(0.0);
            for n_idx in 0..NUM_NOTES {
                let xn = x[n_idx];
                if xn > 1e-7 {
                    for &(b, w) in &dict[n_idx] {
                        recon[b] += w * xn;
                    }
                }
            }
            for n_idx in 0..NUM_NOTES {
                let mut den = 1e-7_f32;
                for &(b, w) in &dict[n_idx] {
                    den += w * recon[b];
                }
                x[n_idx] *= num[n_idx] / den;
            }
        }

        // Fold deconvolved semitone activations into bass & harmonic chromas
        let mut full = [0.0_f32; 12];
        let mut bass = [0.0_f32; 12];
        let mut harmonic_energy = 0.0_f32;
        let mut bass_energy = 0.0_f32;

        for n_idx in 0..NUM_NOTES {
            let act = x[n_idx];
            if act <= 1e-6 {
                continue;
            }
            let pc = (MIN_MIDI + n_idx) % 12;
            let hw = harm_weights[n_idx];
            if hw > 0.0 {
                let v = act * hw;
                full[pc] += v;
                harmonic_energy += v;
            }
            let bw = bass_weights[n_idx];
            if bw > 0.0 {
                let v = act * bw;
                bass[pc] += v;
                bass_energy += v;
            }
        }

        out.push(ChromaFrame {
            time_sec: frame_times[t],
            full,
            bass,
            harmonic_energy,
            bass_energy,
        });
    }

    // Temporal median smoothing (9 frames ≈ 0.42s) on harmonic chroma to suppress transient
    // vocal melody notes and guitar fills before beat aggregation.
    if out.len() >= 5 {
        const MED_HALF: usize = 4; // 9-frame window
        let orig_full: Vec<[f32; 12]> = out.iter().map(|f| f.full).collect();
        let mut buf = [0.0_f32; MED_HALF * 2 + 1];
        for t in 0..out.len() {
            let lo = t.saturating_sub(MED_HALF);
            let hi = (t + MED_HALF + 1).min(out.len());
            let len = hi - lo;
            for pc in 0..12 {
                for (i, ti) in (lo..hi).enumerate() {
                    buf[i] = orig_full[ti][pc];
                }
                out[t].full[pc] = median_in_place(&mut buf[..len]);
            }
        }
    }

    out
}

fn build_analysis_windows(beats: &[BeatMarker], duration_sec: f64) -> Vec<AnalysisWindow> {
    let mut raw_windows: Vec<AnalysisWindow> = Vec::new();
    if beats.len() >= 2 {
        if beats[0].time_sec > 0.25 {
            raw_windows.push(AnalysisWindow {
                start_sec: 0.0,
                end_sec: beats[0].time_sec,
                beat_index: 0,
                is_downbeat: true,
                is_mid_bar: false,
                is_half_beat: false,
            });
        }
        for i in 0..beats.len() {
            let start = if i == 0 && beats[0].time_sec <= 0.25 {
                0.0
            } else {
                beats[i].time_sec
            };
            let end = if i + 1 < beats.len() {
                beats[i + 1].time_sec
            } else {
                duration_sec
            };
            if end > start + 0.04 {
                raw_windows.push(AnalysisWindow {
                    start_sec: start,
                    end_sec: end,
                    beat_index: i,
                    is_downbeat: beats[i].is_downbeat,
                    is_mid_bar: beats[i].beat_in_bar == 2,
                    is_half_beat: false,
                });
            }
        }
    } else {
        let step = 0.5_f64;
        let mut idx = 0_usize;
        let mut t = 0.0;
        while t < duration_sec {
            let end = (t + step).min(duration_sec);
            raw_windows.push(AnalysisWindow {
                start_sec: t,
                end_sec: end,
                beat_index: idx,
                is_downbeat: idx % 4 == 0,
                is_mid_bar: idx % 4 == 2,
                is_half_beat: false,
            });
            t = end;
            idx += 1;
        }
    }

    // Subdivide slow beats (> 0.72s, i.e., < ~83 BPM) into half-beat windows to catch mid-beat changes
    let mut windows = Vec::with_capacity(raw_windows.len());
    for w in raw_windows {
        if (w.end_sec - w.start_sec) > 0.72 {
            let mid = 0.5 * (w.start_sec + w.end_sec);
            windows.push(AnalysisWindow {
                start_sec: w.start_sec,
                end_sec: mid,
                beat_index: w.beat_index,
                is_downbeat: w.is_downbeat,
                is_mid_bar: w.is_mid_bar,
                is_half_beat: false,
            });
            windows.push(AnalysisWindow {
                start_sec: mid,
                end_sec: w.end_sec,
                beat_index: w.beat_index,
                is_downbeat: false,
                is_mid_bar: false,
                is_half_beat: true,
            });
        } else {
            windows.push(w);
        }
    }

    windows
}

fn trimmed_mean(vals: &mut [f32]) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    if vals.len() <= 2 {
        return vals.iter().sum::<f32>() / vals.len() as f32;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let trim = (vals.len() / 5).min((vals.len() - 1) / 2);
    let slice = &vals[trim..vals.len() - trim];
    slice.iter().sum::<f32>() / slice.len() as f32
}

fn aggregate_window_observations(
    frames: &[ChromaFrame],
    windows: &[AnalysisWindow],
) -> Vec<WindowObservation> {
    let max_harm_energy = frames
        .iter()
        .map(|f| f.harmonic_energy)
        .fold(0.0_f32, f32::max)
        .max(1e-6);

    let mut obs: Vec<WindowObservation> = Vec::with_capacity(windows.len());
    let mut pc_vals = Vec::<f32>::with_capacity(32);

    for (w_idx, w) in windows.iter().enumerate() {
        let dur = w.end_sec - w.start_sec;
        // Skip initial strum/kick transient without bleeding past w.end_sec
        let skip = (dur * 0.12).min(0.035);
        let lo_t = w.start_sec + skip;
        let hi_t = (w.end_sec - 0.005).max(lo_t);

        let mut matched: Vec<&ChromaFrame> = frames
            .iter()
            .filter(|fr| fr.time_sec >= lo_t && fr.time_sec <= hi_t)
            .collect();

        if matched.is_empty() {
            matched = frames
                .iter()
                .filter(|fr| fr.time_sec >= w.start_sec && fr.time_sec <= w.end_sec)
                .collect();
        }
        if matched.is_empty() {
            let mid = 0.5 * (w.start_sec + w.end_sec);
            if let Some(nearest) = frames.iter().min_by(|a, b| {
                (a.time_sec - mid)
                    .abs()
                    .partial_cmp(&(b.time_sec - mid).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            }) {
                matched.push(nearest);
            }
        }

        let mut full = [0.0_f32; 12];
        let mut bass = [0.0_f32; 12];

        for pc in 0..12 {
            pc_vals.clear();
            for fr in &matched {
                pc_vals.push(fr.full[pc]);
            }
            full[pc] = trimmed_mean(&mut pc_vals);

            pc_vals.clear();
            for fr in &matched {
                pc_vals.push(fr.bass[pc]);
            }
            bass[pc] = trimmed_mean(&mut pc_vals);
        }

        let avg_harm_e = if matched.is_empty() {
            0.0
        } else {
            matched.iter().map(|f| f.harmonic_energy).sum::<f32>() / matched.len() as f32
        };
        let avg_bass_e = if matched.is_empty() {
            0.0
        } else {
            matched.iter().map(|f| f.bass_energy).sum::<f32>() / matched.len() as f32
        };

        normalize_l2(&mut full);
        normalize_l2(&mut bass);

        let rel_energy = (avg_harm_e / max_harm_energy).clamp(0.0, 1.0);
        // Bass presence indicator in [0, 1] — low for bassless high-register solo instruments
        let bass_presence = ((avg_bass_e / (avg_harm_e + 1e-6)) * 1.6).clamp(0.0, 1.0);

        let hcdf = if w_idx == 0 {
            0.0
        } else {
            let prev = &obs[w_idx - 1].full;
            let mut dot = 0.0_f32;
            for pc in 0..12 {
                dot += prev[pc] * full[pc];
            }
            (1.0 - dot).clamp(0.0, 1.0)
        };

        obs.push(WindowObservation {
            full,
            bass,
            rel_energy,
            bass_presence,
            hcdf,
        });
    }

    obs
}

fn build_chord_templates() -> Vec<ChordTemplate> {
    let mut templates = Vec::with_capacity(NUM_TONAL_STATES);
    for root in 0..12_u8 {
        for &qual in &CANDIDATE_QUALITIES {
            let mut weights = [0.0_f32; 12];
            let mut in_mask = [false; 12];
            let mut chord_tone_pcs = Vec::new();
            let mut essential_pcs = Vec::new();
            let mut inversion_pcs = Vec::new();
            let mut third_pc = None;

            for &(interval, weight) in qual.intervals() {
                let pc = ((root + interval) % 12) as usize;
                weights[pc] = weight;
                in_mask[pc] = true;
                chord_tone_pcs.push(pc);
                if interval == 3 || interval == 4 {
                    third_pc = Some(pc);
                }

                // Defining tones that must be present for this quality (3rd, 7th, sus2/4, dim5/aug5)
                if interval != 0 && interval != 7 {
                    essential_pcs.push(pc);
                }
                if interval != 0 {
                    inversion_pcs.push(pc);
                }
            }
            if qual == ChordQuality::Power5 {
                // Both root and fifth are essential for Power5
                essential_pcs.push(((root + 7) % 12) as usize);
            }

            normalize_l2(&mut weights);
            templates.push(ChordTemplate {
                weights,
                in_mask,
                essential_pcs,
                third_pc,
                inversion_pcs,
                chord_tone_pcs,
            });
        }
    }
    templates
}

/// Scales the missing-third penalty. A quiet third is common in real recordings, so it should not
/// push a major or minor triad towards a sus chord. Fifth and seventh penalties are unchanged.
const MISSING_THIRD_PENALTY_FACTOR: f32 = 0.5;

fn compute_base_emissions(
    win_obs: &[WindowObservation],
    templates: &[ChordTemplate],
) -> Vec<[f32; NUM_STATES]> {
    let mut emissions = vec![[0.0_f32; NUM_STATES]; win_obs.len()];

    for (t_idx, obs) in win_obs.iter().enumerate() {
        let bass_scale = 0.28 * obs.bass_presence.clamp(0.15, 1.0);

        for s in 0..NUM_TONAL_STATES {
            let root = s / 10;
            let qual = CANDIDATE_QUALITIES[s % 10];
            let tpl = &templates[s];

            // 1. Cosine similarity with clean NNLS harmonic chroma
            let mut dot = 0.0_f32;
            let mut out_sq = 0.0_f32;
            for pc in 0..12 {
                if tpl.in_mask[pc] {
                    dot += obs.full[pc] * tpl.weights[pc];
                } else {
                    out_sq += obs.full[pc] * obs.full[pc];
                }
            }
            // 2. Non-chord-tone penalty: penalize chords that leave loud pitch classes unexplained
            let out_penalty = 0.30 * out_sq.sqrt();

            // 3. Missing essential tone penalty (prevents C -> Cmaj7 when B is absent, or D5 -> D when F# is absent)
            let mut missing_penalty = 0.0_f32;
            for &epc in &tpl.essential_pcs {
                let factor = if tpl.third_pc == Some(epc) {
                    MISSING_THIRD_PENALTY_FACTOR
                } else {
                    1.0
                };
                let deficit = (0.22 - obs.full[epc]).max(0.0);
                missing_penalty += 0.65 * factor * deficit;
            }

            // 4. Inversion-aware bass confirmation
            let bass_root = obs.bass[root];
            let bass_inv = tpl
                .inversion_pcs
                .iter()
                .map(|&pc| obs.bass[pc])
                .fold(0.0_f32, f32::max);
            let mut bass_out = 0.0_f32;
            for pc in 0..12 {
                if !tpl.in_mask[pc] {
                    bass_out = bass_out.max(obs.bass[pc]);
                }
            }
            let bass_score = bass_scale * (1.0 * bass_root + 0.45 * bass_inv - 0.35 * bass_out);

            // 5. Calibrated quality complexity prior
            let quality_prior = match qual {
                ChordQuality::Maj | ChordQuality::Min => 0.045,
                ChordQuality::Dom7 | ChordQuality::Min7 | ChordQuality::Maj7 => 0.025,
                ChordQuality::Power5 => -0.015,
                ChordQuality::Sus2 | ChordQuality::Sus4 => -0.020,
                ChordQuality::Dim | ChordQuality::Aug => -0.040,
                ChordQuality::NoChord => 0.0,
            };

            let score = dot - out_penalty - missing_penalty + bass_score + quality_prior;
            emissions[t_idx][s] = if obs.rel_energy < 0.02 {
                score - 0.80
            } else {
                score
            };
        }

        // State 120: NoChord
        emissions[t_idx][NO_CHORD_STATE] = if obs.rel_energy < 0.025 {
            0.90
        } else if obs.rel_energy < 0.05 {
            0.40
        } else {
            0.05
        };
    }

    emissions
}

/// Returns a music-theoretic prior for a full `(root, quality)` pair in the candidate key.
fn diatonic_chord_prior(root: u8, qual: ChordQuality, key_root: u8, is_minor: bool) -> f32 {
    let rel = (root as i32 - key_root as i32).rem_euclid(12) as u8;
    if !is_minor {
        // Major key: I, ii, iii, IV, V, vi, vii°
        let is_diatonic = matches!(
            (rel, qual),
            (0, ChordQuality::Maj | ChordQuality::Maj7 | ChordQuality::Sus2 | ChordQuality::Sus4 | ChordQuality::Power5)
                | (2, ChordQuality::Min | ChordQuality::Min7)
                | (4, ChordQuality::Min | ChordQuality::Min7)
                | (5, ChordQuality::Maj | ChordQuality::Maj7 | ChordQuality::Power5)
                | (7, ChordQuality::Maj | ChordQuality::Dom7 | ChordQuality::Sus4 | ChordQuality::Power5)
                | (9, ChordQuality::Min | ChordQuality::Min7 | ChordQuality::Power5)
                | (11, ChordQuality::Dim)
        );
        if is_diatonic {
            return 0.055;
        }
        // Secondary dominants (V/V=II7, V/vi=III7, V/ii=VI7, V/IV=I7) & modal interchange (bVII, iv, bVI)
        let is_borrowed = matches!(
            (rel, qual),
            (0, ChordQuality::Dom7)
                | (2, ChordQuality::Maj | ChordQuality::Dom7)
                | (4, ChordQuality::Maj | ChordQuality::Dom7)
                | (5, ChordQuality::Min | ChordQuality::Min7)
                | (8, ChordQuality::Maj)
                | (9, ChordQuality::Maj | ChordQuality::Dom7)
                | (10, ChordQuality::Maj | ChordQuality::Power5)
        );
        if is_borrowed {
            return 0.022;
        }
        0.0
    } else {
        // Minor key (natural + harmonic): i, ii°, III, iv, v/V/V7, VI, VII
        let is_diatonic = matches!(
            (rel, qual),
            (0, ChordQuality::Min | ChordQuality::Min7 | ChordQuality::Sus2 | ChordQuality::Sus4 | ChordQuality::Power5)
                | (2, ChordQuality::Dim | ChordQuality::Min | ChordQuality::Min7)
                | (3, ChordQuality::Maj | ChordQuality::Maj7 | ChordQuality::Power5)
                | (5, ChordQuality::Min | ChordQuality::Min7 | ChordQuality::Power5)
                | (7, ChordQuality::Min | ChordQuality::Min7 | ChordQuality::Maj | ChordQuality::Dom7 | ChordQuality::Power5)
                | (8, ChordQuality::Maj | ChordQuality::Maj7 | ChordQuality::Power5)
                | (10, ChordQuality::Maj | ChordQuality::Dom7 | ChordQuality::Power5)
        );
        if is_diatonic {
            return 0.055;
        }
        // Common borrowings in minor: Dorian IV (Maj/Dom7), V/V (II7), Picardy I (Maj)
        let is_borrowed = matches!(
            (rel, qual),
            (0, ChordQuality::Maj)
                | (2, ChordQuality::Maj | ChordQuality::Dom7)
                | (5, ChordQuality::Maj | ChordQuality::Dom7)
                | (11, ChordQuality::Dim)
        );
        if is_borrowed {
            return 0.022;
        }
        0.0
    }
}

/// Circle-of-fifths / tonal proximity transition bonus between two tonal chord roots.
fn root_transition_bonus(prev_root: usize, next_root: usize) -> f32 {
    let diff = ((next_root as isize - prev_root as isize).rem_euclid(12)) as usize;
    match diff {
        0 => 0.025,       // Same root (e.g. Dsus4 -> D, Am -> Am7)
        5 | 7 => 0.024,   // Perfect 4th / 5th (V -> I, IV -> I, ii -> V)
        3 | 4 | 8 | 9 => 0.014, // Relative / mediant (I -> vi, vi -> IV)
        2 | 10 => 0.012,  // Stepwise (IV -> V, bVII -> I)
        _ => -0.015,      // Semitone / tritone jump
    }
}

fn run_viterbi(
    emissions: &[[f32; NUM_STATES]],
    windows: &[AnalysisWindow],
    win_obs: &[WindowObservation],
) -> (Vec<usize>, f32) {
    let n_win = windows.len();
    let mut dp = vec![[f32::NEG_INFINITY; NUM_STATES]; n_win];
    let mut backptr = vec![[0_usize; NUM_STATES]; n_win];

    dp[0] = emissions[0];

    for t in 1..n_win {
        let w = windows[t];
        let base_stay = if w.is_downbeat && !w.is_half_beat {
            0.22_f32
        } else if w.is_mid_bar && !w.is_half_beat {
            0.38_f32
        } else if !w.is_half_beat {
            0.52_f32
        } else {
            0.62_f32
        };
        // Modulate stay bonus by HCDF with a protective floor (0.50) so vocal melody movement
        // cannot collapse self-transition stability and over-segment the track.
        let hcdf_scale = (1.15 - 0.65 * win_obs[t].hcdf).clamp(0.50, 1.15);
        let stay_bonus = base_stay * hcdf_scale;

        // Track top-2 previous states per root (12 roots + NoChord) for fast exact-ish transitions:
        // Since root_transition_bonus depends only on (prev_root, next_root), for each prev_root
        // we only ever need the single best previous state with that root! O(12 * 121) instead of O(121^2).
        let mut best_by_root = [(0_usize, f32::NEG_INFINITY); 12];
        for ps in 0..NUM_TONAL_STATES {
            let r = ps / 10;
            let val = dp[t - 1][ps];
            if val > best_by_root[r].1 {
                best_by_root[r] = (ps, val);
            }
        }
        let prev_nc_val = dp[t - 1][NO_CHORD_STATE];

        // Transition into tonal states
        for s in 0..NUM_TONAL_STATES {
            let next_root = s / 10;
            let mut best_prev = s;
            let mut best_val = dp[t - 1][s] + stay_bonus;

            for (pr, &(ps, pval)) in best_by_root.iter().enumerate() {
                if ps == s {
                    continue;
                }
                let cand = pval + root_transition_bonus(pr, next_root);
                if cand > best_val {
                    best_val = cand;
                    best_prev = ps;
                }
            }
            if prev_nc_val > best_val {
                best_val = prev_nc_val;
                best_prev = NO_CHORD_STATE;
            }

            dp[t][s] = best_val + emissions[t][s];
            backptr[t][s] = best_prev;
        }

        // Transition into NoChord state
        let mut best_prev_nc = NO_CHORD_STATE;
        let mut best_val_nc = prev_nc_val + stay_bonus;
        for &(ps, pval) in &best_by_root {
            if pval > best_val_nc {
                best_val_nc = pval;
                best_prev_nc = ps;
            }
        }
        dp[t][NO_CHORD_STATE] = best_val_nc + emissions[t][NO_CHORD_STATE];
        backptr[t][NO_CHORD_STATE] = best_prev_nc;
    }

    let mut path = vec![0_usize; n_win];
    let mut last_best = 0_usize;
    let mut last_val = f32::NEG_INFINITY;
    for s in 0..NUM_STATES {
        if dp[n_win - 1][s] > last_val {
            last_val = dp[n_win - 1][s];
            last_best = s;
        }
    }
    path[n_win - 1] = last_best;
    for t in (1..n_win).rev() {
        path[t - 1] = backptr[t][path[t]];
    }

    (path, last_val)
}

/// Which Viterbi state space the chord decoder searches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DecodeMode {
    /// One Viterbi pass over every candidate quality.
    #[allow(dead_code)] // Not the default. Selected by tests to check the previous behaviour.
    FullVocabulary,
    /// Viterbi over major, minor and NoChord only, then a per-segment upgrade to a richer label.
    TwoStage,
}

const DEFAULT_DECODE_MODE: DecodeMode = DecodeMode::TwoStage;

/// A richer label (sus, 7th, power5) must beat its segment's triad by this mean emission margin.
const RICH_LABEL_MARGIN: f32 = 0.05;

fn decode_chord_path(
    emissions: &[[f32; NUM_STATES]],
    windows: &[AnalysisWindow],
    win_obs: &[WindowObservation],
    mode: DecodeMode,
) -> (Vec<usize>, f32) {
    match mode {
        DecodeMode::FullVocabulary => run_viterbi(emissions, windows, win_obs),
        DecodeMode::TwoStage => decode_two_stage(emissions, windows, win_obs),
    }
}

/// Stage 1 decodes the harmonic skeleton over major, minor and NoChord. Stage 2 then relabels
/// each triad window with the best richer label of the same root, but only when that label beats
/// the triad by `RICH_LABEL_MARGIN`. The decision is per window, not per triad run, because one
/// triad run can span a power chord and a sus chord on the same root.
fn decode_two_stage(
    emissions: &[[f32; NUM_STATES]],
    windows: &[AnalysisWindow],
    win_obs: &[WindowObservation],
) -> (Vec<usize>, f32) {
    let mut triad_emissions = emissions.to_vec();
    for row in &mut triad_emissions {
        for s in 0..NUM_TONAL_STATES {
            if !matches!(CANDIDATE_QUALITIES[s % 10], ChordQuality::Maj | ChordQuality::Min) {
                row[s] = f32::NEG_INFINITY;
            }
        }
    }
    let (triad_path, score) = run_viterbi(&triad_emissions, windows, win_obs);

    let mut path = triad_path.clone();
    for (t, &st) in triad_path.iter().enumerate() {
        if st == NO_CHORD_STATE {
            continue;
        }
        let root = st / 10;
        let richer: &[ChordQuality] = match CANDIDATE_QUALITIES[st % 10] {
            ChordQuality::Maj => &[
                ChordQuality::Dom7,
                ChordQuality::Maj7,
                ChordQuality::Power5,
                ChordQuality::Sus2,
                ChordQuality::Sus4,
                ChordQuality::Aug,
            ],
            ChordQuality::Min => &[
                ChordQuality::Min7,
                ChordQuality::Power5,
                ChordQuality::Sus2,
                ChordQuality::Sus4,
                ChordQuality::Dim,
            ],
            _ => &[],
        };
        let mut best = (st, emissions[t][st] + RICH_LABEL_MARGIN);
        for &rich in richer {
            let rich_index = CANDIDATE_QUALITIES
                .iter()
                .position(|&q| q == rich)
                .unwrap_or(0);
            let rich_state = root * 10 + rich_index;
            if emissions[t][rich_state] > best.1 {
                best = (rich_state, emissions[t][rich_state]);
            }
        }
        path[t] = best.0;
    }

    (path, score)
}

fn detect_window_bass(
    st: usize,
    obs: &WindowObservation,
    templates: &[ChordTemplate],
) -> Option<u8> {
    if st == NO_CHORD_STATE || obs.bass_presence <= 0.25 {
        return None;
    }
    let root = (st / 10) as u8;
    let tpl = &templates[st];
    let (best_b, best_bv) = obs
        .bass
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or((root as usize, 0.0));
    let root_bv = obs.bass[root as usize];
    let is_chord_tone = tpl.chord_tone_pcs.contains(&best_b);

    if best_b as u8 != root
        && ((is_chord_tone && best_bv > root_bv * 1.45 && best_bv > 0.45)
            || (!is_chord_tone && best_bv > root_bv * 2.20 && best_bv > 0.72))
    {
        Some(best_b as u8)
    } else {
        None
    }
}

fn build_chord_events(
    path: &[usize],
    windows: &[AnalysisWindow],
    win_obs: &[WindowObservation],
    emissions: &[[f32; NUM_STATES]],
    templates: &[ChordTemplate],
) -> Vec<ChordEvent> {
    let n_win = windows.len();
    if n_win == 0 {
        return Vec::new();
    }

    // 1. Resolve per-window slash/inversion bass BEFORE merging so walking-bass progressions
    //    like C -> C/E -> F or Am -> Am/G -> F are preserved as distinct ChordEvents.
    let mut win_bass: Vec<Option<u8>> = (0..n_win)
        .map(|t| detect_window_bass(path[t], &win_obs[t], templates))
        .collect();

    // 2. Suppress isolated 1-window bass blips surrounded by the same chord + bass on both sides
    for t in 1..n_win.saturating_sub(1) {
        if path[t - 1] == path[t]
            && path[t + 1] == path[t]
            && win_bass[t - 1] == win_bass[t + 1]
            && win_bass[t] != win_bass[t - 1]
        {
            win_bass[t] = win_bass[t - 1];
        }
    }

    // 3. Merge consecutive windows with identical (state, bass) into clean ChordEvents
    let mut events = Vec::<ChordEvent>::new();
    let mut i = 0;

    while i < n_win {
        let st = path[i];
        let b_tag = win_bass[i];
        let mut j = i + 1;
        while j < n_win && path[j] == st && win_bass[j] == b_tag {
            j += 1;
        }

        let seg_len = (j - i) as f32;
        let start_sec = windows[i].start_sec;
        let end_sec = windows[j - 1].end_sec;
        let start_beat = windows[i].beat_index;
        let end_beat = windows[j - 1].beat_index + 1;

        let (root, quality) = if st == NO_CHORD_STATE {
            (0_u8, ChordQuality::NoChord)
        } else {
            ((st / 10) as u8, CANDIDATE_QUALITIES[st % 10])
        };

        let mut conf_sum = 0.0_f32;
        for k in i..j {
            conf_sum += emissions[k][st];
        }
        let conf = (conf_sum / seg_len).clamp(0.0, 1.0);

        events.push(ChordEvent {
            id: events.len(),
            start_sec,
            end_sec,
            start_beat,
            end_beat,
            root,
            quality,
            bass: b_tag,
            confidence: conf,
            user_edited: false,
        });

        i = j;
    }

    events
}

/// Chord events shorter than this are absorbed into an adjacent chord event (about 2 beats at 120 BPM).
const MIN_CHORD_EVENT_SEC: f64 = 1.0;

/// Absorbs chord events shorter than `MIN_CHORD_EVENT_SEC` into an adjacent chord event.
///
/// A neighbour with the same root is preferred, otherwise the longer neighbour. The receiving
/// neighbour keeps its own root, quality and bass. NoChord events are never absorbed and never
/// receive a merge, so no merge spans a NoChord region.
fn absorb_short_chord_events(mut events: Vec<ChordEvent>) -> Vec<ChordEvent> {
    fn is_chord(e: &ChordEvent) -> bool {
        e.quality != ChordQuality::NoChord
    }
    fn duration(e: &ChordEvent) -> f64 {
        e.end_sec - e.start_sec
    }
    // Returns the index of the neighbour that should absorb events[idx], if any.
    fn merge_target(events: &[ChordEvent], idx: usize) -> Option<usize> {
        let event = &events[idx];
        if !is_chord(event) || duration(event) >= MIN_CHORD_EVENT_SEC {
            return None;
        }
        let prev = (idx > 0 && is_chord(&events[idx - 1])).then(|| idx - 1);
        let next = (idx + 1 < events.len() && is_chord(&events[idx + 1])).then(|| idx + 1);
        match (prev, next) {
            (Some(p), Some(n)) => Some(if events[p].root == event.root {
                p
            } else if events[n].root == event.root {
                n
            } else if duration(&events[n]) > duration(&events[p]) {
                n
            } else {
                p
            }),
            (Some(p), None) => Some(p),
            (None, Some(n)) => Some(n),
            (None, None) => None,
        }
    }

    while let Some((idx, target)) =
        (0..events.len()).find_map(|i| merge_target(&events, i).map(|t| (i, t)))
    {
        let (start_sec, end_sec, start_beat, end_beat) = {
            let e = &events[idx];
            (e.start_sec, e.end_sec, e.start_beat, e.end_beat)
        };
        let neighbour = &mut events[target];
        if target < idx {
            neighbour.end_sec = end_sec;
            neighbour.end_beat = end_beat;
        } else {
            neighbour.start_sec = start_sec;
            neighbour.start_beat = start_beat;
        }
        events.remove(idx);
    }

    for (i, e) in events.iter_mut().enumerate() {
        e.id = i;
    }
    events
}

fn pearson_correlation(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    let mean_a = a.iter().sum::<f32>() / 12.0;
    let mean_b = b.iter().sum::<f32>() / 12.0;
    let mut num = 0.0_f32;
    let mut da2 = 0.0_f32;
    let mut db2 = 0.0_f32;
    for i in 0..12 {
        let da = a[i] - mean_a;
        let db = b[i] - mean_b;
        num += da * db;
        da2 += da * da;
        db2 += db * db;
    }
    let denom = (da2 * db2).sqrt();
    if denom > 1e-6 {
        num / denom
    } else {
        0.0
    }
}

/// Estimates top-4 candidate keys using Temperley (2001) pitch-class profiles and Pearson correlation.
/// Always ensures the relative major/minor of the top-ranked key is included for joint Viterbi comparison.
fn estimate_candidate_keys(frames: &[ChromaFrame]) -> Vec<SongKey> {
    let mut global_chroma = [0.0_f32; 12];
    for fr in frames {
        let w = fr.harmonic_energy;
        for pc in 0..12 {
            global_chroma[pc] += (fr.full[pc] + 0.45 * fr.bass[pc]) * w;
        }
    }
    normalize_l2(&mut global_chroma);

    let mut all_keys: Vec<(SongKey, f32)> = Vec::with_capacity(24);
    for root in 0..12_u8 {
        let mut rotated = [0.0_f32; 12];
        for i in 0..12 {
            rotated[i] = global_chroma[(root as usize + i) % 12];
        }
        let corr_maj = pearson_correlation(&rotated, &TEMP_MAJOR);
        let corr_min = pearson_correlation(&rotated, &TEMP_MINOR);

        all_keys.push((
            SongKey {
                root,
                is_minor: false,
                confidence: ((corr_maj + 1.0) * 0.5).clamp(0.0, 1.0),
            },
            corr_maj,
        ));
        all_keys.push((
            SongKey {
                root,
                is_minor: true,
                confidence: ((corr_min + 1.0) * 0.5).clamp(0.0, 1.0),
            },
            corr_min,
        ));
    }

    all_keys.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    let mut top: Vec<SongKey> = all_keys.iter().take(4).map(|(k, _)| k.clone()).collect();
    if let Some(first) = top.first().cloned() {
        let rel_root = if first.is_minor {
            (first.root + 3) % 12
        } else {
            (first.root + 9) % 12
        };
        let rel_minor = !first.is_minor;
        if !top.iter().any(|k| k.root == rel_root && k.is_minor == rel_minor) {
            if let Some((rel_key, _)) = all_keys
                .iter()
                .find(|(k, _)| k.root == rel_root && k.is_minor == rel_minor)
            {
                if top.len() >= 4 {
                    top[3] = rel_key.clone();
                } else {
                    top.push(rel_key.clone());
                }
            }
        }
    }

    top
}

fn normalize_l2(v: &mut [f32; 12]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tuning::estimate_tuning_cents;

    const TEST_SR: u32 = 44_100;

    fn midi_hz(midi: u8, detune_cents: f64) -> f64 {
        440.0 * 2.0_f64.powf(((midi as f64 - 69.0) + detune_cents / 100.0) / 12.0)
    }

    /// Synthesizes a realistic guitar/piano chord progression with rich overtones, bass, and optional drums.
    fn synth_progression(
        segments: &[(f64, u8, &[u8])], // (dur_sec, bass_midi, chord_midis) — empty chord_midis = silence
        bpm: f64,
        detune_cents: f64,
        with_drums: bool,
        invert_right_guitar: bool,
    ) -> (Vec<f32>, Vec<f32>, Vec<BeatMarker>, f64) {
        let total_sec: f64 = segments.iter().map(|s| s.0).sum();
        let total_frames = (total_sec * TEST_SR as f64).round() as usize;
        let mut left = vec![0.0_f32; total_frames];
        let mut right = vec![0.0_f32; total_frames];

        let mut cursor_sec = 0.0_f64;
        for &(dur, bass_midi, chord_midis) in segments {
            let start_f = (cursor_sec * TEST_SR as f64).round() as usize;
            let end_f = ((cursor_sec + dur) * TEST_SR as f64)
                .round()
                .min(total_frames as f64) as usize;

            if !chord_midis.is_empty() {
                // Rich plucked-string chord harmonics (h = 1..5)
                for &m in chord_midis {
                    let freq = midi_hz(m, detune_cents);
                    for f in start_f..end_f {
                        let t = (f - start_f) as f64 / TEST_SR as f64;
                        let env = ((t / 0.008).min(1.0) * (-t * 1.1).exp()) as f32;
                        let p = std::f64::consts::TAU * freq * t;
                        let tone = (p.sin()
                            + 0.55 * (2.0 * p).sin()
                            + 0.35 * (3.0 * p).sin()
                            + 0.20 * (4.0 * p).sin()
                            + 0.12 * (5.0 * p).sin()) as f32;
                        let s = tone * env * 0.10;
                        left[f] += s;
                        right[f] += if invert_right_guitar { -s } else { s };
                    }
                }

                // Bass note with 2nd & 3rd overtones
                if bass_midi > 0 {
                    let bfreq = midi_hz(bass_midi, detune_cents);
                    for f in start_f..end_f {
                        let t = (f - start_f) as f64 / TEST_SR as f64;
                        let env = ((t / 0.010).min(1.0) * (-t * 1.3).exp()) as f32;
                        let p = std::f64::consts::TAU * bfreq * t;
                        let b = (p.sin() + 0.40 * (2.0 * p).sin() + 0.18 * (3.0 * p).sin()) as f32
                            * env
                            * 0.22;
                        left[f] += b;
                        right[f] += b;
                    }
                }
            }
            cursor_sec += dur;
        }

        // Build exact beat grid
        let beat_sec = 60.0 / bpm;
        let mut beats = Vec::new();
        let mut idx = 0_usize;
        while (idx as f64 * beat_sec) < total_sec - 0.01 {
            let t = idx as f64 * beat_sec;
            beats.push(BeatMarker {
                index: idx,
                time_sec: t,
                bar_index: idx / 4,
                beat_in_bar: (idx % 4) as u8,
                is_downbeat: idx % 4 == 0,
                strength: if idx % 4 == 0 { 1.0 } else { 0.6 },
            });

            if with_drums {
                let start_f = (t * TEST_SR as f64).round() as usize;
                let end_f = ((t + 0.14) * TEST_SR as f64)
                    .round()
                    .min(total_frames as f64) as usize;
                for f in start_f..end_f {
                    let dt = (f - start_f) as f64 / TEST_SR as f64;
                    let drum = if idx % 2 == 0 {
                        // Kick drum
                        let ph = std::f64::consts::TAU
                            * (46.0 * dt + 85.0 * (1.0 - (-dt * 30.0).exp()) / 30.0);
                        ph.sin() as f32 * (-dt * 18.0).exp() as f32 * 0.26
                    } else {
                        // Snare noise burst
                        let n = ((f as u32)
                            .wrapping_mul(1_664_525)
                            .wrapping_add(1_013_904_223)
                            >> 8) as f32
                            / 8_388_608.0
                            - 1.0;
                        n * (-dt * 24.0).exp() as f32 * 0.18
                    };
                    left[f] += drum;
                    right[f] += drum;
                }
            }
            idx += 1;
        }

        (left, right, beats, total_sec)
    }

    fn chord_at<'a>(events: &'a [ChordEvent], sec: f64) -> &'a ChordEvent {
        events
            .iter()
            .find(|c| sec >= c.start_sec && sec < c.end_sec)
            .unwrap_or_else(|| panic!("No chord covering t={sec:.2}s in {events:?}"))
    }

    #[test]
    fn test_rich_harmonics_triads_and_sevenths_with_drums() {
        // 120 BPM (2s/bar): Am - F - C - G - Dm7 - E7 - Cmaj7 - G7
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (2.0, 45, &[57, 60, 64, 69]),     // Am
            (2.0, 41, &[53, 57, 60, 65]),     // F
            (2.0, 48, &[60, 64, 67, 72]),     // C
            (2.0, 43, &[55, 59, 62, 67]),     // G
            (2.0, 38, &[50, 53, 57, 60]),     // Dm7
            (2.0, 40, &[52, 56, 59, 62]),     // E7
            (2.0, 48, &[60, 64, 67, 71]),     // Cmaj7
            (2.0, 43, &[55, 59, 62, 65]),     // G7
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 120.0, 0.0, true, false);
        let (chords, _key) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, 0.0);

        let expected = [
            (1.0, 9, ChordQuality::Min),
            (3.0, 5, ChordQuality::Maj),
            (5.0, 0, ChordQuality::Maj),
            (7.0, 7, ChordQuality::Maj),
            (9.0, 2, ChordQuality::Min7),
            (11.0, 4, ChordQuality::Dom7),
            (13.0, 0, ChordQuality::Maj7),
            (15.0, 7, ChordQuality::Dom7),
        ];
        for (sec, exp_root, exp_qual) in expected {
            let c = chord_at(&chords, sec);
            assert_eq!(
                (c.root, c.quality),
                (exp_root, exp_qual),
                "At t={sec}s expected ({exp_root}, {exp_qual:?}), got ({}, {:?})",
                c.root,
                c.quality
            );
            assert_eq!(
                c.bass, None,
                "Root-position chord at t={sec}s should not emit spurious slash bass"
            );
        }
    }

    #[test]
    fn test_bass_disambiguation_relative_pairs() {
        // C vs Am7, F vs Dm7, G vs Em7
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (2.0, 36, &[60, 64, 67]),         // C (low C2 bass)
            (2.0, 45, &[57, 60, 64, 67]),     // Am7 (A2 bass)
            (2.0, 41, &[53, 57, 60]),         // F (F2 bass)
            (2.0, 38, &[50, 53, 57, 60]),     // Dm7 (D2 bass)
            (2.0, 43, &[55, 59, 62]),         // G (G2 bass)
            (2.0, 40, &[52, 55, 59, 62]),     // Em7 (E2 bass)
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 120.0, 0.0, true, false);
        let (chords, _) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, 0.0);

        let expected = [
            (1.0, 0, ChordQuality::Maj),
            (3.0, 9, ChordQuality::Min7),
            (5.0, 5, ChordQuality::Maj),
            (7.0, 2, ChordQuality::Min7),
            (9.0, 7, ChordQuality::Maj),
            (11.0, 4, ChordQuality::Min7),
        ];
        for (sec, exp_root, exp_qual) in expected {
            let c = chord_at(&chords, sec);
            assert_eq!(
                (c.root, c.quality),
                (exp_root, exp_qual),
                "At t={sec}s expected ({exp_root}, {exp_qual:?}), got ({}, {:?})",
                c.root,
                c.quality
            );
        }
    }

    #[test]
    fn test_extended_guitar_qualities_power5_sus_dim() {
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (2.0, 38, &[50, 57, 62]),         // D5
            (2.0, 38, &[50, 55, 57, 62]),     // Dsus4
            (2.0, 45, &[57, 59, 64, 69]),     // Asus2
            (2.0, 47, &[59, 62, 65]),         // Bdim
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 120.0, 0.0, false, false);
        let (chords, _) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, 0.0);

        assert_eq!((chord_at(&chords, 1.0).root, chord_at(&chords, 1.0).quality), (2, ChordQuality::Power5));
        assert_eq!((chord_at(&chords, 3.0).root, chord_at(&chords, 3.0).quality), (2, ChordQuality::Sus4));
        assert_eq!((chord_at(&chords, 5.0).root, chord_at(&chords, 5.0).quality), (9, ChordQuality::Sus2));
        assert_eq!((chord_at(&chords, 7.0).root, chord_at(&chords, 7.0).quality), (11, ChordQuality::Dim));
    }

    #[test]
    fn test_slash_chords_and_inversions() {
        // C - C/E - F - G/B - C
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (2.0, 36, &[60, 64, 67, 72]),     // C
            (2.0, 40, &[60, 64, 67, 72]),     // C/E (E2 in bass)
            (2.0, 41, &[53, 57, 60, 65]),     // F
            (2.0, 35, &[55, 59, 62, 67]),     // G/B (B1 in bass!)
            (2.0, 36, &[60, 64, 67, 72]),     // C
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 120.0, 0.0, true, false);
        let (chords, _) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, 0.0);

        let c_inv = chord_at(&chords, 3.0);
        assert_eq!((c_inv.root, c_inv.quality, c_inv.bass), (0, ChordQuality::Maj, Some(4)));

        let g_inv = chord_at(&chords, 7.0);
        assert_eq!((g_inv.root, g_inv.quality, g_inv.bass), (7, ChordQuality::Maj, Some(11)));
    }

    #[test]
    fn test_detuned_a432_track_and_tuning_estimator() {
        // A4 = 432 Hz ≈ -31.77 cents
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (2.0, 40, &[52, 56, 59, 64]),     // E
            (2.0, 45, &[57, 61, 64, 69]),     // A
            (2.0, 47, &[59, 63, 66, 71]),     // B
            (2.0, 40, &[52, 56, 59, 64]),     // E
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 120.0, -32.0, true, false);
        let mono: Vec<f32> = l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect();
        let est_cents = estimate_tuning_cents(&mono, TEST_SR);
        assert!(
            (est_cents - (-32.0)).abs() < 4.0,
            "Expected tuning near -32 cents, got {est_cents}"
        );

        let (chords, _) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, est_cents);
        assert_eq!((chord_at(&chords, 1.0).root, chord_at(&chords, 1.0).quality), (4, ChordQuality::Maj));
        assert_eq!((chord_at(&chords, 3.0).root, chord_at(&chords, 3.0).quality), (9, ChordQuality::Maj));
        assert_eq!((chord_at(&chords, 5.0).root, chord_at(&chords, 5.0).quality), (11, ChordQuality::Maj));
    }

    #[test]
    fn test_stereo_phase_inverted_guitar_and_no_chord_silence() {
        // Silent intro (2s), then phase-inverted stereo guitar (would completely cancel in L+R!)
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (2.0, 0, &[]),                    // NoChord silence
            (2.0, 0, &[60, 64, 67, 72]),      // C (phase-inverted stereo guitar, no bass)
            (2.0, 0, &[57, 60, 64, 69]),      // Am
            (2.0, 0, &[]),                    // NoChord outro
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 120.0, 0.0, false, true);
        let (chords, _) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, 0.0);

        assert_eq!(chord_at(&chords, 1.0).quality, ChordQuality::NoChord);
        assert_eq!((chord_at(&chords, 3.0).root, chord_at(&chords, 3.0).quality), (0, ChordQuality::Maj));
        assert_eq!((chord_at(&chords, 5.0).root, chord_at(&chords, 5.0).quality), (9, ChordQuality::Min));
        assert_eq!(chord_at(&chords, 7.0).quality, ChordQuality::NoChord);
    }

    #[test]
    fn test_mid_bar_chord_changes() {
        // 120 BPM (0.5s/beat): 2 chords per bar (1s each)
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (1.0, 36, &[60, 64, 67]),         // C (beats 0..2)
            (1.0, 43, &[55, 59, 62]),         // G (beats 2..4)
            (1.0, 45, &[57, 60, 64]),         // Am (beats 4..6)
            (1.0, 41, &[53, 57, 60]),         // F (beats 6..8)
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 120.0, 0.0, true, false);
        let (chords, _) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, 0.0);

        assert_eq!((chord_at(&chords, 0.5).root, chord_at(&chords, 0.5).quality), (0, ChordQuality::Maj));
        assert_eq!((chord_at(&chords, 1.5).root, chord_at(&chords, 1.5).quality), (7, ChordQuality::Maj));
        assert_eq!((chord_at(&chords, 2.5).root, chord_at(&chords, 2.5).quality), (9, ChordQuality::Min));
        assert_eq!((chord_at(&chords, 3.5).root, chord_at(&chords, 3.5).quality), (5, ChordQuality::Maj));
    }

    #[test]
    fn test_slow_tempo_half_beat_chord_changes() {
        // 72 BPM (0.833s/beat): chords change on beat 2.5 (half-beat subdivision!)
        let beat = 60.0 / 72.0;
        let segs: Vec<(f64, u8, &[u8])> = vec![
            (beat * 2.5, 36, &[60, 64, 67, 72]), // C for 2.5 beats
            (beat * 1.5, 43, &[55, 59, 62, 67]), // G for 1.5 beats (starts on half-beat!)
            (beat * 2.0, 45, &[57, 60, 64, 69]), // Am for 2 beats
            (beat * 2.0, 41, &[53, 57, 60, 65]), // F for 2 beats
        ];
        let (l, r, beats, dur) = synth_progression(&segs, 72.0, 0.0, true, false);
        let (chords, _) = detect_chords_and_key_stereo(&l, &r, TEST_SR, &beats, dur, 0.0);

        assert_eq!((chord_at(&chords, beat * 1.0).root, chord_at(&chords, beat * 1.0).quality), (0, ChordQuality::Maj));
        assert_eq!((chord_at(&chords, beat * 2.75).root, chord_at(&chords, beat * 2.75).quality), (7, ChordQuality::Maj));
        assert_eq!((chord_at(&chords, beat * 5.0).root, chord_at(&chords, beat * 5.0).quality), (9, ChordQuality::Min));
        assert_eq!((chord_at(&chords, beat * 7.0).root, chord_at(&chords, beat * 7.0).quality), (5, ChordQuality::Maj));
    }

    fn event(start: f64, end: f64, root: u8, quality: ChordQuality) -> ChordEvent {
        ChordEvent {
            id: 0,
            start_sec: start,
            end_sec: end,
            start_beat: (start * 2.0) as usize,
            end_beat: (end * 2.0) as usize,
            root,
            quality,
            bass: None,
            confidence: 0.5,
            user_edited: false,
        }
    }

    #[test]
    fn test_short_chord_flicker_absorbed_into_longer_neighbour() {
        // A 0.5 s F flicker between D major and D minor: the longer neighbour (D major) absorbs it.
        let events = vec![
            event(0.0, 3.0, 2, ChordQuality::Maj),
            event(3.0, 3.5, 5, ChordQuality::Maj),
            event(3.5, 5.0, 2, ChordQuality::Min),
        ];
        let out = absorb_short_chord_events(events);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].root, out[0].quality), (2, ChordQuality::Maj));
        assert_eq!((out[0].start_sec, out[0].end_sec), (0.0, 3.5));
        assert_eq!((out[1].start_sec, out[1].end_sec), (3.5, 5.0));
        assert_eq!(out.iter().map(|e| e.id).collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn test_short_chord_prefers_same_root_neighbour_over_longer_one() {
        // The short E flicker is 0.5 s. The previous chord is longer (3 s) but has root C,
        // so the same-root neighbour (E minor, 2 s) absorbs it instead.
        let events = vec![
            event(0.0, 3.0, 0, ChordQuality::Maj),
            event(3.0, 3.5, 4, ChordQuality::Maj),
            event(3.5, 5.5, 4, ChordQuality::Min),
        ];
        let out = absorb_short_chord_events(events);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].root, out[0].quality), (0, ChordQuality::Maj));
        assert_eq!((out[0].start_sec, out[0].end_sec), (0.0, 3.0));
        assert_eq!((out[1].root, out[1].quality), (4, ChordQuality::Min));
        assert_eq!((out[1].start_sec, out[1].end_sec), (3.0, 5.5));
    }

    #[test]
    fn test_short_chord_never_merged_across_no_chord() {
        // The short G chord sits between two NoChord events and has no chord neighbour, so it stays.
        // NoChord events are neither absorbed nor extended.
        let events = vec![
            event(0.0, 3.0, 2, ChordQuality::Maj),
            event(3.0, 5.0, 0, ChordQuality::NoChord),
            event(5.0, 5.5, 7, ChordQuality::Maj),
            event(5.5, 8.0, 0, ChordQuality::NoChord),
        ];
        let out = absorb_short_chord_events(events);
        assert_eq!(out.len(), 4);
        assert_eq!((out[2].root, out[2].start_sec, out[2].end_sec), (7, 5.0, 5.5));
        assert_eq!(out[1].quality, ChordQuality::NoChord);
        assert_eq!(out[3].quality, ChordQuality::NoChord);
        assert_eq!(out[1].start_sec, 3.0);
        assert_eq!(out[3].end_sec, 8.0);
    }

    /// Four flat windows of D major evidence, with an optional Dsus4 emission bump.
    fn d_chord_decode_inputs(sus4_bump: f32) -> (Vec<[f32; NUM_STATES]>, Vec<AnalysisWindow>, Vec<WindowObservation>) {
        let d_maj = 2 * 10; // root D, Maj
        let d_sus4 = 2 * 10 + 7; // root D, Sus4 (index 7 in CANDIDATE_QUALITIES)
        let mut emissions = vec![[-5.0_f32; NUM_STATES]; 4];
        for row in &mut emissions {
            row[d_maj] = 1.0;
            row[d_sus4] = 1.0 + sus4_bump;
        }
        let windows = (0..4)
            .map(|i| AnalysisWindow {
                start_sec: i as f64,
                end_sec: i as f64 + 1.0,
                beat_index: i,
                is_downbeat: false,
                is_mid_bar: false,
                is_half_beat: false,
            })
            .collect();
        let obs = vec![
            WindowObservation {
                full: [0.0; 12],
                bass: [0.0; 12],
                rel_energy: 1.0,
                bass_presence: 0.5,
                hcdf: 0.0,
            };
            4
        ];
        (emissions, windows, obs)
    }

    #[test]
    fn test_sus4_only_wins_with_clear_margin_in_two_stage_decode() {
        let d_maj = 2 * 10;
        let d_sus4 = 2 * 10 + 7;

        // Below RICH_LABEL_MARGIN: the triad stays.
        let (em, win, obs) = d_chord_decode_inputs(RICH_LABEL_MARGIN * 0.5);
        let (path, _) = decode_chord_path(&em, &win, &obs, DecodeMode::TwoStage);
        assert_eq!(path, vec![d_maj; 4]);
        // The full-vocabulary path has no margin, so the same evidence flips to sus4.
        let (path_full, _) = decode_chord_path(&em, &win, &obs, DecodeMode::FullVocabulary);
        assert_eq!(path_full, vec![d_sus4; 4]);

        // Clearly above the margin: the segment is relabelled to Dsus4 as one run.
        let (em, win, obs) = d_chord_decode_inputs(RICH_LABEL_MARGIN * 2.0);
        let (path, _) = decode_chord_path(&em, &win, &obs, DecodeMode::TwoStage);
        assert_eq!(path, vec![d_sus4; 4]);
    }

    #[test]
    fn test_quiet_third_keeps_major_triad_over_power5() {
        // D with a quiet F# (third, about 0.18 against a loud root) and no fourth. Under the full
        // missing-third penalty, Power5 beat D major here. The scaled penalty keeps D major ahead.
        let mut full = [0.0_f32; 12];
        full[2] = 1.0; // D
        full[9] = 0.7; // A
        full[6] = 0.18; // F# (quiet third)
        let mut bass = [0.0_f32; 12];
        bass[2] = 0.8;
        let obs = WindowObservation {
            full,
            bass,
            rel_energy: 1.0,
            bass_presence: 0.8,
            hcdf: 0.0,
        };
        let em = compute_base_emissions(&[obs], &build_chord_templates())[0];
        let d_maj = em[2 * 10];
        let d_power5 = em[2 * 10 + 5];
        assert!(
            d_maj > d_power5,
            "quiet third should keep D major ahead of D power5: maj {d_maj:.4} vs p5 {d_power5:.4}"
        );
    }
}
