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

/// Krumhansl-Kessler Major & Minor key pitch-class profiles.
const KK_MAJOR: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KK_MINOR: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

#[derive(Clone, Copy)]
struct ChromaFrame {
    time_sec: f64,
    full: [f32; 12],
    bass: [f32; 12],
    energy: f32,
}

/// Detects beat-synchronized chords via harmonic/bass chromagrams + Viterbi HMM, plus global SongKey.
pub fn detect_chords_and_key(
    mono: &[f32],
    sample_rate: u32,
    beats: &[BeatMarker],
    duration_sec: f64,
    tuning_cents: f32,
) -> (Vec<ChordEvent>, SongKey) {
    if mono.is_empty() || sample_rate == 0 || duration_sec <= 0.0 {
        return (
            Vec::new(),
            SongKey {
                root: 0,
                is_minor: false,
                confidence: 0.0,
            },
        );
    }

    let frames = compute_chroma_frames(mono, sample_rate, tuning_cents);
    let key = estimate_key(&frames);

    // Build beat-aligned analysis windows
    let mut windows: Vec<(f64, f64, usize)> = Vec::new();
    if beats.len() >= 2 {
        if beats[0].time_sec > 0.25 {
            windows.push((0.0, beats[0].time_sec, 0));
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
                windows.push((start, end, i));
            }
        }
    } else {
        let step = 0.5_f64;
        let mut idx = 0_usize;
        let mut t = 0.0;
        while t < duration_sec {
            let end = (t + step).min(duration_sec);
            windows.push((t, end, idx));
            t = end;
            idx += 1;
        }
    }

    if windows.is_empty() {
        return (Vec::new(), key);
    }

    // State space: 120 tonal states (12 roots * 10 qualities) + state 120 = NoChord
    let num_states = 121_usize;
    let templates = build_chord_templates();

    // Compute per-window aggregated chroma + bass chroma
    let mut win_obs: Vec<([f32; 12], [f32; 12], f32)> = Vec::with_capacity(windows.len());
    let max_energy = frames
        .iter()
        .map(|f| f.energy)
        .fold(0.0_f32, f32::max)
        .max(1e-6);

    for &(w_start, w_end, _) in &windows {
        let mut sum_full = [0.0_f32; 12];
        let mut sum_bass = [0.0_f32; 12];
        let mut sum_energy = 0.0_f32;
        let mut count = 0_usize;

        for fr in &frames {
            if fr.time_sec >= w_start - 0.05 && fr.time_sec <= w_end + 0.05 {
                for pc in 0..12 {
                    sum_full[pc] += fr.full[pc];
                    sum_bass[pc] += fr.bass[pc];
                }
                sum_energy += fr.energy;
                count += 1;
            }
        }

        if count == 0 {
            // Pick nearest frame
            if let Some(nearest) = frames.iter().min_by(|a, b| {
                let mid = 0.5 * (w_start + w_end);
                (a.time_sec - mid)
                    .abs()
                    .partial_cmp(&(b.time_sec - mid).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            }) {
                sum_full = nearest.full;
                sum_bass = nearest.bass;
                sum_energy = nearest.energy;
            }
        } else {
            let inv = 1.0 / count as f32;
            sum_energy *= inv;
        }

        normalize_l2(&mut sum_full);
        normalize_l2(&mut sum_bass);
        win_obs.push((sum_full, sum_bass, sum_energy / max_energy));
    }

    // Viterbi HMM decoding across windows
    let n_win = windows.len();
    let mut dp = vec![vec![f32::NEG_INFINITY; num_states]; n_win];
    let mut backptr = vec![vec![0_usize; num_states]; n_win];
    let mut emissions = vec![vec![0.0_f32; num_states]; n_win];

    for (t_idx, &(full, bass, rel_energy)) in win_obs.iter().enumerate() {
        for s in 0..120 {
            let root = s / 10;
            let qual_idx = s % 10;
            let qual = CANDIDATE_QUALITIES[qual_idx];
            let tpl = &templates[s];

            // Cosine similarity with harmonic chroma
            let mut dot = 0.0_f32;
            for pc in 0..12 {
                dot += full[pc] * tpl[pc];
            }

            // Root & bass confirmation (separates Dm7 from F, Am7 from C!)
            let bass_root = bass[root];
            // Complexity prior: slight preference for clean triads & common 7ths unless extension tone is clearly present
            let quality_prior = match qual {
                ChordQuality::Maj | ChordQuality::Min => 0.045,
                ChordQuality::Dom7 | ChordQuality::Min7 | ChordQuality::Maj7 => 0.020,
                ChordQuality::Power5 => -0.025,
                ChordQuality::Sus2 | ChordQuality::Sus4 => -0.030,
                ChordQuality::Dim | ChordQuality::Aug => -0.045,
                ChordQuality::NoChord => 0.0,
            };

            // Diatonic key bonus (small prior so out-of-key secondary dominants like E7 in Am still win easily!)
            let key_bonus = if is_diatonic_root(root as u8, key.root, key.is_minor) {
                0.015
            } else {
                0.0
            };

            let score = dot + 0.24 * bass_root + quality_prior + key_bonus;
            emissions[t_idx][s] = if rel_energy < 0.015 {
                score - 0.6
            } else {
                score
            };
        }
        // State 120: NoChord
        emissions[t_idx][120] = if rel_energy < 0.018 { 0.85 } else { 0.15 };
    }

    for s in 0..num_states {
        dp[0][s] = emissions[0][s];
    }

    for t in 1..n_win {
        let is_bar_boundary = beats
            .get(windows[t].2)
            .map(|b| b.is_downbeat)
            .unwrap_or(false);
        // Chords change much more readily on bar downbeats than mid-bar beats!
        let stay_bonus = if is_bar_boundary { 0.09 } else { 0.28 };

        // Pre-find global best previous state for fast O(S) transitions
        let mut best_prev_s = 0_usize;
        let mut best_prev_val = f32::NEG_INFINITY;
        for ps in 0..num_states {
            if dp[t - 1][ps] > best_prev_val {
                best_prev_val = dp[t - 1][ps];
                best_prev_s = ps;
            }
        }

        for s in 0..num_states {
            let stay_val = dp[t - 1][s] + stay_bonus;
            let switch_val = best_prev_val;
            let (chosen_prev, chosen_val) = if stay_val >= switch_val {
                (s, stay_val)
            } else {
                (best_prev_s, switch_val)
            };
            dp[t][s] = chosen_val + emissions[t][s];
            backptr[t][s] = chosen_prev;
        }
    }

    let mut path = vec![0_usize; n_win];
    let mut last_best = 0_usize;
    let mut last_val = f32::NEG_INFINITY;
    for s in 0..num_states {
        if dp[n_win - 1][s] > last_val {
            last_val = dp[n_win - 1][s];
            last_best = s;
        }
    }
    path[n_win - 1] = last_best;
    for t in (1..n_win).rev() {
        path[t - 1] = backptr[t][path[t]];
    }

    // Merge consecutive identical states into clean ChordEvent segments
    let mut events = Vec::<ChordEvent>::new();
    let mut i = 0;
    while i < n_win {
        let st = path[i];
        let mut j = i + 1;
        while j < n_win && path[j] == st {
            j += 1;
        }

        let start_sec = windows[i].0;
        let end_sec = windows[j - 1].1;
        let start_beat = windows[i].2;
        let end_beat = windows[j - 1].2 + 1;

        let (root, quality) = if st == 120 {
            (0_u8, ChordQuality::NoChord)
        } else {
            ((st / 10) as u8, CANDIDATE_QUALITIES[st % 10])
        };

        // Check if dominant bass note is an inversion (e.g. C/G)
        let mut agg_bass = [0.0_f32; 12];
        let mut conf_sum = 0.0_f32;
        for k in i..j {
            for pc in 0..12 {
                agg_bass[pc] += win_obs[k].1[pc];
            }
            conf_sum += emissions[k][st];
        }
        let conf = (conf_sum / (j - i) as f32).clamp(0.0, 1.0);

        let bass = if quality != ChordQuality::NoChord {
            let (best_b, best_bv) = agg_bass
                .iter()
                .copied()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((root as usize, 0.0));
            let root_bv = agg_bass[root as usize];
            if best_b as u8 != root && best_bv > root_bv * 1.45 && best_bv > 0.55 {
                Some(best_b as u8)
            } else {
                None
            }
        } else {
            None
        };

        events.push(ChordEvent {
            id: events.len(),
            start_sec,
            end_sec,
            start_beat,
            end_beat,
            root,
            quality,
            bass,
            confidence: conf,
            user_edited: false,
        });

        i = j;
    }

    (events, key)
}

fn compute_chroma_frames(mono: &[f32], sample_rate: u32, tuning_cents: f32) -> Vec<ChromaFrame> {
    let fft_size = 8192_usize;
    let hop = 2048_usize;
    if mono.len() < fft_size {
        let mut padded = mono.to_vec();
        padded.resize(fft_size, 0.0);
        return compute_chroma_frames(&padded, sample_rate, tuning_cents);
    }

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);
    let window: Vec<f32> = (0..fft_size)
        .map(|i| 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (fft_size - 1) as f32).cos()))
        .collect();

    let a4_hz = 440.0_f32 * 2.0_f32.powf(tuning_cents / 1200.0);
    let min_bin = ((48.0 * fft_size as f32) / sample_rate as f32).ceil().max(2.0) as usize;
    let max_bin = ((2100.0 * fft_size as f32) / sample_rate as f32)
        .floor()
        .min((fft_size / 2 - 2) as f32) as usize;
    let bass_max_bin = ((195.0 * fft_size as f32) / sample_rate as f32)
        .floor()
        .min(max_bin as f32) as usize;

    let num_frames = (mono.len() - fft_size) / hop + 1;
    let mut out = Vec::with_capacity(num_frames);
    let mut buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];

    for f in 0..num_frames {
        let start = f * hop;
        let mut energy = 0.0_f32;
        for i in 0..fft_size {
            let s = mono[start + i];
            energy += s * s;
            buf[i] = Complex::new(s * window[i], 0.0);
        }
        energy = (energy / fft_size as f32).sqrt();
        fft.process(&mut buf);

        let mags: Vec<f32> = buf[..=max_bin + 1].iter().map(|c| c.norm()).collect();

        // Harmonic suppression: attenuate 3rd harmonic energy slightly so fundamentals dominate
        let mut full = [0.0_f32; 12];
        let mut bass = [0.0_f32; 12];

        for k in min_bin..=max_bin {
            let m0 = mags[k - 1];
            let m1 = mags[k];
            let m2 = mags[k + 1];
            // Only accumulate local spectral peaks to reject broadband drum noise!
            if m1 > m0 && m1 >= m2 && m1 > 1e-3 {
                let denom = m0 - 2.0 * m1 + m2;
                let delta = if denom.abs() > 1e-6 {
                    (0.5 * (m0 - m2) / denom).clamp(-0.5, 0.5)
                } else {
                    0.0
                };
                let freq = (k as f32 + delta) * sample_rate as f32 / fft_size as f32;
                let midi = 69.0 + 12.0 * (freq / a4_hz).log2();
                let nearest_midi = midi.round();
                let detune = (midi - nearest_midi).abs();
                // Gaussian pitch-class bin window so slightly detuned notes still land cleanly
                let pitch_weight = (-0.5 * (detune / 0.28).powi(2)).exp();
                let pc = (nearest_midi as i32).rem_euclid(12) as usize;

                // Gently roll off above 800 Hz where upper overtones live
                let reg_weight = if freq < 800.0 {
                    1.0
                } else {
                    800.0 / freq
                };
                let val = m1.powf(0.75) * pitch_weight * reg_weight;
                full[pc] += val;
                if k <= bass_max_bin {
                    bass[pc] += m1.powf(0.85) * pitch_weight;
                }
            }
        }

        normalize_l2(&mut full);
        normalize_l2(&mut bass);

        let center_sec = (start + fft_size / 2) as f64 / sample_rate as f64;
        out.push(ChromaFrame {
            time_sec: center_sec,
            full,
            bass,
            energy,
        });
    }

    out
}

fn build_chord_templates() -> Vec<[f32; 12]> {
    let mut templates = Vec::with_capacity(120);
    for root in 0..12_u8 {
        for &qual in &CANDIDATE_QUALITIES {
            let mut tpl = [0.0_f32; 12];
            for &(interval, weight) in qual.intervals() {
                let pc = ((root + interval) % 12) as usize;
                tpl[pc] = weight;
                // Account for natural 5th overtone bleed (+7 semitones) from plucked strings
                let fifth_bleed = ((pc + 7) % 12) as usize;
                tpl[fifth_bleed] = tpl[fifth_bleed].max(weight * 0.16);
            }
            // Slight penalty on non-chord tones by subtracting small mean and L2-normalizing
            normalize_l2(&mut tpl);
            templates.push(tpl);
        }
    }
    templates
}

fn estimate_key(frames: &[ChromaFrame]) -> SongKey {
    let mut global_chroma = [0.0_f32; 12];
    for fr in frames {
        for pc in 0..12 {
            global_chroma[pc] += (fr.full[pc] + 0.35 * fr.bass[pc]) * fr.energy;
        }
    }
    normalize_l2(&mut global_chroma);

    let mut best_root = 0_u8;
    let mut best_minor = false;
    let mut best_corr = f32::NEG_INFINITY;

    let mut maj_norm = KK_MAJOR;
    let mut min_norm = KK_MINOR;
    normalize_l2(&mut maj_norm);
    normalize_l2(&mut min_norm);

    for root in 0..12_u8 {
        let mut dot_maj = 0.0_f32;
        let mut dot_min = 0.0_f32;
        for i in 0..12_usize {
            let pc = ((root as usize) + i) % 12;
            dot_maj += global_chroma[pc] * maj_norm[i];
            dot_min += global_chroma[pc] * min_norm[i];
        }
        if dot_maj > best_corr {
            best_corr = dot_maj;
            best_root = root;
            best_minor = false;
        }
        if dot_min > best_corr {
            best_corr = dot_min;
            best_root = root;
            best_minor = true;
        }
    }

    SongKey {
        root: best_root,
        is_minor: best_minor,
        confidence: best_corr.clamp(0.0, 1.0),
    }
}

fn is_diatonic_root(chord_root: u8, key_root: u8, is_minor: bool) -> bool {
    let rel = (chord_root as i32 - key_root as i32).rem_euclid(12) as u8;
    if is_minor {
        matches!(rel, 0 | 2 | 3 | 5 | 7 | 8 | 10)
    } else {
        matches!(rel, 0 | 2 | 4 | 5 | 7 | 9 | 11)
    }
}

fn normalize_l2(v: &mut [f32; 12]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}
