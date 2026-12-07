use std::path::{Path, PathBuf};

use riffstation_core::audio::engine::OutputMode;
use riffstation_core::error::ServiceError;
use riffstation_core::models::{
    ChordQuality, ExportAudioRequest, ExportTarget, RiffSlice,
};
use riffstation_core::service::Service;
use sha2::{Digest, Sha256};

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/demo_export.json")
}

fn full_song_request(path: &Path) -> ExportAudioRequest {
    ExportAudioRequest {
        output_path: path.to_string_lossy().into_owned(),
        target: ExportTarget::FullSong,
        bit_depth: 16,
        include_metronome: false,
    }
}

#[test]
fn service_loads_demo_and_exports_matching_golden() {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = Service::new(dir.path().join("data"), OutputMode::Offline, false);
    service.load_demo_track().expect("demo loads");

    let wav_path = dir.path().join("service.wav");
    service
        .export_audio(full_song_request(&wav_path))
        .expect("export succeeds");

    let bytes = std::fs::read(&wav_path).expect("read wav");
    let frames = hound::WavReader::open(&wav_path).expect("open wav").duration() as u64;
    let sha256 = format!("{:x}", Sha256::digest(&bytes));

    let raw = std::fs::read_to_string(fixture_path()).expect("golden fixture");
    let fixture: serde_json::Value = serde_json::from_str(&raw).expect("fixture json");
    assert_eq!(fixture["frames"].as_u64().unwrap(), frames, "frame count drifted");
    assert_eq!(fixture["sha256"].as_str().unwrap(), sha256, "export bytes drifted");
}

#[test]
fn tools_before_load_return_error_not_panic() {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = Service::new(dir.path().to_path_buf(), OutputMode::Offline, false);

    let export = service.export_audio(full_song_request(&dir.path().join("x.wav")));
    assert!(matches!(export, Err(ServiceError::NoSession)));

    let slices: Vec<RiffSlice> = Vec::new();
    assert!(matches!(
        service.update_riff_slices(slices),
        Err(ServiceError::NoSession)
    ));

    assert!(matches!(
        service.edit_chord_event(0, 0, ChordQuality::Maj, None),
        Err(ServiceError::NoSession)
    ));

    let saved = service.save_session(&dir.path().join("s.rfs"), "guitar", false, false);
    assert!(matches!(saved, Err(ServiceError::NoSession)));
}

#[test]
fn ai_actions_are_refused_when_ai_is_disabled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = Service::new(dir.path().to_path_buf(), OutputMode::Offline, false);
    assert!(matches!(
        service.download_ai_model(|_, _| {}),
        Err(ServiceError::AiDisabled)
    ));
    assert!(matches!(
        service.set_chord_engine(riffstation_core::models::ChordEngineMode::AiBtc),
        Err(ServiceError::AiDisabled)
    ));
}

#[test]
fn service_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Service>();
}

#[test]
fn model_with_wrong_content_is_refused_before_loading() {
    use riffstation_core::analysis::ai_chords::{btc_model_path, detect_chords_and_key_ai, verify_btc_model};

    let dir = tempfile::tempdir().expect("tempdir");
    let model = btc_model_path(dir.path());
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    std::fs::write(&model, vec![7u8; 1_100_000]).unwrap();

    let err = verify_btc_model(&model).unwrap_err().to_string();
    assert!(err.contains("SHA-256"), "unexpected message: {err}");

    let audio = vec![0.1f32; 44_100];
    let err = detect_chords_and_key_ai(&audio, &audio, 44_100, &[], 1.0, 0.0, dir.path())
        .map(|_| ())
        .unwrap_err()
        .to_string();
    assert!(err.contains("SHA-256") && err.contains("not loaded"), "unexpected message: {err}");
    assert!(!err.contains("Failed to parse"), "model must be refused before parsing: {err}");
}

#[test]
fn seek_rejects_non_finite_and_negative_and_clamps_past_the_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = Service::new(dir.path().join("data"), OutputMode::Offline, false);
    assert!(matches!(service.seek(1.0), Err(ServiceError::NoSession)));
    service.load_demo_track().expect("demo loads");

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        match service.seek(bad) {
            Err(ServiceError::InvalidParam(m)) => assert!(m.contains("finite"), "{m}"),
            other => panic!("expected InvalidParam for {bad}, got {other:?}"),
        }
    }
    match service.seek(-0.5) {
        Err(ServiceError::InvalidParam(m)) => assert!(m.contains("negative"), "{m}"),
        other => panic!("expected InvalidParam, got {other:?}"),
    }
    let dur = service.with_session(|s| s.analysis.duration_sec).unwrap();
    assert_eq!(service.seek(1e12).unwrap(), dur);
    assert_eq!(service.seek(2.0).unwrap(), 2.0);
}

#[test]
fn seek_in_riff_mode_reaches_past_the_song_duration() {
    let (_dir, service) = demo_service();
    let song = service.with_session(|s| s.buffer.duration_sec()).unwrap();
    let whole = RiffSlice {
        id: "whole".into(),
        name: "whole".into(),
        color: "#10b981".into(),
        start_sec: 0.0,
        end_sec: song,
        start_bar: 1,
        end_bar: 1,
        repeats: 3,
        semitone_offset: 0,
    };
    let preview = service.update_riff_slices(vec![whole]).unwrap().expect("assembles");
    assert!(preview.duration_sec > song * 2.0, "arrangement must be longer than the song");
    service.set_source_mode(riffstation_core::models::PlaybackSourceMode::RiffBuilder);

    let target = song + 5.0;
    let applied = service.seek(target).unwrap();
    assert!((applied - target).abs() < 0.01, "applied {applied}, wanted {target}");
    let mut pos = 0.0;
    for _ in 0..100 {
        pos = service.telemetry().position_sec;
        if pos > song {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(pos > song, "engine position {pos} should be past the song duration {song}");
}

// ---------------------------------------------------------------------------
// Task 9: range checks, riff_builder clamp, mismatched session open
// ---------------------------------------------------------------------------

use riffstation_core::models::JamMasterParams;

fn demo_service() -> (tempfile::TempDir, Service) {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = Service::new(dir.path().join("data"), OutputMode::Offline, false);
    service.load_demo_track().expect("demo loads");
    (dir, service)
}

fn invalid_text(r: Result<(), ServiceError>) -> String {
    match r {
        Err(ServiceError::InvalidParam(m)) => m,
        other => panic!("expected InvalidParam, got {other:?}"),
    }
}

#[test]
fn update_jam_params_rejects_out_of_range_values_naming_the_parameter() {
    let (_dir, service) = demo_service();
    type Edit = fn(&mut JamMasterParams);
    let cases: Vec<(&str, Edit)> = vec![
        ("tempo", |p| p.tempo_ratio = 0.2),
        ("tempo", |p| p.tempo_ratio = 2.5),
        ("tempo", |p| p.tempo_ratio = f32::NAN),
        ("semitones", |p| p.pitch_semitones = 13),
        ("semitones", |p| p.pitch_semitones = -13),
        ("fine tune", |p| p.fine_tune_cents = 150.0),
        ("fine tune", |p| p.fine_tune_cents = f32::INFINITY),
        ("pan", |p| p.isolate.pan_position = 1.5),
        ("width", |p| p.isolate.width = 0.0),
        ("separation", |p| p.isolate.separation = 1.1),
        ("low cut", |p| p.isolate.low_hz = 5.0),
        ("high cut", |p| p.isolate.high_hz = 20000.0),
        ("metronome level", |p| p.metronome_volume = -0.1),
        ("subdivision", |p| p.metronome_subdivision = 3),
        ("master volume", |p| p.master_volume = 2.0),
        ("capo", |p| p.capo_fret = 12),
    ];
    for (name, edit) in cases {
        let mut p = service.with_session(|s| s.jam_params.clone()).unwrap();
        edit(&mut p);
        let msg = invalid_text(service.update_jam_params(p));
        assert!(msg.to_lowercase().contains(name), "{name:?} not in {msg:?}");
    }
}

#[test]
fn update_jam_params_is_all_or_nothing_and_valid_input_still_applies() {
    let (_dir, service) = demo_service();
    let before = service.with_session(|s| s.jam_params.clone()).unwrap();

    let mut mixed = before.clone();
    mixed.tempo_ratio = 0.5; // valid
    mixed.pitch_semitones = 99; // invalid
    assert!(service.update_jam_params(mixed).is_err());
    let after = service.with_session(|s| s.jam_params.clone()).unwrap();
    assert_eq!(after.tempo_ratio, before.tempo_ratio, "valid field must not apply when another is bad");
    assert_eq!(after.pitch_semitones, before.pitch_semitones);

    let mut good = before.clone();
    good.tempo_ratio = 0.5;
    good.pitch_semitones = -12;
    good.fine_tune_cents = 100.0;
    good.isolate.low_hz = 20.0;
    good.isolate.high_hz = 16000.0;
    service.update_jam_params(good).expect("edge values are valid");
    let after = service.with_session(|s| s.jam_params.clone()).unwrap();
    assert_eq!(after.tempo_ratio, 0.5);
    assert_eq!(after.pitch_semitones, -12);
}

#[test]
fn update_beat_grid_rejects_bad_values_and_changes_nothing() {
    let (_dir, service) = demo_service();
    let before = service.with_session(|s| s.analysis.clone()).unwrap();
    let ts = before.time_sig_beats;
    let bad: Vec<(f64, u8, u8, f32, &str)> = vec![
        (10.0, ts, 0, 0.0, "bpm"),
        (300.0, ts, 0, 0.0, "bpm"),
        (f64::NAN, ts, 0, 0.0, "bpm"),
        (120.0, 1, 0, 0.0, "time signature"),
        (120.0, 13, 0, 0.0, "time signature"),
        (120.0, ts, 0, f32::NAN, "offset"),
    ];
    for (bpm, t, ph, off, name) in bad {
        match service.update_beat_grid(bpm, t, ph, off) {
            Err(ServiceError::InvalidParam(m)) => {
                assert!(m.to_lowercase().contains(name), "{name:?} not in {m:?}")
            }
            other => panic!("expected InvalidParam for {name}, got {:?}", other.map(|_| ())),
        }
    }
    let after = service.with_session(|s| s.analysis.clone()).unwrap();
    assert_eq!(after.active_bpm, before.active_bpm);
    assert_eq!(after.beats.len(), before.beats.len());
    assert_eq!(after.chords.len(), before.chords.len());

    service.update_beat_grid(120.0, ts, 0, 0.0).expect("valid grid still applies");
}

#[test]
fn edit_chord_event_rejects_pitch_class_outside_0_to_11() {
    let (_dir, service) = demo_service();
    let id = service.with_session(|s| s.analysis.chords[0].id).unwrap();
    assert!(matches!(
        service.edit_chord_event(id, 12, ChordQuality::Maj, None),
        Err(ServiceError::InvalidParam(_))
    ));
    assert!(matches!(
        service.edit_chord_event(id, 0, ChordQuality::Maj, Some(12)),
        Err(ServiceError::InvalidParam(_))
    ));
    service.edit_chord_event(id, 11, ChordQuality::Min, Some(4)).expect("valid edit");
}

#[test]
fn riff_builder_slice_starting_at_or_past_the_end_does_not_panic() {
    use riffstation_core::audio::decoder::synthesize_demo_song;
    use riffstation_core::dsp::riff_builder::assemble_riff_arrangement;
    let src = synthesize_demo_song();
    let dur = src.duration_sec();
    let mk = |id: &str, start: f64, end: f64| RiffSlice {
        id: id.into(),
        name: id.into(),
        color: "#000".into(),
        start_sec: start,
        end_sec: end,
        start_bar: 1,
        end_bar: 1,
        repeats: 1,
        semitone_offset: 0,
    };
    // start within 0.05 s of the end (min > max in the old clamp), at the end, and beyond it.
    let slices = vec![
        mk("near-end", dur - 0.02, dur),
        mk("at-end", dur, dur + 5.0),
        mk("beyond", dur + 10.0, dur + 20.0),
        mk("ok", 0.0, 1.0),
    ];
    let out = assemble_riff_arrangement(&src, &[], &[], &slices, 4).expect("the valid slice renders");
    assert!(out.buffer.frames() > 0);
}

fn write_short_wav(path: &Path, seconds: f64) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 44_100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    let n = (seconds * 44_100.0) as usize;
    for i in 0..n {
        let v = ((i as f32 * 0.05).sin() * 8000.0) as i16;
        w.write_sample(v).unwrap();
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
}

#[test]
fn opening_a_session_saved_from_a_long_track_onto_a_short_wav_stays_consistent() {
    let (dir, service) = demo_service();
    let long_duration = service.with_session(|s| s.analysis.duration_sec).unwrap();
    let session_path = dir.path().join("long.riffsession");
    service.save_session(&session_path, "guitar", false, false).unwrap();

    // Re-point the saved session at a much shorter wav.
    let short = dir.path().join("short.wav");
    write_short_wav(&short, 1.0);
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&session_path).unwrap()).unwrap();
    v["is_demo"] = serde_json::json!(false);
    v["audio_path"] = serde_json::json!("short.wav");
    std::fs::write(&session_path, serde_json::to_string(&v).unwrap()).unwrap();
    assert!(long_duration > 5.0, "fixture assumption: demo is much longer than the wav");

    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        service.open_session_with_audio(&session_path, &short)
    }));
    // Outcome under test: the open succeeds (saved items are clamped to the short audio).
    outcome
        .expect("opening a mismatched session must not panic")
        .expect("a mismatched session opens, with its saved items clamped");

    let dur = service.with_session(|s| s.analysis.duration_sec).unwrap();
    assert!(dur < 1.5, "the short wav is what is loaded, got {dur}");
    service
        .with_session(|s| {
            for c in &s.analysis.chords {
                assert!(c.start_sec < dur && c.end_sec <= dur + 1e-9, "chord beyond audio: {c:?}");
            }
            for b in &s.analysis.beats {
                assert!(b.time_sec <= dur + 1e-9);
            }
            assert!(s.jam_params.loop_start_sec >= 0.0 && s.jam_params.loop_end_sec <= dur + 1e-9);
            for l in &s.saved_loops {
                assert!(l.start_sec < dur && l.end_sec <= dur + 1e-9, "loop beyond audio: {l:?}");
            }
            for sl in &s.riff_slices {
                assert!(sl.start_sec < dur && sl.end_sec <= dur + 1e-9, "slice beyond audio: {sl:?}");
            }
            if let Some(r) = &s.assembled_riff {
                assert!(r.buffer.duration_sec() > 0.0);
            }
        })
        .unwrap();

    // The engine must be playing the same audio the snapshot describes.
    let mut engine_dur = 0.0;
    for _ in 0..100 {
        engine_dur = service.telemetry().duration_sec;
        if (engine_dur - dur).abs() < 0.05 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!((engine_dur - dur).abs() < 0.05, "engine {engine_dur} vs snapshot {dur}");
}

fn jam_with(edit: impl FnOnce(&mut JamMasterParams)) -> JamMasterParams {
    let mut p = JamMasterParams::default();
    edit(&mut p);
    p
}

#[test]
fn every_jam_range_endpoint_is_accepted_and_just_outside_is_rejected() {
    let (_dir, service) = demo_service();
    // (name, setter, low, high) with the exact f32 values the UI sliders send.
    type Set = fn(&mut JamMasterParams, f32);
    let fields: Vec<(&str, Set, f32, f32)> = vec![
        ("tempo", |p, v| p.tempo_ratio = v, 0.25_f32, 2.0_f32),
        ("fine tune", |p, v| p.fine_tune_cents = v, -100.0, 100.0),
        ("master volume", |p, v| p.master_volume = v, 0.0, 1.25),
        ("metronome level", |p, v| p.metronome_volume = v, 0.0, 1.0),
        ("start tempo", |p, v| p.speed_trainer.start_tempo = v, 0.35_f32, 1.2_f32),
        ("target tempo", |p, v| p.speed_trainer.target_tempo = v, 0.5, 1.5),
        ("pan", |p, v| p.isolate.pan_position = v, -1.0, 1.0),
        ("width", |p, v| p.isolate.width = v, 0.05_f32, 1.0),
        ("separation", |p, v| p.isolate.separation = v, 0.0, 1.0),
        ("low cut", |p, v| p.isolate.low_hz = v, 20.0, 1200.0),
        ("high cut", |p, v| p.isolate.high_hz = v, 500.0, 16000.0),
    ];
    for (name, set, lo, hi) in fields {
        for edge in [lo, hi] {
            service
                .update_jam_params(jam_with(|p| set(p, edge)))
                .unwrap_or_else(|e| panic!("{name} endpoint {edge} must be accepted: {e}"));
        }
        for outside in [lo.next_down(), hi.next_up()] {
            let msg = invalid_text(service.update_jam_params(jam_with(|p| set(p, outside))));
            assert!(msg.to_lowercase().contains(name), "{name}: {msg}");
        }
    }
    // Integer fields, both ends.
    for v in [-12, 12] {
        service.update_jam_params(jam_with(|p| p.pitch_semitones = v)).unwrap();
    }
    for v in [-13, 13] {
        assert!(service.update_jam_params(jam_with(|p| p.pitch_semitones = v)).is_err());
    }
    for v in [0, 11] {
        service.update_jam_params(jam_with(|p| p.capo_fret = v)).unwrap();
    }
    assert!(service.update_jam_params(jam_with(|p| p.capo_fret = 12)).is_err());
    for v in [1, 2] {
        service.update_jam_params(jam_with(|p| p.metronome_subdivision = v)).unwrap();
    }
    for v in [0, 3] {
        assert!(service.update_jam_params(jam_with(|p| p.metronome_subdivision = v)).is_err());
    }
}

#[test]
fn beat_grid_endpoints_are_accepted_and_phase_wraps_like_before() {
    let (_dir, service) = demo_service();
    service.update_beat_grid(35.0, 2, 0, 0.0).expect("lowest");
    service.update_beat_grid(280.0, 12, 11, 0.0).expect("highest");
    // 4 beats per bar with phase 3, then 3 beats per bar: the phase wraps to 0 (old behaviour).
    service.update_beat_grid(120.0, 4, 3, 0.0).unwrap();
    let a = service.update_beat_grid(120.0, 3, 3, 0.0).expect("phase wraps instead of failing");
    assert_eq!(a.downbeat_phase, 0);
    assert_eq!(a.time_sig_beats, 3);
}

#[test]
fn opening_a_session_with_out_of_range_saved_values_clamps_them() {
    let (dir, service) = demo_service();
    let session_path = dir.path().join("odd.riffsession");
    service.save_session(&session_path, "guitar", false, false).unwrap();
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&session_path).unwrap()).unwrap();
    v["jam_params"]["tempo_ratio"] = serde_json::json!(9.0);
    v["jam_params"]["pitch_semitones"] = serde_json::json!(40);
    v["jam_params"]["speed_trainer"]["start_tempo"] = serde_json::json!(5.0);
    v["jam_params"]["isolate"]["low_hz"] = serde_json::json!(99999.0);
    v["bpm"] = serde_json::json!(9999.0);
    v["time_sig_beats"] = serde_json::json!(40);
    v["downbeat_phase"] = serde_json::json!(33);
    std::fs::write(&session_path, serde_json::to_string(&v).unwrap()).unwrap();

    service.open_session(&session_path).expect("an out-of-range session still opens");
    let (p, bpm, ts, phase) = service
        .with_session(|s| (s.jam_params.clone(), s.analysis.active_bpm, s.analysis.time_sig_beats, s.analysis.downbeat_phase))
        .unwrap();
    assert_eq!(p.tempo_ratio, 2.0);
    assert_eq!(p.pitch_semitones, 12);
    assert_eq!(p.speed_trainer.start_tempo, 1.2_f32);
    assert_eq!(p.isolate.low_hz, 1200.0);
    assert_eq!(bpm, 280.0);
    assert_eq!(ts, 12);
    assert!(phase < ts);
    // Later updates built from the opened state are not poisoned.
    service.update_jam_params(p).expect("opened params are valid");
}

fn slice(name: &str, start: f64, end: f64, repeats: u32) -> RiffSlice {
    RiffSlice {
        id: format!("s-{name}-{start}"),
        name: name.into(),
        color: "#10b981".into(),
        start_sec: start,
        end_sec: end,
        start_bar: 1,
        end_bar: 1,
        repeats,
        semitone_offset: 0,
    }
}

#[test]
fn riff_slices_keep_app_compatible_behaviour() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path().join("data"), OutputMode::Offline, false);
    service.load_demo_track().unwrap();
    let dur = service.with_session(|s| s.buffer.duration_sec()).unwrap();
    // Empty name, very long name and an end beyond the song are all accepted (the app can send them).
    let long = "x".repeat(500);
    let p = service
        .update_riff_slices(vec![slice("", 0.0, 2.0, 1), slice(&long, 1.0, dur + 50.0, 1)])
        .unwrap()
        .expect("assembles");
    assert!(p.duration_sec <= 2.0 + (dur - 1.0) + 0.1, "end clamped to the song: {}", p.duration_sec);
    // A whole-song slice repeated 32 times (over 1800 s on a long song) still assembles.
    let many = vec![slice("whole", 0.0, dur, 32); 4];
    let p = service.update_riff_slices(many).unwrap().expect("assembles");
    assert!(p.duration_sec > dur * 100.0);
    // Non-finite times are the only thing refused.
    assert!(matches!(
        service.update_riff_slices(vec![slice("n", f64::NAN, 1.0, 1)]),
        Err(ServiceError::InvalidParam(_))
    ));
}

#[test]
fn saved_loops_near_the_song_end_are_clamped_and_saved() {
    use riffstation_core::models::SavedLoop;
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path().join("data"), OutputMode::Offline, false);
    service.load_demo_track().unwrap();
    let dur = service.with_session(|s| s.buffer.duration_sec()).unwrap();
    let l = SavedLoop { slot: 1, name: String::new(), start_sec: dur - 0.2, end_sec: dur + 3.0, color: "#fff".into() };
    service.update_saved_loops(vec![l]).unwrap();
    let saved = service.with_session(|s| s.saved_loops.clone()).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].end_sec, dur);
    assert_eq!(saved[0].name, "");
    // Too many or duplicate slots are still refused, and nothing is applied.
    let mk = |slot| SavedLoop { slot, name: "a".into(), start_sec: 0.0, end_sec: 1.0, color: "#fff".into() };
    assert!(service.update_saved_loops(vec![mk(1), mk(1)]).is_err());
    assert!(service.update_saved_loops((1..=5).map(mk).collect()).is_err());
    assert_eq!(service.with_session(|s| s.saved_loops.len()).unwrap(), 1);
}

#[test]
fn current_loop_export_with_loop_past_the_end_does_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(dir.path().join("data"), OutputMode::Offline, false);
    service.load_demo_track().unwrap();
    let dur = service.with_session(|s| s.buffer.duration_sec()).unwrap();
    service.with_session_mut(|s| {
        s.jam_params.loop_start_sec = dur - 0.01;
        s.jam_params.loop_end_sec = dur + 5.0;
    }).unwrap();
    let out = dir.path().join("l.wav");
    let req = ExportAudioRequest { output_path: out.to_string_lossy().into_owned(), target: ExportTarget::CurrentLoop, bit_depth: 16, include_metronome: false };
    service.export_audio(req).expect("exports a clamped region");
}
