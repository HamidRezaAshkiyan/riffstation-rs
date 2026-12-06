//! Transport tools: play, pause, stop, seek, set_loop, get_telemetry.

use super::{check_keys, req_bool, req_number, service_error};
use crate::server::{McpServer, ToolDef, ToolError};
use serde_json::{json, Value};

pub fn register(server: &mut McpServer) {
    let empty = || json!({"type": "object", "properties": {}, "additionalProperties": false});
    server.register(ToolDef {
        name: "play",
        description: "Start or resume playback of the loaded track from the current position. Errors if no track is loaded.",
        input_schema: empty(),
        handler: play,
    });
    server.register(ToolDef {
        name: "pause",
        description: "Pause playback, keeping the current position. Errors if no track is loaded.",
        input_schema: empty(),
        handler: pause,
    });
    server.register(ToolDef {
        name: "stop",
        description: "Stop playback and return to the start (or to the loop start when looping is enabled). Errors if no track is loaded.",
        input_schema: empty(),
        handler: stop,
    });
    server.register(ToolDef {
        name: "seek",
        description: "Move the playhead to a position in seconds from the start of the track. Must be a finite number \
that is not negative. A value beyond the end of the track is clamped to duration_sec and the result says so (clamped: true). \
Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "seconds": {"type": "number", "description": "Target position in seconds from the start of the track (0 to duration_sec)."}
            },
            "required": ["seconds"],
            "additionalProperties": false
        }),
        handler: seek,
    });
    server.register(ToolDef {
        name: "set_loop",
        description: "Set the practice loop region and turn looping on or off. Times are in seconds from the start of the \
track. start_sec must be 0 or more and end_sec must be greater than start_sec. start_sec must also be before the end of the \
track: a later start is refused. An end_sec past the end of the track is set to the track end and the result says so \
(end_clamped). Only the loop settings change; tempo, pitch and everything else are kept. Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "start_sec": {"type": "number", "description": "Loop start in seconds from the start of the track. Must be 0 or more."},
                "end_sec": {"type": "number", "description": "Loop end in seconds from the start of the track. Must be greater than start_sec."},
                "enabled": {"type": "boolean", "description": "true to loop playback between start_sec and end_sec, false to play straight through."}
            },
            "required": ["start_sec", "end_sec", "enabled"],
            "additionalProperties": false
        }),
        handler: set_loop,
    });
    server.register(ToolDef {
        name: "get_telemetry",
        description: "Live playback readout: playing, position_sec, duration_sec, source_mode, active_bar, beat_in_bar, \
active_chord_index, loop_iteration and effective_tempo_ratio. Works with or without a loaded track (duration_sec is 0 without one).",
        input_schema: empty(),
        handler: get_telemetry,
    });
}

fn require_track(server: &McpServer) -> Result<(), ToolError> {
    server.service.with_session(|_| ()).map_err(|e| service_error(e, None))
}

fn transport_result(server: &McpServer, playing: bool) -> Value {
    let t = server.service.telemetry();
    json!({ "playing": playing, "position_sec": t.position_sec, "duration_sec": t.duration_sec })
}

fn play(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    require_track(server)?;
    server.service.play();
    Ok(transport_result(server, true))
}

fn pause(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    require_track(server)?;
    server.service.pause();
    Ok(transport_result(server, false))
}

fn stop(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    require_track(server)?;
    server.service.stop();
    Ok(transport_result(server, false))
}

fn seek(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["seconds"])?;
    let requested = req_number(&args, "seconds", "seconds from the start of the track")?;
    let applied = server.service.seek(requested).map_err(|e| service_error(e, None))?;
    let clamped = applied < requested;
    let duration = server.service.telemetry().duration_sec;
    let notes = if clamped {
        vec![format!("{requested} seconds is beyond the end of the track, so the position was clamped to the track duration ({applied} seconds).")]
    } else {
        vec![]
    };
    Ok(json!({ "position_sec": applied, "duration_sec": duration, "clamped": clamped, "notes": notes }))
}

fn set_loop(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["start_sec", "end_sec", "enabled"])?;
    let start = req_number(&args, "start_sec", "seconds from the start of the track")?;
    let end = req_number(&args, "end_sec", "seconds from the start of the track")?;
    let enabled = req_bool(&args, "enabled")?;
    if !start.is_finite() || start < 0.0 {
        return Err(ToolError::new("start_sec must be a finite number of seconds, 0 or more."));
    }
    if !end.is_finite() || end <= start {
        return Err(ToolError::new("end_sec must be a finite number of seconds greater than start_sec."));
    }
    let duration = server
        .service
        .with_session(|s| s.analysis.duration_sec)
        .map_err(|e| service_error(e, None))?;
    if start >= duration {
        return Err(ToolError::new(format!(
            "start_sec {start} is past the end of the track ({duration:.2} s). Choose a start before the track ends."
        )));
    }
    let requested_end = end;
    let end = end.min(duration);
    let mut params = server
        .service
        .with_session(|s| s.jam_params.clone())
        .map_err(|e| service_error(e, None))?;
    params.loop_start_sec = start;
    params.loop_end_sec = end;
    params.loop_enabled = enabled;
    server.service.update_jam_params(params).map_err(|e| service_error(e, None))?;
    let mut result = json!({ "loop": { "enabled": enabled, "start_sec": start, "end_sec": end } });
    if requested_end > duration {
        result["end_clamped"] = json!(true);
        result["notes"] = json!([format!(
            "end_sec {requested_end} is past the end of the track, so the loop end was set to {duration:.2} s."
        )]);
    }
    Ok(result)
}

fn get_telemetry(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &[])?;
    let t = server.service.telemetry();
    Ok(json!({
        "playing": t.is_playing,
        "position_sec": t.position_sec,
        "duration_sec": t.duration_sec,
        "source_mode": t.source_mode,
        "active_bar": t.active_bar,
        "beat_in_bar": t.beat_in_bar,
        "active_chord_index": t.active_chord_index,
        "loop_iteration": t.loop_iteration,
        "effective_tempo_ratio": t.effective_tempo_ratio,
    }))
}
