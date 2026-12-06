//! Analysis tools: get_chords, get_beats, get_key_and_tuning, edit_chord,
//! set_beat_grid, set_chord_engine.

use super::{check_keys, format_pitch_class, opt_number, opt_str, opt_whole, req_str, service_error};
use crate::server::{McpServer, ToolDef, ToolError};
use riffstation_core::error::ServiceError;
use riffstation_core::models::{
    parse_pitch_class, transpose_pitch_class, ChordEngineMode, ChordEvent, ChordQuality,
};
use serde_json::{json, Value};

const QUALITIES: &str = "maj, min, dom7, maj7, min7, power5, sus2, sus4, dim, aug, no_chord";

pub fn register(server: &mut McpServer) {
    server.register(ToolDef {
        name: "get_chords",
        description: "List the detected chords in time order. Each has index (use it with edit_chord), start_sec, end_sec \
(seconds from the start of the track), name, root, quality and bass (only when the chord has a different bass note). Names and \
roots are as they sound after the current pitch shift (set_pitch semitones), not at the original pitch; transposed_semitones \
says how far. Capo and chord-simplification display settings are not applied. Also reports chord_engine (fast_dsp or \
ai_btc: the detector actually used) and notes in plain English, for example when the built-in detector ran although AI was \
allowed. Errors if no track is loaded.",
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        handler: get_chords,
    });
    server.register(ToolDef {
        name: "get_beats",
        description: "Report the beat grid: bpm (the grid's tempo), detected_bpm, time_signature_beats (beats per bar), \
downbeat_phase, beat_offset_ms (milliseconds), beat_count, beat_times_sec and downbeat_times_sec (seconds from the start \
of the track, at original speed, unaffected by set_tempo). Errors if no track is loaded.",
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        handler: get_beats,
    });
    server.register(ToolDef {
        name: "get_key_and_tuning",
        description: "Report the detected key (key such as 'Am', root, mode major or minor, confidence 0 to 1) and the \
tuning offset of the recording in cents (tuning_offset_cents, 100 cents is one semitone; positive means sharp of A440). \
key is the original; sounding_key is the key after the current pitch shift. Errors if no track is loaded.",
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        handler: get_key_and_tuning,
    });
    server.register(ToolDef {
        name: "edit_chord",
        description: "Correct one chord. 'index' is the position in get_chords (0 is the first chord). 'root' and optional \
'bass' are note names (C, C#, Db, ...) and 'quality' is one of maj, min, dom7, maj7, min7, power5, sus2, sus4, dim, aug, \
no_chord. Give them as get_chords reports them (after the current pitch shift). Omit 'bass' for no slash bass. The chord is \
marked as edited and kept when the beat grid or chord engine is re-run. Errors if no track is loaded, the index does not \
exist, or a name is not recognised.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "index": {"type": "integer", "minimum": 0, "description": "Position of the chord in the get_chords list, starting at 0."},
                "root": {"type": "string", "description": "Root note name: C, C#, Db, D, ... (sharps or flats)."},
                "quality": {"type": "string", "enum": ["maj", "min", "dom7", "maj7", "min7", "power5", "sus2", "sus4", "dim", "aug", "no_chord"], "description": "Chord quality."},
                "bass": {"type": "string", "description": "Optional bass note name for a slash chord, for example E in C/E."}
            },
            "required": ["index", "root", "quality"],
            "additionalProperties": false
        }),
        handler: edit_chord,
    });
    server.register(ToolDef {
        name: "set_beat_grid",
        description: "Change the beat grid and re-detect chords against it (this can take a few seconds). 'bpm' is 35 to 280 \
beats per minute; 'time_sig_beats' is beats per bar, 2 to 12; 'downbeat_phase' is which beat starts the bar, 0 up to \
time_sig_beats minus 1; 'beat_offset_ms' shifts the whole grid in milliseconds. Give at least one; a value you leave out \
keeps its current setting. Manual chord edits are kept. Invalid values are refused and nothing changes. A downbeat_phase \
you leave out that no longer fits a new time_sig_beats wraps to fit it. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "bpm": {"type": "number", "minimum": 35, "maximum": 280, "description": "Grid tempo in beats per minute, 35 to 280."},
                "time_sig_beats": {"type": "integer", "minimum": 2, "maximum": 12, "description": "Beats per bar, 2 to 12."},
                "downbeat_phase": {"type": "integer", "minimum": 0, "maximum": 11, "description": "Which beat starts the bar: 0 up to time_sig_beats minus 1."},
                "beat_offset_ms": {"type": "number", "description": "Shift the whole grid by this many milliseconds (positive is later)."}
            },
            "additionalProperties": false
        }),
        handler: set_beat_grid,
    });
    server.register(ToolDef {
        name: "set_chord_engine",
        description: "Choose the chord detector and re-detect chords (can take a few seconds). 'fast_dsp' is the built-in \
detector. 'ai_btc' is the AI detector: it is refused unless AI is allowed for this server (the environment variable \
RIFFSTATION_ALLOW_MODEL_DOWNLOAD was set when it started) and the AI model is already installed and passes its integrity \
check. This tool never downloads a model. Manual chord edits are kept. The result reports the chord_engine actually used, \
chord_count and key. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "mode": {"type": "string", "enum": ["fast_dsp", "ai_btc"], "description": "fast_dsp for the built-in detector, ai_btc for the AI detector (needs AI allowed and the model installed)."}
            },
            "required": ["mode"],
            "additionalProperties": false
        }),
        handler: set_chord_engine,
    });
}

use riffstation_core::models::chord_display_name as chord_name;

fn quality_name(q: ChordQuality) -> Value {
    serde_json::to_value(q).unwrap_or(Value::Null)
}

fn chord_json(index: usize, c: &ChordEvent, semis: i32) -> Value {
    let mut v = json!({
        "index": index,
        "start_sec": c.start_sec,
        "end_sec": c.end_sec,
        "name": chord_name(c.root, c.quality, c.bass, semis),
        "root": format_pitch_class(transpose_pitch_class(c.root, semis), false),
        "quality": quality_name(c.quality),
        "user_edited": c.user_edited,
    });
    if let Some(b) = c.bass {
        v["bass"] = json!(format_pitch_class(transpose_pitch_class(b, semis), false));
    }
    v
}

/// Plain-English note when AI chords were the preferred engine but the built-in detector ran.
fn engine_notes(server: &McpServer, used: ChordEngineMode) -> Vec<String> {
    let svc = &server.service;
    super::ai_fallback_note(svc.preferred_chord_engine(), used, svc.ai_model_status().installed)
        .into_iter()
        .collect()
}

fn get_chords(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    let (engine, semis, chords) = server
        .service
        .with_session(|s| {
            (
                s.analysis.chord_engine,
                s.jam_params.pitch_semitones,
                s.analysis.chords.iter().enumerate().map(|(i, c)| chord_json(i, c, s.jam_params.pitch_semitones)).collect::<Vec<_>>(),
            )
        })
        .map_err(|e| service_error(e, None))?;
    Ok(json!({
        "chord_engine": engine,
        "transposed_semitones": semis,
        "count": chords.len(),
        "chords": chords,
        "notes": engine_notes(server, engine),
    }))
}

fn get_beats(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    server
        .service
        .with_session(|s| {
            let a = &s.analysis;
            let beats: Vec<f64> = a.beats.iter().map(|b| b.time_sec).collect();
            let downs: Vec<f64> = a.beats.iter().filter(|b| b.is_downbeat).map(|b| b.time_sec).collect();
            json!({
                "bpm": a.active_bpm,
                "detected_bpm": a.detected_bpm,
                "time_signature_beats": a.time_sig_beats,
                "downbeat_phase": a.downbeat_phase,
                "beat_offset_ms": a.beat_offset_ms,
                "beat_count": beats.len(),
                "beat_times_sec": beats,
                "downbeat_times_sec": downs,
            })
        })
        .map_err(|e| service_error(e, None))
}

fn key_label(root: u8, minor: bool) -> String {
    format!("{}{}", format_pitch_class(root, false), if minor { "m" } else { "" })
}

fn get_key_and_tuning(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    server
        .service
        .with_session(|s| {
            let a = &s.analysis;
            let sounding = transpose_pitch_class(a.key.root, s.jam_params.pitch_semitones);
            json!({
                "key": key_label(a.key.root, a.key.is_minor),
                "root": format_pitch_class(a.key.root, false),
                "mode": if a.key.is_minor { "minor" } else { "major" },
                "confidence": a.key.confidence,
                "sounding_key": key_label(sounding, a.key.is_minor),
                "pitch_shift_semitones": s.jam_params.pitch_semitones,
                "tuning_offset_cents": a.detected_tuning_cents,
            })
        })
        .map_err(|e| service_error(e, None))
}

fn parse_note(args: &Value, name: &str, required: bool) -> Result<Option<u8>, ToolError> {
    let raw = if required { Some(req_str(args, name)?) } else { opt_str(args, name)? };
    match raw {
        None => Ok(None),
        Some(r) => parse_pitch_class(&r).map(Some).ok_or_else(|| {
            ToolError::new(format!(
                "'{name}' value '{r}' is not a note name. Use C, C#, Db, D, D#, Eb, E, F, F#, Gb, G, G#, Ab, A, A#, Bb or B."
            ))
        }),
    }
}

fn edit_chord(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["index", "root", "quality", "bass"])?;
    let index = opt_whole(&args, "index", "position in the get_chords list, starting at 0")?
        .ok_or_else(|| ToolError::new("Missing required argument 'index' (a whole number, the position in get_chords)."))?;
    let root = match parse_note(&args, "root", true)? {
        Some(r) => r,
        None => return Err(ToolError::new("Missing required argument 'root' (a note name such as C or F#).")),
    };
    let bass = parse_note(&args, "bass", false)?;
    let quality_text = req_str(&args, "quality")?;
    let quality: ChordQuality = serde_json::from_value(Value::String(quality_text.clone()))
        .map_err(|_| ToolError::new(format!("Unknown quality '{quality_text}'. Use one of: {QUALITIES}.")))?;

    let (count, id, semis) = server
        .service
        .with_session(|s| {
            let id = usize::try_from(index).ok().and_then(|i| s.analysis.chords.get(i)).map(|c| c.id);
            (s.analysis.chords.len(), id, s.jam_params.pitch_semitones)
        })
        .map_err(|e| service_error(e, None))?;
    let Some(id) = id else {
        return Err(ToolError::new(if index < 0 {
            "'index' must be 0 or more (the position in get_chords).".to_string()
        } else {
            format!("'index' {index} is out of range: this track has {count} chords, so use 0 to {}.", count.saturating_sub(1))
        }));
    };
    // The agent works in the frame get_chords reports (after the pitch shift); the
    // stored chord is at the original pitch.
    let back = |pc: u8| transpose_pitch_class(pc, -semis);
    server
        .service
        .edit_chord_event(id, back(root), quality, bass.map(back))
        .map_err(|e| service_error(e, None))?;
    let chord = server
        .service
        .with_session(|s| chord_json(index as usize, &s.analysis.chords[index as usize], s.jam_params.pitch_semitones))
        .map_err(|e| service_error(e, None))?;
    Ok(json!({ "chord": chord }))
}

fn u8_arg(v: Option<i64>, name: &str, what: &str) -> Result<Option<u8>, ToolError> {
    match v {
        None => Ok(None),
        Some(n) => u8::try_from(n)
            .map(Some)
            .map_err(|_| ToolError::new(format!("'{name}' {n} is out of range: it must be {what}."))),
    }
}

fn set_beat_grid(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["bpm", "time_sig_beats", "downbeat_phase", "beat_offset_ms"])?;
    let bpm = opt_number(&args, "bpm", "beats per minute, 35 to 280")?;
    let ts = u8_arg(opt_whole(&args, "time_sig_beats", "beats per bar, 2 to 12")?, "time_sig_beats", "beats per bar, 2 to 12")?;
    let phase = u8_arg(
        opt_whole(&args, "downbeat_phase", "0 up to time_sig_beats minus 1")?,
        "downbeat_phase",
        "0 up to time_sig_beats minus 1",
    )?;
    let offset = opt_number(&args, "beat_offset_ms", "milliseconds")?;
    if bpm.is_none() && ts.is_none() && phase.is_none() && offset.is_none() {
        return Err(ToolError::new("Give at least one of bpm, time_sig_beats, downbeat_phase or beat_offset_ms."));
    }
    let (cur_bpm, cur_ts, cur_phase, cur_offset) = server
        .service
        .with_session(|s| {
            let a = &s.analysis;
            (a.active_bpm, a.time_sig_beats, a.downbeat_phase, a.beat_offset_ms)
        })
        .map_err(|e| service_error(e, None))?;
    // Only an explicit phase is refused. A stored phase that no longer fits a new bar length still wraps in Service.
    let bar_beats = ts.unwrap_or(cur_ts);
    if let Some(p) = phase.filter(|&p| p >= bar_beats) {
        return Err(ToolError::new(format!(
            "'downbeat_phase' {p} is out of range: in a {bar_beats}-beat bar it must be 0 up to {}.",
            bar_beats.saturating_sub(1)
        )));
    }
    let a = server
        .service
        .update_beat_grid(
            bpm.unwrap_or(cur_bpm),
            ts.unwrap_or(cur_ts),
            phase.unwrap_or(cur_phase),
            offset.map(|o| o as f32).unwrap_or(cur_offset),
        )
        .map_err(|e| service_error(e, None))?;
    Ok(json!({
        "bpm": a.active_bpm,
        "time_signature_beats": a.time_sig_beats,
        "downbeat_phase": a.downbeat_phase,
        "beat_offset_ms": a.beat_offset_ms,
        "beat_count": a.beats.len(),
        "chord_count": a.chords.len(),
        "chord_engine": a.chord_engine,
    }))
}

fn set_chord_engine(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["mode"])?;
    let mode_text = req_str(&args, "mode")?;
    let mode = match mode_text.as_str() {
        "fast_dsp" => ChordEngineMode::FastDsp,
        "ai_btc" => ChordEngineMode::AiBtc,
        other => {
            return Err(ToolError::new(format!("Unknown mode '{other}'. Use fast_dsp (built-in detector) or ai_btc (AI detector).")))
        }
    };
    server.service.with_session(|_| ()).map_err(|e| service_error(e, None))?;
    if mode == ChordEngineMode::AiBtc {
        if !server.service.ai_allowed() {
            return Err(ToolError::new(
                "ai_btc is not available: AI features are off for this server (set RIFFSTATION_ALLOW_MODEL_DOWNLOAD in the environment that starts it to allow them). Use fast_dsp.",
            ));
        }
        if !server.service.ai_model_status().installed {
            return Err(ToolError::new(
                "ai_btc is not available: the AI chord model is not installed on this server, or it failed its integrity check. This server \
never downloads models and no tool can install one. AI chords need a user to place a copy of the model at \
.riffstation-data/models/btc_chords.onnx inside the workspace, outside the agent, and to start the server with \
RIFFSTATION_ALLOW_MODEL_DOWNLOAD=1. fast_dsp is still available.",
            ));
        }
    }
    let a = server.service.set_chord_engine(mode).map_err(|e| match e {
        ServiceError::AiDisabled => ToolError::new(
            "ai_btc is not available: AI features are off for this server. Use fast_dsp.",
        ),
        other => service_error(other, None),
    })?;
    let mut notes = engine_notes(server, a.chord_engine);
    if mode == ChordEngineMode::AiBtc && a.chord_engine == ChordEngineMode::FastDsp && notes.is_empty() {
        notes.push("AI chord detection failed on this track, so the built-in chord detector (fast_dsp) was used instead.".to_string());
    }
    Ok(json!({
        "chord_engine": a.chord_engine,
        "requested": mode,
        "chord_count": a.chords.len(),
        "key": key_label(a.key.root, a.key.is_minor),
        "notes": notes,
    }))
}
