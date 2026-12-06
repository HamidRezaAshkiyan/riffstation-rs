//! End-to-end checks through the real `riffstation-mcp` binary over stdio, and a check that
//! the agent skill files only name tools, flags and variables that exist.

use riffstation_core::audio::engine::OutputMode;
use riffstation_core::service::Service;
use riffstation_core::workspace::Workspace;
use riffstation_mcp::server::McpServer;
use riffstation_mcp::tools;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const REPLY_TIMEOUT: Duration = Duration::from_secs(60);

/// A running server. Replies are read on a thread, so a hung server fails the test
/// at the timeout instead of hanging it. The child is killed when this is dropped.
struct StdioServer {
    child: Child,
    stdin: ChildStdin,
    replies: Receiver<String>,
    next_id: u64,
}

impl StdioServer {
    fn start(workspace: &Path) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_riffstation-mcp"));
        // Clear every inherited RIFFSTATION_* variable, then set only what the test needs.
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("RIFFSTATION_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("RIFFSTATION_WORKSPACE", workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().expect("spawn riffstation-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(l) => {
                        if tx.send(l).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        Self { child, stdin, replies: rx, next_id: 1 }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{msg}").unwrap();
        self.stdin.flush().unwrap();
        let line = self
            .replies
            .recv_timeout(REPLY_TIMEOUT)
            .unwrap_or_else(|_| panic!("no reply to {method} within {REPLY_TIMEOUT:?}"));
        let reply: Value = serde_json::from_str(&line).expect("reply is JSON");
        assert_eq!(reply["id"], id, "reply out of order: {reply}");
        assert!(reply.get("error").is_none(), "JSON-RPC error for {method}: {reply}");
        reply["result"].clone()
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": args}))
    }
}

impl Drop for StdioServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn e2e_stdio_demo_workflow() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    // A different temp dir from the workspace, so the refused export has a real target outside it.
    let outside_dir = tempfile::tempdir().unwrap();
    let outside = outside_dir.path().join("x.wav");

    let mut s = StdioServer::start(&ws);
    let init = s.request("initialize", json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}}));
    assert_eq!(init["serverInfo"]["name"], "riffstation-mcp");
    let list = s.request("tools/list", json!({}));
    let names: Vec<&str> = list["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for n in ["load_track", "set_tempo", "set_pitch", "export_audio"] {
        assert!(names.contains(&n), "tools/list is missing {n}");
    }

    let load = s.call("load_track", json!({"demo": true}));
    assert_eq!(load["isError"], false, "{load}");
    let demo_len_sec = load["structuredContent"]["duration_sec"].as_f64().unwrap();

    let ratio = 0.8;
    let t = s.call("set_tempo", json!({"ratio": ratio}));
    assert_eq!(t["isError"], false, "{t}");
    let p = s.call("set_pitch", json!({"semitones": -2}));
    assert_eq!(p["isError"], false, "{p}");

    let ex = s.call("export_audio", json!({"target": "full", "path": "out/demo.wav", "bit_depth": 16}));
    assert_eq!(ex["isError"], false, "{ex}");
    assert_eq!(ex["structuredContent"]["path"], "out/demo.wav");
    let on_disk = ws.join("out/demo.wav");
    assert!(on_disk.is_file(), "exported WAV must exist inside the workspace");
    let mut reader = hound::WavReader::open(&on_disk).expect("valid WAV");
    let spec = reader.spec();
    let frames = reader.duration() as f64;
    assert_eq!(spec.sample_rate, 44100, "{spec:?}");
    assert_eq!(spec.channels, 2, "{spec:?}");
    let peak = reader.samples::<i16>().map(|s| s.expect("readable sample").unsigned_abs()).max().unwrap_or(0);
    assert!(peak > 0, "exported WAV is silent");
    // Slowing to 0.8x makes the audio 1/0.8 as long.
    let expected = demo_len_sec * spec.sample_rate as f64 / ratio;
    let diff_pct = (frames - expected).abs() / expected * 100.0;
    eprintln!("demo {demo_len_sec} s, ratio {ratio}, sample rate {}, expected {expected:.0} frames, got {frames}, off by {diff_pct:.3}%", spec.sample_rate);
    assert!(diff_pct <= 2.0, "frames {frames} vs expected {expected:.0} ({diff_pct:.2}% off)");

    // An absolute path outside the workspace is refused and nothing is written there.
    let refused = s.call("export_audio", json!({"target": "full", "path": outside.to_string_lossy(), "bit_depth": 16}));
    assert_eq!(refused["isError"], true, "{refused}");
    let msg = refused["content"][0]["text"].as_str().unwrap();
    assert!(msg.contains("'path' argument was refused") && msg.contains("outside the workspace"), "{msg}");
    assert!(!outside.exists(), "no file may appear outside the workspace");
    assert_eq!(std::fs::read_dir(outside_dir.path()).unwrap().count(), 0, "outside dir must stay empty");
}

// ---- skills ----

fn skills_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agent/skills")
}

const SKILLS: [&str; 3] = ["learn-a-song", "make-a-backing-track", "transpose-and-export"];

/// Backticked words that are not tool names but appear in the skills: argument values,
/// field names in tool results, file names and similar.
const ALLOWED_WORDS: &[&str] = &[
    "demo", "full", "loop", "riff", "notes", "chord_engine", "fast_dsp", "ai_btc", "start_sec", "end_sec",
    "duration_sec", "bpm", "key", "ratio", "semitones", "path", "target", "bit_depth", "slices", "name",
    "index", "root", "quality", "enabled", "overwrote", "frames", "sample_rate", "downbeat_times_sec",
    "beat_times_sec", "time_signature_beats", "tuning_offset_cents", "sounding_key", "transposed_semitones",
    "chord_count", "isError", "structuredContent", "wav", "true", "false", "slice_count", "repeats",
    "semitone_offset", "start_bar", "end_bar", "fine_cents", "tempo_ratio", "tempo_percent", "original_bpm", "downbeat_phase", "is_demo",
];
/// CLI flags the skills may mention (verified against `riffstation --help`).
const ALLOWED_FLAGS: &[&str] = &[
    "--json", "--workspace", "--out", "--target", "--tempo-ratio", "--pitch", "--fine", "--isolate",
    "--loop-start", "--loop-end", "--bit-depth",
];
/// Environment variables the skills may mention (all read by the server or CLI).
const ALLOWED_ENV: &[&str] =
    &["RIFFSTATION_WORKSPACE", "RIFFSTATION_ALLOW_DIRS", "RIFFSTATION_AUDIO", "RIFFSTATION_ALLOW_MODEL_DOWNLOAD"];
/// CLI commands and the binary name.
const ALLOWED_CLI: &[&str] = &["riffstation", "info", "chords", "beats", "export", "export-session"];

fn backticked(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.find('`') {
        let after = &rest[a + 1..];
        let Some(b) = after.find('`') else { break };
        out.push(after[..b].to_string());
        rest = &after[b + 1..];
    }
    out
}

fn is_ident(t: &str) -> bool {
    !t.is_empty()
        && t.chars().next().unwrap().is_ascii_alphabetic()
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn real_tool_names() -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    let ws = Workspace::new(root.clone(), vec![]).unwrap();
    let service = Service::new(root.join(".riffstation-data"), OutputMode::Offline, false);
    let mut server = McpServer::new(service, ws);
    tools::register_all(&mut server);
    let r = server.handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
    r["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

/// Returns the problems found in one skill's text (empty when it only names real things).
fn skill_problems(text: &str, tools: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for tok in backticked(text) {
        let tok = tok.trim();
        if tok.starts_with("--") {
            let flag = tok.split(|c: char| c.is_whitespace() || c == '=').next().unwrap();
            if !ALLOWED_FLAGS.contains(&flag) {
                problems.push(format!("unknown CLI flag `{tok}`"));
            }
        } else if tok.starts_with("RIFFSTATION_") {
            let var = tok.split('=').next().unwrap();
            if !ALLOWED_ENV.contains(&var) {
                problems.push(format!("unknown environment variable `{tok}`"));
            }
        } else if is_ident(tok) {
            let known = tools.iter().any(|t| t == tok)
                || ALLOWED_WORDS.contains(&tok)
                || ALLOWED_CLI.contains(&tok);
            if !known {
                problems.push(format!("`{tok}` is not a tool in tools/list and is not in the allow-list"));
            }
        }
        // Anything else (paths, JSON snippets, shell commands) is not a name to check.
    }
    problems
}

#[test]
fn skills_reference_only_real_tools() {
    let tools = real_tool_names();
    assert_eq!(tools.len(), 26, "tool count changed; update the skills and README: {tools:?}");
    let mut seen_tools = std::collections::BTreeSet::new();
    for skill in SKILLS {
        let path = skills_dir().join(skill).join("SKILL.md");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        assert!(text.starts_with("---\n"), "{skill}: missing YAML frontmatter");
        assert!(text.contains(&format!("\nname: {skill}\n")), "{skill}: frontmatter name must match the folder");
        assert!(text.contains("\ndescription: "), "{skill}: frontmatter needs a description");
        assert!(!text.contains('\u{2014}'), "{skill}: no em dashes");
        assert!(text.contains("`notes`"), "{skill}: must tell the agent to relay `notes` to the user");
        let problems = skill_problems(&text, &tools);
        assert!(problems.is_empty(), "{skill}: {problems:?}");
        for tok in backticked(&text) {
            if tools.contains(&tok) {
                seen_tools.insert(tok);
            }
        }
    }
    assert!(seen_tools.len() >= 8, "skills should name real tools, found only {seen_tools:?}");
}

#[test]
fn skill_check_catches_a_nonexistent_tool() {
    let tools = real_tool_names();
    let bad = "Call `load_track` then `detect_chords_deluxe` and `--no-such-flag`.";
    let problems = skill_problems(bad, &tools);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains("detect_chords_deluxe"));
    assert!(skill_problems("Call `load_track` and `export_audio`.", &tools).is_empty());
}
