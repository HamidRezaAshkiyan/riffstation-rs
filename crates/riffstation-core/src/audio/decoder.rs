use std::fs::File;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::models::WaveformOverview;

pub const INTERNAL_SAMPLE_RATE: u32 = 44_100;
pub const MACRO_WAVEFORM_BINS: usize = 1_800;
pub const ZOOM_WAVEFORM_BINS: usize = 9_600;
pub const AZIMUTH_BINS: usize = 37;

/// Planar stereo PCM audio buffer normalized to `INTERNAL_SAMPLE_RATE` (44.1 kHz).
#[derive(Clone)]
pub struct StereoAudioBuffer {
    pub title: String,
    pub source_path: Option<String>,
    pub is_demo: bool,
    pub sample_rate: u32,
    pub original_channels: u16,
    pub left: Arc<Vec<f32>>,
    pub right: Arc<Vec<f32>>,
}

impl StereoAudioBuffer {
    pub fn frames(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    pub fn duration_sec(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames() as f64 / self.sample_rate as f64
        }
    }

    pub fn compute_waveform_overview(&self) -> WaveformOverview {
        let total = self.frames();
        if total == 0 {
            return WaveformOverview {
                macro_min: vec![0.0; 64],
                macro_max: vec![0.0; 64],
                macro_rms: vec![0.0; 64],
                zoom_min: vec![0.0; 64],
                zoom_max: vec![0.0; 64],
                azimuth_histogram: vec![0.0; AZIMUTH_BINS],
            };
        }

        let macro_bins = MACRO_WAVEFORM_BINS.min(total).max(1);
        let zoom_bins = ZOOM_WAVEFORM_BINS.min(total).max(1);

        let mut macro_min = Vec::with_capacity(macro_bins);
        let mut macro_max = Vec::with_capacity(macro_bins);
        let mut macro_rms = Vec::with_capacity(macro_bins);

        for b in 0..macro_bins {
            let start = b * total / macro_bins;
            let end = ((b + 1) * total / macro_bins).max(start + 1).min(total);
            let mut mn = 1.0_f32;
            let mut mx = -1.0_f32;
            let mut sum_sq = 0.0_f64;
            for i in start..end {
                let mid = 0.5 * (self.left[i] + self.right[i]);
                mn = mn.min(mid);
                mx = mx.max(mid);
                sum_sq += (mid as f64) * (mid as f64);
            }
            let rms = (sum_sq / (end - start) as f64).sqrt() as f32;
            macro_min.push(mn);
            macro_max.push(mx);
            macro_rms.push(rms);
        }

        let mut zoom_min = Vec::with_capacity(zoom_bins);
        let mut zoom_max = Vec::with_capacity(zoom_bins);
        for b in 0..zoom_bins {
            let start = b * total / zoom_bins;
            let end = ((b + 1) * total / zoom_bins).max(start + 1).min(total);
            let mut mn = 1.0_f32;
            let mut mx = -1.0_f32;
            for i in start..end {
                let mid = 0.5 * (self.left[i] + self.right[i]);
                mn = mn.min(mid);
                mx = mx.max(mid);
            }
            zoom_min.push(mn);
            zoom_max.push(mx);
        }

        // Compute stereo azimuth energy histogram across short windows
        let mut az = vec![0.0_f32; AZIMUTH_BINS];
        let win = 512_usize;
        let step = 1024_usize;
        let mut idx = 0;
        while idx + win <= total {
            let mut el = 0.0_f32;
            let mut er = 0.0_f32;
            for k in idx..(idx + win) {
                el += self.left[k].abs();
                er += self.right[k].abs();
            }
            let sum = el + er;
            if sum > 1e-3 {
                let pan = ((er - el) / sum).clamp(-1.0, 1.0);
                let bin = (((pan + 1.0) * 0.5) * (AZIMUTH_BINS - 1) as f32).round() as usize;
                az[bin.min(AZIMUTH_BINS - 1)] += sum / win as f32;
            }
            idx += step;
        }
        let max_az = az.iter().copied().fold(0.0_f32, f32::max);
        if max_az > 1e-6 {
            for v in &mut az {
                *v /= max_az;
            }
        }

        WaveformOverview {
            macro_min,
            macro_max,
            macro_rms,
            zoom_min,
            zoom_max,
            azimuth_histogram: az,
        }
    }
}

/// Decode an audio file via pure-Rust `symphonia`, with automatic `ffmpeg` fallback.
pub fn decode_audio_file(path: &Path) -> Result<StereoAudioBuffer> {
    if !path.exists() {
        bail!("Audio file does not exist: {}", path.display());
    }

    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled Track")
        .to_string();

    match decode_with_symphonia(path, &title) {
        Ok(buf) if buf.frames() > 0 => Ok(buf),
        sym_err => {
            if let Ok(buf) = decode_with_ffmpeg(path, &title) {
                if buf.frames() > 0 {
                    return Ok(buf);
                }
            }
            match sym_err {
                Err(e) => Err(e).context("Failed to decode audio file (Symphonia & FFmpeg)"),
                Ok(_) => Err(anyhow!("Decoded audio file contained zero samples")),
            }
        }
    }
}

fn decode_with_symphonia(path: &Path, title: &str) -> Result<StereoAudioBuffer> {
    let file = File::open(path).with_context(|| format!("Unable to open {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    )?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| anyhow!("No supported audio track found"))?;

    let track_id = track.id;
    let src_rate = track.codec_params.sample_rate.unwrap_or(INTERNAL_SAMPLE_RATE);
    let mut channels_detected: u16 = track
        .codec_params
        .channels
        .map(|c| c.count() as u16)
        .unwrap_or(2);

    let mut decoder =
        symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;

    let mut left_raw = Vec::<f32>::new();
    let mut right_raw = Vec::<f32>::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id() != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(audio_buf) => {
                let spec = *audio_buf.spec();
                let ch_count = spec.channels.count().max(1);
                channels_detected = ch_count as u16;
                let capacity = audio_buf.capacity() as u64;

                if sample_buf
                    .as_ref()
                    .map(|b| b.capacity() < audio_buf.capacity() * ch_count)
                    .unwrap_or(true)
                {
                    sample_buf = Some(SampleBuffer::<f32>::new(capacity, spec));
                }

                if let Some(ref mut sbuf) = sample_buf {
                    sbuf.copy_interleaved_ref(audio_buf);
                    let samples = sbuf.samples();
                    let frames = samples.len() / ch_count;
                    left_raw.reserve(frames);
                    right_raw.reserve(frames);
                    if ch_count == 1 {
                        for &s in samples {
                            let v = s.clamp(-1.5, 1.5);
                            left_raw.push(v);
                            right_raw.push(v);
                        }
                    } else {
                        for f in 0..frames {
                            let base = f * ch_count;
                            left_raw.push(samples[base].clamp(-1.5, 1.5));
                            right_raw.push(samples[base + 1].clamp(-1.5, 1.5));
                        }
                    }
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(ref err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(_) => break,
        }
    }

    if left_raw.is_empty() {
        bail!("No audio frames decoded from {}", path.display());
    }

    let (left, right) = if src_rate == INTERNAL_SAMPLE_RATE {
        (left_raw, right_raw)
    } else {
        (
            resample_channel(&left_raw, src_rate, INTERNAL_SAMPLE_RATE),
            resample_channel(&right_raw, src_rate, INTERNAL_SAMPLE_RATE),
        )
    };

    Ok(StereoAudioBuffer {
        title: title.to_string(),
        source_path: Some(path.to_string_lossy().into_owned()),
        is_demo: false,
        sample_rate: INTERNAL_SAMPLE_RATE,
        original_channels: channels_detected,
        left: Arc::new(left),
        right: Arc::new(right),
    })
}

const FFMPEG_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Arguments for the ffmpeg fallback. Only the `file` and `pipe` protocols are allowed (so a
/// crafted playlist cannot reach the network), stdin is never read, and the input is given as
/// a `file:` URL so names containing ':' or starting with '-' are not misparsed.
fn ffmpeg_args(path: &Path) -> Vec<String> {
    let abs = std::fs::canonicalize(path)
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_default().join(path));
    [
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([
        format!("file:{}", abs.to_string_lossy()),
        "-f".into(),
        "f32le".into(),
        "-acodec".into(),
        "pcm_f32le".into(),
        "-ac".into(),
        "2".into(),
        "-ar".into(),
        INTERNAL_SAMPLE_RATE.to_string(),
        "-".into(),
    ])
    .collect()
}

fn run_ffmpeg_with_timeout(path: &Path, timeout: std::time::Duration) -> Result<Vec<u8>> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = Command::new("ffmpeg")
        .args(ffmpeg_args(path))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("ffmpeg command not available")?;
    let mut stdout = child.stdout.take().ok_or_else(|| anyhow!("ffmpeg gave no output"))?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(st) => break st,
            None if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                bail!("ffmpeg timed out decoding file");
            }
            None => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    let out = reader.join().map_err(|_| anyhow!("ffmpeg reader failed"))?;
    if !status.success() {
        bail!("ffmpeg failed to decode file");
    }
    Ok(out)
}

fn decode_with_ffmpeg(path: &Path, title: &str) -> Result<StereoAudioBuffer> {
    let output_stdout = run_ffmpeg_with_timeout(path, FFMPEG_TIMEOUT)?;
    if output_stdout.len() < 8 {
        bail!("ffmpeg failed to decode file");
    }
    struct Out {
        stdout: Vec<u8>,
    }
    let output = Out { stdout: output_stdout };

    let total_samples = output.stdout.len() / 4;
    let frames = total_samples / 2;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);

    for f in 0..frames {
        let base = f * 8;
        let l = f32::from_le_bytes([
            output.stdout[base],
            output.stdout[base + 1],
            output.stdout[base + 2],
            output.stdout[base + 3],
        ]);
        let r = f32::from_le_bytes([
            output.stdout[base + 4],
            output.stdout[base + 5],
            output.stdout[base + 6],
            output.stdout[base + 7],
        ]);
        left.push(l.clamp(-1.5, 1.5));
        right.push(r.clamp(-1.5, 1.5));
    }

    Ok(StereoAudioBuffer {
        title: title.to_string(),
        source_path: Some(path.to_string_lossy().into_owned()),
        is_demo: false,
        sample_rate: INTERNAL_SAMPLE_RATE,
        original_channels: 2,
        left: Arc::new(left),
        right: Arc::new(right),
    })
}

/// 4-point Hermite sample-rate converter for clean rate normalization.
pub fn resample_channel(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return input.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    let max_idx = (input.len() - 1) as isize;

    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as isize;
        let frac = (pos - idx as f64) as f32;

        let y0 = input[(idx - 1).clamp(0, max_idx) as usize];
        let y1 = input[idx.clamp(0, max_idx) as usize];
        let y2 = input[(idx + 1).clamp(0, max_idx) as usize];
        let y3 = input[(idx + 2).clamp(0, max_idx) as usize];

        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        let val = ((c3 * frac + c2) * frac + c1) * frac + c0;
        out.push(val);
    }
    out
}

/// Synthesizes a rich 8-bar (16.0s @ 120 BPM) stereo multi-instrument guitar track:
/// Progression: | Am | F | C | G | Dm7 | E7 | Am | E7 |
/// - Rhythm Guitar: panned -58% Left (strummed chords with realistic string harmonics)
/// - Lead Guitar Riff: panned +58% Right (pentatonic melody licks in higher octave)
/// - Bass Guitar & Drums: dead Center (0% pan) for testing Riffstation Isolate/Mute!
pub fn synthesize_demo_song() -> StereoAudioBuffer {
    let sr = INTERNAL_SAMPLE_RATE;
    let bpm = 120.0_f64;
    let beat_sec = 60.0 / bpm; // 0.5s
    let bars = 8_usize;
    let total_beats = bars * 4;
    let total_sec = total_beats as f64 * beat_sec;
    let total_frames = (total_sec * sr as f64).round() as usize;

    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];

    // MIDI note numbers for each bar: (bass_midi, chord_midis, lead_arpeggio_midis)
    let bar_defs: [(u8, &[u8], &[u8]); 8] = [
        // Bar 1: Am (A2, E3, A3, C4, E4)
        (45, &[57, 60, 64, 69], &[72, 76, 81, 79]),
        // Bar 2: F (F2, F3, A3, C4, F4)
        (41, &[53, 57, 60, 65], &[77, 76, 72, 69]),
        // Bar 3: C (C2, E3, G3, C4, E4)
        (48, &[55, 60, 64, 67], &[76, 79, 84, 79]),
        // Bar 4: G (G2, G3, B3, D4, G4)
        (43, &[55, 59, 62, 67], &[74, 79, 83, 79]),
        // Bar 5: Dm7 (D2, D3, F3, A3, C4)
        (38, &[50, 53, 57, 60], &[74, 77, 81, 84]),
        // Bar 6: E7 (E2, E3, G#3, B3, D4)
        (40, &[52, 56, 59, 62], &[76, 80, 83, 86]),
        // Bar 7: Am (A2, E3, A3, C4, E4)
        (45, &[57, 60, 64, 69], &[81, 79, 76, 72]),
        // Bar 8: E7 (E2, E3, G#3, B3, D4)
        (40, &[52, 56, 59, 62], &[74, 76, 80, 83]),
    ];

    let midi_to_hz = |m: u8| -> f64 { 440.0 * 2.0_f64.powf((m as f64 - 69.0) / 12.0) };

    // Constant-power pan helper: pan in [-1.0, +1.0]
    let pan_gains = |pan: f32| -> (f32, f32) {
        let angle = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
        (angle.cos(), angle.sin())
    };

    let (rhythm_l, rhythm_r) = pan_gains(-0.58);
    let (lead_l, lead_r) = pan_gains(0.58);

    for bar in 0..bars {
        let (bass_midi, chord_notes, lead_notes) = bar_defs[bar];
        let bar_start_sec = (bar * 4) as f64 * beat_sec;

        // Strum rhythm guitar on beats 1, 2, 2.5, 3.5, 4
        let strum_beats = [0.0, 1.0, 1.5, 2.5, 3.0, 3.5];
        for (si, &sb) in strum_beats.iter().enumerate() {
            let dur = if si == 0 || si == 3 {
                beat_sec * 0.98
            } else {
                beat_sec * 0.52
            };
            for (ni, &note) in chord_notes.iter().enumerate() {
                let note_start = bar_start_sec + sb * beat_sec + (ni as f64 * 0.011);
                let freq = midi_to_hz(note);
                let start_f = (note_start * sr as f64) as usize;
                let end_f = ((note_start + dur) * sr as f64).min(total_frames as f64) as usize;
                for f in start_f..end_f {
                    let t = (f - start_f) as f64 / sr as f64;
                    let attack = (t / 0.004).min(1.0);
                    let env = (attack * (-t * 3.4).exp()) as f32;
                    let p = std::f64::consts::TAU * freq * t;
                    let tone = (p.sin()
                        + 0.48 * (2.0 * p).sin() * (-t * 2.0).exp()
                        + 0.24 * (3.0 * p).sin() * (-t * 4.0).exp()
                        + 0.12 * (4.0 * p).sin() * (-t * 6.0).exp())
                        as f32;
                    let s = tone * env * 0.12;
                    left[f] += s * rhythm_l;
                    right[f] += s * rhythm_r;
                }
            }
        }

        // Lead guitar riff (panned Right +58%) on every beat (eighth-note melodic phrasing)
        for beat in 0..4 {
            let note = lead_notes[beat];
            let note_start = bar_start_sec + beat as f64 * beat_sec;
            let dur = beat_sec * 0.88;
            let freq = midi_to_hz(note);
            let start_f = (note_start * sr as f64) as usize;
            let end_f = ((note_start + dur) * sr as f64).min(total_frames as f64) as usize;
            for f in start_f..end_f {
                let t = (f - start_f) as f64 / sr as f64;
                let vibrato = 1.0 + 0.0025 * (std::f64::consts::TAU * 5.5 * t).sin();
                let attack = (t / 0.006).min(1.0);
                let env = (attack * (-t * 3.1).exp()) as f32;
                let p = std::f64::consts::TAU * freq * vibrato * t;
                // Warm overdriven lead guitar harmonic profile
                let raw = (p.sin() + 0.55 * (2.0 * p).sin() + 0.30 * (3.0 * p).sin()) as f32;
                let driven = (raw * 1.35).tanh() * env * 0.13;
                left[f] += driven * lead_l;
                right[f] += driven * lead_r;
            }

            // Center Bass + Drum groove on each beat
            let bass_freq = midi_to_hz(bass_midi);
            let b_end = ((note_start + beat_sec * 0.92) * sr as f64).min(total_frames as f64) as usize;
            for f in start_f..b_end {
                let t = (f - start_f) as f64 / sr as f64;
                let attack = (t / 0.008).min(1.0);
                let env = (attack * (-t * 4.2).exp()) as f32;
                let p = std::f64::consts::TAU * bass_freq * t;
                let bass = (p.sin() + 0.35 * (2.0 * p).sin()) as f32 * env * 0.18;
                left[f] += bass;
                right[f] += bass;
            }

            // Kick on beats 0 & 2, Snare crisp transient on beats 1 & 3
            let drum_end = ((note_start + 0.16) * sr as f64).min(total_frames as f64) as usize;
            for f in start_f..drum_end {
                let t = (f - start_f) as f64 / sr as f64;
                if beat == 0 || beat == 2 {
                    // Pitch-swept kick drum (130 Hz -> 48 Hz)
                    let phase = std::f64::consts::TAU * (48.0 * t + 82.0 * (1.0 - (-t * 32.0).exp()) / 32.0);
                    let kick = phase.sin() as f32 * (-t * 18.0).exp() as f32 * 0.24;
                    left[f] += kick;
                    right[f] += kick;
                } else {
                    // Deterministic pseudo-noise snare + body
                    let n = ((f as u32).wrapping_mul(1_664_525).wrapping_add(1_013_904_223) >> 8) as f32
                        / 8_388_608.0
                        - 1.0;
                    let body = (std::f64::consts::TAU * 185.0 * t).sin() as f32 * (-t * 28.0).exp() as f32;
                    let snare = (0.55 * n * (-t * 24.0).exp() as f32 + 0.45 * body) * 0.16;
                    left[f] += snare;
                    right[f] += snare;
                }
            }
        }
    }

    // Gentle master soft-clip normalization to -1.0 dBFS
    let mut peak = 0.0_f32;
    for i in 0..total_frames {
        peak = peak.max(left[i].abs()).max(right[i].abs());
    }
    if peak > 1e-5 {
        let gain = 0.88 / peak;
        for i in 0..total_frames {
            left[i] *= gain;
            right[i] *= gain;
        }
    }

    StereoAudioBuffer {
        title: "Sunset Riff in Am (Demo Session)".to_string(),
        source_path: None,
        is_demo: true,
        sample_rate: sr,
        original_channels: 2,
        left: Arc::new(left),
        right: Arc::new(right),
    }
}

#[cfg(test)]
mod ffmpeg_tests {
    use super::*;

    #[test]
    fn ffmpeg_args_restrict_protocols_and_stdin() {
        let a = ffmpeg_args(Path::new("-weird:name.wav"));
        let i = a.iter().position(|x| x == "-protocol_whitelist").unwrap();
        assert_eq!(a[i + 1], "file,pipe");
        assert!(a.contains(&"-nostdin".to_string()));
        let input_flag = a.iter().position(|x| x == "-i").unwrap();
        assert!(i < input_flag);
        let input = &a[input_flag + 1];
        let rest = input
            .strip_prefix("file:")
            .unwrap_or_else(|| panic!("expected file: prefix in {a:?}"));
        assert!(Path::new(rest).is_absolute(), "{a:?}");
    }
}
