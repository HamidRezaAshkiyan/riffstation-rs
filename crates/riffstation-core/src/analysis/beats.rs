use rustfft::{num_complex::Complex, FftPlanner};

use crate::models::BeatMarker;

pub struct BeatAnalysisResult {
    pub bpm: f64,
    pub downbeat_phase: u8,
    pub beats: Vec<BeatMarker>,
}

/// Detects global BPM, beat positions, and Bar-1 downbeat phase from mono audio.
pub fn detect_beats_and_tempo(
    mono: &[f32],
    sample_rate: u32,
    time_sig_beats: u8,
) -> BeatAnalysisResult {
    let duration_sec = if sample_rate > 0 {
        mono.len() as f64 / sample_rate as f64
    } else {
        0.0
    };
    let time_sig = time_sig_beats.max(2);

    let fft_size = 1024_usize;
    let hop = 256_usize;
    if mono.len() < fft_size * 2 || sample_rate == 0 {
        let beats = build_regular_beats(duration_sec, 120.0, 0.0, time_sig, 0, &[], 1.0);
        return BeatAnalysisResult {
            bpm: 120.0,
            downbeat_phase: 0,
            beats,
        };
    }

    let env_rate = sample_rate as f64 / hop as f64;
    let (onset_env, bass_env) = compute_onset_envelopes(mono, sample_rate, fft_size, hop);

    // 1. Autocorrelation tempogram over [60, 200] BPM with perceptual prior around 120 BPM
    let min_bpm = 62.0_f64;
    let max_bpm = 196.0_f64;
    let min_lag = ((60.0 / max_bpm) * env_rate).floor().max(2.0) as usize;
    let max_lag = ((60.0 / min_bpm) * env_rate)
        .ceil()
        .min((onset_env.len() / 2).max(min_lag + 1) as f64) as usize;

    let mut acf = vec![0.0_f64; max_lag + 2];
    for lag in min_lag..=max_lag.min(onset_env.len().saturating_sub(2)) {
        let mut sum = 0.0_f64;
        let count = onset_env.len() - lag;
        for i in 0..count {
            sum += onset_env[i] as f64 * onset_env[i + lag] as f64;
        }
        let raw = if count > 0 { sum / count as f64 } else { 0.0 };

        // Also reinforce 2x and 4x integer lag harmonics (comb-filter style)
        let mut comb = raw;
        if lag * 2 < onset_env.len() {
            let mut s2 = 0.0_f64;
            let c2 = onset_env.len() - lag * 2;
            for i in 0..c2 {
                s2 += onset_env[i] as f64 * onset_env[i + lag * 2] as f64;
            }
            if c2 > 0 {
                comb += 0.5 * (s2 / c2 as f64);
            }
        }

        let cand_bpm = 60.0 * env_rate / lag as f64;
        // Log-Gaussian prior centered around 120 BPM so 60 vs 120 vs 240 prefers natural feel
        let log_diff = (cand_bpm / 120.0).ln();
        let prior = (-0.5 * (log_diff / 0.42).powi(2)).exp();
        acf[lag] = comb * (0.55 + 0.45 * prior);
    }

    let mut best_lag = ((60.0 / 120.0) * env_rate).round() as usize;
    let mut best_score = -1.0_f64;
    for lag in min_lag..=max_lag {
        if acf[lag] > best_score {
            best_score = acf[lag];
            best_lag = lag;
        }
    }

    // Parabolic sub-lag interpolation for high-precision BPM
    let refined_lag = if best_lag > min_lag && best_lag < max_lag {
        let y0 = acf[best_lag - 1];
        let y1 = acf[best_lag];
        let y2 = acf[best_lag + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-9 {
            best_lag as f64 + (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5)
        } else {
            best_lag as f64
        }
    } else {
        best_lag as f64
    };

    let raw_bpm = (60.0 * env_rate / refined_lag).clamp(60.0, 200.0);
    // Snap very close integer tempos (e.g. 119.88 -> 120.0) when within 0.25 BPM
    let nearest_int = raw_bpm.round();
    let bpm = if (raw_bpm - nearest_int).abs() <= 0.30 {
        nearest_int
    } else {
        (raw_bpm * 10.0).round() / 10.0
    };

    // 2. Find optimal beat phase offset in [0, beat_period)
    let beat_period_frames = (60.0 / bpm) * env_rate;
    let phase_steps = (beat_period_frames.ceil() as usize).max(8);
    let mut best_phase_sec = 0.0_f64;
    let mut best_phase_score = -1.0_f64;

    for s in 0..phase_steps {
        let start_f = (s as f64 / phase_steps as f64) * beat_period_frames;
        let mut score = 0.0_f64;
        let mut k = 0_usize;
        loop {
            let pos = (start_f + k as f64 * beat_period_frames).round() as usize;
            if pos >= onset_env.len() {
                break;
            }
            let prev = onset_env[pos.saturating_sub(1)] as f64;
            let curr = onset_env[pos] as f64;
            let next = onset_env[(pos + 1).min(onset_env.len() - 1)] as f64;
            score += 0.25 * prev + curr + 0.25 * next;
            k += 1;
        }
        if score > best_phase_score {
            best_phase_score = score;
            best_phase_sec = start_f / env_rate;
        }
    }

    // 3. Detect downbeat (Beat 1 of the bar) using bass/kick accent energy across phases 0..time_sig
    let mut best_downbeat = 0_u8;
    let mut best_downbeat_score = -1.0_f64;
    for phase in 0..time_sig {
        let mut score = 0.0_f64;
        let mut count = 0_usize;
        let mut b_idx = phase as usize;
        loop {
            let t_sec = best_phase_sec + b_idx as f64 * (60.0 / bpm);
            let f_idx = (t_sec * env_rate).round() as usize;
            if f_idx >= bass_env.len() {
                break;
            }
            score += bass_env[f_idx] as f64 + 0.4 * onset_env[f_idx] as f64;
            // Bonus if the very first downbeat lands near start of track
            if b_idx == 0 {
                score *= 1.04;
            }
            count += 1;
            b_idx += time_sig as usize;
        }
        let avg = if count > 0 { score / count as f64 } else { 0.0 };
        if avg > best_downbeat_score {
            best_downbeat_score = avg;
            best_downbeat = phase;
        }
    }

    let beats = build_regular_beats(
        duration_sec,
        bpm,
        best_phase_sec,
        time_sig,
        best_downbeat,
        &onset_env,
        env_rate,
    );

    BeatAnalysisResult {
        bpm,
        downbeat_phase: best_downbeat,
        beats,
    }
}

pub fn build_manual_beat_grid(
    mono: &[f32],
    sample_rate: u32,
    duration_sec: f64,
    bpm: f64,
    time_sig_beats: u8,
    downbeat_phase: u8,
    beat_offset_ms: f32,
) -> Vec<BeatMarker> {
    let safe_bpm = bpm.clamp(30.0, 300.0);
    let time_sig = time_sig_beats.clamp(2, 12);
    let (onset_env, _) = if mono.len() >= 2048 && sample_rate > 0 {
        compute_onset_envelopes(mono, sample_rate, 1024, 256)
    } else {
        (Vec::new(), Vec::new())
    };
    let env_rate = if sample_rate > 0 {
        sample_rate as f64 / 256.0
    } else {
        1.0
    };
    let beat_period = 60.0 / safe_bpm;
    let first_beat = ((beat_offset_ms as f64 / 1000.0).rem_euclid(beat_period)).max(0.0);

    build_regular_beats(
        duration_sec,
        safe_bpm,
        first_beat,
        time_sig,
        downbeat_phase % time_sig,
        &onset_env,
        env_rate,
    )
}

fn build_regular_beats(
    duration_sec: f64,
    bpm: f64,
    first_beat_sec: f64,
    time_sig: u8,
    downbeat_phase: u8,
    onset_env: &[f32],
    env_rate: f64,
) -> Vec<BeatMarker> {
    let beat_sec = 60.0 / bpm.max(20.0);
    let mut beats = Vec::new();
    let ts = time_sig.max(1) as usize;
    let db = (downbeat_phase % time_sig.max(1)) as usize;

    let mut idx = 0_usize;
    loop {
        let t = first_beat_sec + idx as f64 * beat_sec;
        if t >= duration_sec - 0.005 {
            break;
        }
        let shifted = idx + ts - db;
        let bar_index = shifted / ts;
        let beat_in_bar = (shifted % ts) as u8;
        let is_downbeat = beat_in_bar == 0;

        let strength = if !onset_env.is_empty() {
            let e_idx = ((t * env_rate).round() as usize).min(onset_env.len() - 1);
            onset_env[e_idx].clamp(0.0, 1.0)
        } else if is_downbeat {
            1.0
        } else {
            0.6
        };

        beats.push(BeatMarker {
            index: idx,
            time_sec: t,
            bar_index,
            beat_in_bar,
            is_downbeat,
            strength,
        });
        idx += 1;
    }

    beats
}

fn compute_onset_envelopes(
    mono: &[f32],
    sample_rate: u32,
    fft_size: usize,
    hop: usize,
) -> (Vec<f32>, Vec<f32>) {
    let num_frames = (mono.len().saturating_sub(fft_size)) / hop + 1;
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let window: Vec<f32> = (0..fft_size)
        .map(|i| 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (fft_size - 1) as f32).cos()))
        .collect();

    let half = fft_size / 2;
    let bass_max_bin = ((190.0 * fft_size as f32) / sample_rate as f32)
        .ceil()
        .min(half as f32) as usize;

    let mut prev_mag = vec![0.0_f32; half + 1];
    let mut onset = Vec::with_capacity(num_frames);
    let mut bass_onset = Vec::with_capacity(num_frames);
    let mut buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];

    for f in 0..num_frames {
        let start = f * hop;
        for i in 0..fft_size {
            buf[i] = Complex::new(mono[start + i] * window[i], 0.0);
        }
        fft.process(&mut buf);

        let mut flux = 0.0_f32;
        let mut bass_flux = 0.0_f32;
        for k in 1..=half {
            let mag = (1.0 + 20.0 * buf[k].norm()).ln();
            let diff = (mag - prev_mag[k]).max(0.0);
            flux += diff;
            if k <= bass_max_bin {
                bass_flux += diff;
            }
            prev_mag[k] = mag;
        }
        onset.push(flux);
        bass_onset.push(bass_flux);
    }

    normalize_envelope(&mut onset);
    normalize_envelope(&mut bass_onset);
    (onset, bass_onset)
}

fn normalize_envelope(env: &mut [f32]) {
    if env.is_empty() {
        return;
    }
    // Subtract local moving average (half-wave rectified novelty)
    let orig = env.to_vec();
    let win = 12_usize;
    for i in 0..env.len() {
        let s = i.saturating_sub(win);
        let e = (i + win + 1).min(env.len());
        let mean: f32 = orig[s..e].iter().sum::<f32>() / (e - s) as f32;
        env[i] = (orig[i] - 0.85 * mean).max(0.0);
    }
    let max_v = env.iter().copied().fold(0.0_f32, f32::max);
    if max_v > 1e-6 {
        for v in env.iter_mut() {
            *v /= max_v;
        }
    }
}

/// One tempo hypothesis from the autocorrelation tempogram (diagnostic only).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct TempoScore {
    /// Tempo implied by the integer lag (`60 * env_rate / lag`).
    pub bpm: f64,
    /// Score the detector maximises: comb-filtered autocorrelation with the 120 BPM prior applied.
    pub score: f64,
    /// The same comb-filtered autocorrelation without the 120 BPM prior.
    pub prior_free_score: f64,
}

/// Tempo search landscape computed the same way as `detect_beats_and_tempo`. It never selects a tempo.
pub struct TempoLandscape {
    env_rate: f64,
    min_lag: usize,
    max_lag: usize,
    comb: Vec<f64>,
    weighted: Vec<f64>,
}

impl TempoLandscape {
    /// Score at the lag nearest to `bpm`, or `None` when that tempo is outside the detector's search range.
    pub fn score_at(&self, bpm: f64) -> Option<TempoScore> {
        if bpm <= 0.0 {
            return None;
        }
        let lag = ((60.0 * self.env_rate) / bpm).round() as usize;
        if lag < self.min_lag || lag > self.max_lag {
            return None;
        }
        Some(self.score_for_lag(lag))
    }

    /// The `k` best local maxima of the prior-weighted score, best first.
    pub fn top(&self, k: usize) -> Vec<TempoScore> {
        let mut peaks: Vec<usize> = (self.min_lag + 1..self.max_lag)
            .filter(|&l| {
                self.weighted[l] > 0.0
                    && self.weighted[l] >= self.weighted[l - 1]
                    && self.weighted[l] > self.weighted[l + 1]
            })
            .collect();
        peaks.sort_by(|&a, &b| {
            self.weighted[b]
                .partial_cmp(&self.weighted[a])
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        peaks
            .into_iter()
            .take(k)
            .map(|l| self.score_for_lag(l))
            .collect()
    }

    fn score_for_lag(&self, lag: usize) -> TempoScore {
        TempoScore {
            bpm: 60.0 * self.env_rate / lag as f64,
            score: self.weighted[lag],
            prior_free_score: self.comb[lag],
        }
    }
}

/// Builds the tempo landscape with the same onset envelope, comb filter and 120 BPM prior as
/// `detect_beats_and_tempo`. The scoring block mirrors that function; the detector itself is unchanged.
/// Returns `None` when the audio is too short for the detector's tempo search.
pub fn tempo_landscape(mono: &[f32], sample_rate: u32) -> Option<TempoLandscape> {
    let fft_size = 1024_usize;
    let hop = 256_usize;
    if mono.len() < fft_size * 2 || sample_rate == 0 {
        return None;
    }

    let env_rate = sample_rate as f64 / hop as f64;
    let (onset_env, _) = compute_onset_envelopes(mono, sample_rate, fft_size, hop);

    let min_bpm = 62.0_f64;
    let max_bpm = 196.0_f64;
    let min_lag = ((60.0 / max_bpm) * env_rate).floor().max(2.0) as usize;
    let max_lag = ((60.0 / min_bpm) * env_rate)
        .ceil()
        .min((onset_env.len() / 2).max(min_lag + 1) as f64) as usize;

    let mut comb_scores = vec![0.0_f64; max_lag + 2];
    let mut weighted = vec![0.0_f64; max_lag + 2];
    for lag in min_lag..=max_lag.min(onset_env.len().saturating_sub(2)) {
        let mut sum = 0.0_f64;
        let count = onset_env.len() - lag;
        for i in 0..count {
            sum += onset_env[i] as f64 * onset_env[i + lag] as f64;
        }
        let raw = if count > 0 { sum / count as f64 } else { 0.0 };

        let mut comb = raw;
        if lag * 2 < onset_env.len() {
            let mut s2 = 0.0_f64;
            let c2 = onset_env.len() - lag * 2;
            for i in 0..c2 {
                s2 += onset_env[i] as f64 * onset_env[i + lag * 2] as f64;
            }
            if c2 > 0 {
                comb += 0.5 * (s2 / c2 as f64);
            }
        }

        let cand_bpm = 60.0 * env_rate / lag as f64;
        let log_diff = (cand_bpm / 120.0).ln();
        let prior = (-0.5 * (log_diff / 0.42).powi(2)).exp();
        comb_scores[lag] = comb;
        weighted[lag] = comb * (0.55 + 0.45 * prior);
    }

    Some(TempoLandscape {
        env_rate,
        min_lag,
        max_lag,
        comb: comb_scores,
        weighted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click_train(bpm: f64, seconds: f64, sample_rate: u32) -> Vec<f32> {
        let n = (seconds * sample_rate as f64) as usize;
        let mut mono = vec![0.0_f32; n];
        let period = (60.0 / bpm * sample_rate as f64) as usize;
        let mut start = 0;
        while start < n {
            for j in 0..256.min(n - start) {
                let decay = (-(j as f32) / 40.0).exp();
                mono[start + j] += decay * (j as f32 * 0.7).sin();
            }
            start += period;
        }
        mono
    }

    #[test]
    fn tempo_landscape_top_candidate_matches_detector_tempo() {
        let sr = 44_100;
        let mono = click_train(120.0, 12.0, sr);
        let detected = detect_beats_and_tempo(&mono, sr, 4).bpm;
        assert!((detected - 120.0).abs() <= 2.0, "detector returned {detected}");

        let landscape = tempo_landscape(&mono, sr).expect("audio long enough");
        let top = landscape.top(5);
        assert!(!top.is_empty());
        assert!((top[0].bpm - detected).abs() <= 1.0, "top {} vs detected {detected}", top[0].bpm);
        assert!(top.windows(2).all(|w| w[0].score >= w[1].score));

        let at_top = landscape.score_at(top[0].bpm).expect("top tempo is in range");
        assert_eq!(at_top.score, top[0].score);
        assert_eq!(at_top.prior_free_score, top[0].prior_free_score);
    }

    #[test]
    fn tempo_landscape_reports_out_of_range_tempos_as_none() {
        let sr = 44_100;
        let mono = click_train(120.0, 12.0, sr);
        let landscape = tempo_landscape(&mono, sr).expect("audio long enough");
        assert!(landscape.score_at(0.0).is_none());
        assert!(landscape.score_at(30.0).is_none());
        assert!(landscape.score_at(120.0).is_some());
        assert!(tempo_landscape(&mono[..100], sr).is_none());
    }
}
