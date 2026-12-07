use rustfft::{num_complex::Complex, FftPlanner};

/// Estimates concert pitch tuning offset in cents (`[-50.0, +50.0]`) relative to A4 = 440.0 Hz.
///
/// Uses log-magnitude parabolic peak interpolation (for low-bias Hann-window frequency estimation)
/// and filters out broadband/percussive frames via a spectral crest check.
pub fn estimate_tuning_cents(mono: &[f32], sample_rate: u32) -> f32 {
    let fft_size = 8192_usize;
    let hop = 4096_usize;
    if mono.len() < fft_size || sample_rate == 0 {
        return 0.0;
    }

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let window: Vec<f32> = (0..fft_size)
        .map(|i| 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (fft_size - 1) as f32).cos()))
        .collect();

    let min_bin = ((110.0 * fft_size as f32) / sample_rate as f32)
        .ceil()
        .max(2.0) as usize;
    let max_bin = ((1400.0 * fft_size as f32) / sample_rate as f32)
        .floor()
        .min((fft_size / 2 - 2) as f32) as usize;
    if max_bin <= min_bin + 2 {
        return 0.0;
    }

    let mut sum_sin = 0.0_f64;
    let mut sum_cos = 0.0_f64;
    let mut total_weight = 0.0_f64;

    // Sample up to 100 evenly spaced frames across the track
    let max_frames = (mono.len() - fft_size) / hop + 1;
    let stride = (max_frames / 100).max(1);
    let mut buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];

    for frame_idx in (0..max_frames).step_by(stride) {
        let offset = frame_idx * hop;
        for i in 0..fft_size {
            buf[i] = Complex::new(mono[offset + i] * window[i], 0.0);
        }
        fft.process(&mut buf);

        let mags: Vec<f32> = buf[..=max_bin + 1].iter().map(|c| c.norm()).collect();
        let band = &mags[min_bin..=max_bin];
        let frame_peak = band.iter().copied().fold(0.0_f32, f32::max);
        if frame_peak < 1e-2 {
            continue;
        }

        // Reject broadband/percussive frames via peak-to-mean spectral crest factor
        let frame_mean = band.iter().copied().sum::<f32>() / band.len() as f32;
        if frame_mean <= 1e-6 || (frame_peak / frame_mean) < 3.5 {
            continue;
        }

        let threshold = frame_peak * 0.20;

        for k in min_bin..=max_bin {
            let m0 = mags[k - 1];
            let m1 = mags[k];
            let m2 = mags[k + 1];
            if m1 > threshold && m1 > m0 && m1 >= m2 {
                // Log-magnitude parabolic interpolation (far lower bias for Hann windows)
                let l0 = m0.max(1e-12).ln();
                let l1 = m1.max(1e-12).ln();
                let l2 = m2.max(1e-12).ln();
                let denom = l0 - 2.0 * l1 + l2;
                let delta = if denom.abs() > 1e-6 {
                    (0.5 * (l0 - l2) / denom).clamp(-0.5, 0.5)
                } else {
                    0.0
                };

                let true_bin = k as f64 + delta as f64;
                let freq = true_bin * sample_rate as f64 / fft_size as f64;
                let midi = 69.0 + 12.0 * (freq / 440.0).log2();
                let frac_semitone = midi - midi.round(); // [-0.5, +0.5]
                let angle = frac_semitone * std::f64::consts::TAU;
                // Weight by peak prominence (m1 - local average)
                let w = (m1 - 0.5 * (m0 + m2)).max(0.0) as f64;
                sum_sin += w * angle.sin();
                sum_cos += w * angle.cos();
                total_weight += w;
            }
        }
    }

    if total_weight < 1e-4 {
        return 0.0;
    }

    let mean_angle = sum_sin.atan2(sum_cos);
    let cents = (mean_angle / std::f64::consts::TAU) * 100.0;
    if cents.abs() < 1.5 {
        0.0
    } else {
        (cents as f32).clamp(-50.0, 50.0)
    }
}
