use std::fs;
use std::path::{Path, PathBuf};

use riffstation_core::audio::engine::OutputMode;
use riffstation_core::cache::{hash_file, AnalysisCache, CacheKey, CACHE_FORMAT_VERSION};
use riffstation_core::models::ChordEngineMode;
use riffstation_core::service::Service;

/// Writes a short mono wav: a sine tone with a click on every beat, so analysis has something to find.
fn write_wav(path: &Path, tone_hz: f32) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 22_050,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    let beat = 22_050 / 2;
    for i in 0..(22_050 * 6) {
        let t = i as f32 / 22_050.0;
        let mut s = (t * tone_hz * std::f32::consts::TAU).sin() * 0.3;
        if i % beat < 400 {
            s += 0.6 * (1.0 - (i % beat) as f32 / 400.0);
        }
        w.write_sample((s.clamp(-1.0, 1.0) * 30_000.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

fn svc(data: &Path) -> Service {
    Service::new(data.to_path_buf(), OutputMode::Offline, false)
        .with_cache(AnalysisCache::new(data).unwrap())
}

fn entries(data: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(data.join("cache"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    v.sort();
    v
}

fn key_for(wav: &Path, engine: ChordEngineMode) -> CacheKey {
    CacheKey::new(hash_file(wav).unwrap(), engine)
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    wav: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let data = root.join(".riffstation-data");
    let wav = root.join("song.wav");
    write_wav(&wav, 220.0);
    Fixture { _dir: dir, root, data, wav }
}

#[test]
fn cache_hit_skips_analysis() {
    let f = fixture();
    let s = svc(&f.data);
    let first = s.load_audio_track(&f.wav).unwrap();
    assert_eq!(s.analysis_runs(), 1);
    let second = s.load_audio_track(&f.wav).unwrap();
    assert_eq!(s.analysis_runs(), 1, "second load must not run the analyzer");
    assert_eq!(
        serde_json::to_value(&first.analysis).unwrap(),
        serde_json::to_value(&second.analysis).unwrap()
    );
    assert_eq!(second.analysis.title, "song");
    assert_eq!(second.analysis.source_path.as_deref(), Some(f.wav.to_str().unwrap()));
}

#[test]
fn different_engine_mode_is_a_miss() {
    let f = fixture();
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    let cache = AnalysisCache::new(&f.data).unwrap();
    assert!(cache.get(&key_for(&f.wav, ChordEngineMode::FastDsp)).is_some());
    assert!(cache.get(&key_for(&f.wav, ChordEngineMode::AiBtc)).is_none());
}

#[test]
fn changed_audio_is_a_miss() {
    let f = fixture();
    let other = f.root.join("other.wav");
    write_wav(&other, 330.0);
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    s.load_audio_track(&other).unwrap();
    assert_eq!(s.analysis_runs(), 2);
    assert_eq!(entries(&f.data).len(), 2);
}

#[test]
fn corrupt_cache_entry_is_ignored_not_fatal() {
    let f = fixture();
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    let entry = entries(&f.data).remove(0);
    fs::write(&entry, b"{ this is not json").unwrap();
    s.load_audio_track(&f.wav).expect("load survives a corrupt entry");
    assert_eq!(s.analysis_runs(), 2);
    let cache = AnalysisCache::new(&f.data).unwrap();
    assert!(cache.get(&key_for(&f.wav, ChordEngineMode::FastDsp)).is_some(), "entry rewritten");
    s.load_audio_track(&f.wav).unwrap();
    assert_eq!(s.analysis_runs(), 2, "rewritten entry is served");
}

#[test]
fn cache_files_stay_inside_workspace_cache_dir() {
    let f = fixture();
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    let mut top: Vec<String> = fs::read_dir(&f.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    top.sort();
    assert_eq!(top, vec![".riffstation-data".to_string(), "song.wav".to_string()]);
    let mut in_data: Vec<String> = fs::read_dir(&f.data)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    in_data.sort();
    // recent_sessions.json is the Service's own history file, not the cache's.
    assert_eq!(in_data, vec!["cache".to_string(), "recent_sessions.json".to_string()]);
    let files = entries(&f.data);
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.ends_with(".json") && name.len() == 64 + 5, "hash-named json: {name}");
    let body = fs::read_to_string(&files[0]).unwrap();
    assert!(!body.contains("song"), "no file name stored");
    assert!(!body.contains(f.root.to_str().unwrap()), "no absolute path stored");
}

#[test]
fn format_version_bump_invalidates() {
    let f = fixture();
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    let cache = AnalysisCache::new(&f.data).unwrap();
    let good = key_for(&f.wav, ChordEngineMode::FastDsp);
    let mut bumped = good.clone();
    bumped.format_version = CACHE_FORMAT_VERSION + 1;
    assert!(cache.get(&good).is_some());
    assert!(cache.get(&bumped).is_none());
    // Even an old entry planted under the new name is rejected: the stored key must match.
    fs::copy(cache.entry_path(&good), cache.entry_path(&bumped)).unwrap();
    assert!(cache.get(&bumped).is_none());
}

#[test]
fn entry_with_mismatched_stored_key_is_a_miss() {
    let f = fixture();
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    let cache = AnalysisCache::new(&f.data).unwrap();
    let a = key_for(&f.wav, ChordEngineMode::FastDsp);
    let b = key_for(&f.wav, ChordEngineMode::AiBtc);
    fs::copy(cache.entry_path(&a), cache.entry_path(&b)).unwrap();
    assert!(cache.get(&b).is_none());
}

#[test]
fn invalid_analysis_is_a_miss() {
    let f = fixture();
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    let cache = AnalysisCache::new(&f.data).unwrap();
    let key = key_for(&f.wav, ChordEngineMode::FastDsp);
    let path = cache.entry_path(&key);
    let original: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(cache.get(&key).is_some());
    assert!(original["analysis"]["beats"].as_array().unwrap().len() >= 4);
    assert!(!original["analysis"]["chords"].as_array().unwrap().is_empty());

    type Mutation = (&'static str, Box<dyn Fn(&mut serde_json::Value)>);
    let mutations: Vec<Mutation> = vec![
        ("bpm out of band", Box::new(|v| v["analysis"]["active_bpm"] = 5000.0.into())),
        ("beats unsorted", Box::new(|v| {
            let b = v["analysis"]["beats"].as_array_mut().unwrap();
            b.swap(0, 2);
        })),
        ("beat beyond duration", Box::new(|v| v["analysis"]["beats"][1]["time_sec"] = 99_999.0.into())),
        ("negative beat time", Box::new(|v| v["analysis"]["beats"][0]["time_sec"] = (-5.0).into())),
        ("chord root 12", Box::new(|v| v["analysis"]["chords"][0]["root"] = 12.into())),
        ("chord beyond duration", Box::new(|v| v["analysis"]["chords"][0]["end_sec"] = 99_999.0.into())),
        ("key root 12", Box::new(|v| v["analysis"]["key"]["root"] = 12.into())),
        ("non finite tuning (null)", Box::new(|v| v["analysis"]["detected_tuning_cents"] = serde_json::Value::Null)),
        ("tuning huge", Box::new(|v| v["analysis"]["detected_tuning_cents"] = 1.0e30.into())),
        ("engine disagrees with key", Box::new(|v| v["analysis"]["chord_engine"] = "ai_btc".into())),
        ("too many beats", Box::new(|v| {
            let b = v["analysis"]["beats"][0].clone();
            v["analysis"]["beats"] = serde_json::Value::Array(vec![b; 100_001]);
        })),
    ];
    for (name, m) in mutations {
        let mut v = original.clone();
        m(&mut v);
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(cache.get(&key).is_none(), "mutation should be a miss: {name}");
    }
    // NaN token is not JSON at all: parse failure is a miss too.
    let text = serde_json::to_string(&original).unwrap().replacen("\"detected_tuning_cents\":", "\"detected_tuning_cents\":NaN,\"x\":", 1);
    fs::write(&path, text).unwrap();
    assert!(cache.get(&key).is_none(), "NaN");
    // Restoring the original makes it a hit again.
    fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
    assert!(cache.get(&key).is_some());
}

#[test]
fn oversized_entry_file_is_a_miss() {
    let f = fixture();
    let s = svc(&f.data);
    s.load_audio_track(&f.wav).unwrap();
    let cache = AnalysisCache::new(&f.data).unwrap();
    let key = key_for(&f.wav, ChordEngineMode::FastDsp);
    let path = cache.entry_path(&key);
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(17 * 1024 * 1024).unwrap();
    drop(file);
    assert!(cache.get(&key).is_none());
    s.load_audio_track(&f.wav).unwrap();
    assert_eq!(s.analysis_runs(), 2);
    assert!(cache.get(&key).is_some(), "overwritten by the next put");
}

#[cfg(unix)]
#[test]
fn unwritable_cache_dir_does_not_fail_a_load() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    let s = svc(&f.data);
    let cache_dir = f.data.join("cache");
    fs::set_permissions(&cache_dir, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(cache_dir.join("probe"), b"x").is_ok() {
        // chmod not honoured (running as root): nothing to test here.
        fs::remove_file(cache_dir.join("probe")).unwrap();
        fs::set_permissions(&cache_dir, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let result = s.load_audio_track(&f.wav);
    let listing = entries(&f.data);
    fs::set_permissions(&cache_dir, fs::Permissions::from_mode(0o755)).unwrap();
    result.expect("load succeeds even when the cache cannot be written");
    assert!(listing.is_empty(), "failed write leaves nothing behind");
}

#[test]
fn no_cache_service_behaves_as_before() {
    let f = fixture();
    let s = Service::new(f.data.clone(), OutputMode::Offline, false);
    s.load_audio_track(&f.wav).unwrap();
    s.load_audio_track(&f.wav).unwrap();
    assert_eq!(s.analysis_runs(), 2);
    assert!(!f.data.join("cache").exists(), "no cache dir is created without a cache");
}

#[test]
fn put_is_atomic_and_leaves_no_temp_files() {
    let f = fixture();
    let s = svc(&f.data);
    let loaded = s.load_audio_track(&f.wav).unwrap();
    let cache = AnalysisCache::new(&f.data).unwrap();
    let key = key_for(&f.wav, ChordEngineMode::FastDsp);
    for _ in 0..3 {
        cache.put(&key, &loaded.analysis).unwrap();
    }
    let files = entries(&f.data);
    assert_eq!(files.len(), 1);
    assert!(files.iter().all(|p| p.extension().unwrap() == "json"));
    assert!(files.iter().all(|p| !p.file_name().unwrap().to_string_lossy().ends_with(".tmp")));
}

#[test]
fn engine_mismatch_between_key_and_analysis_is_a_miss() {
    let f = fixture();
    let s = svc(&f.data);
    let loaded = s.load_audio_track(&f.wav).unwrap();
    assert_eq!(loaded.analysis.chord_engine, ChordEngineMode::FastDsp);
    let cache = AnalysisCache::new(&f.data).unwrap();
    let ai_key = key_for(&f.wav, ChordEngineMode::AiBtc);
    // A built-in-detector analysis stored under the AI key must never be served as AI.
    cache.put(&ai_key, &loaded.analysis).unwrap();
    assert!(cache.get(&ai_key).is_none());
}
