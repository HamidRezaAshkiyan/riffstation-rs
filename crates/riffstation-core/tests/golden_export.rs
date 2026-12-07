use std::path::PathBuf;

use riffstation_core::analysis::analyze_track;
use riffstation_core::audio::decoder::synthesize_demo_song;
use riffstation_core::dsp::export::export_processed_wav;
use riffstation_core::models::{ExportAudioRequest, ExportTarget, JamMasterParams};
use sha2::{Digest, Sha256};

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/demo_export.json")
}

/// Exports the demo song (full song, default JamMasterParams, 16 bit, no metronome)
/// and returns (frame count, SHA-256 hex of the WAV bytes).
fn export_demo() -> (u64, String) {
    let dir = tempfile::tempdir().expect("tempdir");
    let wav_path = dir.path().join("golden.wav");
    let demo = synthesize_demo_song();
    let analysis = analyze_track(&demo);
    export_processed_wav(
        &demo,
        &analysis.beats,
        &JamMasterParams::default(),
        &ExportAudioRequest {
            output_path: wav_path.to_string_lossy().into_owned(),
            target: ExportTarget::FullSong,
            bit_depth: 16,
            include_metronome: false,
        },
        None,
    )
    .expect("WAV export succeeded");

    let bytes = std::fs::read(&wav_path).expect("read exported wav");
    let frames = hound::WavReader::open(&wav_path)
        .expect("open wav")
        .duration() as u64;
    (frames, format!("{:x}", Sha256::digest(&bytes)))
}

#[test]
fn golden_export_matches_fixture() {
    let (frames, sha256) = export_demo();
    let path = fixture_path();

    if !path.exists() && std::env::var("GOLDEN_UPDATE").as_deref() == Ok("1") {
        let json = serde_json::json!({
            "frames": frames,
            "sha256": sha256,
            "note": "Demo song, FullSong, default JamMasterParams, 16 bit, no metronome, FastDsp beats.",
        });
        std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap() + "\n")
            .expect("write fixture");
        return;
    }

    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("fixture {} missing: {e} (run with GOLDEN_UPDATE=1)", path.display()));
    let fixture: serde_json::Value = serde_json::from_str(&raw).expect("fixture json");
    assert_eq!(fixture["frames"].as_u64().unwrap(), frames, "frame count drifted");
    assert_eq!(fixture["sha256"].as_str().unwrap(), sha256, "export bytes drifted");
}
