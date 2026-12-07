use riffstation_core::audio::engine::OutputMode;
use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use riffstation_mcp::server::McpServer;
use riffstation_mcp::tools;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn server_in(dir: &tempfile::TempDir) -> McpServer {
    let ws = Workspace::new(dir.path().to_path_buf(), vec![]).unwrap();
    let service = Service::new(dir.path().join(".riffstation-data"), OutputMode::Offline, false);
    let mut s = McpServer::new(service, ws);
    tools::register_all(&mut s);
    s
}

/// Returns the `result` object of a tools/call (panics on a JSON-RPC error).
fn call(s: &McpServer, name: &str, args: Value) -> Value {
    let r = s
        .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}))
        .unwrap();
    assert!(r.get("error").is_none(), "unexpected JSON-RPC error: {r}");
    r["result"].clone()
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
        "stop", "seek", "set_loop", "get_telemetry",
    ] {
        assert!(names.contains(&n), "missing tool {n}");
    }
    assert!(names.len() >= 11, "the session and transport tools must stay registered");
    for t in tools {
        let schema = &t["inputSchema"];
        assert_eq!(schema["type"], "object", "{}", t["name"]);
        assert_eq!(schema["additionalProperties"], false, "{}", t["name"]);
        for (k, p) in schema["properties"].as_object().unwrap() {
            assert!(
                p["description"].as_str().map(|d| !d.is_empty()).unwrap_or(false),
                "{}.{k} needs a description",
                t["name"]
            );
        }
    }
}

#[test]
fn load_demo_then_get_state_reports_bpm_key_and_chords() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let loaded = call(&s, "load_track", json!({"demo": true}));
    assert_eq!(loaded["isError"], false, "{loaded}");
    let st = &loaded["structuredContent"];
    assert!(st["bpm"].as_f64().unwrap() > 40.0);
    assert!(st["chord_count"].as_u64().unwrap() > 0);

    let r = call(&s, "get_state", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    let st = &r["structuredContent"];
    assert!(st["bpm"].as_f64().unwrap() > 40.0);
    assert!(st["key"].as_str().map(|k| !k.is_empty()).unwrap_or(false));
    assert!(st["chord_count"].as_u64().unwrap() > 0);
    assert!(st["duration_sec"].as_f64().unwrap() > 1.0);
    assert_eq!(st["position_sec"].as_f64().unwrap(), 0.0);
    assert_eq!(st["playing"], false);
    assert_eq!(st["chord_engine"], "fast_dsp");
    assert!(st["loop"]["end_sec"].as_f64().unwrap() > st["loop"]["start_sec"].as_f64().unwrap());
    assert!(st["title"].is_string());
    assert!(st["notes"].as_array().unwrap().is_empty(), "no AI requested, so no fallback note");
}

#[test]
fn load_track_outside_workspace_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = call(&s, "load_track", json!({"path": "/etc/hosts"}));
    assert_tool_error(&r, &["path", "refused", "workspace"]);
    let r = call(&s, "load_track", json!({"path": "../../etc/hosts"}));
    assert_tool_error(&r, &["path", "refused", "workspace"]);
    // Neither attempt may have loaded anything.
    assert_tool_error(&call(&s, "get_state", json!({})), &["load_track"]);
}

#[test]
fn load_track_needs_exactly_one_of_path_or_demo() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    assert_tool_error(&call(&s, "load_track", json!({})), &["path", "demo"]);
    assert_tool_error(&call(&s, "load_track", json!({"path": "a.wav", "demo": true})), &["path", "demo"]);
}

#[test]
fn load_non_audio_file_returns_readable_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("song.wav"), "this is just text, not audio").unwrap();
    let s = server_in(&dir);
    let r = call(&s, "load_track", json!({"path": "song.wav"}));
    assert_tool_error(&r, &["could not be decoded", "mp3"]);
}

#[test]
fn load_zero_byte_file_returns_readable_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("empty.mp3"), b"").unwrap();
    let s = server_in(&dir);
    let r = call(&s, "load_track", json!({"path": "empty.mp3"}));
    assert_tool_error(&r, &["could not be decoded", "mp3"]);
}

#[test]
fn load_missing_file_is_a_readable_error() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    assert_tool_error(&call(&s, "load_track", json!({"path": "nope.wav"})), &["nope.wav"]);
}

#[test]
fn tools_before_a_track_is_loaded_return_readable_errors() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    for (name, args) in [
        ("get_state", json!({})),
        ("play", json!({})),
        ("seek", json!({"seconds": 1.0})),
        ("save_session", json!({"path": "x.riffsession"})),
        ("set_loop", json!({"start_sec": 1.0, "end_sec": 2.0, "enabled": true})),
    ] {
        let r = call(&s, name, args);
        assert_tool_error(&r, &["no track loaded", "load_track"]);
    }
}

#[test]
fn seek_nan_and_negative_are_rejected_or_clamped_with_message() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));

    // JSON cannot carry NaN; an agent can only send a string.
    let r = call(&s, "seek", json!({"seconds": "NaN"}));
    assert_tool_error(&r, &["seconds"]);
    let r = call(&s, "seek", json!({"seconds": -5}));
    assert_tool_error(&r, &["negative"]);

    // Beyond the end is clamped to the duration and says so.
    let dur = call(&s, "get_state", json!({}))["structuredContent"]["duration_sec"].as_f64().unwrap();
    let r = call(&s, "seek", json!({"seconds": 1e12}));
    assert_eq!(r["isError"], false, "{r}");
    let st = &r["structuredContent"];
    assert!((st["position_sec"].as_f64().unwrap() - dur).abs() < 1e-6);
    assert_eq!(st["clamped"], true);
    assert!(st["notes"][0].as_str().unwrap().to_lowercase().contains("duration"));

    let r = call(&s, "seek", json!({"seconds": 1.5}));
    assert_eq!(r["structuredContent"]["clamped"], false);
}

#[test]
fn set_loop_validates_and_preserves_other_params() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    let before = s.service.with_session(|x| x.jam_params.clone()).unwrap();

    assert_tool_error(&call(&s, "set_loop", json!({"start_sec": -1, "end_sec": 4, "enabled": true})), &["start_sec"]);
    assert_tool_error(&call(&s, "set_loop", json!({"start_sec": 4, "end_sec": 4, "enabled": true})), &["end_sec"]);
    assert_tool_error(&call(&s, "set_loop", json!({"start_sec": "NaN", "end_sec": 4, "enabled": true})), &["start_sec"]);

    let r = call(&s, "set_loop", json!({"start_sec": 2.0, "end_sec": 6.5, "enabled": true}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["loop"], json!({"enabled": true, "start_sec": 2.0, "end_sec": 6.5}));
    let after = s.service.with_session(|x| x.jam_params.clone()).unwrap();
    assert_eq!(after.loop_start_sec, 2.0);
    assert_eq!(after.loop_end_sec, 6.5);
    assert!(after.loop_enabled);
    assert_eq!(after.tempo_ratio, before.tempo_ratio);
    assert_eq!(after.master_volume, before.master_volume);
    assert_eq!(after.pitch_semitones, before.pitch_semitones);
}

#[test]
fn play_then_telemetry_position_advances_offline() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    let r = call(&s, "play", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut advanced = false;
    while Instant::now() < deadline {
        let t = call(&s, "get_telemetry", json!({}));
        let st = &t["structuredContent"];
        if st["playing"] == true && st["position_sec"].as_f64().unwrap() > 0.05 {
            assert!(st["duration_sec"].as_f64().unwrap() > 1.0);
            advanced = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(advanced, "position never advanced within 3 s");
    let r = call(&s, "pause", json!({}));
    assert_eq!(r["structuredContent"]["playing"], false);
    let r = call(&s, "stop", json!({}));
    assert_eq!(r["isError"], false);
}

#[test]
fn save_then_open_session_round_trips_inside_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    call(&s, "set_loop", json!({"start_sec": 1.0, "end_sec": 3.0, "enabled": true}));
    let r = call(&s, "save_session", json!({"path": "sessions/my.riffsession"}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["file"], "my.riffsession");
    assert!(dir.path().join("sessions/my.riffsession").exists());

    let s2 = server_in(&dir);
    let r = call(&s2, "open_session", json!({"path": "sessions/my.riffsession"}));
    assert_eq!(r["isError"], false, "{r}");
    let st = &r["structuredContent"];
    assert!(st["chord_count"].as_u64().unwrap() > 0);
    assert_eq!(st["loop"]["start_sec"].as_f64().unwrap(), 1.0);
    assert_eq!(st["loop"]["enabled"], true);
}

#[test]
fn save_session_outside_workspace_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    let r = call(&s, "save_session", json!({"path": "/tmp/riffstation-escape.riffsession"}));
    assert_tool_error(&r, &["path", "refused", "workspace"]);
    assert!(!std::path::Path::new("/tmp/riffstation-escape.riffsession").exists());
    let r = call(&s, "open_session", json!({"path": "/etc/hosts"}));
    assert_tool_error(&r, &["path", "refused", "workspace"]);
}

#[test]
fn list_recent_after_save_reports_file_names_only() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    call(&s, "save_session", json!({"path": "a/b/take1.riffsession"}));
    let r = call(&s, "list_recent", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    let recent = r["structuredContent"]["recent"].as_array().unwrap();
    assert!(!recent.is_empty());
    assert!(recent.iter().any(|e| e["session_file"] == "take1.riffsession"));
    let dump = r.to_string();
    assert!(!dump.contains(dir.path().to_str().unwrap()), "absolute path leaked: {dump}");
    assert!(!dump.contains(".riffstation-data"));
}

#[test]
fn allowed_ai_with_no_model_says_nothing_when_fast_dsp_was_never_requested() {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::new(dir.path().to_path_buf(), vec![]).unwrap();
    let service = Service::new(dir.path().join(".riffstation-data"), OutputMode::Offline, true);
    let mut s = McpServer::new(service, ws);
    tools::register_all(&mut s);
    let r = call(&s, "load_track", json!({"demo": true}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["chord_engine"], "fast_dsp");
    assert!(r["structuredContent"]["notes"].as_array().unwrap().is_empty(), "nobody asked for AI: {r}");
}

#[test]
fn open_session_refusing_audio_outside_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    call(&s, "save_session", json!({"path": "ok.riffsession"}));
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("ok.riffsession")).unwrap()).unwrap();
    v["is_demo"] = json!(false);
    v["audio_path"] = json!("/etc/hosts");
    std::fs::write(dir.path().join("evil.riffsession"), v.to_string()).unwrap();
    let r = call(&s, "open_session", json!({"path": "evil.riffsession"}));
    assert_tool_error(&r, &["outside the workspace"]);
}

fn write_sine_wav(path: &std::path::Path, secs: u32) {
    let sr = 44_100u32;
    let n = sr * secs;
    let mut data = Vec::with_capacity(n as usize * 2);
    for i in 0..n {
        let v = ((i as f32 * 2.0 * std::f32::consts::PI * 220.0 / sr as f32).sin() * 12_000.0) as i16;
        data.extend_from_slice(&v.to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    std::fs::write(path, out).unwrap();
}

fn assert_no_leak(r: &Value, dir: &tempfile::TempDir) {
    let t = text(r);
    assert!(!t.contains(dir.path().to_str().unwrap()), "workspace path leaked: {t}");
    let canon = std::fs::canonicalize(dir.path()).unwrap();
    assert!(!t.contains(canon.to_str().unwrap()), "canonical path leaked: {t}");
    assert!(!t.contains("/private") && !t.contains("/var/"), "path leaked: {t}");
}

#[test]
fn save_session_onto_existing_directory_does_not_leak_paths() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("taken")).unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    let r = call(&s, "save_session", json!({"path": "taken"}));
    assert_tool_error(&r, &["taken"]);
    assert_no_leak(&r, &dir);
}

#[test]
fn open_session_with_invalid_file_does_not_leak_paths() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bad.riffsession"), "not json").unwrap();
    let s = server_in(&dir);
    let r = call(&s, "open_session", json!({"path": "bad.riffsession"}));
    assert_tool_error(&r, &["bad.riffsession"]);
    assert_no_leak(&r, &dir);
}

#[test]
fn service_error_mapper_never_forwards_io_or_audio_text() {
    use riffstation_core::error::ServiceError;
    for e in [
        ServiceError::Io("Failed to write session file /Users/x/secret/a.riffsession".into()),
        ServiceError::Audio("Failed to decode /Users/x/secret/a.wav".into()),
    ] {
        let m = tools::service_error_for_tests(e).message;
        assert!(!m.contains("/Users"), "{m}");
        assert!(!m.is_empty());
    }
}

#[test]
fn directory_empty_and_reserved_paths_are_refused_or_readable() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("folder")).unwrap();
    std::fs::create_dir(dir.path().join(".riffstation-data")).unwrap();
    std::fs::write(dir.path().join(".riffstation-data/x.wav"), "x").unwrap();
    let s = server_in(&dir);
    call(&s, "load_track", json!({"demo": true}));
    assert_tool_error(&call(&s, "load_track", json!({"path": "folder"})), &["folder"]);
    assert_tool_error(&call(&s, "load_track", json!({"path": ""})), &["path", "refused"]);
    assert_tool_error(&call(&s, "load_track", json!({"path": ".riffstation-data/x.wav"})), &["path", "refused", "reserved"]);
    assert_tool_error(&call(&s, "save_session", json!({"path": ".riffstation-data/x.riffsession"})), &["path", "refused"]);
}

fn session_pointing_at(dir: &tempfile::TempDir, audio_file: &str, audio_value: &str) {
    let s = server_in(dir);
    let r = call(&s, "load_track", json!({"path": audio_file}));
    assert_eq!(r["isError"], false, "{r}");
    call(&s, "save_session", json!({"path": "base.riffsession"}));
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("base.riffsession")).unwrap()).unwrap();
    v["audio_path"] = json!(audio_value);
    std::fs::write(dir.path().join("rel.riffsession"), v.to_string()).unwrap();
}

#[test]
fn open_session_relative_audio_path_resolves_against_workspace_not_cwd() {
    let dir = tempfile::tempdir().unwrap();
    write_sine_wav(&dir.path().join("x.wav"), 3);
    session_pointing_at(&dir, "x.wav", "x.wav");
    let s = server_in(&dir);
    let r = call(&s, "open_session", json!({"path": "rel.riffsession"}));
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["file"], "x.wav");

    // A relative audio_path that exists only in the process CWD is refused.
    let cwd_only = format!("cwd-only-{}.wav", std::process::id());
    write_sine_wav(std::path::Path::new(&cwd_only), 1);
    let dir2 = tempfile::tempdir().unwrap();
    write_sine_wav(&dir2.path().join("y.wav"), 1);
    session_pointing_at(&dir2, "y.wav", &cwd_only);
    let s2 = server_in(&dir2);
    let r = call(&s2, "open_session", json!({"path": "rel.riffsession"}));
    std::fs::remove_file(&cwd_only).unwrap();
    assert_tool_error(&r, &["not found"]);
}

#[test]
fn ffconcat_text_file_returns_decode_error_without_hanging() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("song.wav"), "ffconcat version 1.0\nfile '/etc/hosts'\n").unwrap();
    let s = server_in(&dir);
    let start = Instant::now();
    let r = call(&s, "load_track", json!({"path": "song.wav"}));
    assert!(start.elapsed() < Duration::from_secs(30));
    assert_tool_error(&r, &["could not be decoded"]);
}
