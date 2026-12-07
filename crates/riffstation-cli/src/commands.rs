//! Command handlers. Each is a few lines over `Service`; every path argument goes through
//! `Workspace::resolve_read` / `resolve_write` before the service is touched, exactly like
//! the MCP adapters. Failures become plain English that names files by file name only.

use crate::output::{print as write_out, BeatsOut, ChordRow, ChordsOut, ExportOut, InfoOut};
use crate::{Cmd, ExportArgs, ExportTargetArg, SessionTarget};
use riffstation_core::audio::engine::OutputMode;
use riffstation_core::cache::AnalysisCache;
use riffstation_core::error::ServiceError;
use riffstation_core::models::{
    chord_display_name, format_pitch_class, ExportAudioRequest, ExportTarget, IsolateMode, JamMasterParams,
};
use riffstation_core::service::Service;
use riffstation_core::storage::load_session_file;
use riffstation_core::temp_file::TempFile;
use riffstation_core::workspace::Workspace;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};

pub enum CliError {
    Message(String),
    /// The reader of stdout went away; not an error for a shell pipeline.
    BrokenPipe,
}

type Res<T> = Result<T, CliError>;

fn fail<T>(msg: impl Into<String>) -> Res<T> {
    Err(CliError::Message(msg.into()))
}

const DECODE_HELP: &str = "supported: mp3, ogg, flac, wav, m4a/aac";

struct Ctx {
    ws: Workspace,
    svc: Service,
}

/// Renders to stdout. A closed pipe is not a failure; any other write error gets a fixed message.
fn print<T: crate::output::Render>(json: bool, value: &T) -> Res<()> {
    write_out(json, value).map_err(|e| {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            CliError::BrokenPipe
        } else {
            CliError::Message("could not write the result to standard output.".to_string())
        }
    })
}

pub fn run(workspace: Option<PathBuf>, json: bool, cmd: Cmd) -> Res<()> {
    #[cfg(debug_assertions)]
    if std::env::var_os("RIFFSTATION_TEST_PANIC").is_some() {
        // Test hook, compiled out of release builds: proves a panic becomes a clean exit 1.
        panic!("forced test panic at /private/secret/path");
    }
    let ctx = setup(workspace)?;
    match cmd {
        Cmd::Info { input } => {
            load_input(&ctx, &input)?;
            print(json, &info(&ctx)?)?;
        }
        Cmd::Chords { input } => {
            load_input(&ctx, &input)?;
            print(json, &chords(&ctx)?)?;
        }
        Cmd::Beats { input } => {
            load_input(&ctx, &input)?;
            print(json, &beats(&ctx)?)?;
        }
        Cmd::Export(args) => print(json, &export(&ctx, args)?)?,
        Cmd::ExportSession { session, target, out, bit_depth } => {
            print(json, &export_session(&ctx, &session, target, &out, bit_depth)?)?
        }
    }
    Ok(())
}

/// Same sandbox and data folder as the MCP server. The CLI is always offline (no speakers)
/// and never allows AI model download.
fn setup(workspace: Option<PathBuf>) -> Res<Ctx> {
    let ws = Workspace::from_env_with_root(workspace)
        .or_else(|e| fail(format!("cannot set up the workspace: {e}")))?;
    let data_dir = ws.prepare_data_dir().or_else(fail)?;
    let cache = AnalysisCache::new(&data_dir);
    let mut svc = Service::new(data_dir, OutputMode::Offline, false);
    match cache {
        Ok(c) => svc = svc.with_cache(c),
        Err(e) => eprintln!("riffstation: analysis cache disabled: {e}"),
    }
    Ok(Ctx { ws, svc })
}

/// Plain-English message for a service failure. Io and Audio text can embed absolute paths,
/// so it is never forwarded; path refusals are fixed text that never echoes the argument.
fn service_error(e: ServiceError, what: &str) -> CliError {
    CliError::Message(match e {
        ServiceError::NoSession => "No track is loaded.".to_string(),
        ServiceError::PathNotAllowed(_) => format!(
            "The {what} was refused. Files must be inside the workspace folder (use a path relative to it), \
without '..', and not in the reserved .riffstation-data folder."
        ),
        ServiceError::InvalidParam(m) => m,
        ServiceError::Io(_) => {
            "A file operation failed. Check that the file name is valid and the workspace folder is writable.".to_string()
        }
        ServiceError::Audio(_) => format!("The audio could not be processed ({DECODE_HELP})."),
        ServiceError::AiDisabled => "AI features are disabled in the command line tool.".to_string(),
    })
}

fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string())
}

fn decode_message(name: &str) -> String {
    format!("'{name}' could not be decoded as audio ({DECODE_HELP}). Check that it is a real audio file and not empty or corrupt.")
}

fn load_input(ctx: &Ctx, input: &str) -> Res<()> {
    if input == "demo" {
        ctx.svc.load_demo_track().map_err(|e| service_error(e, "input"))?;
        return Ok(());
    }
    let resolved = ctx.ws.resolve_read(input).map_err(|e| service_error(e, "input file path"))?;
    let name = file_name(input);
    if !resolved.is_file() {
        return fail(format!("No audio file found at '{name}' inside the workspace folder."));
    }
    match catch_unwind(AssertUnwindSafe(|| ctx.svc.load_audio_track(&resolved))) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(ServiceError::Audio(_))) | Err(_) => fail(decode_message(&name)),
        Ok(Err(e)) => Err(service_error(e, "input file path")),
    }
}

fn key_label(root: u8, minor: bool) -> String {
    format!("{}{}", format_pitch_class(root, false), if minor { "m" } else { "" })
}

fn engine_name(engine: impl serde::Serialize) -> String {
    serde_json::to_value(engine).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

fn info(ctx: &Ctx) -> Res<InfoOut> {
    ctx.svc
        .with_session(|s| {
            let a = &s.analysis;
            InfoOut {
                file: a.source_path.as_deref().map(file_name),
                is_demo: a.is_demo,
                duration_sec: a.duration_sec,
                bpm: a.active_bpm,
                key: key_label(a.key.root, a.key.is_minor),
                tuning_cents: a.detected_tuning_cents,
                time_signature_beats: a.time_sig_beats,
                chord_count: a.chords.len(),
                chord_engine: engine_name(a.chord_engine),
            }
        })
        .map_err(|e| service_error(e, "input"))
}

/// Names and transposition match the MCP get_chords tool (shared `chord_display_name`).
fn chords(ctx: &Ctx) -> Res<ChordsOut> {
    ctx.svc
        .with_session(|s| {
            let semis = s.jam_params.pitch_semitones;
            let chords: Vec<ChordRow> = s
                .analysis
                .chords
                .iter()
                .enumerate()
                .map(|(index, c)| ChordRow {
                    index,
                    start_sec: c.start_sec,
                    end_sec: c.end_sec,
                    name: chord_display_name(c.root, c.quality, c.bass, semis),
                })
                .collect();
            ChordsOut { chord_engine: engine_name(s.analysis.chord_engine), count: chords.len(), chords }
        })
        .map_err(|e| service_error(e, "input"))
}

fn beats(ctx: &Ctx) -> Res<BeatsOut> {
    ctx.svc
        .with_session(|s| {
            let a = &s.analysis;
            let beat_times_sec: Vec<f64> = a.beats.iter().map(|b| b.time_sec).collect();
            BeatsOut {
                bpm: a.active_bpm,
                detected_bpm: a.detected_bpm,
                time_signature_beats: a.time_sig_beats,
                downbeat_phase: a.downbeat_phase,
                beat_offset_ms: a.beat_offset_ms,
                beat_count: beat_times_sec.len(),
                downbeat_times_sec: a.beats.iter().filter(|b| b.is_downbeat).map(|b| b.time_sec).collect(),
                beat_times_sec,
            }
        })
        .map_err(|e| service_error(e, "input"))
}

/// Reads the Jam Master settings, lets `edit` change them and applies the result through
/// `Service::update_jam_params`, which range-checks every field (the CLI adds no checks).
fn update_jam(ctx: &Ctx, edit: impl FnOnce(&mut JamMasterParams)) -> Res<()> {
    let mut p = ctx.svc.with_session(|s| s.jam_params.clone()).map_err(|e| service_error(e, "input"))?;
    edit(&mut p);
    ctx.svc.update_jam_params(p).map_err(|e| service_error(e, "input"))
}

fn export(ctx: &Ctx, a: ExportArgs) -> Res<ExportOut> {
    // Cheap argument checks first, before any audio is decoded.
    let target = match (a.target, a.loop_start, a.loop_end) {
        (ExportTargetArg::Full, None, None) => ExportTarget::FullSong,
        (ExportTargetArg::Full, _, _) => {
            return fail("--loop-start and --loop-end only apply with --target loop.")
        }
        (ExportTargetArg::Loop, Some(start), Some(end)) => {
            if !(start >= 0.0 && end > start) {
                return fail("The loop region needs --loop-start of 0 or more and a --loop-end after it (seconds).");
            }
            ExportTarget::CurrentLoop
        }
        (ExportTargetArg::Loop, _, _) => {
            return fail("--target loop needs a loop region: give both --loop-start and --loop-end (seconds).")
        }
    };
    load_input(ctx, &a.input)?;
    if let ExportTarget::CurrentLoop = target {
        let duration = ctx.svc.with_session(|s| s.analysis.duration_sec).map_err(|e| service_error(e, "input"))?;
        let start = a.loop_start.unwrap_or(0.0);
        if start >= duration {
            return fail(format!("--loop-start {start} is past the end of the track ({duration:.2} s)."));
        }
    }
    let wants_settings =
        a.tempo_ratio.is_some() || a.pitch.is_some() || a.fine.is_some() || a.isolate || target == ExportTarget::CurrentLoop;
    if wants_settings {
        update_jam(ctx, |p| {
            if let Some(v) = a.tempo_ratio {
                p.tempo_ratio = v;
            }
            if let Some(v) = a.pitch {
                p.pitch_semitones = v;
            }
            if let Some(v) = a.fine {
                p.fine_tune_cents = v;
            }
            if a.isolate {
                p.isolate.mode = IsolateMode::Isolate;
            }
            if target == ExportTarget::CurrentLoop {
                p.loop_enabled = true;
                p.loop_start_sec = a.loop_start.unwrap_or(0.0);
                p.loop_end_sec = a.loop_end.unwrap_or(0.0);
            }
        })?;
    }
    render(ctx, &a.out, target, a.bit_depth)
}

fn export_session(ctx: &Ctx, session: &str, target: SessionTarget, out: &str, bit_depth: u16) -> Res<ExportOut> {
    let resolved = ctx.ws.resolve_read(session).map_err(|e| service_error(e, "session file path"))?;
    let name = file_name(session);
    if !resolved.is_file() {
        return fail(format!("No session file found at '{name}' inside the workspace folder."));
    }
    // A session names the audio it was made from; hold that path to the same workspace rules.
    let file = load_session_file(&resolved)
        .or_else(|_| fail(format!("'{name}' is not a valid Riffstation session file.")))?;
    let mut audio_resolved = None;
    if let (false, Some(audio)) = (file.is_demo, file.audio_path.as_deref()) {
        let r = ctx.ws.resolve_read(audio).or_else(|_| {
            fail(format!(
                "The session '{name}' refers to an audio file outside the workspace folder, so it was not opened. \
Copy the audio into the workspace folder and save the session again from there."
            ))
        })?;
        if !r.is_file() {
            return fail(format!("The audio file for session '{name}' was not found inside the workspace folder."));
        }
        audio_resolved = Some(r);
    }
    let opened = catch_unwind(AssertUnwindSafe(|| match &audio_resolved {
        Some(a) => ctx.svc.open_session_with_audio(&resolved, a),
        None => ctx.svc.open_session(&resolved),
    }));
    match opened {
        Ok(Ok(_)) => {}
        Ok(Err(ServiceError::Audio(_))) => {
            return fail(format!("The audio for session '{name}' could not be decoded ({DECODE_HELP})."))
        }
        Ok(Err(ServiceError::Io(_))) => return fail(format!("The session file '{name}' could not be read.")),
        Ok(Err(e)) => return Err(service_error(e, "session file path")),
        Err(_) => return fail(format!("The session '{name}' could not be opened.")),
    }
    let target = match target {
        SessionTarget::Riff => ExportTarget::RiffBuilder,
        SessionTarget::Full => ExportTarget::FullSong,
    };
    render(ctx, out, target, bit_depth)
}

/// Mirrors the MCP export_audio tool: `.wav` rule, preconditions before rendering, render to a
/// temporary file in the target folder, rename into place, report the workspace-relative path.
fn render(ctx: &Ctx, supplied: &str, target: ExportTarget, bit_depth: u16) -> Res<ExportOut> {
    let mut notes: Vec<String> = Vec::new();
    let mut path = supplied.to_string();
    let leaf = Path::new(&path).file_name().and_then(|n| n.to_str()).unwrap_or("");
    if path.is_empty() {
        return fail("--out must name a .wav file inside the workspace folder.");
    }
    if leaf.eq_ignore_ascii_case(".wav") {
        return fail("--out must name a file such as take1.wav, not just the extension '.wav'.");
    }
    if path.ends_with('/') || path.ends_with('\\') {
        return fail("--out must name a .wav file, not a folder.");
    }
    match Path::new(&path).extension().and_then(|e| e.to_str()) {
        None => {
            path.push_str(".wav");
            notes.push("The file name had no extension, so '.wav' was added.".to_string());
        }
        Some(e) if e.eq_ignore_ascii_case("wav") => {}
        Some(_) => {
            return fail("The output file name must end in .wav (or have no extension, in which case .wav is added).")
        }
    }

    if target == ExportTarget::RiffBuilder {
        let empty = ctx.svc.with_session(|s| s.assembled_riff.is_none()).map_err(|e| service_error(e, "input"))?;
        if empty {
            return fail(
                "No riff slices are set in this session, so there is no riff to export. Add slices in Riffstation, save the session and try again.",
            );
        }
    }

    let resolved = ctx.ws.resolve_write(&path).map_err(|e| match e {
        ServiceError::Io(_) => CliError::Message(
            "Could not create the folder for --out. Check the path is inside the workspace folder and no file is in the way."
                .to_string(),
        ),
        other => service_error(other, "--out path"),
    })?;
    let display = file_name(&path);
    if resolved.is_dir() {
        return fail(format!("'{display}' is an existing folder, not a file. Choose a different file name."));
    }
    let Some(parent) = resolved.parent() else {
        return fail("--out must name a file inside the workspace folder.");
    };
    let temp_file = TempFile::create_in(parent).map_err(|_| {
        CliError::Message(format!(
            "The export failed while rendering or writing '{display}'. Nothing was saved. Check the workspace folder is writable and has free space."
        ))
    })?;
    let temp = temp_file.path().to_path_buf();
    let req = ExportAudioRequest {
        output_path: temp.to_string_lossy().into_owned(),
        target,
        bit_depth,
        include_metronome: false,
    };
    let result = match catch_unwind(AssertUnwindSafe(|| ctx.svc.export_audio(req))) {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            let _ = std::fs::remove_file(&temp);
            return Err(match e {
                ServiceError::Audio(_) | ServiceError::Io(_) => CliError::Message(format!(
                    "The export failed while rendering or writing '{display}'. Nothing was saved. Check the workspace folder is writable and has free space."
                )),
                other => service_error(other, "--out path"),
            });
        }
        Err(_) => {
            let _ = std::fs::remove_file(&temp);
            return fail(format!("The export of '{display}' failed unexpectedly. Nothing was saved."));
        }
    };
    let overwrote = resolved.exists();
    if temp_file.persist(&resolved).is_err() {
        let _ = std::fs::remove_file(&temp);
        return fail(format!(
            "The audio was rendered but '{display}' could not be saved. Nothing was written. Check the workspace folder is writable."
        ));
    }
    let rel = resolved
        .strip_prefix(ctx.ws.root())
        .map(|r| {
            r.components()
                .filter_map(|c| match c {
                    Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or(display);
    Ok(ExportOut {
        path: rel,
        frames: (result.duration_sec * result.sample_rate as f64).round() as u64,
        duration_sec: result.duration_sec,
        sample_rate: result.sample_rate,
        bit_depth,
        overwrote,
        notes,
    })
}
