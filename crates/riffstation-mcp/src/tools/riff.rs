//! Riff Builder and saved-loop tools: set_riff_slices, get_riff_preview, set_saved_loops.
//! Adapters over `Service::update_riff_slices` and `Service::update_saved_loops`. The whole
//! array is validated here first and applied once, so a rejected call changes nothing.

use super::{check_keys, opt_str, opt_whole, req_number, service_error};
use crate::server::{McpServer, ToolDef, ToolError};
use riffstation_core::models::{RiffSlice, SavedLoop};
use riffstation_core::service::MAX_SAVED_LOOPS;
use serde_json::{json, Value};

// Agent-facing limits. They are enforced here, not in `Service`, on purpose: the desktop app
// must keep working exactly as before (any slice name, loops that run to the end of the song,
// very long arrangements), while an agent gets strict, readable errors instead of silent
// clamping. Beyond-duration slices and loops are REJECTED here; the core clamps them.
const MAX_RIFF_SLICES: usize = 128;
const MAX_RIFF_DURATION_SEC: f64 = 1800.0;
const MIN_SLICE_LENGTH_SEC: f64 = 0.05;
const MAX_NAME_CHARS: usize = 80;
const END_TOLERANCE_SEC: f64 = 0.01;

/// The desktop app's slice and loop colours, cycled by position or slot.
const COLORS: [&str; 6] = ["#10b981", "#06b6d4", "#f59e0b", "#8b5cf6", "#ec4899", "#3b82f6"];

pub fn register(server: &mut McpServer) {
    server.register(ToolDef {
        name: "set_riff_slices",
        description: "Replace the Riff Builder arrangement: an ordered list of slices of the loaded song that are played back to \
back (with short crossfades) as a custom backing track. All times are in seconds from the start of the track. Each slice needs \
start_sec (0 or more, before the end of the track) and end_sec (greater than start_sec by at least 0.05, and no later than the \
track length; get_state reports duration_sec). Optional per slice: name (1 to 80 characters, default 'Slice N'), repeats (whole \
number 1 to 32, default 1: how many times the slice is played in a row) and semitone_offset (whole number -12 to 12, default 0: \
transposes just that slice). Give at most 128 slices and no more than 1800 seconds in total (slice length times repeats). The \
whole list replaces the current arrangement; an empty list clears it. If any slice is invalid nothing is changed and the error \
names the slice, for example slices[1]. The result reports slice_count, the assembled duration_sec and the slices. Use \
get_riff_preview to read it back and export_audio with target riff to render it. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "slices": {
                    "type": "array",
                    "maxItems": MAX_RIFF_SLICES,
                    "description": "The full arrangement, in playing order. Replaces any existing slices; [] clears it.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string", "minLength": 1, "maxLength": 80, "description": "Label for the slice. Default 'Slice N'."},
                            "start_sec": {"type": "number", "minimum": 0, "description": "Slice start in seconds from the start of the track."},
                            "end_sec": {"type": "number", "description": "Slice end in seconds from the start of the track. At least 0.05 after start_sec and not beyond the track length."},
                            "repeats": {"type": "integer", "minimum": 1, "maximum": 32, "description": "Times the slice is played in a row, 1 to 32. Default 1."},
                            "semitone_offset": {"type": "integer", "minimum": -12, "maximum": 12, "description": "Transpose this slice by whole semitones, -12 to 12. Default 0."}
                        },
                        "required": ["start_sec", "end_sec"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["slices"],
            "additionalProperties": false
        }),
        handler: set_riff_slices,
    });
    server.register(ToolDef {
        name: "get_riff_preview",
        description: "Report the assembled Riff Builder arrangement: slice_count, the total duration_sec (in seconds, including \
repeats and crossfades), beat_count and chord_count of the assembled track, and the slices in playing order, each with index, id, \
name, start_sec, end_sec and length_sec (seconds in the source song), start_bar and end_bar (1-based song bars), repeats and \
semitone_offset. The Riff Builder has a single ordered list of slices, not banks or steps. When no slices are set, slice_count \
and duration_sec are 0 and notes explains how to add some with set_riff_slices. The demo song starts with two example slices. \
Errors if no track is loaded.",
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        handler: get_riff_preview,
    });
    server.register(ToolDef {
        name: "set_saved_loops",
        description: "Replace the saved loop slots (the numbered loop buttons #1 to #4 in the app). The app has four slots, so give \
at most 4 loops with slot 1 to 4, each slot at most once. Each loop needs slot (whole number 1 to 4), start_sec (0 or more) and \
end_sec (greater than start_sec and no later than the track length), in seconds from the start of the track. Optional: name \
(1 to 80 characters, default 'Loop N'). The whole list replaces the saved loops; slots you leave out are cleared and an empty \
list clears all of them. Saving a slot does not change the active loop (use set_loop for that). If any loop is invalid nothing \
is changed. The result reports loop_count and the loops. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "loops": {
                    "type": "array",
                    "maxItems": MAX_SAVED_LOOPS,
                    "description": "The full set of saved loops. Replaces the existing ones; [] clears them all.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "slot": {"type": "integer", "minimum": 1, "maximum": MAX_SAVED_LOOPS, "description": "Slot number, 1 to 4. Each slot may appear once."},
                            "name": {"type": "string", "minLength": 1, "maxLength": 80, "description": "Label for the loop. Default 'Loop N'."},
                            "start_sec": {"type": "number", "minimum": 0, "description": "Loop start in seconds from the start of the track."},
                            "end_sec": {"type": "number", "description": "Loop end in seconds from the start of the track. After start_sec and not beyond the track length."}
                        },
                        "required": ["slot", "start_sec", "end_sec"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["loops"],
            "additionalProperties": false
        }),
        handler: set_saved_loops,
    });
}

/// Prefixes an item-level error with the item's position, for example `slices[1]: ...`.
fn at(prefix: &str, e: ToolError) -> ToolError {
    ToolError::new(format!("{prefix}: {}", e.message))
}

fn items<'a>(args: &'a Value, key: &str) -> Result<&'a Vec<Value>, ToolError> {
    match args.get(key) {
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(ToolError::new(format!("'{key}' must be a list of objects."))),
        None => Err(ToolError::new(format!("Missing required argument '{key}' (a list; use [] to clear)."))),
    }
}

fn check_name(p: &str, name: &str) -> Result<(), ToolError> {
    let n = name.chars().count();
    if name.trim().is_empty() || n > MAX_NAME_CHARS {
        return Err(ToolError::new(format!("{p}.name must be 1 to {MAX_NAME_CHARS} characters (got {n} characters).")));
    }
    Ok(())
}

/// Strict range check for an agent-supplied span: inside the track, end after start.
fn check_span(p: &str, start: f64, end: f64, duration: f64, min_len: f64) -> Result<(), ToolError> {
    if !(start >= 0.0 && start < duration) {
        return Err(ToolError::new(format!(
            "{p}.start_sec must be between 0 and the track length of {duration:.3} seconds (got {start})."
        )));
    }
    if end > duration + END_TOLERANCE_SEC {
        return Err(ToolError::new(format!(
            "{p}.end_sec must be at most the track length of {duration:.3} seconds (got {end})."
        )));
    }
    if end <= start || end < start + min_len {
        return Err(ToolError::new(format!(
            "{p}.end_sec must be greater than start_sec by at least {} seconds (got start {start}, end {end}).",
            if min_len > 0.0 { min_len } else { 0.0 }
        )));
    }
    Ok(())
}

fn saturate_u32(v: i64) -> u32 {
    u32::try_from(v).unwrap_or(if v < 0 { 0 } else { u32::MAX })
}

fn saturate_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

fn saturate_u8(v: i64) -> u8 {
    u8::try_from(v).unwrap_or(if v < 0 { 0 } else { u8::MAX })
}

fn slices_value(slices: &[RiffSlice]) -> Vec<Value> {
    slices
        .iter()
        .enumerate()
        .map(|(i, s)| {
            json!({
                "index": i,
                "id": s.id,
                "name": s.name,
                "start_sec": s.start_sec,
                "end_sec": s.end_sec,
                "length_sec": s.end_sec - s.start_sec,
                "start_bar": s.start_bar,
                "end_bar": s.end_bar,
                "repeats": s.repeats,
                "semitone_offset": s.semitone_offset,
            })
        })
        .collect()
}

fn set_riff_slices(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["slices"])?;
    let (beats, duration) = server
        .service
        .with_session(|s| (s.analysis.beats.clone(), s.buffer.duration_sec()))
        .map_err(|e| service_error(e, None))?;
    let raw = items(&args, "slices")?;
    if raw.len() > MAX_RIFF_SLICES {
        return Err(ToolError::new(format!(
            "slices can hold at most {MAX_RIFF_SLICES} entries (got {}).",
            raw.len()
        )));
    }
    let mut total = 0.0_f64;
    let mut slices = Vec::with_capacity(raw.len().min(MAX_RIFF_SLICES + 1));
    for (i, item) in raw.iter().enumerate() {
        let p = format!("slices[{i}]");
        if !item.is_object() {
            return Err(ToolError::new(format!("{p}: each slice must be an object with start_sec and end_sec.")));
        }
        check_keys(item, &["name", "start_sec", "end_sec", "repeats", "semitone_offset"]).map_err(|e| at(&p, e))?;
        let start = req_number(item, "start_sec", "seconds from the start of the track").map_err(|e| at(&p, e))?;
        let end = req_number(item, "end_sec", "seconds from the start of the track").map_err(|e| at(&p, e))?;
        let name = opt_str(item, "name").map_err(|e| at(&p, e))?.unwrap_or_else(|| format!("Slice {}", i + 1));
        let repeats = opt_whole(item, "repeats", "1 to 32").map_err(|e| at(&p, e))?.unwrap_or(1);
        let semis = opt_whole(item, "semitone_offset", "-12 to 12").map_err(|e| at(&p, e))?.unwrap_or(0);
        check_name(&p, &name)?;
        check_span(&p, start, end, duration, MIN_SLICE_LENGTH_SEC)?;
        if !(1..=32).contains(&repeats) {
            return Err(ToolError::new(format!("{p}.repeats must be between 1 and 32 (got {repeats}).")));
        }
        if !(-12..=12).contains(&semis) {
            return Err(ToolError::new(format!(
                "{p}.semitone_offset must be between -12 and 12 semitones (got {semis})."
            )));
        }
        total += (end - start) * repeats as f64;
        // Bar numbers follow the app: the bar of the first beat in the slice and of the last.
        let start_bar = beats.iter().find(|b| b.time_sec >= start - 0.05).map(|b| b.bar_index).unwrap_or(0) + 1;
        let end_bar = beats
            .iter()
            .rev()
            .find(|b| b.time_sec < end - 0.05)
            .map(|b| b.bar_index + 1)
            .unwrap_or(start_bar)
            .max(start_bar);
        slices.push(RiffSlice {
            id: format!("slice-{}", i + 1),
            name,
            color: COLORS[i % COLORS.len()].to_string(),
            start_sec: start,
            end_sec: end,
            start_bar,
            end_bar,
            repeats: saturate_u32(repeats),
            semitone_offset: saturate_i32(semis),
        });
    }
    if total > MAX_RIFF_DURATION_SEC {
        return Err(ToolError::new(format!(
            "The arrangement would be {total:.0} seconds long; the limit is {MAX_RIFF_DURATION_SEC:.0} seconds. Use fewer repeats or shorter slices."
        )));
    }
    let preview = server.service.update_riff_slices(slices).map_err(|e| service_error(e, None))?;
    let applied = server
        .service
        .with_session(|s| s.riff_slices.clone())
        .map_err(|e| service_error(e, None))?;
    let duration = preview.map(|p| p.duration_sec).unwrap_or(0.0);
    let notes: Vec<String> = if applied.is_empty() {
        vec!["The arrangement is now empty. Add slices with set_riff_slices before exporting the riff.".to_string()]
    } else {
        vec![]
    };
    Ok(json!({
        "slice_count": applied.len(),
        "duration_sec": duration,
        "slices": slices_value(&applied),
        "notes": notes,
    }))
}

fn get_riff_preview(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    let (slices, assembled) = server
        .service
        .with_session(|s| {
            (
                s.riff_slices.clone(),
                s.assembled_riff.as_ref().map(|a| (a.buffer.duration_sec(), a.beats.len(), a.chords.len())),
            )
        })
        .map_err(|e| service_error(e, None))?;
    let (duration, beat_count, chord_count) = assembled.unwrap_or((0.0, 0, 0));
    let notes: Vec<String> = if slices.is_empty() {
        vec!["No riff slices are set. Call set_riff_slices to build an arrangement.".to_string()]
    } else {
        vec![]
    };
    Ok(json!({
        "slice_count": slices.len(),
        "duration_sec": duration,
        "beat_count": beat_count,
        "chord_count": chord_count,
        "slices": slices_value(&slices),
        "notes": notes,
    }))
}

fn set_saved_loops(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["loops"])?;
    let duration = server
        .service
        .with_session(|s| s.buffer.duration_sec())
        .map_err(|e| service_error(e, None))?;
    let raw = items(&args, "loops")?;
    if raw.len() > MAX_SAVED_LOOPS {
        return Err(ToolError::new(format!(
            "loops can hold at most {MAX_SAVED_LOOPS} entries, one per slot 1 to {MAX_SAVED_LOOPS} (got {}).",
            raw.len()
        )));
    }
    let mut seen = [false; MAX_SAVED_LOOPS + 1];
    let mut loops = Vec::with_capacity(raw.len().min(MAX_SAVED_LOOPS + 1));
    for (i, item) in raw.iter().enumerate() {
        let p = format!("loops[{i}]");
        if !item.is_object() {
            return Err(ToolError::new(format!("{p}: each loop must be an object with slot, start_sec and end_sec.")));
        }
        check_keys(item, &["slot", "name", "start_sec", "end_sec"]).map_err(|e| at(&p, e))?;
        let slot = opt_whole(item, "slot", "1 to 4").map_err(|e| at(&p, e))?;
        let slot = slot.ok_or_else(|| at(&p, ToolError::new("Missing required argument 'slot' (a whole number, 1 to 4).")))?;
        let start = req_number(item, "start_sec", "seconds from the start of the track").map_err(|e| at(&p, e))?;
        let end = req_number(item, "end_sec", "seconds from the start of the track").map_err(|e| at(&p, e))?;
        let slot = saturate_u8(slot);
        if !(1..=MAX_SAVED_LOOPS as u8).contains(&slot) {
            return Err(ToolError::new(format!("{p}.slot must be between 1 and {MAX_SAVED_LOOPS} (got {slot}).")));
        }
        if std::mem::replace(&mut seen[slot as usize], true) {
            return Err(ToolError::new(format!("{p}.slot: slot {slot} is used more than once; each slot may appear once.")));
        }
        let name = opt_str(item, "name").map_err(|e| at(&p, e))?.unwrap_or_else(|| format!("Loop {slot}"));
        check_name(&p, &name)?;
        check_span(&p, start, end, duration, 0.0)?;
        loops.push(SavedLoop {
            slot,
            name,
            start_sec: start,
            end_sec: end,
            color: COLORS[(slot as usize).saturating_sub(1) % COLORS.len()].to_string(),
        });
    }
    server.service.update_saved_loops(loops).map_err(|e| service_error(e, None))?;
    let applied = server
        .service
        .with_session(|s| s.saved_loops.clone())
        .map_err(|e| service_error(e, None))?;
    let out: Vec<Value> = applied
        .iter()
        .map(|l| json!({"slot": l.slot, "name": l.name, "start_sec": l.start_sec, "end_sec": l.end_sec}))
        .collect();
    Ok(json!({ "loop_count": out.len(), "loops": out, "notes": Vec::<String>::new() }))
}
