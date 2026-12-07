//! Spawns the real `riffstation` binary against a temporary workspace.

use riffstation_core::audio::engine::OutputMode;
use riffstation_core::models::{IsolateParams, RiffSlice};
use riffstation_core::service::Service;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// A command with every RIFFSTATION_* variable removed from the child's environment.
fn base_cmd() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_riffstation"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RIFFSTATION_") {
            c.env_remove(k);
        }
    }
    c
}

fn run_with(ws: &Path, args: &[&str]) -> Run {
    let mut c = base_cmd();
    c.env("RIFFSTATION_WORKSPACE", ws);
    c.args(args);
    finish(c.output().expect("spawn riffstation"))
}

fn finish(o: Output) -> Run {
    Run {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn ws() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn write_tone(path: &Path, secs: u32) {
    let spec = hound::WavSpec { channels: 2, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..(44100 * secs) {
        let t = i as f32 / 44100.0;
        let env = 0.5 + 0.5 * (-(t * 2.0).fract() * 4.0).exp();
        let s = (0.2 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
            + 0.15 * (2.0 * std::f32::consts::PI * 261.63 * t).sin()
            + 0.15 * (2.0 * std::f32::consts::PI * 329.63 * t).sin())
            * env;
        let v = (s * 20000.0) as i16;
        w.write_sample(v).unwrap();
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
}

fn all_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(all_files(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn info_demo_prints_bpm_key_duration() {
    let w = ws();
    let r = run_with(w.path(), &["info", "demo"]);
    assert_eq!(r.code, 0, "stderr: {}", r.stderr);
    let out = r.stdout.to_lowercase();
    assert!(out.contains("bpm"), "{out}");
    assert!(out.contains("key"), "{out}");
    assert!(out.contains("duration"), "{out}");
    assert!(r.stderr.is_empty(), "stderr should be empty: {}", r.stderr);
}

#[test]
fn info_json_parses() {
    let w = ws();
    let r = run_with(w.path(), &["info", "demo", "--json"]);
    assert_eq!(r.code, 0, "stderr: {}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("single JSON document");
    assert!(v["bpm"].as_f64().unwrap() > 30.0);
    assert!(v["duration_sec"].as_f64().unwrap() > 1.0);
    assert!(v["key"].is_string());
    assert!(v["tuning_cents"].is_number());
    assert!(v["time_signature_beats"].is_u64());
    assert!(v["chord_count"].is_u64());
    assert!(v["chord_engine"].is_string());
    assert!(r.stderr.is_empty(), "{}", r.stderr);
}

#[test]
fn beats_json_parses() {
    let w = ws();
    let r = run_with(w.path(), &["beats", "demo", "--json"]);
    assert_eq!(r.code, 0, "stderr: {}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("json");
    assert!(v["bpm"].as_f64().unwrap() > 30.0);
    assert!(v["beat_times_sec"].as_array().unwrap().len() > 4);
    assert!(v["time_signature_beats"].is_u64());
    assert!(v["downbeat_phase"].is_u64());
    assert!(v["beat_offset_ms"].is_number());
    let t = run_with(w.path(), &["beats", "demo"]);
    assert_eq!(t.code, 0, "{}", t.stderr);
    assert!(t.stdout.to_lowercase().contains("bpm"));
}

#[test]
fn chords_demo_json_parses_and_is_time_ordered() {
    let w = ws();
    let r = run_with(w.path(), &["chords", "demo", "--json"]);
    assert_eq!(r.code, 0, "stderr: {}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("json");
    let chords = v["chords"].as_array().expect("chords array");
    assert!(!chords.is_empty());
    let mut last = -1.0;
    for (i, c) in chords.iter().enumerate() {
        assert_eq!(c["index"].as_u64().unwrap() as usize, i);
        let s = c["start_sec"].as_f64().unwrap();
        let e = c["end_sec"].as_f64().unwrap();
        assert!(s >= last && e > s, "not time ordered at {i}");
        assert!(!c["name"].as_str().unwrap().is_empty());
        last = s;
    }
    let t = run_with(w.path(), &["chords", "demo"]);
    assert_eq!(t.code, 0);
    assert!(t.stdout.contains(chords[0]["name"].as_str().unwrap()));
}

#[test]
fn export_demo_writes_wav_in_workspace_and_prints_path() {
    let w = ws();
    let r = run_with(w.path(), &["export", "demo", "--out", "exports/demo.wav"]);
    assert_eq!(r.code, 0, "stderr: {}", r.stderr);
    assert!(r.stdout.contains("exports/demo.wav"), "{}", r.stdout);
    assert!(!r.stdout.contains(w.path().to_str().unwrap()), "absolute path leaked: {}", r.stdout);
    assert!(r.stderr.is_empty(), "{}", r.stderr);
    let file = w.path().join("exports/demo.wav");
    assert!(file.is_file());
    let reader = hound::WavReader::open(&file).expect("valid wav");
    assert_eq!(reader.spec().bits_per_sample, 16);
    assert!(reader.duration() > 0);
    assert!(all_files(&w.path().join("exports")).iter().all(|p| !p.to_string_lossy().ends_with(".tmp")));
}

#[test]
fn export_json_has_relative_path_and_no_stdout_noise() {
    let w = ws();
    let r = run_with(w.path(), &["export", "demo", "--out", "a/b.wav", "--bit-depth", "24", "--json"]);
    assert_eq!(r.code, 0, "stderr: {}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).expect("stdout is exactly one JSON document");
    assert_eq!(v["path"], "a/b.wav");
    assert_eq!(v["bit_depth"], 24);
    assert_eq!(v["overwrote"], false);
    assert!(v["frames"].as_u64().unwrap() > 0);
    assert!(r.stderr.is_empty(), "{}", r.stderr);
    assert_eq!(hound::WavReader::open(w.path().join("a/b.wav")).unwrap().spec().bits_per_sample, 24);
}

#[test]
fn export_twice_reports_overwrite() {
    let w = ws();
    let a = run_with(w.path(), &["export", "demo", "--out", "x.wav"]);
    assert_eq!(a.code, 0, "{}", a.stderr);
    assert!(!a.stdout.contains("overwrote"));
    let b = run_with(w.path(), &["export", "demo", "--out", "x.wav"]);
    assert_eq!(b.code, 0, "{}", b.stderr);
    assert!(b.stdout.contains("overwrote existing file"), "{}", b.stdout);
    let j = run_with(w.path(), &["export", "demo", "--out", "x.wav", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&j.stdout).unwrap();
    assert_eq!(v["overwrote"], true);
}

#[test]
fn export_adds_wav_extension_and_refuses_others() {
    let w = ws();
    let a = run_with(w.path(), &["export", "demo", "--out", "noext"]);
    assert_eq!(a.code, 0, "{}", a.stderr);
    assert!(w.path().join("noext.wav").is_file());
    let b = run_with(w.path(), &["export", "demo", "--out", "song.mp3"]);
    assert_eq!(b.code, 1);
    assert!(b.stderr.contains(".wav"), "{}", b.stderr);
    assert!(!w.path().join("song.mp3").exists());
}

#[test]
fn export_pitch_minus_two_changes_output_hash_vs_default() {
    let w = ws();
    assert_eq!(run_with(w.path(), &["export", "demo", "--out", "default.wav"]).code, 0);
    let r = run_with(w.path(), &["export", "demo", "--out", "down.wav", "--pitch", "-2"]);
    assert_eq!(r.code, 0, "stderr: {}", r.stderr);
    let a = fs::read(w.path().join("default.wav")).unwrap();
    let b = fs::read(w.path().join("down.wav")).unwrap();
    assert_ne!(a, b, "pitch -2 must change the rendered audio");
}

#[test]
fn export_out_of_workspace_exits_1_with_message() {
    let w = ws();
    let outside = ws();
    let abs = outside.path().join("evil.wav");
    let abs_s = abs.to_str().unwrap().to_string();
    let outside_s = outside.path().to_str().unwrap().to_string();
    let ws_s = w.path().to_str().unwrap().to_string();
    for out in [abs_s.as_str(), "../escape.wav", ".riffstation-data/evil.wav", "sub/../../escape.wav"] {
        let r = run_with(w.path(), &["export", "demo", "--out", out]);
        assert_eq!(r.code, 1, "{out}: stdout {} stderr {}", r.stdout, r.stderr);
        assert!(r.stderr.to_lowercase().contains("workspace"), "{out}: {}", r.stderr);
        assert!(!r.stderr.contains(&outside_s), "{out}: absolute path leaked: {}", r.stderr);
        assert!(!r.stderr.contains(&ws_s), "{out}: absolute path leaked: {}", r.stderr);
        assert!(r.stdout.is_empty(), "{}", r.stdout);
    }
    assert!(!abs.exists());
    assert!(all_files(outside.path()).is_empty());
    assert!(!w.path().parent().unwrap().join("escape.wav").exists());
    assert!(!w.path().join(".riffstation-data/evil.wav").exists());
}

#[test]
fn input_outside_workspace_is_refused() {
    let w = ws();
    let outside = ws();
    let f = outside.path().join("in.wav");
    write_tone(&f, 2);
    let r = run_with(w.path(), &["info", f.to_str().unwrap()]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.to_lowercase().contains("workspace"), "{}", r.stderr);
    assert!(!r.stderr.contains(outside.path().to_str().unwrap()), "{}", r.stderr);
    let r = run_with(w.path(), &["info", ".riffstation-data/x.wav"]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.to_lowercase().contains("workspace"));
}

#[test]
fn export_tempo_ratio_out_of_range_exits_1() {
    let w = ws();
    for bad in ["0.1", "3.0"] {
        let r = run_with(w.path(), &["export", "demo", "--out", "t.wav", "--tempo-ratio", bad]);
        assert_eq!(r.code, 1, "{bad}: {}", r.stderr);
        assert!(r.stderr.contains("25 to 200 percent"), "{bad}: {}", r.stderr);
        assert!(!w.path().join("t.wav").exists());
    }
    // A non-numeric value is a usage error (clap), exit 2.
    let r = run_with(w.path(), &["export", "demo", "--out", "t.wav", "--tempo-ratio", "fast"]);
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(!w.path().join("t.wav").exists());
}

#[test]
fn export_pitch_and_fine_out_of_range_exit_1() {
    let w = ws();
    let r = run_with(w.path(), &["export", "demo", "--out", "p.wav", "--pitch", "13"]);
    assert_eq!(r.code, 1, "{}", r.stderr);
    assert!(r.stderr.contains("-12"), "{}", r.stderr);
    let r = run_with(w.path(), &["export", "demo", "--out", "p.wav", "--fine", "150"]);
    assert_eq!(r.code, 1, "{}", r.stderr);
    assert!(r.stderr.contains("100"), "{}", r.stderr);
    assert!(!w.path().join("p.wav").exists());
}

#[test]
fn unknown_subcommand_exits_2() {
    let w = ws();
    let r = run_with(w.path(), &["frobnicate"]);
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert!(r.stdout.is_empty());
    let r = run_with(w.path(), &["export", "demo"]); // missing --out
    assert_eq!(r.code, 2, "{}", r.stderr);
    let r = run_with(w.path(), &["info"]); // missing input
    assert_eq!(r.code, 2, "{}", r.stderr);
    let r = run_with(w.path(), &[]);
    assert_eq!(r.code, 2, "{}", r.stderr);
}

#[test]
fn second_chords_run_uses_cache() {
    let w = ws();
    write_tone(&w.path().join("tone.wav"), 6);
    let first = run_with(w.path(), &["chords", "tone.wav", "--json"]);
    assert_eq!(first.code, 0, "stderr: {}", first.stderr);
    let cache_dir = w.path().join(".riffstation-data/cache");
    let entries = all_files(&cache_dir);
    assert!(!entries.is_empty(), "no cache entry written under {cache_dir:?}");
    let second = run_with(w.path(), &["chords", "tone.wav", "--json"]);
    assert_eq!(second.code, 0, "stderr: {}", second.stderr);
    assert_eq!(first.stdout, second.stdout, "cached run must give identical output");
    assert!(second.stderr.is_empty(), "{}", second.stderr);
    assert_eq!(all_files(&cache_dir).len(), entries.len());
}

#[test]
fn export_real_file_and_demo_literal_name() {
    let w = ws();
    write_tone(&w.path().join("song.wav"), 4);
    let r = run_with(w.path(), &["export", "song.wav", "--out", "out/song.wav", "--tempo-ratio", "0.5"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let orig = hound::WavReader::open(w.path().join("song.wav")).unwrap().duration();
    let out = hound::WavReader::open(w.path().join("out/song.wav")).unwrap().duration();
    assert!(out > orig * 3 / 2, "half speed should be about twice as long: {orig} vs {out}");
    // A real file literally named demo is addressed as ./demo
    fs::copy(w.path().join("song.wav"), w.path().join("demo")).unwrap();
    let r = run_with(w.path(), &["info", "./demo", "--json"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(v["file"], "demo");
    assert!((v["duration_sec"].as_f64().unwrap() - 4.0).abs() < 0.1);
}

#[test]
fn undecodable_file_message_names_file_only() {
    let w = ws();
    fs::write(w.path().join("bad.mp3"), b"not audio at all").unwrap();
    let r = run_with(w.path(), &["info", "bad.mp3"]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.contains("bad.mp3") && r.stderr.contains("decoded"), "{}", r.stderr);
    assert!(!r.stderr.contains(w.path().to_str().unwrap()), "{}", r.stderr);
    let r = run_with(w.path(), &["info", "missing.wav"]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.contains("missing.wav"), "{}", r.stderr);
}

#[test]
fn export_loop_requires_loop_flags_and_renders_region() {
    let w = ws();
    let r = run_with(w.path(), &["export", "demo", "--out", "l.wav", "--target", "loop"]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.contains("--loop-start") && r.stderr.contains("--loop-end"), "{}", r.stderr);
    assert!(!w.path().join("l.wav").exists());
    let r = run_with(w.path(), &["export", "demo", "--out", "l.wav", "--target", "loop", "--loop-start", "2", "--loop-end", "1"]);
    assert_eq!(r.code, 1, "{}", r.stderr);
    let r = run_with(
        w.path(),
        &["export", "demo", "--out", "l.wav", "--target", "loop", "--loop-start", "1", "--loop-end", "3", "--json"],
    );
    assert_eq!(r.code, 0, "{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    let d = v["duration_sec"].as_f64().unwrap();
    assert!((d - 2.0).abs() < 0.2, "loop of 2 s rendered {d} s");
    let r = run_with(w.path(), &["export", "demo", "--out", "f.wav", "--loop-start", "1"]);
    assert_eq!(r.code, 1);
}

#[test]
fn export_isolate_changes_output() {
    let w = ws();
    assert_eq!(run_with(w.path(), &["export", "demo", "--out", "a.wav"]).code, 0);
    let r = run_with(w.path(), &["export", "demo", "--out", "b.wav", "--isolate"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_ne!(fs::read(w.path().join("a.wav")).unwrap(), fs::read(w.path().join("b.wav")).unwrap());
}

fn make_session(root: &Path, name: &str, with_slices: bool) {
    let data = tempfile::tempdir().unwrap();
    let svc = Service::new(data.path().to_path_buf(), OutputMode::Offline, false);
    svc.load_demo_track().unwrap();
    // The demo track comes with default riff slices, so clear them for the no-slices case.
    svc.update_riff_slices(vec![]).unwrap();
    if with_slices {
        svc.update_riff_slices(vec![RiffSlice {
            id: "s1".into(),
            name: "intro".into(),
            color: "#ff0000".into(),
            start_sec: 0.0,
            end_sec: 4.0,
            start_bar: 0,
            end_bar: 2,
            repeats: 1,
            semitone_offset: 0,
        }])
        .unwrap();
    }
    svc.save_session(&root.join(name), "guitar", false, false).unwrap();
}

#[test]
fn export_session_riff_with_no_slices_exits_1_clearly() {
    let w = ws();
    make_session(w.path(), "song.rfs", false);
    let r = run_with(w.path(), &["export-session", "song.rfs", "--target", "riff", "--out", "riff.wav"]);
    assert_eq!(r.code, 1, "stdout {} stderr {}", r.stdout, r.stderr);
    assert!(r.stderr.to_lowercase().contains("no riff slices"), "{}", r.stderr);
    assert!(!w.path().join("riff.wav").exists());
    assert!(r.stdout.is_empty());
}

#[test]
fn export_session_full_and_riff_with_slices_write_wav() {
    let w = ws();
    make_session(w.path(), "song.rfs", true);
    let r = run_with(w.path(), &["export-session", "song.rfs", "--target", "full", "--out", "full.wav"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(hound::WavReader::open(w.path().join("full.wav")).unwrap().duration() > 0);
    let r = run_with(w.path(), &["export-session", "song.rfs", "--target", "riff", "--out", "riff.wav", "--json"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(v["path"], "riff.wav");
    assert!(hound::WavReader::open(w.path().join("riff.wav")).unwrap().duration() > 0);
}

#[test]
fn export_session_refuses_bad_inputs() {
    let w = ws();
    let r = run_with(w.path(), &["export-session", "nope.rfs", "--target", "full", "--out", "o.wav"]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.contains("nope.rfs"), "{}", r.stderr);
    fs::write(w.path().join("junk.rfs"), "{ not a session").unwrap();
    let r = run_with(w.path(), &["export-session", "junk.rfs", "--target", "full", "--out", "o.wav"]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.contains("not a valid"), "{}", r.stderr);
    // A session whose audio is outside the workspace is refused.
    let outside = ws();
    let audio = outside.path().join("a.wav");
    write_tone(&audio, 2);
    make_session(w.path(), "tmp.rfs", false);
    let session = fs::read_to_string(w.path().join("tmp.rfs")).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&session).unwrap();
    v["is_demo"] = false.into();
    v["audio_path"] = audio.to_str().unwrap().into();
    fs::write(w.path().join("evil.rfs"), v.to_string()).unwrap();
    let r = run_with(w.path(), &["export-session", "evil.rfs", "--target", "full", "--out", "o.wav"]);
    assert_eq!(r.code, 1, "{}", r.stderr);
    assert!(r.stderr.to_lowercase().contains("workspace"), "{}", r.stderr);
    assert!(!r.stderr.contains(outside.path().to_str().unwrap()), "{}", r.stderr);
    assert!(!w.path().join("o.wav").exists());
}

#[test]
fn help_mentions_workspace_demo_and_isolate_defaults() {
    let w = ws();
    let top = run_with(w.path(), &["--help"]);
    assert_eq!(top.code, 0);
    assert!(top.stdout.contains("--workspace") && top.stdout.contains("--json"));
    assert!(top.stdout.contains("demo") && top.stdout.contains("./demo"));
    assert!(!top.stdout.contains('\u{2014}'));
    let ex = run_with(w.path(), &["export", "--help"]);
    assert_eq!(ex.code, 0);
    let d = IsolateParams::default();
    for needle in [format!("{}", d.width), format!("{}", d.separation), format!("{}", d.low_hz), format!("{}", d.high_hz)] {
        assert!(ex.stdout.contains(&needle), "export --help should state isolate default {needle}:\n{}", ex.stdout);
    }
}

#[test]
fn workspace_flag_works_and_missing_dir_is_created() {
    let base = ws();
    let target = base.path().join("fresh/ws");
    let mut c = base_cmd();
    c.args(["--workspace", target.to_str().unwrap(), "export", "demo", "--out", "w.wav"]);
    let r = finish(c.output().unwrap());
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(target.join("w.wav").is_file());
    assert!(target.join(".riffstation-data").is_dir());
}

#[cfg(unix)]
#[test]
fn data_dir_symlink_is_refused() {
    let w = ws();
    let elsewhere = ws();
    std::os::unix::fs::symlink(elsewhere.path(), w.path().join(".riffstation-data")).unwrap();
    let r = run_with(w.path(), &["info", "demo"]);
    assert_eq!(r.code, 1);
    assert!(r.stderr.contains("symbolic link"), "{}", r.stderr);
    assert!(!r.stderr.contains(w.path().to_str().unwrap()), "{}", r.stderr);
}

#[test]
fn model_download_and_speaker_variables_are_not_honoured() {
    let w = ws();
    let mut c = base_cmd();
    c.env("RIFFSTATION_WORKSPACE", w.path());
    c.env("RIFFSTATION_ALLOW_MODEL_DOWNLOAD", "1");
    c.env("RIFFSTATION_AUDIO", "speakers");
    c.args(["info", "demo", "--json"]);
    let r = finish(c.output().unwrap());
    assert_eq!(r.code, 0, "{}", r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(v["chord_engine"], "fast_dsp");
}

#[test]
fn closed_stdout_pipe_is_not_a_crash() {
    use std::process::Stdio;
    let w = ws();
    let mut c = base_cmd();
    c.env("RIFFSTATION_WORKSPACE", w.path()).args(["chords", "demo"]);
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    drop(child.stdout.take()); // reader closes before the command writes (it decodes first)
    let o = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_ne!(o.status.code(), Some(101), "stderr: {stderr}");
    assert_eq!(o.status.code(), Some(0), "stderr: {stderr}");
    assert!(!stderr.contains("panicked") && !stderr.contains(w.path().to_str().unwrap()), "{stderr}");
}

#[cfg(debug_assertions)]
#[test]
fn panic_outside_the_guarded_calls_is_exit_1_internal_error() {
    let w = ws();
    let mut c = base_cmd();
    c.env("RIFFSTATION_WORKSPACE", w.path()).env("RIFFSTATION_TEST_PANIC", "1").args(["info", "demo"]);
    let r = finish(c.output().unwrap());
    assert_eq!(r.code, 1, "{}", r.stderr);
    assert_eq!(r.stderr.trim(), "riffstation: internal error");
    assert!(r.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn planted_symlinks_at_old_predictable_temp_names_are_not_followed() {
    let w = ws();
    let outside = ws();
    let victim = outside.path().join("victim.txt");
    fs::write(&victim, "keep me").unwrap();
    // The old scheme was .riffstation-export-<pid>.tmp; plant links for a range of pids.
    for pid in 1..400u32 {
        let _ = std::os::unix::fs::symlink(&victim, w.path().join(format!(".riffstation-export-{pid}.tmp")));
    }
    let r = run_with(w.path(), &["export", "demo", "--out", "o.wav"]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep me");
    assert_eq!(all_files(outside.path()).len(), 1);
    assert!(w.path().join("o.wav").is_file());
}
