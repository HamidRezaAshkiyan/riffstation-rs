//! On-disk cache of track analysis, so loading the same song again skips beat, chord, key and
//! tuning analysis (decoding still runs; it is not cached).
//!
//! The cache lives in `<data_dir>/cache/`. For the MCP server and CLI the data dir is the
//! workspace's reserved `.riffstation-data` folder, which the `Workspace` sandbox never exposes
//! to agents through any tool. That is deliberate: an agent that could write into the cache could
//! plant entries that are later trusted as analysis. Entries are still defended in depth: each
//! one carries its full key (a swapped or colliding file is a miss), the analysis is sanity
//! checked before it is returned, and any problem at all is a miss, never an error.
//!
//! Key: SHA-256 of the audio file bytes, the chord engine that actually produced the analysis,
//! and `CACHE_FORMAT_VERSION`. Entries hold no absolute path and no file name: the title and
//! source path are blank in the file and refilled from the freshly decoded track on a hit.
//! Entry file: `<sha256 of the canonical key string, hex>.json` containing
//! `{ "key": {...}, "analysis": {...} }`, written to a unique temp file in the same directory
//! and renamed into place.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::{ChordEngineMode, TrackAnalysis};

/// Bump when `TrackAnalysis` or the analysers change in a way that makes old entries wrong.
pub const CACHE_FORMAT_VERSION: u32 = 2;

/// Entry files larger than this are rejected without being read in full.
const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
/// More beats or chords than this is not a real song.
const MAX_EVENTS: usize = 100_000;
/// Slack for events that end at or just past the track duration.
const TIME_EPSILON_SEC: f64 = 1.0;
const MAX_DURATION_SEC: f64 = 172_800.0;
const MAX_WAVEFORM_BINS: usize = 20_000;
const MAX_AZIMUTH_BINS: usize = 1_000;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheKey {
    pub audio_sha256: String,
    pub engine: ChordEngineMode,
    pub format_version: u32,
}

impl CacheKey {
    pub fn new(audio_sha256: String, engine: ChordEngineMode) -> Self {
        Self { audio_sha256, engine, format_version: CACHE_FORMAT_VERSION }
    }

    fn canonical(&self) -> String {
        let engine = match self.engine {
            ChordEngineMode::FastDsp => "fast_dsp",
            ChordEngineMode::AiBtc => "ai_btc",
        };
        format!("riffstation-analysis|v{}|{}|{}", self.format_version, engine, self.audio_sha256)
    }
}

/// SHA-256 (lowercase hex) of the file's bytes, streamed so the file is not held in memory.
pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[derive(Debug)]
pub struct AnalysisCache {
    dir: PathBuf,
}

#[derive(Serialize)]
struct EntryOut<'a> {
    key: &'a CacheKey,
    analysis: &'a TrackAnalysis,
}

#[derive(Deserialize)]
struct EntryIn {
    key: CacheKey,
    analysis: TrackAnalysis,
}

impl AnalysisCache {
    /// Creates `<data_dir>/cache/` (and `data_dir` if needed).
    pub fn new(data_dir: &Path) -> io::Result<Self> {
        let dir = data_dir.join("cache");
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    /// Where the entry for the given key lives (inside the cache dir).
    pub fn entry_path(&self, cache_key: &CacheKey) -> PathBuf {
        let name = format!("{:x}.json", Sha256::digest(cache_key.canonical().as_bytes()));
        self.dir.join(name)
    }

    /// The cached analysis for the key, or `None` for anything missing, unreadable, oversized,
    /// corrupt, stored under a different key, or failing the sanity checks.
    pub fn get(&self, cache_key: &CacheKey) -> Option<TrackAnalysis> {
        let path = self.entry_path(cache_key);
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_ENTRY_BYTES {
            return None;
        }
        let mut bytes = Vec::new();
        File::open(&path).ok()?.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            return None;
        }
        let entry: EntryIn = serde_json::from_slice(&bytes).ok()?;
        if entry.key != *cache_key || !analysis_is_sane(cache_key, &entry.analysis) {
            return None;
        }
        Some(entry.analysis)
    }

    /// Stores `analysis` for the key (title and source path are blanked first). Atomic: a
    /// failure leaves no partial entry behind.
    pub fn put(&self, cache_key: &CacheKey, analysis: &TrackAnalysis) -> io::Result<()> {
        let mut scrubbed = analysis.clone();
        scrubbed.title.clear();
        scrubbed.source_path = None;
        let json = serde_json::to_vec(&EntryOut { key: cache_key, analysis: &scrubbed })
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let dest = self.entry_path(cache_key);
        let tmp = self.dir.join(format!(
            ".{}.{}.{}.tmp",
            dest.file_stem().and_then(|s| s.to_str()).unwrap_or("entry"),
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let write = || -> io::Result<()> {
            let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, &dest)
        };
        let result = write();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

fn all_finite32(v: &[f32], max_len: usize) -> bool {
    v.len() <= max_len && v.iter().all(|x| x.is_finite())
}

/// Cheap plausibility checks. Bounds: bpm 30..300 is the widest band the analyser and the beat
/// grid editor produce (`detect_beats_and_tempo` gives 60..200, manual grids clamp to 30..300);
/// tuning is clamped to +-50 cents by the estimator; beats per bar 2..12 as in the grid editor.
fn analysis_is_sane(cache_key: &CacheKey, a: &TrackAnalysis) -> bool {
    if a.chord_engine != cache_key.engine || a.is_demo {
        return false;
    }
    let dur = a.duration_sec;
    if !(dur.is_finite() && dur > 0.0 && dur <= MAX_DURATION_SEC) || a.sample_rate == 0 {
        return false;
    }
    if !(a.detected_bpm.is_finite() && (30.0..=300.0).contains(&a.detected_bpm))
        || !(a.active_bpm.is_finite() && (30.0..=300.0).contains(&a.active_bpm))
    {
        return false;
    }
    if !a.detected_tuning_cents.is_finite() || a.detected_tuning_cents.abs() > 50.0 {
        return false;
    }
    if !(2..=12).contains(&a.time_sig_beats) || a.downbeat_phase >= a.time_sig_beats {
        return false;
    }
    if !a.beat_offset_ms.is_finite() || a.key.root > 11 || !a.key.confidence.is_finite() {
        return false;
    }
    let limit = dur + TIME_EPSILON_SEC;
    if a.beats.len() > MAX_EVENTS || a.chords.len() > MAX_EVENTS {
        return false;
    }
    let mut prev = 0.0_f64;
    for b in &a.beats {
        if !b.time_sec.is_finite() || b.time_sec < prev || b.time_sec > limit || !b.strength.is_finite() {
            return false;
        }
        prev = b.time_sec;
    }
    let mut prev = 0.0_f64;
    for c in &a.chords {
        if !c.start_sec.is_finite()
            || !c.end_sec.is_finite()
            || c.start_sec < prev
            || c.end_sec < c.start_sec
            || c.end_sec > limit
            || c.root > 11
            || c.bass.map_or(false, |b| b > 11)
            || !c.confidence.is_finite()
        {
            return false;
        }
        prev = c.start_sec;
    }
    let w = &a.waveform;
    all_finite32(&w.macro_min, MAX_WAVEFORM_BINS)
        && all_finite32(&w.macro_max, MAX_WAVEFORM_BINS)
        && all_finite32(&w.macro_rms, MAX_WAVEFORM_BINS)
        && all_finite32(&w.zoom_min, MAX_WAVEFORM_BINS)
        && all_finite32(&w.zoom_max, MAX_WAVEFORM_BINS)
        && all_finite32(&w.azimuth_histogram, MAX_AZIMUTH_BINS)
}
