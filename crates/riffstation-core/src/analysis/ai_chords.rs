use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, Context, Result};
use rustfft::{num_complex::Complex, FftPlanner};
use sha2::{Digest, Sha256};
use tract_onnx::prelude::*;

use crate::models::{AiModelStatus, BeatMarker, ChordEvent, ChordQuality, SongKey};

pub const BTC_MODEL_NAME: &str = "BTC Transformer (170 chords)";
pub const BTC_MODEL_FILENAME: &str = "btc_chords.onnx";
pub const BTC_MODEL_URL: &str =
    "https://huggingface.co/leejsool/dsmuse-models/resolve/main/btc_chords.onnx";
pub const BTC_MODEL_SIZE_BYTES: u64 = 13_069_786;
pub const BTC_MODEL_SHA256: &str =
    "9ab226df3c81d4cb94e630e5ac6ecb46a8a020840a79dafb97450cbf967d7e0f";

const BTC_SR: f64 = 22_050.0;
const BTC_HOP: usize = 2048; // ~92.88 ms/frame
const BTC_SEQ_LEN: usize = 108; // ~10.03 s per window
const BTC_N_BINS: usize = 144; // 6 octaves x 24 bins/octave
const BTC_BINS_PER_OCT: usize = 24;
const BTC_OCTAVES: usize = 6;
const BTC_FMIN: f64 = 32.703_195_662_574_83; // C1
const BTC_MEAN: f32 = -2.227_99;
const BTC_STD: f32 = 1.719_13;
const BTC_NUM_CLASSES: usize = 170;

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
const NO_CHORD_STATE: usize = 120;
const NUM_STATES: usize = 121;

type BtcRunnablePlan = SimplePlan<TypedFact, Box<dyn TypedOp>, Graph<TypedFact, Box<dyn TypedOp>>>;

static LOADED_BTC_PLAN: OnceLock<Mutex<Option<(PathBuf, Arc<BtcRunnablePlan>)>>> = OnceLock::new();

pub fn btc_model_path(data_dir: &Path) -> PathBuf {
    data_dir.join("models").join(BTC_MODEL_FILENAME)
}

pub fn get_ai_model_status(data_dir: &Path) -> AiModelStatus {
    let path = btc_model_path(data_dir);
    let installed = fs::metadata(&path)
        .map(|m| m.is_file() && m.len() >= 1_000_000)
        .unwrap_or(false)
        && verify_btc_model(&path).is_ok();
    AiModelStatus {
        installed,
        model_name: BTC_MODEL_NAME.to_string(),
        size_bytes: BTC_MODEL_SIZE_BYTES,
        path: if installed {
            Some(path.to_string_lossy().into_owned())
        } else {
            None
        },
    }
}

/// Downloads `btc_chords.onnx` (13 MB) into `<data_dir>/models/btc_chords.onnx` with streaming
/// progress callback and strict SHA-256 verification.
pub fn download_btc_model<F>(data_dir: &Path, mut on_progress: F) -> Result<AiModelStatus>
where
    F: FnMut(u64, u64),
{
    let dest = btc_model_path(data_dir);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).context("Failed to create models directory")?;
    }

    let tmp_path = dest.with_extension("onnx.part");
    let resp = ureq::get(BTC_MODEL_URL)
        .call()
        .map_err(|e| anyhow!("Failed to download BTC AI model: {e}"))?;

    let total = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(BTC_MODEL_SIZE_BYTES);

    let mut reader = resp.into_reader();
    let mut file = File::create(&tmp_path).context("Failed to create temp model file")?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; 65_536];
    let mut downloaded = 0_u64;
    let mut last_reported = 0_u64;

    loop {
        let n = reader
            .read(&mut buf)
            .context("Error reading model download stream")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .context("Error writing model file to disk")?;
        hasher.update(&buf[..n]);
        downloaded += n as u64;
        if downloaded - last_reported >= 131_072 || downloaded >= total {
            on_progress(downloaded, total);
            last_reported = downloaded;
        }
    }
    file.flush()?;
    drop(file);

    let digest = format!("{:x}", hasher.finalize());
    if digest != BTC_MODEL_SHA256 {
        let _ = fs::remove_file(&tmp_path);
        return Err(anyhow!(
            "Downloaded model SHA-256 mismatch (expected {BTC_MODEL_SHA256}, got {digest})"
        ));
    }

    fs::rename(&tmp_path, &dest).context("Failed to finalize model file")?;
    on_progress(downloaded, downloaded.max(total));

    // Warm up / validate ONNX model immediately so any load error surfaces right away
    let _ = get_or_load_plan(&dest)?;

    Ok(get_ai_model_status(data_dir))
}

/// Last file (path, size, mtime) whose SHA-256 matched the pinned hash.
static VERIFIED_BTC_MODEL: Mutex<Option<(PathBuf, u64, std::time::SystemTime)>> = Mutex::new(None);

/// Checks the installed model against the pinned SHA-256 before it is loaded.
/// A match is remembered for the process lifetime, keyed by path, size and mtime,
/// so the file is hashed once per run unless it changes on disk.
pub fn verify_btc_model(model_path: &Path) -> Result<()> {
    let meta = fs::metadata(model_path).context("Failed to read AI model file")?;
    let key = (model_path.to_path_buf(), meta.len(), meta.modified().ok());
    let mut guard = VERIFIED_BTC_MODEL
        .lock()
        .map_err(|_| anyhow!("AI model verification lock poisoned"))?;
    if let (Some((p, len, mtime)), Some(m)) = (guard.as_ref(), key.2) {
        if *p == key.0 && *len == key.1 && *mtime == m {
            return Ok(());
        }
    }
    let mut file = File::open(model_path).context("Failed to open AI model file")?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).context("Failed to read AI model file")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = format!("{:x}", hasher.finalize());
    if digest != BTC_MODEL_SHA256 {
        *guard = None;
        eprintln!(
            "riffstation: AI chord model at {} failed its SHA-256 check and was not loaded; chords fall back to the built-in detector",
            model_path.display()
        );
        return Err(anyhow!(
            "The AI chord model at {} failed its SHA-256 check (expected {BTC_MODEL_SHA256}, got {digest}); it was not loaded. Delete the file and download it again.",
            model_path.display()
        ));
    }
    if let Some(m) = key.2 {
        *guard = Some((key.0, key.1, m));
    }
    Ok(())
}

fn get_or_load_plan(model_path: &Path) -> Result<Arc<BtcRunnablePlan>> {
    verify_btc_model(model_path)?;
    let cell = LOADED_BTC_PLAN.get_or_init(|| Mutex::new(None));
    let mut guard = cell
        .lock()
        .map_err(|_| anyhow!("AI model cache lock poisoned"))?;

    if let Some((ref cached_path, ref plan)) = *guard {
        if cached_path == model_path {
            return Ok(Arc::clone(plan));
        }
    }

    let model = tract_onnx::onnx()
        .model_for_path(model_path)
        .with_context(|| format!("Failed to parse ONNX model at {}", model_path.display()))?
        .with_input_fact(0, f32::fact([1, BTC_SEQ_LEN, BTC_N_BINS]).into())
        .context("Failed to set BTC input shape [1, 108, 144]")?
        .into_optimized()
        .context("Failed to optimize BTC ONNX graph")?
        .into_runnable()
        .context("Failed to compile BTC ONNX runnable plan")?;

    let arc = Arc::new(model);
    *guard = Some((model_path.to_path_buf(), Arc::clone(&arc)));
    Ok(arc)
}

/// Runs on-device BTC Transformer chord recognition and aligns predictions to the track's beat grid.
pub fn detect_chords_and_key_ai(
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
    beats: &[BeatMarker],
    duration_sec: f64,
    tuning_cents: f32,
    data_dir: &Path,
) -> Result<(Vec<ChordEvent>, SongKey)> {
    let n = left.len().min(right.len());
    if n == 0 || sample_rate == 0 || duration_sec <= 0.0 {
        return Ok((
            Vec::new(),
            SongKey {
                root: 0,
                is_minor: false,
                confidence: 0.0,
            },
        ));
    }

    let model_path = btc_model_path(data_dir);
    if !model_path.is_file() {
        return Err(anyhow!(
            "BTC AI model is not installed at {}",
            model_path.display()
        ));
    }
    let plan = get_or_load_plan(&model_path)?;

    // 1. Arithmetic-mean mono downmix (matches librosa.load gain) and resample to 22,050 Hz
    let mut mono = Vec::with_capacity(n);
    for i in 0..n {
        mono.push(0.5 * (left[i] + right[i]));
    }
    let audio_22k = resample_to_22050(&mono, sample_rate);

    // 2. Librosa-equivalent recursive 6-octave CQT (144 bins, 24 bins/oct, hop 2048)
    let features = compute_btc_log_cqt(&audio_22k, tuning_cents);
    let num_frames = features.len();
    if num_frames == 0 {
        return Ok((
            Vec::new(),
            SongKey {
                root: 0,
                is_minor: false,
                confidence: 0.0,
            },
        ));
    }

    // 3. Run BTC Transformer in 108-frame (~10 s) windows
    let num_windows = (num_frames + BTC_SEQ_LEN - 1) / BTC_SEQ_LEN;
    let mut raw_logits = Vec::with_capacity(num_frames);

    for w in 0..num_windows {
        let start = w * BTC_SEQ_LEN;
        let mut input_data = vec![0.0_f32; BTC_SEQ_LEN * BTC_N_BINS];
        for t in 0..BTC_SEQ_LEN {
            let src_t = start + t;
            if src_t < num_frames {
                let row = &features[src_t];
                let dst = &mut input_data[t * BTC_N_BINS..(t + 1) * BTC_N_BINS];
                dst.copy_from_slice(row);
            }
        }

        let input_tensor = tract_ndarray::Array3::from_shape_vec(
            (1, BTC_SEQ_LEN, BTC_N_BINS),
            input_data,
        )?
        .into_tensor();

        let outputs = plan
            .run(tvec!(input_tensor.into()))
            .context("BTC ONNX inference failed")?;
        let out_arr = outputs[0].to_array_view::<f32>()?;
        let flat = out_arr
            .as_slice()
            .ok_or_else(|| anyhow!("Non-contiguous BTC output tensor"))?;

        for t in 0..BTC_SEQ_LEN {
            let src_t = start + t;
            if src_t >= num_frames {
                break;
            }
            let mut row = [0.0_f32; BTC_NUM_CLASSES];
            row.copy_from_slice(&flat[t * BTC_NUM_CLASSES..(t + 1) * BTC_NUM_CLASSES]);
            raw_logits.push(row);
        }
    }

    // 4. Uniform 9-frame temporal logit smoothing (standard BTC post-processing)
    let smoothed_probs = smooth_and_map_to_121_probs(&raw_logits);
    let frame_dur = BTC_HOP as f64 / BTC_SR;

    // 5. Beat-synchronous aggregation + bar-aware Viterbi decoding
    let (events, key) = decode_beats_from_ai_probs(&smoothed_probs, frame_dur, beats, duration_sec);
    Ok((events, key))
}

/// 15-tap Hann-windowed low-pass FIR decimation by 2x (cutoff ~0.44 Nyquist).
fn decimate_2x(sig: &[f32]) -> Vec<f32> {
    if sig.len() < 4 {
        return sig.to_vec();
    }
    const TAPS: usize = 15;
    const HALF: usize = TAPS / 2;
    let mut kernel = [0.0_f32; TAPS];
    let fc = 0.22_f32;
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

    let out_len = (sig.len() + 1) / 2;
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

fn resample_to_22050(mono: &[f32], sample_rate: u32) -> Vec<f32> {
    if sample_rate == 22_050 {
        return mono.to_vec();
    }
    if sample_rate == 44_100 {
        return decimate_2x(mono);
    }
    // General ratio linear interpolation (with 2x pre-decimation if >= 40 kHz)
    let (src, src_sr) = if sample_rate >= 40_000 {
        (decimate_2x(mono), sample_rate as f64 * 0.5)
    } else {
        (mono.to_vec(), sample_rate as f64)
    };
    let ratio = src_sr / BTC_SR;
    let out_len = ((src.len() as f64 / ratio).ceil() as usize).max(1);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let i0 = (pos.floor() as usize).min(src.len().saturating_sub(1));
        let i1 = (i0 + 1).min(src.len().saturating_sub(1));
        let frac = (pos - i0 as f64) as f32;
        out.push(src[i0] * (1.0 - frac) + src[i1] * frac);
    }
    out
}

/// Computes librosa-equivalent recursive 6-octave CQT (`144` bins, `24` bins/oct, `hop = 2048` @ 22.05 kHz),
/// returning normalized `((ln(|CQT| + 1e-6) - BTC_MEAN) / BTC_STD)` frames.
fn compute_btc_log_cqt(audio_22k: &[f32], tuning_cents: f32) -> Vec<[f32; BTC_N_BINS]> {
    if audio_22k.is_empty() {
        return Vec::new();
    }

    let num_frames = (audio_22k.len() / BTC_HOP) + 1;
    let mut cqt_mag = vec![[0.0_f32; BTC_N_BINS]; num_frames];

    // Q factor for 24 bins/octave: Q = 1 / (2^(1/24) - 1) ≈ 34.127
    let q = 1.0_f64 / (2.0_f64.powf(1.0 / BTC_BINS_PER_OCT as f64) - 1.0);
    let tuning_scale = 2.0_f64.powf(tuning_cents as f64 / 1200.0);

    // Top octave (octave index 5: C6..B6, 1046.5..1975.5 Hz) at sr = 22050 Hz.
    // Each lower octave decimates audio by 2x and halves hop_length while reusing the EXACT same
    // filter bank kernels relative to the decimated sample rate!
    let top_oct_fmin = BTC_FMIN * 2.0_f64.powi((BTC_OCTAVES - 1) as i32) * tuning_scale;

    // Precompute the 24 L2-normalized complex CQT kernels in the frequency domain for the top octave
    let max_win_len = (q * BTC_SR / top_oct_fmin).ceil() as usize;
    let fft_size = max_win_len.next_power_of_two().max(1024);

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(fft_size);

    let mut kernels_freq: Vec<Vec<(usize, Complex<f32>)>> = Vec::with_capacity(BTC_BINS_PER_OCT);
    for b in 0..BTC_BINS_PER_OCT {
        let freq = top_oct_fmin * 2.0_f64.powf(b as f64 / BTC_BINS_PER_OCT as f64);
        let n_k = ((q * BTC_SR / freq).round() as usize).clamp(16, fft_size);

        // Center-align the Hann-windowed complex exponential inside fft_size
        let mut k_buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];
        let start = (fft_size - n_k) / 2;
        let mut energy_sq = 0.0_f64;
        for i in 0..n_k {
            let win = 0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / n_k as f64).cos());
            energy_sq += win * win;
            let t = i as f64 - 0.5 * n_k as f64;
            let angle = std::f64::consts::TAU * freq * t / BTC_SR;
            k_buf[start + i] = Complex::new((win * angle.cos()) as f32, (win * angle.sin()) as f32);
        }

        // L2-normalize kernel (matches librosa.cqt(norm=1, scale=True))
        let l2 = energy_sq.sqrt().max(1e-8) as f32;
        for c in &mut k_buf {
            *c /= l2;
        }

        fft.process(&mut k_buf);
        // Keep only significant FFT bins (sparse spectral kernel -> 20x faster dot product)
        let peak_norm = k_buf.iter().map(|c| c.norm()).fold(0.0_f32, f32::max);
        let thresh = peak_norm * 0.005;
        let inv_fft = 1.0 / fft_size as f32;
        let sparse: Vec<(usize, Complex<f32>)> = k_buf
            .iter()
            .enumerate()
            .filter(|&(_, c)| c.norm() > thresh)
            .map(|(k, &c)| (k, c.conj() * inv_fft))
            .collect();
        kernels_freq.push(sparse);
    }

    let mut cur_audio = audio_22k.to_vec();
    let mut cur_hop = BTC_HOP as f64;
    let mut gain_comp = 1.0_f32; // Each 2x decimation preserves amplitude; L2 energy scales by sqrt(2)
    let mut fft_buf = vec![Complex::new(0.0_f32, 0.0_f32); fft_size];

    for oct_rev in 0..BTC_OCTAVES {
        let oct = BTC_OCTAVES - 1 - oct_rev; // 5 down to 0
        let bin_offset = oct * BTC_BINS_PER_OCT;
        let cur_len = cur_audio.len();

        for f in 0..num_frames {
            let center = (f as f64 * cur_hop).round() as isize;
            let half = (fft_size / 2) as isize;

            for i in 0..fft_size {
                let idx = center + i as isize - half;
                let s = if idx >= 0 && (idx as usize) < cur_len {
                    cur_audio[idx as usize]
                } else {
                    0.0
                };
                fft_buf[i] = Complex::new(s, 0.0);
            }
            fft.process(&mut fft_buf);

            for b in 0..BTC_BINS_PER_OCT {
                let mut acc = Complex::new(0.0_f32, 0.0_f32);
                for &(k, w_conj) in &kernels_freq[b] {
                    acc += fft_buf[k] * w_conj;
                }
                cqt_mag[f][bin_offset + b] = acc.norm() * gain_comp;
            }
        }

        if oct > 0 {
            cur_audio = decimate_2x(&cur_audio);
            cur_hop *= 0.5;
            gain_comp *= std::f32::consts::SQRT_2;
        }
    }

    // Log compression & BTC checkpoint normalization
    let mut features = Vec::with_capacity(num_frames);
    for row in &cqt_mag {
        let mut feat = [0.0_f32; BTC_N_BINS];
        for b in 0..BTC_N_BINS {
            let log_v = (row[b] + 1e-6_f32).ln();
            feat[b] = (log_v - BTC_MEAN) / BTC_STD;
        }
        features.push(feat);
    }
    features
}

/// Maps a 170-class BTC chord index to `(root, ChordQuality)`.
pub fn map_btc_class_to_chord(idx: usize) -> (u8, ChordQuality) {
    if idx >= 168 {
        return (0, ChordQuality::NoChord);
    }
    let root = (idx / 14) as u8;
    let qual = match idx % 14 {
        0 => ChordQuality::Min,    // min
        1 => ChordQuality::Maj,    // maj
        2 => ChordQuality::Dim,    // dim
        3 => ChordQuality::Aug,    // aug
        4 => ChordQuality::Min,    // min6 -> Min
        5 => ChordQuality::Maj,    // maj6 -> Maj
        6 => ChordQuality::Min7,   // min7
        7 => ChordQuality::Min,    // minmaj7 -> Min
        8 => ChordQuality::Maj7,   // maj7
        9 => ChordQuality::Dom7,   // 7
        10 => ChordQuality::Dim,   // dim7 -> Dim
        11 => ChordQuality::Dim,   // hdim7 -> Dim
        12 => ChordQuality::Sus2,  // sus2
        13 => ChordQuality::Sus4,  // sus4
        _ => ChordQuality::NoChord,
    };
    (root, qual)
}

fn quality_to_index(q: ChordQuality) -> Option<usize> {
    CANDIDATE_QUALITIES.iter().position(|&c| c == q)
}

/// Applies 9-frame uniform smoothing to BTC logits, converts to probabilities via softmax,
/// and projects the 170 BTC classes onto our 121-state space (`12*10 + NoChord`).
fn smooth_and_map_to_121_probs(raw_logits: &[[f32; BTC_NUM_CLASSES]]) -> Vec<[f32; NUM_STATES]> {
    let n = raw_logits.len();
    const HALF: usize = 4; // 9-frame kernel

    // Precompute 170 -> 121 state mapping
    let mut class_to_state = [NO_CHORD_STATE; BTC_NUM_CLASSES];
    for c in 0..BTC_NUM_CLASSES {
        let (root, qual) = map_btc_class_to_chord(c);
        class_to_state[c] = match quality_to_index(qual) {
            Some(qi) => (root as usize) * 10 + qi,
            None => NO_CHORD_STATE,
        };
    }

    let mut out = Vec::with_capacity(n);
    for t in 0..n {
        let lo = t.saturating_sub(HALF);
        let hi = (t + HALF + 1).min(n);
        let inv = 1.0 / (hi - lo) as f32;

        let mut avg_logits = [0.0_f32; BTC_NUM_CLASSES];
        for k in lo..hi {
            for c in 0..BTC_NUM_CLASSES {
                avg_logits[c] += raw_logits[k][c];
            }
        }
        let mut max_l = f32::NEG_INFINITY;
        for v in &mut avg_logits {
            *v *= inv;
            if *v > max_l {
                max_l = *v;
            }
        }

        let mut sum_exp = 0.0_f32;
        let mut probs_170 = [0.0_f32; BTC_NUM_CLASSES];
        for c in 0..BTC_NUM_CLASSES {
            let e = (avg_logits[c] - max_l).exp();
            probs_170[c] = e;
            sum_exp += e;
        }
        let inv_sum = 1.0 / sum_exp.max(1e-12);

        let mut probs_121 = [0.0_f32; NUM_STATES];
        for c in 0..BTC_NUM_CLASSES {
            probs_121[class_to_state[c]] += probs_170[c] * inv_sum;
        }
        out.push(probs_121);
    }
    out
}

fn decode_beats_from_ai_probs(
    frame_probs: &[[f32; NUM_STATES]],
    frame_dur: f64,
    beats: &[BeatMarker],
    duration_sec: f64,
) -> (Vec<ChordEvent>, SongKey) {
    // Build beat-aligned windows
    let mut windows: Vec<(f64, f64, usize, bool, bool)> = Vec::new();
    if beats.len() >= 2 {
        if beats[0].time_sec > 0.25 {
            windows.push((0.0, beats[0].time_sec, 0, true, false));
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
                windows.push((start, end, i, beats[i].is_downbeat, beats[i].beat_in_bar == 2));
            }
        }
    } else {
        let step = 0.5_f64;
        let mut idx = 0_usize;
        let mut t = 0.0;
        while t < duration_sec {
            let end = (t + step).min(duration_sec);
            windows.push((t, end, idx, idx % 4 == 0, idx % 4 == 2));
            t = end;
            idx += 1;
        }
    }

    if windows.is_empty() {
        return (
            Vec::new(),
            SongKey {
                root: 0,
                is_minor: false,
                confidence: 0.0,
            },
        );
    }

    // Aggregate AI probabilities over each beat window
    let n_win = windows.len();
    let mut win_probs = vec![[0.0_f32; NUM_STATES]; n_win];
    let mut emissions = vec![[0.0_f32; NUM_STATES]; n_win];

    for (w_idx, &(w_start, w_end, _, _, _)) in windows.iter().enumerate() {
        let mut f_lo = (w_start / frame_dur).floor() as usize;
        let mut f_hi = (w_end / frame_dur).ceil() as usize;
        f_lo = f_lo.min(frame_probs.len().saturating_sub(1));
        f_hi = f_hi.clamp(f_lo + 1, frame_probs.len());

        let count = (f_hi - f_lo) as f32;
        for f in f_lo..f_hi {
            for s in 0..NUM_STATES {
                win_probs[w_idx][s] += frame_probs[f][s];
            }
        }
        for s in 0..NUM_STATES {
            let p = (win_probs[w_idx][s] / count).max(1e-6);
            win_probs[w_idx][s] = p;
            emissions[w_idx][s] = p.ln();
        }
    }

    // Beat/bar-aware Viterbi decoding in log-probability space
    let mut dp = vec![[f32::NEG_INFINITY; NUM_STATES]; n_win];
    let mut backptr = vec![[0_usize; NUM_STATES]; n_win];
    dp[0] = emissions[0];

    for t in 1..n_win {
        let (_, _, _, is_downbeat, is_mid_bar) = windows[t];
        let stay_bonus = if is_downbeat {
            0.45_f32
        } else if is_mid_bar {
            0.95_f32
        } else {
            1.45_f32
        };

        let mut best_prev_s = 0_usize;
        let mut best_prev_val = f32::NEG_INFINITY;
        for ps in 0..NUM_STATES {
            if dp[t - 1][ps] > best_prev_val {
                best_prev_val = dp[t - 1][ps];
                best_prev_s = ps;
            }
        }

        for s in 0..NUM_STATES {
            let stay_val = dp[t - 1][s] + stay_bonus;
            let (chosen_prev, chosen_val) = if stay_val >= best_prev_val {
                (s, stay_val)
            } else {
                (best_prev_s, best_prev_val)
            };
            dp[t][s] = chosen_val + emissions[t][s];
            backptr[t][s] = chosen_prev;
        }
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

    // Merge consecutive identical states into ChordEvents
    let mut events = Vec::<ChordEvent>::new();
    let mut i = 0;
    while i < n_win {
        let st = path[i];
        let mut j = i + 1;
        while j < n_win && path[j] == st {
            j += 1;
        }

        let seg_len = (j - i) as f32;
        let (root, quality) = if st == NO_CHORD_STATE {
            (0_u8, ChordQuality::NoChord)
        } else {
            ((st / 10) as u8, CANDIDATE_QUALITIES[st % 10])
        };

        let conf = (i..j)
            .map(|k| win_probs[k][st])
            .sum::<f32>()
            / seg_len;

        events.push(ChordEvent {
            id: events.len(),
            start_sec: windows[i].0,
            end_sec: windows[j - 1].1,
            start_beat: windows[i].2,
            end_beat: windows[j - 1].2 + 1,
            root,
            quality,
            bass: None,
            confidence: conf.clamp(0.0, 1.0),
            user_edited: false,
        });
        i = j;
    }

    let key = estimate_key_from_events(&events);
    (events, key)
}

/// Estimates SongKey directly from the duration-weighted AI chord progression.
fn estimate_key_from_events(events: &[ChordEvent]) -> SongKey {
    let mut best_root = 0_u8;
    let mut best_minor = false;
    let mut best_score = f32::NEG_INFINITY;
    let mut total_dur = 0.0_f32;

    for ev in events {
        if ev.quality != ChordQuality::NoChord {
            total_dur += (ev.end_sec - ev.start_sec) as f32;
        }
    }
    if total_dur < 1e-3 {
        return SongKey {
            root: 0,
            is_minor: false,
            confidence: 0.0,
        };
    }

    for k_root in 0..12_u8 {
        for &is_minor in &[false, true] {
            let mut score = 0.0_f32;
            for ev in events {
                if ev.quality == ChordQuality::NoChord {
                    continue;
                }
                let dur = (ev.end_sec - ev.start_sec) as f32;
                let rel = (ev.root as i32 - k_root as i32).rem_euclid(12) as u8;
                let w = if !is_minor {
                    match (rel, ev.quality) {
                        (0, ChordQuality::Maj | ChordQuality::Maj7) => 1.35, // Tonic I
                        (7, ChordQuality::Maj | ChordQuality::Dom7) => 1.15, // Dominant V
                        (5, ChordQuality::Maj | ChordQuality::Maj7) => 1.05, // Subdominant IV
                        (9, ChordQuality::Min | ChordQuality::Min7) => 0.95, // vi
                        (2, ChordQuality::Min | ChordQuality::Min7) => 0.90, // ii
                        (4, ChordQuality::Min | ChordQuality::Min7) => 0.85, // iii
                        (11, ChordQuality::Dim) => 0.70,
                        _ => 0.0,
                    }
                } else {
                    match (rel, ev.quality) {
                        (0, ChordQuality::Min | ChordQuality::Min7) => 1.35, // Tonic i
                        (7, ChordQuality::Min | ChordQuality::Min7 | ChordQuality::Maj | ChordQuality::Dom7) => 1.10, // v / V
                        (5, ChordQuality::Min | ChordQuality::Min7) => 1.00, // iv
                        (8, ChordQuality::Maj | ChordQuality::Maj7) => 1.00, // VI
                        (10, ChordQuality::Maj | ChordQuality::Dom7) => 1.00, // VII
                        (3, ChordQuality::Maj | ChordQuality::Maj7) => 0.95, // III
                        (2, ChordQuality::Dim | ChordQuality::Min | ChordQuality::Min7) => 0.80,
                        _ => 0.0,
                    }
                };
                score += dur * w;
            }
            if score > best_score {
                best_score = score;
                best_root = k_root;
                best_minor = is_minor;
            }
        }
    }

    SongKey {
        root: best_root,
        is_minor: best_minor,
        confidence: (best_score / (total_dur * 1.25)).clamp(0.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_btc_vocabulary_mapping() {
        assert_eq!(map_btc_class_to_chord(0), (0, ChordQuality::Min)); // C:min
        assert_eq!(map_btc_class_to_chord(1), (0, ChordQuality::Maj)); // C
        assert_eq!(map_btc_class_to_chord(4 * 14), (4, ChordQuality::Min)); // E:min
        assert_eq!(map_btc_class_to_chord(2 * 14 + 1), (2, ChordQuality::Maj)); // D
        assert_eq!(map_btc_class_to_chord(7 * 14 + 9), (7, ChordQuality::Dom7)); // G:7
        assert_eq!(map_btc_class_to_chord(168), (0, ChordQuality::NoChord)); // X
        assert_eq!(map_btc_class_to_chord(169), (0, ChordQuality::NoChord)); // N
    }

    #[test]
    fn test_btc_cqt_feature_shape_and_finite() {
        // 3 seconds of A4 (440 Hz) at 22,050 Hz
        let sr = 22_050_usize;
        let sig: Vec<f32> = (0..sr * 3)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin() * 0.4)
            .collect();
        let feats = compute_btc_log_cqt(&sig, 0.0);
        assert!(feats.len() >= 30);
        // Peak bin for A4 (MIDI 69 = C1(24) + 45 semitones = bin 90)
        let mid = &feats[feats.len() / 2];
        assert!(mid.iter().all(|v| v.is_finite()));
        let (peak_bin, _) = mid
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
            .unwrap();
        assert!(
            (peak_bin as isize - 90).abs() <= 1,
            "Expected A4 peak near bin 90, got {peak_bin}"
        );
    }

    #[test]
    #[ignore] // Local benchmark against shahin-najafi-fou-album-radikal.mp3
    fn test_benchmark_shahin_najafi_fou() {
        use crate::analysis::beats::detect_beats_and_tempo;
        use crate::analysis::chords::detect_chords_and_key_stereo;
        use crate::analysis::mix_to_mono;
        use crate::analysis::tuning::estimate_tuning_cents;
        use crate::audio::decoder::decode_audio_file;
        use crate::models::format_pitch_class;
        use std::collections::HashMap;
        use std::time::Instant;

        let mp3 = std::env::var("RIFFSTATION_BENCH_MP3")
            .expect("set RIFFSTATION_BENCH_MP3 to the path of the audio file to benchmark");
        let buf = decode_audio_file(Path::new(&mp3)).expect("decode mp3");
        let mono = mix_to_mono(&buf.left, &buf.right);
        let tuning = estimate_tuning_cents(&mono, buf.sample_rate);
        let beat_res = detect_beats_and_tempo(&mono, buf.sample_rate, 4);

        println!(
            "Track: {} ({:.1}s), BPM={:.1}, tuning={:.1}c, beats={}",
            buf.title,
            buf.duration_sec(),
            beat_res.bpm,
            tuning,
            beat_res.beats.len()
        );

        let t0 = Instant::now();
        let (dsp_chords, dsp_key) = detect_chords_and_key_stereo(
            &buf.left,
            &buf.right,
            buf.sample_rate,
            &beat_res.beats,
            buf.duration_sec(),
            tuning,
        );
        let dsp_ms = t0.elapsed().as_millis();
        let mut dsp_durs: HashMap<String, f64> = HashMap::new();
        for c in &dsp_chords {
            let label = format!("{}{}", format_pitch_class(c.root, false), c.quality.suffix());
            *dsp_durs.entry(label).or_default() += c.end_sec - c.start_sec;
        }
        let mut dsp_sorted: Vec<_> = dsp_durs.into_iter().collect();
        dsp_sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        println!(
            "[FastDsp] {}ms | key={}{} | events={} | top chords: {:?}",
            dsp_ms,
            format_pitch_class(dsp_key.root, false),
            if dsp_key.is_minor { "m" } else { "" },
            dsp_chords.len(),
            &dsp_sorted[..dsp_sorted.len().min(6)]
        );

        let cache_dir = std::env::temp_dir().join("riffstation-btc-test");
        if !get_ai_model_status(&cache_dir).installed {
            println!("Downloading BTC model (13 MB)...");
            download_btc_model(&cache_dir, |_, _| {}).expect("download BTC model");
        }

        let t1 = Instant::now();
        let (ai_chords, ai_key) = detect_chords_and_key_ai(
            &buf.left,
            &buf.right,
            buf.sample_rate,
            &beat_res.beats,
            buf.duration_sec(),
            tuning,
            &cache_dir,
        )
        .expect("AI chord detection");
        let ai_ms = t1.elapsed().as_millis();
        let mut ai_durs: HashMap<String, f64> = HashMap::new();
        for c in &ai_chords {
            let label = format!("{}{}", format_pitch_class(c.root, false), c.quality.suffix());
            *ai_durs.entry(label).or_default() += c.end_sec - c.start_sec;
        }
        let mut ai_sorted: Vec<_> = ai_durs.into_iter().collect();
        ai_sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        println!(
            "[AiBtc]   {}ms | key={}{} | events={} | top chords: {:?}",
            ai_ms,
            format_pitch_class(ai_key.root, false),
            if ai_key.is_minor { "m" } else { "" },
            ai_chords.len(),
            &ai_sorted[..ai_sorted.len().min(6)]
        );
        println!("First 16 AI chords:");
        for c in ai_chords.iter().take(16) {
            println!(
                "  {:5.1}s - {:5.1}s : {}{} (conf={:.2})",
                c.start_sec,
                c.end_sec,
                format_pitch_class(c.root, false),
                c.quality.suffix(),
                c.confidence
            );
        }
    }
}
