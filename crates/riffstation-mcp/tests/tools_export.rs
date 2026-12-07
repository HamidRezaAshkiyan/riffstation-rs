use riffstation_core::audio::engine::OutputMode;
use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use riffstation_mcp::server::McpServer;
use riffstation_mcp::tools;
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

/// Workspace is `<tmp>/ws`; `<tmp>` itself is "outside" so escapes can be detected.
fn server_in(dir: &tempfile::TempDir) -> McpServer {
    let root = dir.path().join("ws");
    let ws = Workspace::new(root.clone(), vec![]).unwrap();
    let service = Service::new(root.join(".riffstation-data"), OutputMode::Offline, false);
    let mut s = McpServer::new(service, ws);
    tools::register_all(&mut s);
    s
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

fn duration(s: &McpServer) -> f64 {
    ok(s, "get_state", json!({}))["duration_sec"].as_f64().unwrap()
}

fn wav_info(path: &Path) -> (u32, u16, u32) {
    let r = hound::WavReader::open(path).expect("exported file must be a valid WAV");
    let spec = r.spec();
    assert_eq!(spec.channels, 2);
    (r.duration(), spec.bits_per_sample, spec.sample_rate)
}

#[test]
fn tools_list_has_riff_and_export_tools() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    let r = s.handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    let tools = r["result"]["tools"].as_array().unwrap();
    for n in ["set_riff_slices", "get_riff_preview", "set_saved_loops", "export_audio"] {
        let t = tools.iter().find(|t| t["name"] == n).unwrap_or_else(|| panic!("missing {n}"));
        assert_eq!(t["inputSchema"]["additionalProperties"], false);
    }
    let exp = tools.iter().find(|t| t["name"] == "export_audio").unwrap();
    assert_eq!(exp["inputSchema"]["properties"]["target"]["enum"], json!(["full", "loop", "riff"]));
    assert_eq!(exp["inputSchema"]["properties"]["bit_depth"]["enum"], json!([16, 24]));
}

#[test]
fn export_full_song_writes_wav_inside_workspace_and_length_matches() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    for bits in [16u16, 24] {
        let rel = format!("out/song{bits}.wav");
        let r = ok(&s, "export_audio", json!({"target": "full", "path": rel, "bit_depth": bits}));
        assert_eq!(r["path"], rel.as_str());
        assert_eq!(r["bit_depth"], bits);
        assert_eq!(r["overwrote"], false);
        let on_disk = dir.path().join("ws").join(&rel);
        assert!(on_disk.is_file());
        let (frames, file_bits, sr) = wav_info(&on_disk);
        assert_eq!(file_bits, bits, "WAV header bit depth");
        assert_eq!(r["sample_rate"].as_u64().unwrap() as u32, sr);
        assert_eq!(r["frames"].as_u64().unwrap() as u32, frames, "reported frames match the file");
        let from_duration = r["duration_sec"].as_f64().unwrap() * sr as f64;
        assert!((from_duration - frames as f64).abs() <= 1.0, "{from_duration} vs {frames}");
        // Whole song at original tempo: about the song length (the exporter pads to a block).
        let song = duration(&s) * sr as f64;
        assert!((frames as f64 - song).abs() <= 2048.0, "frames {frames} vs song {song}");
        // No leftover temp files next to the export.
        let leftovers: Vec<_> = std::fs::read_dir(on_disk.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with("song"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
    }
}

#[test]
fn export_result_never_contains_an_absolute_path() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let abs = dir.path().join("ws").join("abs.wav");
    // An absolute path inside the workspace is accepted but reported relative.
    let r = ok(&s, "export_audio", json!({"target": "full", "path": abs.to_string_lossy(), "bit_depth": 16}));
    assert_eq!(r["path"], "abs.wav");
    let all = r.to_string();
    let tmp = dir.path().to_string_lossy().to_string();
    assert!(!all.contains(&tmp), "temp dir leaked: {all}");
    assert!(!all.contains("/private/") && !all.contains("/var/") && !all.contains("/Users/"), "{all}");
    assert!(r["notes"].is_array());
}

#[test]
fn export_outside_workspace_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let sibling = dir.path().join("escape.wav");
    let cases = [
        "/etc/riffstation_export_test.wav".to_string(),
        "../escape.wav".to_string(),
        "sub/../../escape.wav".to_string(),
        sibling.to_string_lossy().into_owned(),
        ".riffstation-data/x.wav".to_string(),
    ];
    let root = dir.path().join("ws").to_string_lossy().into_owned();
    for p in cases {
        let r = call(&s, "export_audio", json!({"target": "full", "path": p, "bit_depth": 16}));
        assert_eq!(r["isError"], true, "{r}");
        let t = text(&r);
        assert!(t.to_lowercase().contains("path"), "{t}");
        // The refusal may repeat what the agent sent, but never the server's workspace root.
        assert!(!t.contains(&root), "workspace root leaked: {t}");
    }
    assert!(!Path::new("/etc/riffstation_export_test.wav").exists());
    assert!(!sibling.exists());
    assert!(!dir.path().join("escape.wav").exists());
    assert!(!dir.path().join("ws").join(".riffstation-data").join("x.wav").exists());
}

#[test]
fn export_overwrite_sets_flag() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let args = json!({"target": "full", "path": "o.wav", "bit_depth": 16});
    assert_eq!(ok(&s, "export_audio", args.clone())["overwrote"], false);
    assert_eq!(ok(&s, "export_audio", args.clone())["overwrote"], true);
    let (frames, _, _) = wav_info(&dir.path().join("ws").join("o.wav"));
    assert!(frames > 0);
}

#[test]
fn export_riff_with_no_slices_returns_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    ok(&s, "set_riff_slices", json!({"slices": []}));
    let r = call(&s, "export_audio", json!({"target": "riff", "path": "r.wav", "bit_depth": 16}));
    assert_tool_error(&r, &["no riff slices", "set_riff_slices"]);
    assert!(!dir.path().join("ws").join("r.wav").exists());
}

#[test]
fn export_creates_missing_subfolder_inside_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let r = ok(&s, "export_audio", json!({"target": "full", "path": "new/deeper/x.wav", "bit_depth": 24}));
    assert_eq!(r["path"], "new/deeper/x.wav");
    assert!(dir.path().join("ws/new/deeper/x.wav").is_file());
}

#[test]
fn export_extension_directory_and_argument_errors() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    // No extension: .wav is appended and a note says so.
    let r = ok(&s, "export_audio", json!({"target": "full", "path": "noext", "bit_depth": 16}));
    assert_eq!(r["path"], "noext.wav");
    assert!(dir.path().join("ws/noext.wav").is_file());
    assert!(r["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains(".wav")));
    // Uppercase extension is accepted as is.
    assert_eq!(ok(&s, "export_audio", json!({"target": "full", "path": "UP.WAV", "bit_depth": 16}))["path"], "UP.WAV");
    // A bare ".wav" name is refused rather than becoming ".wav.wav".
    assert_tool_error(&call(&s, "export_audio", json!({"target": "full", "path": "sub/.wav", "bit_depth": 16})), &[".wav"]);
    assert!(!dir.path().join("ws/sub/.wav.wav").exists());
    // A different extension is refused.
    assert_tool_error(&call(&s, "export_audio", json!({"target": "full", "path": "a.mp3", "bit_depth": 16})), &[".wav"]);
    assert!(!dir.path().join("ws/a.mp3").exists());
    // Existing directory at the target.
    std::fs::create_dir(dir.path().join("ws/adir.wav")).unwrap();
    assert_tool_error(&call(&s, "export_audio", json!({"target": "full", "path": "adir.wav", "bit_depth": 16})), &["folder"]);
    // Bit depth, target, missing and unknown arguments.
    for bd in [json!(8), json!(32), json!(16.5), json!("24")] {
        assert_tool_error(&call(&s, "export_audio", json!({"target": "full", "path": "b.wav", "bit_depth": bd})), &["bit_depth"]);
    }
    assert_tool_error(&call(&s, "export_audio", json!({"target": "song", "path": "b.wav", "bit_depth": 16})), &["target"]);
    assert_tool_error(&call(&s, "export_audio", json!({"target": "full", "bit_depth": 16})), &["path"]);
    assert_tool_error(&call(&s, "export_audio", json!({"path": "b.wav", "bit_depth": 16})), &["target"]);
    assert_tool_error(&call(&s, "export_audio", json!({"target": "full", "path": "b.wav"})), &["bit_depth"]);
    assert_tool_error(&call(&s, "export_audio", json!({"target": "full", "path": "b.wav", "bit_depth": 16, "x": 1})), &["unknown argument"]);
    assert!(!dir.path().join("ws/b.wav").exists());
}

#[test]
fn export_loop_needs_a_loop_and_uses_its_region() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    ok(&s, "set_loop", json!({"start_sec": 1.0, "end_sec": 3.0, "enabled": false}));
    let r = call(&s, "export_audio", json!({"target": "loop", "path": "l.wav", "bit_depth": 16}));
    assert_tool_error(&r, &["loop", "set_loop"]);
    assert!(!dir.path().join("ws/l.wav").exists());
    ok(&s, "set_loop", json!({"start_sec": 1.0, "end_sec": 3.0, "enabled": true}));
    let r = ok(&s, "export_audio", json!({"target": "loop", "path": "l.wav", "bit_depth": 16}));
    let d = r["duration_sec"].as_f64().unwrap();
    assert!((d - 2.0).abs() < 0.1, "loop export should be about 2 s, got {d}");
}

#[test]
fn set_loop_refuses_a_start_past_the_track_and_says_when_the_end_was_clamped() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let duration = ok(&s, "get_state", json!({}))["duration_sec"].as_f64().unwrap();
    assert!((duration - 16.0).abs() < 0.01, "demo track is 16 s, got {duration}");

    let r = call(&s, "set_loop", json!({"start_sec": 500.0, "end_sec": 600.0, "enabled": true}));
    assert_tool_error(&r, &["16.00", "past the end"]);
    let r = call(&s, "set_loop", json!({"start_sec": 16.0, "end_sec": 17.0, "enabled": true}));
    assert_tool_error(&r, &["past the end"]);
    assert!(ok(&s, "get_state", json!({}))["loop"]["start_sec"].as_f64().unwrap() < 1.0, "refused calls change nothing");
    let r = call(&s, "export_audio", json!({"target": "loop", "path": "x.wav", "bit_depth": 16}));
    assert_tool_error(&r, &["loop"]);
    assert!(!dir.path().join("ws/x.wav").exists());

    let r = ok(&s, "set_loop", json!({"start_sec": 15.0, "end_sec": 600.0, "enabled": true}));
    assert_eq!(r["loop"]["end_sec"].as_f64().unwrap(), duration);
    assert_eq!(r["end_clamped"], true, "{r}");
    assert!(r["notes"][0].as_str().unwrap().contains("16.00 s"), "{r}");

    let r = ok(&s, "set_loop", json!({"start_sec": 4.0, "end_sec": 16.0, "enabled": true}));
    assert_eq!(r["loop"]["end_sec"].as_f64().unwrap(), duration);
    assert!(r.get("end_clamped").is_none(), "an end at the track end is not clamped: {r}");
    let r = ok(&s, "set_loop", json!({"start_sec": 4.0, "end_sec": 8.0, "enabled": true}));
    assert!(r.get("end_clamped").is_none(), "{r}");
}

#[test]
fn riff_slices_preview_and_export_agree() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let r = ok(
        &s,
        "set_riff_slices",
        json!({"slices": [
            {"name": "Intro", "start_sec": 0.0, "end_sec": 2.0},
            {"start_sec": 2.0, "end_sec": 3.5, "repeats": 2, "semitone_offset": 2}
        ]}),
    );
    assert_eq!(r["slice_count"], 2);
    let p = ok(&s, "get_riff_preview", json!({}));
    assert_eq!(p["slice_count"], 2);
    let total = p["duration_sec"].as_f64().unwrap();
    assert!(total > 3.0 && total < 5.0 + 0.1, "{total}");
    assert_eq!(p["slices"][0]["name"], "Intro");
    assert_eq!(p["slices"][1]["repeats"], 2);
    assert_eq!(p["slices"][1]["semitone_offset"], 2);
    assert_eq!(p["slices"][0]["start_sec"], 0.0);
    assert_eq!(p["slices"][0]["end_sec"], 2.0);
    assert!(p["notes"].as_array().unwrap().is_empty());
    assert_eq!(r["duration_sec"], p["duration_sec"]);
    let e = ok(&s, "export_audio", json!({"target": "riff", "path": "riff.wav", "bit_depth": 16}));
    let (frames, _, sr) = wav_info(&dir.path().join("ws/riff.wav"));
    let expected = total * sr as f64;
    // The exporter renders in 1024-frame blocks and pads the last one.
    assert!((frames as f64 - expected).abs() <= 1024.0, "frames {frames} vs preview {expected}");
    assert_eq!(e["frames"].as_u64().unwrap() as u32, frames);
}

#[test]
fn empty_riff_preview_has_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    ok(&s, "set_riff_slices", json!({"slices": []}));
    let p = ok(&s, "get_riff_preview", json!({}));
    assert_eq!(p["slice_count"], 0);
    assert_eq!(p["duration_sec"], 0.0);
    assert_eq!(p["slices"], json!([]));
    assert!(p["notes"][0].as_str().unwrap().contains("set_riff_slices"));
}

#[test]
fn invalid_riff_slices_are_readable_errors_and_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let before = ok(&s, "get_riff_preview", json!({}));
    let dur = duration(&s);
    let good = json!({"start_sec": 0.0, "end_sec": 1.0});
    let bad: Vec<(Value, &str)> = vec![
        (json!({"start_sec": 2.0, "end_sec": 2.0}), "end_sec"),
        (json!({"start_sec": 3.0, "end_sec": 1.0}), "end_sec"),
        (json!({"start_sec": -1.0, "end_sec": 1.0}), "start_sec"),
        (json!({"start_sec": "NaN", "end_sec": 1.0}), "start_sec"),
        (json!({"start_sec": 0.0, "end_sec": "inf"}), "end_sec"),
        (json!({"start_sec": 0.0, "end_sec": dur + 10.0}), "end_sec"),
        (json!({"start_sec": dur + 1.0, "end_sec": dur + 2.0}), "start_sec"),
        (json!({"start_sec": 0.0, "end_sec": 0.01}), "end_sec"),
        (json!({"start_sec": 0.0, "end_sec": 1.0, "repeats": 0}), "repeats"),
        (json!({"start_sec": 0.0, "end_sec": 1.0, "repeats": 33}), "repeats"),
        (json!({"start_sec": 0.0, "end_sec": 1.0, "repeats": 1.5}), "repeats"),
        (json!({"start_sec": 0.0, "end_sec": 1.0, "semitone_offset": 13}), "semitone_offset"),
        (json!({"start_sec": 0.0, "end_sec": 1.0, "semitone_offset": -13}), "semitone_offset"),
        (json!({"start_sec": 0.0, "end_sec": 1.0, "name": ""}), "name"),
        (json!({"start_sec": 0.0, "end_sec": 1.0, "bogus": 1}), "unknown"),
        (json!({"end_sec": 1.0}), "start_sec"),
        (json!("not an object"), "slices"),
    ];
    for (item, needle) in bad {
        // Valid first item followed by the bad one: nothing may be applied.
        let r = call(&s, "set_riff_slices", json!({"slices": [good.clone(), item.clone()]}));
        assert_tool_error(&r, &[needle]);
        if item.is_object() {
            assert!(text(&r).contains("slices[1]"), "error should name the item: {}", text(&r));
        }
        assert_eq!(ok(&s, "get_riff_preview", json!({})), before, "state changed after rejected {item}");
    }
    // Too many slices; wrong container types.
    let many: Vec<Value> = (0..129).map(|_| good.clone()).collect();
    assert_tool_error(&call(&s, "set_riff_slices", json!({"slices": many})), &["128"]);
    assert_tool_error(&call(&s, "set_riff_slices", json!({"slices": "x"})), &["slices"]);
    assert_tool_error(&call(&s, "set_riff_slices", json!({})), &["slices"]);
    assert_eq!(ok(&s, "get_riff_preview", json!({})), before);
}

#[test]
fn set_saved_loops_accepts_the_apps_maximum_and_rejects_bad_items() {
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let dur = duration(&s);
    let four: Vec<Value> = (1..=4)
        .map(|n| json!({"slot": n, "name": format!("Loop {n}"), "start_sec": n as f64, "end_sec": n as f64 + 1.0}))
        .collect();
    let r = ok(&s, "set_saved_loops", json!({"loops": four}));
    assert_eq!(r["loop_count"], 4);
    assert_eq!(r["loops"][3]["slot"], 4);
    assert_eq!(r["loops"][3]["start_sec"], 4.0);
    assert!(r["notes"].is_array());
    let before = r.clone();
    let bad: Vec<(Value, &str)> = vec![
        (json!({"slot": 5, "start_sec": 1.0, "end_sec": 2.0}), "slot"),
        (json!({"slot": 0, "start_sec": 1.0, "end_sec": 2.0}), "slot"),
        (json!({"slot": 1.5, "start_sec": 1.0, "end_sec": 2.0}), "slot"),
        (json!({"slot": 1, "start_sec": 2.0, "end_sec": 2.0}), "end_sec"),
        (json!({"slot": 1, "start_sec": -1.0, "end_sec": 2.0}), "start_sec"),
        (json!({"slot": 1, "start_sec": "NaN", "end_sec": 2.0}), "start_sec"),
        (json!({"slot": 1, "start_sec": 1.0, "end_sec": dur + 5.0}), "end_sec"),
        (json!({"slot": 1, "start_sec": 1.0, "end_sec": 2.0, "name": ""}), "name"),
        (json!({"slot": 1, "start_sec": 1.0, "end_sec": 2.0, "x": 1}), "unknown"),
        (json!({"start_sec": 1.0, "end_sec": 2.0}), "slot"),
    ];
    for (item, needle) in bad {
        let r = call(&s, "set_saved_loops", json!({"loops": [item.clone()]}));
        assert_tool_error(&r, &[needle]);
        let again = ok(&s, "set_saved_loops", json!({"loops": [{"slot": 1, "start_sec": 1.0, "end_sec": 2.0}]}));
        assert_eq!(again["loop_count"], 1);
        // Restore the four for the next comparison.
        ok(&s, "set_saved_loops", json!({"loops": before["loops"].clone()}));
    }
    // Duplicate slots and too many loops are refused, and a failed call keeps the previous four.
    let dup = json!({"loops": [{"slot": 1, "start_sec": 1.0, "end_sec": 2.0}, {"slot": 1, "start_sec": 2.0, "end_sec": 3.0}]});
    assert_tool_error(&call(&s, "set_saved_loops", dup), &["slot 1", "once"]);
    let five: Vec<Value> = (1..=5).map(|n| json!({"slot": n, "start_sec": 1.0, "end_sec": 2.0})).collect();
    assert_tool_error(&call(&s, "set_saved_loops", json!({"loops": five})), &["4"]);
    let kept = ok(&s, "set_saved_loops", json!({"loops": before["loops"].clone()}));
    assert_eq!(kept["loop_count"], 4);
    // Empty list clears.
    assert_eq!(ok(&s, "set_saved_loops", json!({"loops": []}))["loop_count"], 0);
}

#[test]
fn riff_and_export_tools_before_load_are_readable_errors() {
    let dir = tempfile::tempdir().unwrap();
    let s = server_in(&dir);
    for (name, args) in [
        ("set_riff_slices", json!({"slices": []})),
        ("get_riff_preview", json!({})),
        ("set_saved_loops", json!({"loops": []})),
        ("export_audio", json!({"target": "full", "path": "n.wav", "bit_depth": 16})),
    ] {
        let r = call(&s, name, args);
        assert_tool_error(&r, &["load_track"]);
    }
    assert!(!dir.path().join("ws/n.wav").exists());
}

#[test]
fn load_while_export_running_does_not_deadlock() {
    use std::sync::{mpsc, Arc};
    let dir = tempfile::tempdir().unwrap();
    let s = Arc::new(loaded(&dir));
    // Quarter speed makes the render four times as long, so it overlaps the other calls.
    ok(&s, "set_tempo", json!({"ratio": 0.25}));
    let limit = Duration::from_secs(10);

    // Both sides run on detached worker threads and report over channels, so a blocked call
    // fails this test at the 10 s mark instead of hanging it.
    let (etx, erx) = mpsc::channel();
    let es = Arc::clone(&s);
    std::thread::spawn(move || {
        let t0 = Instant::now();
        let r = call(&es, "export_audio", json!({"target": "full", "path": "slow.wav", "bit_depth": 24}));
        let _ = etx.send((r, t0.elapsed()));
    });
    std::thread::sleep(Duration::from_millis(50));

    let (ctx, crx) = mpsc::channel();
    let cs = Arc::clone(&s);
    std::thread::spawn(move || {
        let t1 = Instant::now();
        let st = call(&cs, "get_state", json!({}));
        let lp = call(&cs, "set_loop", json!({"start_sec": 1.0, "end_sec": 2.0, "enabled": false}));
        let quick = t1.elapsed();
        let ld = call(&cs, "load_track", json!({"demo": true}));
        let _ = ctx.send((st, lp, ld, quick));
    });
    let (st, lp, ld, quick_calls) = crx
        .recv_timeout(limit)
        .expect("get_state, set_loop and load_track did not finish within 10 s while the export ran");
    assert_eq!(st["isError"], false, "{st}");
    assert_eq!(lp["isError"], false, "{lp}");
    assert_eq!(ld["isError"], false, "{ld}");

    // The export thread completes successfully and the file is valid.
    let (r, export_took) = erx.recv_timeout(limit).expect("export did not finish within 10 s");
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["path"], "slow.wav");
    assert!(
        quick_calls < export_took / 4,
        "get_state and set_loop took {quick_calls:?} while the export took {export_took:?}: the render held the session lock"
    );
    let (frames, bits, _) = wav_info(&dir.path().join("ws/slow.wav"));
    assert_eq!(bits, 24);
    assert!(frames > 100_000, "slow export should be long, got {frames} frames");
}

#[test]
fn tool_layer_is_stricter_than_service() {
    use riffstation_core::models::{RiffSlice, SavedLoop};
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let dur = duration(&s);
    // The tool refuses an empty name and an end beyond the track ...
    assert_tool_error(&call(&s, "set_riff_slices", json!({"slices": [{"name": "", "start_sec": 0.0, "end_sec": 1.0}]})), &["name"]);
    assert_tool_error(&call(&s, "set_riff_slices", json!({"slices": [{"start_sec": 0.0, "end_sec": dur + 5.0}]})), &["end_sec"]);
    assert_tool_error(&call(&s, "set_saved_loops", json!({"loops": [{"slot": 1, "start_sec": 0.0, "end_sec": dur + 5.0}]})), &["end_sec"]);
    // ... while the Service (what the desktop app calls) accepts the same input.
    let slice = |name: &str, end: f64| RiffSlice {
        id: "a".into(), name: name.into(), color: "#fff".into(), start_sec: 0.0, end_sec: end,
        start_bar: 1, end_bar: 1, repeats: 1, semitone_offset: 0,
    };
    assert!(s.service.update_riff_slices(vec![slice("", dur + 5.0)]).unwrap().is_some());
    let l = SavedLoop { slot: 1, name: String::new(), start_sec: 0.0, end_sec: dur + 5.0, color: "#fff".into() };
    s.service.update_saved_loops(vec![l]).unwrap();
}

#[cfg(unix)]
#[test]
fn failed_export_leaves_no_file_and_leaks_no_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let s = loaded(&dir);
    let ro = dir.path().join("ws/ro");
    std::fs::create_dir(&ro).unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
    let writable = std::fs::File::create(ro.join("probe")).is_ok();
    if !writable {
        let r = call(&s, "export_audio", json!({"target": "full", "path": "ro/x.wav", "bit_depth": 16}));
        assert_tool_error(&r, &["x.wav", "nothing"]);
        assert!(!text(&r).contains(&dir.path().to_string_lossy().to_string()));
        assert_eq!(std::fs::read_dir(&ro).unwrap().count(), 0, "no file or temp file may remain");
    }
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
}
