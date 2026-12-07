//! Session tools: load_track, get_state, save_session, open_session, list_recent.

use super::{check_keys, file_name_of, opt_str, req_str, service_error, state_value};
use crate::server::{McpServer, ToolDef, ToolError};
use riffstation_core::error::ServiceError;
use riffstation_core::storage::load_session_file;
use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

const DECODE_HELP: &str = "supported: mp3, ogg, flac, wav, m4a/aac";

pub fn register(server: &mut McpServer) {
    server.register(ToolDef {
        name: "load_track",
        description: "Load a track to work on, replacing any loaded track, and analyse it (tempo, key, chords). \
Give exactly one of 'path' (an audio file inside the workspace folder: mp3, ogg, flac, wav, m4a/aac) or 'demo: true' \
(the built-in demo song). Analysis can take several seconds for a full-length song. The result reports bpm, key, \
chord_count, duration_sec, the chord_engine actually used, and notes in plain English when something unexpected \
happened (for example AI chord detection falling back to the built-in detector).",
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Audio file to load, inside the workspace folder. Relative paths resolve against the workspace root. '..' is not allowed."},
                "demo": {"type": "boolean", "description": "Set true to load the built-in demo song instead of a file."}
            },
            "additionalProperties": false
        }),
        handler: load_track,
    });
    server.register(ToolDef {
        name: "get_state",
        description: "Report the loaded track: title, file name, duration_sec, bpm, key, chord_count, chord_engine, \
playing, position_sec, the loop {enabled,start_sec,end_sec} and the Jam Master settings in 'jam': \
tempo_ratio, tempo_percent, bpm (effective: track bpm times tempo_ratio), original_bpm, semitones, fine_cents, \
isolate {enabled,mode,pan,width,separation,low_cut_hz,high_cut_hz} and metronome {enabled,level,subdivision}. \
Errors if no track is loaded.",
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        handler: get_state,
    });
    server.register(ToolDef {
        name: "save_session",
        description: "Save the current track, chords, loop and settings to a session file inside the workspace folder. \
Missing folders are created. An existing file at that path is overwritten (the result says so). Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Where to write the session file, inside the workspace folder (for example 'sessions/song.rfs'). Use the .rfs extension: the desktop app's Open dialog lists .rfs and .json files only. Relative paths resolve against the workspace root."}
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        handler: save_session,
    });
    server.register(ToolDef {
        name: "open_session",
        description: "Open a session file saved earlier, restoring its track, chords, loop and settings. The session file \
and the audio it refers to must be inside the workspace folder (the demo needs no audio file). Replaces any loaded track.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Session file to open, inside the workspace folder. Relative paths resolve against the workspace root."}
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        handler: open_session,
    });
    server.register(ToolDef {
        name: "list_recent",
        description: "List recently loaded or saved tracks and sessions, newest first. Entries carry file names only \
(title, session_file, audio_file, bpm, key, updated_at), never full paths.",
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        handler: list_recent,
    });
}

fn decode_message(name: &str) -> String {
    format!("'{name}' could not be decoded as audio ({DECODE_HELP}). Check that it is a real audio file and not empty or corrupt.")
}

/// Turns a service error from loading audio into a readable message; decoder
/// failures become the standard "could not be decoded" text.
fn load_error(e: ServiceError, name: &str, path_arg: &str) -> ToolError {
    match e {
        ServiceError::Audio(_) => ToolError::new(decode_message(name)),
        other => service_error(other, Some(path_arg)),
    }
}

fn load_track(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["path", "demo"])?;
    let path = opt_str(&args, "path")?;
    let demo = match args.get("demo") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(ToolError::new("'demo' must be true or false.")),
    };
    match (path, demo) {
        (Some(_), true) => Err(ToolError::new("Give either 'path' or 'demo: true', not both.")),
        (None, false) => Err(ToolError::new(
            "Nothing to load: give 'path' (an audio file inside the workspace folder) or 'demo: true'.",
        )),
        (None, true) => {
            server.service.load_demo_track().map_err(|e| service_error(e, None))?;
            state_value(server, vec![])
        }
        (Some(p), false) => {
            let resolved = server.workspace.resolve_read(&p).map_err(|e| service_error(e, Some("path")))?;
            let name = file_name_of(&p).unwrap_or_else(|| p.clone());
            if !resolved.is_file() {
                return Err(ToolError::new(format!("No audio file found at '{p}' inside the workspace folder.")));
            }
            let loaded = catch_unwind(AssertUnwindSafe(|| server.service.load_audio_track(&resolved)));
            match loaded {
                Ok(Ok(_)) => state_value(server, vec![]),
                Ok(Err(e)) => Err(load_error(e, &name, "path")),
                Err(_) => {
                    eprintln!("riffstation-mcp: decoder panicked on {name}");
                    Err(ToolError::new(decode_message(&name)))
                }
            }
        }
    }
}

fn get_state(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    state_value(server, vec![])
}

fn save_session(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["path"])?;
    let p = req_str(&args, "path")?;
    server.service.with_session(|_| ()).map_err(|e| service_error(e, None))?;
    let resolved = server.workspace.resolve_write(&p).map_err(|e| match e {
        ServiceError::Io(_) => ToolError::new(format!(
            "Could not create the folder for '{p}'. Check the path is inside the workspace folder and no file is in the way."
        )),
        other => service_error(other, Some("path")),
    })?;
    let existed = resolved.exists();
    let file = file_name_of(&p).unwrap_or_else(|| p.clone());
    server
        .service
        .save_session(&resolved, "guitar", false, false)
        .map_err(|e| match e {
            ServiceError::Io(_) => ToolError::new(format!(
                "Could not write the session file '{file}'. Check that the name is not an existing folder and that the workspace folder is writable."
            )),
            other => service_error(other, Some("path")),
        })?;
    Ok(json!({
        "saved": true,
        "file": file,
        "overwrote_existing": existed,
        "notes": if existed { vec![format!("An existing file named {file} was overwritten.")] } else { vec![] },
    }))
}

fn open_session(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["path"])?;
    let p = req_str(&args, "path")?;
    let resolved = server.workspace.resolve_read(&p).map_err(|e| service_error(e, Some("path")))?;
    let name = file_name_of(&p).unwrap_or_else(|| p.clone());
    if !resolved.is_file() {
        return Err(ToolError::new(format!("No session file found at '{p}' inside the workspace folder.")));
    }
    // A session file names the audio it was made from. Hold that path to the same
    // workspace rules, so a crafted session cannot make the server read elsewhere.
    let file = load_session_file(&resolved)
        .map_err(|_| ToolError::new(format!("'{name}' is not a valid Riffstation session file.")))?;
    let mut audio_resolved = None;
    if let (false, Some(audio)) = (file.is_demo, file.audio_path.as_deref()) {
        let r = server.workspace.resolve_read(audio).map_err(|_| {
            ToolError::new(format!(
                "The session '{name}' refers to an audio file outside the workspace folder, so it was not opened. \
Copy the audio into the workspace folder and save the session again from there."
            ))
        })?;
        if !r.is_file() {
            return Err(ToolError::new(format!(
                "The audio file for session '{name}' was not found inside the workspace folder."
            )));
        }
        audio_resolved = Some(r);
    }
    let opened = catch_unwind(AssertUnwindSafe(|| match &audio_resolved {
        Some(a) => server.service.open_session_with_audio(&resolved, a),
        None => server.service.open_session(&resolved),
    }));
    match opened {
        Ok(Ok(_)) => state_value(server, vec![]),
        Ok(Err(ServiceError::Audio(_))) => Err(ToolError::new(format!(
            "The audio for session '{name}' could not be decoded ({DECODE_HELP})."
        ))),
        Ok(Err(ServiceError::Io(_))) => Err(ToolError::new(format!(
            "The session file '{name}' could not be read."
        ))),
        Ok(Err(e)) => Err(service_error(e, Some("path"))),
        Err(_) => Err(ToolError::new(format!("The session '{name}' could not be opened."))),
    }
}

fn list_recent(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    let recent: Vec<Value> = server
        .service
        .recent_sessions()
        .into_iter()
        .map(|e| {
            json!({
                "title": e.title,
                "session_file": e.session_path.as_deref().and_then(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned())),
                "audio_file": e.audio_path.as_deref().and_then(file_name_of),
                "is_demo": e.is_demo,
                "bpm": e.bpm,
                "key": e.key_label,
                "updated_at": e.updated_at,
            })
        })
        .collect();
    Ok(json!({ "recent": recent }))
}
