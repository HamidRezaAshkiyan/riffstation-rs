//! Jam Master tools: set_tempo, set_pitch, set_isolate, set_metronome, reset_jam.
//! All are adapters over `Service::update_jam_params`, which range-checks every field
//! before applying any, so a rejected call changes nothing.

use super::{check_keys, jam_value, opt_bool, opt_number, opt_whole, service_error, update_jam};
use crate::server::{McpServer, ToolDef, ToolError};
use riffstation_core::models::{IsolateMode, JamMasterParams};
use serde_json::{json, Value};

pub fn register(server: &mut McpServer) {
    server.register(ToolDef {
        name: "set_tempo",
        description: "Change playback speed without changing pitch. Give exactly one of 'ratio' or 'bpm'. \
'ratio' is a multiple of the original speed from 0.25 to 2.0 (25 to 200 percent): 0.5 is half speed, 1.0 is original. \
'bpm' is a target tempo in beats per minute; it is converted to a ratio using the loaded track's tempo (the bpm that \
get_state reports), so the allowed bpm range is 0.25 times to 2.0 times that tempo. Values outside the range are refused \
and nothing changes. The result reports tempo_ratio, tempo_percent, the effective bpm and original_bpm. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "ratio": {"type": "number", "minimum": 0.25, "maximum": 2.0, "description": "Speed as a multiple of the original, 0.25 to 2.0 (25 to 200 percent). 1.0 is original speed."},
                "bpm": {"type": "number", "description": "Target tempo in beats per minute. Converted to ratio = bpm / track bpm, then held to the same 0.25 to 2.0 range."}
            },
            "additionalProperties": false
        }),
        handler: set_tempo,
    });
    server.register(ToolDef {
        name: "set_pitch",
        description: "Transpose the playback. 'semitones' is a whole number from -12 to 12; 'fine_cents' is fine tuning from \
-100 to 100 cents (100 cents is one semitone). Give at least one; a value you leave out keeps its current setting. \
Chord names reported by get_chords follow the semitone shift. Out-of-range or non-numeric values are refused and nothing \
changes. The result reports semitones and fine_cents. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "semitones": {"type": "integer", "minimum": -12, "maximum": 12, "description": "Whole semitones to shift, -12 to 12. 0 is original pitch."},
                "fine_cents": {"type": "number", "minimum": -100, "maximum": 100, "description": "Fine tuning in cents, -100 to 100 (100 cents is one semitone)."}
            },
            "additionalProperties": false
        }),
        handler: set_pitch,
    });
    server.register(ToolDef {
        name: "set_isolate",
        description: "Isolate or mute a region of the stereo field (for example the guitar panned left) using the Jam Master \
isolate filter. 'enabled' turns it on or off; 'mode' is isolate (keep only the region), mute (remove the region) or bypass \
(off). enabled:false is the same as mode bypass; enabled:true without a mode uses the current mode, or isolate if it was off. \
'pan' -1 (hard left) to 1 (hard right); 'width' 0.05 to 1; 'separation' 0 to 1; 'low_cut_hz' 20 to 1200 Hz; 'high_cut_hz' \
500 to 16000 Hz. Give at least one argument; only the ones you give change. If any value is out of range nothing is applied. \
The result reports the isolate settings. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "enabled": {"type": "boolean", "description": "true to turn the isolate filter on, false to bypass it."},
                "mode": {"type": "string", "enum": ["isolate", "mute", "bypass"], "description": "isolate keeps only the chosen region, mute removes it, bypass turns the filter off."},
                "pan": {"type": "number", "minimum": -1, "maximum": 1, "description": "Centre of the region: -1 hard left, 0 centre, 1 hard right."},
                "width": {"type": "number", "minimum": 0.05, "maximum": 1, "description": "Width of the region: 0.05 narrow to 1 wide."},
                "separation": {"type": "number", "minimum": 0, "maximum": 1, "description": "Strength of the effect: 0 none to 1 full (0.88 is the default)."},
                "low_cut_hz": {"type": "number", "minimum": 20, "maximum": 1200, "description": "High-pass cutoff of the region in Hz, 20 to 1200."},
                "high_cut_hz": {"type": "number", "minimum": 500, "maximum": 16000, "description": "Low-pass cutoff of the region in Hz, 500 to 16000."}
            },
            "additionalProperties": false
        }),
        handler: set_isolate,
    });
    server.register(ToolDef {
        name: "set_metronome",
        description: "Control the beat-locked metronome click. 'enabled' turns it on or off; 'level' is the click volume from 0 \
to 1; 'subdivision' is 1 (quarter notes) or 2 (eighth notes). Give at least one; only the ones you give change. Out-of-range \
values are refused and nothing changes. The result reports metronome {enabled, level, subdivision}. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "enabled": {"type": "boolean", "description": "true to play the click, false to silence it."},
                "level": {"type": "number", "minimum": 0, "maximum": 1, "description": "Click volume, 0 (silent) to 1 (full). Default 0.55."},
                "subdivision": {"type": "integer", "minimum": 1, "maximum": 2, "description": "1 for quarter-note clicks, 2 for eighth-note clicks."}
            },
            "additionalProperties": false
        }),
        handler: set_metronome,
    });
    server.register(ToolDef {
        name: "reset_jam",
        description: "Restore every Jam Master setting to its default: tempo 100 percent, pitch and fine tune 0, isolate off, \
metronome off, capo off, master volume and speed trainer defaults. The practice loop (set_loop), snap-to-beat setting, beat \
grid and chords are not touched. Errors if no track is loaded.",
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        handler: reset_jam,
    });
}

fn set_tempo(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["ratio", "bpm"])?;
    let ratio = opt_number(&args, "ratio", "a multiple of the original speed, 0.25 to 2.0")?;
    let bpm = opt_number(&args, "bpm", "beats per minute")?;
    if ratio.is_some() == bpm.is_some() {
        return Err(ToolError::new(
            "Give exactly one of 'ratio' (0.25 to 2.0, a multiple of the original speed) or 'bpm' (a target tempo), not both and not neither.",
        ));
    }
    let base = server.service.with_session(|s| s.analysis.active_bpm).map_err(|e| service_error(e, None))?;
    let r = ratio.unwrap_or_else(|| bpm.unwrap_or(f64::NAN) / base);
    match update_jam(server, |p| {
        p.tempo_ratio = r as f32;
        Ok(())
    }) {
        Ok((p, track_bpm)) => Ok(jam_value(&p, track_bpm)),
        Err(e) if bpm.is_some() => Err(ToolError::new(format!(
            "{} For bpm, this track's tempo is {:.1}, so the allowed range here is {:.1} to {:.1} bpm.",
            e.message,
            base,
            base * 0.25,
            base * 2.0
        ))),
        Err(e) => Err(e),
    }
}

fn i32_saturating(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

fn set_pitch(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["semitones", "fine_cents"])?;
    let semis = opt_whole(&args, "semitones", "whole semitones, -12 to 12")?;
    let cents = opt_number(&args, "fine_cents", "cents, -100 to 100")?;
    if semis.is_none() && cents.is_none() {
        return Err(ToolError::new("Give at least one of 'semitones' (-12 to 12) or 'fine_cents' (-100 to 100)."));
    }
    let (p, bpm) = update_jam(server, |p| {
        if let Some(s) = semis {
            p.pitch_semitones = i32_saturating(s);
        }
        if let Some(c) = cents {
            p.fine_tune_cents = c as f32;
        }
        Ok(())
    })?;
    let j = jam_value(&p, bpm);
    Ok(json!({ "semitones": j["semitones"], "fine_cents": j["fine_cents"], "jam": j }))
}

fn set_isolate(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["enabled", "mode", "pan", "width", "separation", "low_cut_hz", "high_cut_hz"])?;
    let enabled = opt_bool(&args, "enabled")?;
    let mode = match args.get("mode") {
        None | Some(Value::Null) => None,
        Some(Value::String(m)) => Some(match m.as_str() {
            "isolate" => IsolateMode::Isolate,
            "mute" => IsolateMode::Mute,
            "bypass" => IsolateMode::Bypass,
            other => {
                return Err(ToolError::new(format!(
                    "Unknown mode '{other}'. Use isolate (keep the region), mute (remove it) or bypass (off)."
                )))
            }
        }),
        Some(_) => return Err(ToolError::new("'mode' must be a string: isolate, mute or bypass.")),
    };
    let pan = opt_number(&args, "pan", "-1 hard left to 1 hard right")?;
    let width = opt_number(&args, "width", "0.05 to 1")?;
    let separation = opt_number(&args, "separation", "0 to 1")?;
    let low = opt_number(&args, "low_cut_hz", "Hz, 20 to 1200")?;
    let high = opt_number(&args, "high_cut_hz", "Hz, 500 to 16000")?;
    if enabled.is_none() && mode.is_none() && pan.is_none() && width.is_none() && separation.is_none() && low.is_none() && high.is_none() {
        return Err(ToolError::new(
            "Give at least one of enabled, mode, pan, width, separation, low_cut_hz or high_cut_hz.",
        ));
    }
    if enabled == Some(false) && matches!(mode, Some(IsolateMode::Isolate) | Some(IsolateMode::Mute)) {
        return Err(ToolError::new(
            "'enabled: false' and a mode of isolate or mute contradict each other. Use enabled:false alone (or mode bypass) to turn it off.",
        ));
    }
    if enabled == Some(true) && mode == Some(IsolateMode::Bypass) {
        return Err(ToolError::new(
            "'enabled: true' and mode bypass contradict each other. Pick isolate or mute, or drop 'mode'.",
        ));
    }
    let (p, bpm) = update_jam(server, |p| {
        let iso = &mut p.isolate;
        iso.mode = match (enabled, mode) {
            (_, Some(m)) => m,
            (Some(false), None) => IsolateMode::Bypass,
            (Some(true), None) if iso.mode == IsolateMode::Bypass => IsolateMode::Isolate,
            _ => iso.mode,
        };
        if let Some(v) = pan {
            iso.pan_position = v as f32;
        }
        if let Some(v) = width {
            iso.width = v as f32;
        }
        if let Some(v) = separation {
            iso.separation = v as f32;
        }
        if let Some(v) = low {
            iso.low_hz = v as f32;
        }
        if let Some(v) = high {
            iso.high_hz = v as f32;
        }
        Ok(())
    })?;
    let j = jam_value(&p, bpm);
    Ok(json!({ "isolate": j["isolate"] }))
}

fn set_metronome(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["enabled", "level", "subdivision"])?;
    let enabled = opt_bool(&args, "enabled")?;
    let level = opt_number(&args, "level", "0 to 1")?;
    let sub = opt_whole(&args, "subdivision", "1 or 2")?;
    if enabled.is_none() && level.is_none() && sub.is_none() {
        return Err(ToolError::new("Give at least one of enabled, level or subdivision."));
    }
    let (p, bpm) = update_jam(server, |p| {
        if let Some(e) = enabled {
            p.metronome_enabled = e;
        }
        if let Some(l) = level {
            p.metronome_volume = l as f32;
        }
        if let Some(s) = sub {
            p.metronome_subdivision = u8::try_from(s).unwrap_or(u8::MAX);
        }
        Ok(())
    })?;
    Ok(json!({ "metronome": jam_value(&p, bpm)["metronome"] }))
}

fn reset_jam(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    let (p, bpm) = update_jam(server, |p| {
        // Same as the desktop app's reset: defaults, except the loop and snap-to-beat stay.
        let d = JamMasterParams::default();
        *p = JamMasterParams {
            loop_enabled: p.loop_enabled,
            loop_start_sec: p.loop_start_sec,
            loop_end_sec: p.loop_end_sec,
            snap_to_beat: p.snap_to_beat,
            ..d
        };
        Ok(())
    })?;
    Ok(json!({ "reset": true, "jam": jam_value(&p, bpm) }))
}
