//! MCP tools. Each tool is a thin adapter over a `Service` action: parse and
//! validate arguments, resolve paths through the `Workspace`, call the service,
//! shape a JSON result with units, and turn failures into plain-English messages.

pub mod analysis;
pub mod export;
pub mod jam;
pub mod riff;
pub mod session;
pub mod transport;

use crate::server::{McpServer, ToolError};
use riffstation_core::error::ServiceError;
use riffstation_core::models::{format_pitch_class, ChordEngineMode, IsolateMode, JamMasterParams};
use serde_json::{json, Map, Value};

/// Registers every tool in this module tree.
pub fn register_all(server: &mut McpServer) {
    session::register(server);
    transport::register(server);
    jam::register(server);
    analysis::register(server);
    riff::register(server);
    export::register(server);
}

pub(crate) const NO_TRACK: &str = "No track loaded. Call load_track first (use demo: true for the built-in demo song).";

/// Maps a service failure to a plain-English tool error. `path_arg` names the
/// argument a `PathNotAllowed` refers to.
pub(crate) fn service_error(e: ServiceError, path_arg: Option<&str>) -> ToolError {
    match e {
        ServiceError::NoSession => ToolError::new(NO_TRACK),
        ServiceError::PathNotAllowed(m) => ToolError::new(format!(
            "The '{}' argument was refused: {m}. Put files inside the workspace folder and use a path relative to it.",
            path_arg.unwrap_or("path")
        )),
        ServiceError::InvalidParam(m) => ToolError::new(m),
        // Io and Audio text can embed absolute server paths (anyhow context), so it is
        // never forwarded. Callers that know the file name give a more specific message first.
        ServiceError::Io(_) => ToolError::new(
            "A file operation failed. Check that the file name is valid and the workspace folder is writable.",
        ),
        ServiceError::Audio(_) => ToolError::new(
            "The audio could not be processed (supported: mp3, ogg, flac, wav, m4a/aac).",
        ),
        ServiceError::AiDisabled => ToolError::new("AI features are disabled for this session."),
    }
}

/// Rejects arguments that are not in `allowed` (the schemas say `additionalProperties: false`).
pub(crate) fn check_keys(args: &Value, allowed: &[&str]) -> Result<(), ToolError> {
    if let Some(obj) = args.as_object() {
        for k in obj.keys() {
            if !allowed.contains(&k.as_str()) {
                let list = if allowed.is_empty() { "none".to_string() } else { allowed.join(", ") };
                return Err(ToolError::new(format!("Unknown argument '{k}'. Accepted arguments: {list}.")));
            }
        }
    }
    Ok(())
}

pub(crate) fn opt_str(args: &Value, name: &str) -> Result<Option<String>, ToolError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(ToolError::new(format!("'{name}' must be a string."))),
    }
}

pub(crate) fn req_str(args: &Value, name: &str) -> Result<String, ToolError> {
    opt_str(args, name)?.ok_or_else(|| ToolError::new(format!("Missing required argument '{name}'.")))
}

pub(crate) fn req_number(args: &Value, name: &str, unit: &str) -> Result<f64, ToolError> {
    match args.get(name) {
        Some(v) if v.is_number() => Ok(v.as_f64().unwrap_or(f64::NAN)),
        Some(_) => Err(ToolError::new(format!("'{name}' must be a number ({unit}), for example 12.5."))),
        None => Err(ToolError::new(format!("Missing required argument '{name}' (a number, {unit})."))),
    }
}

pub(crate) fn opt_number(args: &Value, name: &str, unit: &str) -> Result<Option<f64>, ToolError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) if v.is_number() => Ok(Some(v.as_f64().unwrap_or(f64::NAN))),
        Some(_) => Err(ToolError::new(format!("'{name}' must be a number ({unit}), for example 12.5."))),
    }
}

/// A whole number. A fractional value is refused; a huge one is saturated so the
/// service's own range check reports it.
pub(crate) fn opt_whole(args: &Value, name: &str, unit: &str) -> Result<Option<i64>, ToolError> {
    match opt_number(args, name, unit)? {
        None => Ok(None),
        Some(f) if f.fract() == 0.0 => Ok(Some(f as i64)),
        Some(_) => Err(ToolError::new(format!("'{name}' must be a whole number ({unit}), for example 2."))),
    }
}

pub(crate) fn opt_bool(args: &Value, name: &str) -> Result<Option<bool>, ToolError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(ToolError::new(format!("'{name}' must be true or false."))),
    }
}

/// Rounds a float parameter for display so f32 storage noise (0.4 as 0.4000000059) is hidden.
pub(crate) fn round4(v: f32) -> f64 {
    ((v as f64) * 10_000.0).round() / 10_000.0
}

/// The Jam Master settings as an agent sees them. `bpm` is the effective tempo
/// (the track's tempo times tempo_ratio); `original_bpm` is the track's own.
pub(crate) fn jam_value(p: &JamMasterParams, track_bpm: f64) -> Value {
    json!({
        "tempo_ratio": round4(p.tempo_ratio),
        "tempo_percent": (p.tempo_ratio as f64 * 100.0).round(),
        "bpm": ((track_bpm * p.tempo_ratio as f64) * 100.0).round() / 100.0,
        "original_bpm": track_bpm,
        "semitones": p.pitch_semitones,
        "fine_cents": round4(p.fine_tune_cents),
        "isolate": {
            "enabled": p.isolate.mode != IsolateMode::Bypass,
            "mode": p.isolate.mode,
            "pan": round4(p.isolate.pan_position),
            "width": round4(p.isolate.width),
            "separation": round4(p.isolate.separation),
            "low_cut_hz": round4(p.isolate.low_hz),
            "high_cut_hz": round4(p.isolate.high_hz),
        },
        "metronome": {
            "enabled": p.metronome_enabled,
            "level": round4(p.metronome_volume),
            "subdivision": p.metronome_subdivision,
        },
    })
}

/// Reads the Jam Master settings, lets `edit` change them, and applies the result through
/// `Service::update_jam_params` (which range-checks every field before applying any).
/// Returns the applied settings and the track's own bpm.
pub(crate) fn update_jam(
    server: &McpServer,
    edit: impl FnOnce(&mut JamMasterParams) -> Result<(), ToolError>,
) -> Result<(JamMasterParams, f64), ToolError> {
    let (mut params, track_bpm) = server
        .service
        .with_session(|s| (s.jam_params.clone(), s.analysis.active_bpm))
        .map_err(|e| service_error(e, None))?;
    edit(&mut params)?;
    server.service.update_jam_params(params.clone()).map_err(|e| service_error(e, None))?;
    Ok((params, track_bpm))
}

pub(crate) fn req_bool(args: &Value, name: &str) -> Result<bool, ToolError> {
    match args.get(name) {
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(ToolError::new(format!("'{name}' must be true or false."))),
        None => Err(ToolError::new(format!("Missing required argument '{name}' (true or false)."))),
    }
}

/// File name component only; never an absolute path.
pub(crate) fn file_name_of(path: &str) -> Option<String> {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned())
}

/// The shared "current track" result: analysis, loop and transport position.
/// `extra_notes` are appended after any engine-fallback note.
pub(crate) fn state_value(server: &McpServer, extra_notes: Vec<String>) -> Result<Value, ToolError> {
    let svc = &server.service;
    let mut v = svc
        .with_session(|s| {
            let a = &s.analysis;
            let key = format!(
                "{}{}",
                format_pitch_class(a.key.root, false),
                if a.key.is_minor { "m" } else { "" }
            );
            let mut notes: Vec<String> = Vec::new();
            if let Some(note) = ai_fallback_note(
                svc.preferred_chord_engine(),
                a.chord_engine,
                svc.ai_model_status().installed,
            ) {
                notes.push(note);
            }
            json!({
                "title": a.title,
                "file": a.source_path.as_deref().and_then(file_name_of),
                "is_demo": a.is_demo,
                "duration_sec": a.duration_sec,
                "bpm": a.active_bpm,
                "key": key,
                "time_signature_beats": a.time_sig_beats,
                "chord_count": a.chords.len(),
                "chord_engine": a.chord_engine,
                "loop": {
                    "enabled": s.jam_params.loop_enabled,
                    "start_sec": s.jam_params.loop_start_sec,
                    "end_sec": s.jam_params.loop_end_sec,
                },
                "jam": jam_value(&s.jam_params, a.active_bpm),
                "notes": notes,
            })
        })
        .map_err(|e| service_error(e, None))?;
    let t = svc.telemetry();
    let obj: &mut Map<String, Value> = v.as_object_mut().expect("object");
    obj.insert("playing".into(), json!(t.is_playing));
    obj.insert("position_sec".into(), json!(t.position_sec));
    if !extra_notes.is_empty() {
        let notes = obj.get_mut("notes").and_then(Value::as_array_mut).expect("notes array");
        notes.extend(extra_notes.into_iter().map(Value::String));
    }
    Ok(v)
}

/// Plain-English note when AI chords were the preferred engine but the built-in detector ran.
/// Nothing is said when AI was never requested (for example AI allowed, no model, preferred fast_dsp).
pub(crate) fn ai_fallback_note(preferred: ChordEngineMode, used: ChordEngineMode, model_installed: bool) -> Option<String> {
    if preferred != ChordEngineMode::AiBtc || used != ChordEngineMode::FastDsp {
        return None;
    }
    Some(if model_installed {
        "AI chord detection was requested but failed on this track, so the built-in chord detector (fast_dsp) was used instead."
            .to_string()
    } else {
        "AI chord detection was requested but the AI model is missing or failed its integrity check, so the built-in chord detector (fast_dsp) was used instead."
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChordEngineMode::{AiBtc, FastDsp};

    #[test]
    fn ai_note_only_when_ai_was_the_preferred_engine_and_the_builtin_one_ran() {
        // Preferred fast_dsp (for example flag set, no model): never a note.
        assert_eq!(ai_fallback_note(FastDsp, FastDsp, false), None);
        assert_eq!(ai_fallback_note(FastDsp, FastDsp, true), None);
        // Preferred AI and AI ran: nothing to say.
        assert_eq!(ai_fallback_note(AiBtc, AiBtc, true), None);
        // Preferred AI but the built-in detector ran: a note, worded by whether the model is there.
        let missing = ai_fallback_note(AiBtc, FastDsp, false).expect("note");
        assert!(missing.contains("missing") && missing.contains("fast_dsp"), "{missing}");
        let failed = ai_fallback_note(AiBtc, FastDsp, true).expect("note");
        assert!(failed.contains("failed on this track") && failed.contains("fast_dsp"), "{failed}");
    }
}

#[doc(hidden)]
pub fn service_error_for_tests(e: ServiceError) -> ToolError {
    service_error(e, None)
}
