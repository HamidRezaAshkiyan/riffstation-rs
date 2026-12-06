use riffstation_core::analysis::ai_chords::btc_model_path;
use riffstation_core::audio::engine::OutputMode;
use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use riffstation_mcp::server::McpServer;
use riffstation_mcp::tools;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn server_with(dir: &tempfile::TempDir, allow_ai: bool) -> McpServer {
    let ws = Workspace::new(dir.path().to_path_buf(), vec![]).unwrap();
    let service = Service::new(dir.path().join(".riffstation-data"), OutputMode::Offline, allow_ai);
    let mut s = McpServer::new(service, ws);
    tools::register_all(&mut s);
    s
}

fn server_in(dir: &tempfile::TempDir) -> McpServer {
    server_with(dir, false)
}

fn loaded(dir: &tempfile::TempDir) -> McpServer {
    let s = server_in(dir);
    let r = call(&s, "load_track", json!({"demo": true}));
    assert_eq!(r["isError"], false, "{r}");
    s
}

fn call(s: &McpServer, name: &str, args: Value) -> Value {
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}))
        .unwrap();
    assert!(r.get("error").is_none(), "unexpected JSON-RPC error: {r}");
    r["result"].clone()
}

fn ok(s: &McpServer, name: &str, args: Value) -> Value {
    let r = call(s, name, args);
    assert_eq!(r["isError"], false, "{name} failed: {r}");
    r["structuredContent"].clone()
}

fn text(r: &Value) -> String {
    r["content"][0]["text"].as_str().unwrap().to_string()
}

fn assert_tool_error(r: &Value, needles: &[&str]) {
    assert_eq!(r["isError"], true, "expected a tool error, got {r}");
    let t = text(r).to_lowercase();
    for n in needles {
        assert!(t.contains(&n.to_lowercase()), "error text {t:?} should mention {n:?}");
    }
    assert!(!t.contains("/users/") && !t.contains("/tmp/") && !t.contains("/var/"), "path leaked: {t}");
}

fn pitch_class(name: &str) -> i32 {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    N.iter().position(|n| *n == name).unwrap_or_else(|| panic!("unknown root {name}")) as i32
}

fn roots(s: &McpServer) -> Vec<(String, String)> {
    let r = ok(s, "get_chords", json!({}));
    r["chords"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["root"].as_str().unwrap().to_string(), c["quality"].as_str().unwrap().to_string()))
        .collect()
}

#[test]
fn tools_list_includes_all_tools_with_schemas() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for n in [
        "load_track", "get_state", "save_session", "open_session", "list_recent", "play", "pause",
        "stop", "seek", "set_loop", "get_telemetry", "set_tempo", "set_pitch", "set_isolate",
        "set_metronome", "reset_jam", "get_chords", "get_beats", "edit_chord", "set_beat_grid",
        "get_key_and_tuning", "set_chord_engine", "set_riff_slices", "get_riff_preview",
        "set_saved_loops", "export_audio",
    ] {
        assert!(names.contains(&n), "missing tool {n}");
    }
    assert_eq!(names.len(), 26);
    for t in tools {
        let schema = &t["inputSchema"];
        assert_eq!(schema["type"], "object", "{}", t["name"]);
        assert_eq!(schema["additionalProperties"], false, "{}", t["name"]);
        assert!(t["description"].as_str().unwrap().len() > 40, "{} needs a real description", t["name"]);
        for (k, p) in schema["properties"].as_object().unwrap() {
            assert!(
                p["description"].as_str().map(|d| !d.is_empty()).unwrap_or(false),
                "{}.{k} needs a description",
                t["name"]
            );
        }
    }
    let by = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap().clone();
    assert_eq!(by("set_pitch")["inputSchema"]["properties"]["semitones"]["minimum"], -12);
    assert_eq!(by("set_pitch")["inputSchema"]["properties"]["fine_cents"]["maximum"], 100);
    assert_eq!(by("set_tempo")["inputSchema"]["properties"]["ratio"]["minimum"], 0.25);
    assert_eq!(by("set_tempo")["inputSchema"]["properties"]["ratio"]["maximum"], 2.0);
}

#[test]
fn new_tools_before_a_track_is_loaded_return_readable_errors() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    for (name, args) in [
        ("set_tempo", json!({"ratio": 0.5})),
        ("set_pitch", json!({"semitones": 1})),
        ("set_isolate", json!({"enabled": true})),
        ("set_metronome", json!({"enabled": true})),
        ("reset_jam", json!({})),
        ("get_chords", json!({})),
        ("get_beats", json!({})),
        ("edit_chord", json!({"index": 0, "root": "C", "quality": "maj"})),
        ("set_beat_grid", json!({"bpm": 100})),
        ("get_key_and_tuning", json!({})),
        ("set_chord_engine", json!({"mode": "fast_dsp"})),
    ] {
        assert_tool_error(&call(&s, name, args), &["no track loaded", "load_track"]);
    }
}

#[test]
fn set_tempo_by_ratio_and_by_bpm_reports_effective_values() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let base = ok(&s, "get_state", json!({}))["bpm"].as_f64().unwrap();

    let r = ok(&s, "set_tempo", json!({"ratio": 0.5}));
    assert_eq!(r["tempo_ratio"].as_f64().unwrap(), 0.5);
    assert_eq!(r["tempo_percent"].as_f64().unwrap(), 50.0);
    assert!((r["bpm"].as_f64().unwrap() - base * 0.5).abs() < 0.01);
    assert!((r["original_bpm"].as_f64().unwrap() - base).abs() < 0.01);

    let r = ok(&s, "set_tempo", json!({"bpm": base * 0.75}));
    assert!((r["tempo_ratio"].as_f64().unwrap() - 0.75).abs() < 0.001, "{r}");
    assert!((r["bpm"].as_f64().unwrap() - base * 0.75).abs() < 0.05);

    // get_state shows it.
    let st = ok(&s, "get_state", json!({}));
    assert!((st["jam"]["tempo_ratio"].as_f64().unwrap() - 0.75).abs() < 0.001);
}

#[test]
fn set_tempo_needs_exactly_one_of_ratio_or_bpm() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    assert_tool_error(&call(&s, "set_tempo", json!({})), &["ratio", "bpm"]);
    assert_tool_error(&call(&s, "set_tempo", json!({"ratio": 1.0, "bpm": 90})), &["ratio", "bpm", "not both"]);
}

#[test]
fn set_tempo_out_of_range_is_rejected_with_message() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let before = s.service.with_session(|x| x.jam_params.tempo_ratio).unwrap();
    // 10 (ratio 10 is 1000 percent), 250 percent (2.5), 0, -1, below the 25 percent floor, a string.
    for v in [json!(10), json!(2.5), json!(0), json!(-1), json!(0.1), json!("fast"), json!("NaN")] {
        let r = call(&s, "set_tempo", json!({"ratio": v.clone()}));
        assert_tool_error(&r, &["ratio"]);
        if v.is_number() {
            assert_tool_error(&r, &["25", "200", "percent"]);
        }
    }
    // bpm far outside what the track allows, with the bpm range spelled out.
    let r = call(&s, "set_tempo", json!({"bpm": 100000}));
    assert_tool_error(&r, &["25", "200", "bpm"]);
    let after = s.service.with_session(|x| x.jam_params.tempo_ratio).unwrap();
    assert_eq!(after, before, "a rejected call must change nothing");
}

#[test]
fn set_pitch_minus_one_changes_reported_chord_names() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let before = roots(&s);
    assert!(before.len() >= 4);
    let first = ok(&s, "get_chords", json!({}))["chords"][0]["name"].as_str().unwrap().to_string();

    let r = ok(&s, "set_pitch", json!({"semitones": -1}));
    assert_eq!(r["semitones"], -1);
    assert_eq!(r["fine_cents"].as_f64().unwrap(), 0.0);

    let after = roots(&s);
    assert_eq!(before.len(), after.len());
    let mut checked = 0;
    for (b, a) in before.iter().zip(after.iter()).take(8) {
        if b.1 == "no_chord" {
            continue;
        }
        assert_eq!(
            (pitch_class(&b.0) - 1).rem_euclid(12),
            pitch_class(&a.0),
            "root {} should drop a semitone, got {}",
            b.0,
            a.0
        );
        assert_eq!(b.1, a.1, "quality must not change");
        checked += 1;
    }
    assert!(checked >= 4, "only {checked} chords compared");
    let renamed = ok(&s, "get_chords", json!({}))["chords"][0]["name"].as_str().unwrap().to_string();
    assert_ne!(first, renamed, "chord name must change with the pitch shift");
    assert_eq!(ok(&s, "get_chords", json!({}))["transposed_semitones"], -1);
}

#[test]
fn set_pitch_keeps_the_other_value_and_needs_one_argument() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    ok(&s, "set_pitch", json!({"semitones": 3}));
    let r = ok(&s, "set_pitch", json!({"fine_cents": -40}));
    assert_eq!(r["semitones"], 3, "semitones kept");
    assert_eq!(r["fine_cents"].as_f64().unwrap(), -40.0);
    let r = ok(&s, "set_pitch", json!({"semitones": 0}));
    assert_eq!(r["fine_cents"].as_f64().unwrap(), -40.0, "fine tune kept");
    assert_tool_error(&call(&s, "set_pitch", json!({})), &["semitones", "fine_cents"]);
}

#[test]
fn set_pitch_nan_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    assert_tool_error(&call(&s, "set_pitch", json!({"semitones": "NaN"})), &["semitones"]);
    assert_tool_error(&call(&s, "set_pitch", json!({"fine_cents": "NaN"})), &["fine_cents"]);
    assert_tool_error(&call(&s, "set_pitch", json!({"semitones": 13})), &["semitones", "-12", "12"]);
    assert_tool_error(&call(&s, "set_pitch", json!({"semitones": -13})), &["semitones", "-12", "12"]);
    assert_tool_error(&call(&s, "set_pitch", json!({"fine_cents": 150})), &["fine tune", "-100", "100"]);
    assert_tool_error(&call(&s, "set_pitch", json!({"semitones": 1.5})), &["semitones", "whole"]);
    assert_tool_error(&call(&s, "set_pitch", json!({"semitones": 1e30})), &["semitones"]);
    let p = s.service.with_session(|x| x.jam_params.clone()).unwrap();
    assert_eq!(p.pitch_semitones, 0);
    assert_eq!(p.fine_tune_cents, 0.0);
}

#[test]
fn set_isolate_applies_params_and_get_state_shows_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let r = ok(
        &s,
        "set_isolate",
        json!({"enabled": true, "mode": "mute", "pan": -0.5, "width": 0.4, "separation": 0.6, "low_cut_hz": 200, "high_cut_hz": 5000}),
    );
    let iso = &r["isolate"];
    assert_eq!(iso["enabled"], true);
    assert_eq!(iso["mode"], "mute");

    let st = ok(&s, "get_state", json!({}));
    let iso = &st["jam"]["isolate"];
    assert_eq!(iso["enabled"], true);
    assert_eq!(iso["mode"], "mute");
    assert!((iso["pan"].as_f64().unwrap() + 0.5).abs() < 1e-6);
    assert!((iso["width"].as_f64().unwrap() - 0.4).abs() < 1e-6);
    assert!((iso["separation"].as_f64().unwrap() - 0.6).abs() < 1e-6);
    assert_eq!(iso["low_cut_hz"].as_f64().unwrap(), 200.0);
    assert_eq!(iso["high_cut_hz"].as_f64().unwrap(), 5000.0);
    let p = s.service.with_session(|x| x.jam_params.isolate).unwrap();
    assert_eq!(p.mode, riffstation_core::models::IsolateMode::Mute);
    assert_eq!(p.pan_position, -0.5);

    // enabled:true with no mode picks isolate when it was bypassed; enabled:false bypasses.
    let r = ok(&s, "set_isolate", json!({"enabled": false}));
    assert_eq!(r["isolate"]["mode"], "bypass");
    assert_eq!(r["isolate"]["enabled"], false);
    assert_eq!(r["isolate"]["pan"].as_f64().unwrap(), -0.5, "other fields kept");
    let r = ok(&s, "set_isolate", json!({"enabled": true}));
    assert_eq!(r["isolate"]["mode"], "isolate");
    let r = ok(&s, "set_isolate", json!({"mode": "bypass"}));
    assert_eq!(r["isolate"]["enabled"], false);
    assert_tool_error(&call(&s, "set_isolate", json!({"enabled": false, "mode": "mute"})), &["enabled", "mode"]);
    assert_tool_error(&call(&s, "set_isolate", json!({"mode": "solo"})), &["mode", "isolate", "mute", "bypass"]);
    assert_tool_error(&call(&s, "set_isolate", json!({})), &["at least one"]);
}

#[test]
fn set_isolate_is_all_or_nothing_when_one_field_is_bad() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    ok(&s, "set_isolate", json!({"mode": "isolate", "pan": 0.25, "width": 0.5}));
    let before = s.service.with_session(|x| x.jam_params.clone()).unwrap();

    let r = call(&s, "set_isolate", json!({"mode": "mute", "pan": -0.9, "width": 0.7, "separation": 5.0}));
    assert_tool_error(&r, &["separation", "0", "1"]);
    let after = s.service.with_session(|x| x.jam_params.clone()).unwrap();
    assert_eq!(after.isolate.mode, before.isolate.mode);
    assert_eq!(after.isolate.pan_position, before.isolate.pan_position);
    assert_eq!(after.isolate.width, before.isolate.width);

    for (k, v, needle) in [
        ("pan", json!(2), "pan"),
        ("width", json!(0), "width"),
        ("low_cut_hz", json!(5), "low cut"),
        ("high_cut_hz", json!(30000), "high cut"),
        ("pan", json!("left"), "pan"),
    ] {
        let mut args = serde_json::Map::new();
        args.insert(k.to_string(), v);
        assert_tool_error(&call(&s, "set_isolate", Value::Object(args)), &[needle]);
    }
}

#[test]
fn set_metronome_and_reset_jam() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let r = ok(&s, "set_metronome", json!({"enabled": true, "level": 0.8, "subdivision": 2}));
    assert_eq!(r["metronome"], json!({"enabled": true, "level": r["metronome"]["level"], "subdivision": 2}));
    assert!((r["metronome"]["level"].as_f64().unwrap() - 0.8).abs() < 1e-6);
    let r = ok(&s, "set_metronome", json!({"level": 0.3}));
    assert_eq!(r["metronome"]["enabled"], true, "kept");
    assert_eq!(r["metronome"]["subdivision"], 2, "kept");
    assert_tool_error(&call(&s, "set_metronome", json!({"subdivision": 3})), &["subdivision"]);
    assert_tool_error(&call(&s, "set_metronome", json!({"level": 1.5})), &["metronome level"]);
    assert_tool_error(&call(&s, "set_metronome", json!({})), &["at least one"]);

    ok(&s, "set_tempo", json!({"ratio": 0.6}));
    ok(&s, "set_pitch", json!({"semitones": 4, "fine_cents": 20}));
    ok(&s, "set_isolate", json!({"mode": "isolate", "pan": 0.7}));
    ok(&s, "set_loop", json!({"start_sec": 2.0, "end_sec": 5.0, "enabled": true}));
    let r = ok(&s, "reset_jam", json!({}));
    assert_eq!(r["jam"]["tempo_ratio"].as_f64().unwrap(), 1.0);
    assert_eq!(r["jam"]["semitones"], 0);
    assert_eq!(r["jam"]["fine_cents"].as_f64().unwrap(), 0.0);
    assert_eq!(r["jam"]["isolate"]["mode"], "bypass");
    assert_eq!(r["jam"]["metronome"]["enabled"], false);
    let st = ok(&s, "get_state", json!({}));
    assert_eq!(st["loop"], json!({"enabled": true, "start_sec": 2.0, "end_sec": 5.0}), "loop kept");
}

#[test]
fn get_chords_returns_time_ordered_events_with_start_and_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let r = ok(&s, "get_chords", json!({}));
    assert_eq!(r["chord_engine"], "fast_dsp");
    assert!(r["notes"].as_array().unwrap().is_empty());
    let chords = r["chords"].as_array().unwrap();
    assert!(chords.len() >= 4);
    assert_eq!(r["count"].as_u64().unwrap() as usize, chords.len());
    let mut prev_end = 0.0;
    let mut prev_start = -1.0;
    for (i, c) in chords.iter().enumerate() {
        assert_eq!(c["index"].as_u64().unwrap() as usize, i);
        let (st, en) = (c["start_sec"].as_f64().unwrap(), c["end_sec"].as_f64().unwrap());
        assert!(st < en, "start must be before end: {c}");
        assert!(st > prev_start || i == 0, "not ascending: {c}");
        assert!(st + 1e-9 >= prev_end, "overlap at {c}");
        assert!(c["name"].is_string() && c["root"].is_string() && c["quality"].is_string());
        prev_start = st;
        prev_end = en;
    }
    assert!(chords.iter().any(|c| c.get("bass").is_some()) || chords.iter().all(|c| c.get("bass").is_none()));
}

#[test]
fn get_chords_has_no_ai_note_when_ai_is_allowed_but_fast_dsp_was_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_with(&dir, true);
    ok(&s, "load_track", json!({"demo": true}));
    let r = ok(&s, "get_chords", json!({}));
    assert_eq!(r["chord_engine"], "fast_dsp");
    assert!(r["notes"].as_array().unwrap().is_empty(), "nobody asked for AI, so no note: {r}");
    let r = ok(&s, "set_chord_engine", json!({"mode": "fast_dsp"}));
    assert!(r["notes"].as_array().unwrap().is_empty(), "explicit fast_dsp, no note: {r}");
    assert!(ok(&s, "get_state", json!({}))["notes"].as_array().unwrap().is_empty());
}

#[test]
fn get_beats_and_key_and_tuning_report_units() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let b = ok(&s, "get_beats", json!({}));
    assert!(b["bpm"].as_f64().unwrap() > 40.0);
    assert!(b["time_signature_beats"].as_u64().unwrap() >= 2);
    assert!(b["beat_offset_ms"].is_number());
    assert!(b["downbeat_phase"].is_number());
    let beats = b["beat_times_sec"].as_array().unwrap();
    let downs = b["downbeat_times_sec"].as_array().unwrap();
    assert!(beats.len() > 8 && !downs.is_empty() && downs.len() < beats.len());
    assert_eq!(b["beat_count"].as_u64().unwrap() as usize, beats.len());
    assert!(beats.windows(2).all(|w| w[0].as_f64().unwrap() < w[1].as_f64().unwrap()));

    let k = ok(&s, "get_key_and_tuning", json!({}));
    assert!(k["key"].as_str().unwrap().len() >= 1);
    assert!(k["mode"] == "major" || k["mode"] == "minor");
    assert!(k["tuning_offset_cents"].is_number());
    assert!(text(&call(&s, "get_key_and_tuning", json!({}))).to_lowercase().contains("cents"));
    ok(&s, "set_pitch", json!({"semitones": 2}));
    let k2 = ok(&s, "get_key_and_tuning", json!({}));
    assert_eq!(k2["key"], k["key"], "detected key stays the original");
    assert_ne!(k2["sounding_key"], k["key"], "sounding key follows the pitch shift");
}

#[test]
fn edit_chord_changes_the_chord_validates_names_and_index() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let n = ok(&s, "get_chords", json!({}))["count"].as_u64().unwrap();

    let r = ok(&s, "edit_chord", json!({"index": 1, "root": "D", "quality": "min7", "bass": "F"}));
    assert_eq!(r["chord"]["name"], "Dm7/F");
    let c = &ok(&s, "get_chords", json!({}))["chords"][1];
    assert_eq!(c["root"], "D");
    assert_eq!(c["quality"], "min7");
    assert_eq!(c["bass"], "F");

    // edits are in the frame get_chords reports (after the pitch shift).
    ok(&s, "set_pitch", json!({"semitones": 2}));
    ok(&s, "edit_chord", json!({"index": 0, "root": "E", "quality": "maj"}));
    assert_eq!(ok(&s, "get_chords", json!({}))["chords"][0]["name"], "E");
    ok(&s, "set_pitch", json!({"semitones": 0}));
    assert_eq!(ok(&s, "get_chords", json!({}))["chords"][0]["name"], "D");

    assert_tool_error(&call(&s, "edit_chord", json!({"index": n, "root": "C", "quality": "maj"})), &["index", &(n - 1).to_string()]);
    assert_tool_error(&call(&s, "edit_chord", json!({"index": -1, "root": "C", "quality": "maj"})), &["index"]);
    assert_tool_error(&call(&s, "edit_chord", json!({"index": 0, "root": "H", "quality": "maj"})), &["root"]);
    assert_tool_error(&call(&s, "edit_chord", json!({"index": 0, "root": "C", "quality": "wobbly"})), &["quality", "maj", "min7"]);
    assert_tool_error(&call(&s, "edit_chord", json!({"index": 0, "root": "C", "quality": "maj", "bass": "Z"})), &["bass"]);
}

#[test]
fn set_beat_grid_updates_values_and_rejects_bad_ones() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let r = ok(&s, "set_beat_grid", json!({"bpm": 100}));
    assert_eq!(r["bpm"].as_f64().unwrap(), 100.0);
    let ts = r["time_signature_beats"].as_u64().unwrap();
    let r = ok(&s, "set_beat_grid", json!({"time_sig_beats": 3, "downbeat_phase": 1, "beat_offset_ms": 20}));
    assert_eq!(r["bpm"].as_f64().unwrap(), 100.0, "bpm kept");
    assert_eq!(r["time_signature_beats"], 3);
    assert_eq!(r["downbeat_phase"], 1);
    assert_eq!(r["beat_offset_ms"].as_f64().unwrap(), 20.0);
    assert_ne!(ts, 0);

    let before = ok(&s, "get_beats", json!({}));
    for (args, needle) in [
        (json!({"bpm": 10}), "bpm"),
        (json!({"bpm": 300}), "bpm"),
        (json!({"bpm": "NaN"}), "bpm"),
        (json!({"time_sig_beats": 1}), "time signature"),
        (json!({"time_sig_beats": 400}), "time_sig_beats"),
        (json!({"downbeat_phase": 300}), "out of range"),
        (json!({"downbeat_phase": -1}), "out of range"),
        (json!({"time_sig_beats": 300}), "out of range"),
        (json!({"beat_offset_ms": "x"}), "beat_offset_ms"),
    ] {
        assert_tool_error(&call(&s, "set_beat_grid", args), &[needle]);
    }
    assert_tool_error(&call(&s, "set_beat_grid", json!({})), &["at least one"]);
    assert_eq!(ok(&s, "get_beats", json!({})), before, "rejected calls change nothing");
}

#[test]
fn set_chord_engine_fast_dsp_works_and_ai_is_refused_without_env_flag() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let r = ok(&s, "set_chord_engine", json!({"mode": "fast_dsp"}));
    assert_eq!(r["chord_engine"], "fast_dsp");
    assert!(r["chord_count"].as_u64().unwrap() > 0);

    let r = call(&s, "set_chord_engine", json!({"mode": "ai_btc"}));
    assert_tool_error(&r, &["RIFFSTATION_ALLOW_MODEL_DOWNLOAD", "fast_dsp"]);
    assert_tool_error(&call(&s, "set_chord_engine", json!({"mode": "magic"})), &["mode", "fast_dsp", "ai_btc"]);
    assert_eq!(ok(&s, "get_state", json!({}))["chord_engine"], "fast_dsp");
}

#[test]
fn set_chord_engine_ai_refused_when_allowed_but_model_missing_or_corrupt_and_never_downloads() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_with(&dir, true);
    ok(&s, "load_track", json!({"demo": true}));
    let data = dir.path().join(".riffstation-data");

    let started = Instant::now();
    let r = call(&s, "set_chord_engine", json!({"mode": "ai_btc"}));
    assert_tool_error(&r, &["model", "not installed", "never downloads"]);
    assert!(started.elapsed() < Duration::from_secs(20), "must refuse immediately, not try the network");
    assert!(!btc_model_path(&data).exists(), "nothing may be downloaded");
    assert_eq!(ok(&s, "get_state", json!({}))["chord_engine"], "fast_dsp");

    // A file that fails its integrity check is refused with a message about the model, untouched.
    std::fs::create_dir_all(btc_model_path(&data).parent().unwrap()).unwrap();
    std::fs::write(btc_model_path(&data), b"not a real model").unwrap();
    let r = call(&s, "set_chord_engine", json!({"mode": "ai_btc"}));
    assert_tool_error(&r, &["model", "integrity"]);
    assert_eq!(std::fs::read(btc_model_path(&data)).unwrap(), b"not a real model");
    assert_eq!(ok(&s, "get_state", json!({}))["chord_engine"], "fast_dsp");
}

#[test]
fn set_tempo_exact_boundaries_are_accepted_and_just_outside_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    for ratio in [0.25, 2.0] {
        let r = ok(&s, "set_tempo", json!({"ratio": ratio}));
        assert_eq!(r["tempo_ratio"].as_f64().unwrap(), ratio);
    }
    // 24.99 percent and 200.01 percent.
    for ratio in [0.2499, 2.0001] {
        assert_tool_error(&call(&s, "set_tempo", json!({"ratio": ratio})), &["25", "200"]);
    }
    assert_eq!(s.service.with_session(|x| x.jam_params.tempo_ratio).unwrap(), 2.0);
}

#[test]
fn set_beat_grid_refuses_a_downbeat_phase_past_the_bar() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    ok(&s, "set_beat_grid", json!({"time_sig_beats": 4, "downbeat_phase": 0}));
    let before = ok(&s, "get_beats", json!({}));
    assert_tool_error(&call(&s, "set_beat_grid", json!({"downbeat_phase": 7})), &["downbeat_phase", "7", "0 up to 3"]);
    assert_tool_error(
        &call(&s, "set_beat_grid", json!({"time_sig_beats": 3, "downbeat_phase": 3})),
        &["downbeat_phase", "3", "0 up to 2"],
    );
    assert_eq!(ok(&s, "get_beats", json!({})), before, "refused calls change nothing");
    let r = ok(&s, "set_beat_grid", json!({"time_sig_beats": 4, "downbeat_phase": 3}));
    assert_eq!(r["downbeat_phase"], 3);
}

#[test]
fn set_beat_grid_time_signature_change_wraps_the_stored_phase() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    ok(&s, "set_beat_grid", json!({"time_sig_beats": 4, "downbeat_phase": 3}));
    let r = ok(&s, "set_beat_grid", json!({"time_sig_beats": 3}));
    assert_eq!(r["time_signature_beats"], 3);
    assert_eq!(r["downbeat_phase"], 0);
    let r = call(&s, "set_beat_grid", json!({"time_sig_beats": -1}));
    assert_tool_error(&r, &["out of range", "2 to 12"]);
}
