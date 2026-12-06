use std::sync::Arc;
use std::time::{Duration, Instant};

use riffstation_core::analysis::analyze_track;
use riffstation_core::audio::decoder::synthesize_demo_song;
use riffstation_core::audio::engine::{
    ActivePlaybackTrack, EngineCommand, OutputMode, RealtimeAudioEngine,
};

#[test]
fn offline_engine_advances_position_and_reports_peaks() {
    let engine = RealtimeAudioEngine::start_with(OutputMode::Offline);

    let demo = synthesize_demo_song();
    let analysis = analyze_track(&demo);
    engine.send(EngineCommand::SetSongTrack(ActivePlaybackTrack {
        buffer: demo,
        beats: Arc::new(analysis.beats.clone()),
        chords: Arc::new(analysis.chords.clone()),
        bpm: analysis.detected_bpm,
        time_sig_beats: 4,
    }));
    engine.send(EngineCommand::Play);

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut peak_seen = 0.0_f32;
    let mut snap = engine.telemetry_snapshot();
    while Instant::now() < deadline {
        snap = engine.telemetry_snapshot();
        peak_seen = peak_seen.max(snap.peak_l);
        if snap.position_sec > 0.0 && peak_seen > 0.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    engine.send(EngineCommand::Pause);
    assert!(snap.position_sec > 0.0, "position did not advance: {}", snap.position_sec);
    assert!(peak_seen > 0.0, "no peak reported");
}
