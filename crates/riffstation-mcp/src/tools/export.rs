//! export_audio: render the song, the current loop or the riff arrangement to a WAV
//! file inside the workspace. The path is resolved through `Workspace::resolve_write`
//! before the service is touched. The WAV is rendered to a temporary file in the same
//! folder and renamed into place, so a failed export never leaves a half-written file at
//! the target. Results carry the workspace-relative path only.

use super::{check_keys, opt_whole, req_str, service_error};
use crate::server::{McpServer, ToolDef, ToolError};
use riffstation_core::error::ServiceError;
use riffstation_core::models::{ExportAudioRequest, ExportTarget};
use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path};
use riffstation_core::temp_file::TempFile;

pub fn register(server: &mut McpServer) {
    server.register(ToolDef {
        name: "export_audio",
        description: "Render audio to a stereo WAV file inside the workspace folder. 'target' is full (the whole song with the \
current tempo, pitch and isolate settings applied), loop (only the current practice loop region, which must be switched on \
first with set_loop enabled:true) or riff (the Riff Builder arrangement, which needs slices from set_riff_slices). 'path' is a \
file path inside the workspace folder, relative to its root; missing sub-folders are created, '..' is refused and so is the \
reserved .riffstation-data folder. The name must end in .wav (any letter case); a name with no extension gets .wav added, \
and a different extension is refused. An existing file is overwritten and the result says so with overwrote:true; an existing \
folder at that path is refused. 'bit_depth' is 16 or 24. The metronome click is not included. Rendering is faster than \
real time but a long song at a slow tempo can take a while, and the server handles one request at a time, so other tools wait until the export finishes. The result reports path \
(workspace-relative), frames, duration_sec, sample_rate (Hz), bit_depth and overwrote. A failed export leaves no file behind. \
Errors if no track is loaded.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "target": {"type": "string", "enum": ["full", "loop", "riff"], "description": "What to render: full song, the current loop region, or the Riff Builder arrangement."},
                "path": {"type": "string", "description": "Output .wav file inside the workspace folder, relative to its root (for example exports/take1.wav). Sub-folders are created; '..' is not allowed."},
                "bit_depth": {"type": "integer", "enum": [16, 24], "description": "WAV sample size in bits: 16 or 24."}
            },
            "required": ["target", "path", "bit_depth"],
            "additionalProperties": false
        }),
        handler: export_audio,
    });
}

fn export_audio(server: &McpServer, args: Value) -> Result<Value, ToolError> {
    check_keys(&args, &["target", "path", "bit_depth"])?;
    let target = match req_str(&args, "target")?.as_str() {
        "full" => ExportTarget::FullSong,
        "loop" => ExportTarget::CurrentLoop,
        "riff" => ExportTarget::RiffBuilder,
        other => {
            return Err(ToolError::new(format!(
                "Unknown target '{other}'. Use full (whole song), loop (current loop region) or riff (Riff Builder arrangement)."
            )))
        }
    };
    let bit_depth = match opt_whole(&args, "bit_depth", "16 or 24")? {
        Some(16) => 16u16,
        Some(24) => 24u16,
        Some(other) => return Err(ToolError::new(format!("'bit_depth' must be 16 or 24 (got {other})."))),
        None => return Err(ToolError::new("Missing required argument 'bit_depth' (16 or 24).")),
    };
    let supplied = req_str(&args, "path")?;
    let mut notes: Vec<String> = Vec::new();
    let mut path = supplied.clone();
    if !path.is_empty() {
        let leaf = Path::new(&path).file_name().and_then(|n| n.to_str()).unwrap_or("");
        if leaf.eq_ignore_ascii_case(".wav") {
            return Err(ToolError::new("'path' must name a file such as take1.wav, not just the extension '.wav'."));
        }
        if path.ends_with('/') || path.ends_with('\\') {
            return Err(ToolError::new("'path' must name a .wav file, not a folder."));
        }
        match Path::new(&path).extension().and_then(|e| e.to_str()) {
            None => {
                path.push_str(".wav");
                notes.push("The file name had no extension, so '.wav' was added.".to_string());
            }
            Some(e) if e.eq_ignore_ascii_case("wav") => {}
            Some(_) => {
                return Err(ToolError::new(
                    "The output file name must end in .wav (or have no extension, in which case .wav is added).",
                ))
            }
        }
    }

    // The path is validated and resolved before the service is touched.
    let resolved = server.workspace.resolve_write(&path).map_err(|e| match e {
        ServiceError::Io(_) => ToolError::new(
            "Could not create the folder for 'path'. Check the path is inside the workspace folder and no file is in the way.",
        ),
        other => service_error(other, Some("path")),
    })?;
    let display = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
    if resolved.is_dir() {
        return Err(ToolError::new(format!(
            "'{display}' is an existing folder, not a file. Choose a different file name."
        )));
    }

    // Preconditions the agent can act on, checked before rendering.
    server
        .service
        .with_session(|s| match target {
            ExportTarget::CurrentLoop if !s.jam_params.loop_enabled => Err(ToolError::new(
                "No loop is set, so there is no loop region to export. Call set_loop with enabled:true first, or export target full.",
            )),
            ExportTarget::RiffBuilder if s.assembled_riff.is_none() => Err(ToolError::new(
                "No riff slices are set, so there is no riff to export. Call set_riff_slices first.",
            )),
            _ => Ok(()),
        })
        .map_err(|e| service_error(e, None))??;

    let parent = resolved.parent().ok_or_else(|| ToolError::new("'path' must name a file inside the workspace folder."))?;
    let temp_file = TempFile::create_in(parent).map_err(|_| {
        ToolError::new(format!(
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
    let rendered = catch_unwind(AssertUnwindSafe(|| server.service.export_audio(req)));
    let result = match rendered {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            let _ = std::fs::remove_file(&temp);
            return Err(match e {
                ServiceError::Audio(_) | ServiceError::Io(_) => ToolError::new(format!(
                    "The export failed while rendering or writing '{display}'. Nothing was saved. Check the workspace folder is writable and has free space."
                )),
                other => service_error(other, Some("path")),
            });
        }
        Err(_) => {
            let _ = std::fs::remove_file(&temp);
            eprintln!("riffstation-mcp: export panicked");
            return Err(ToolError::new(format!("The export of '{display}' failed unexpectedly. Nothing was saved.")));
        }
    };
    let overwrote = resolved.exists();
    if temp_file.persist(&resolved).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err(ToolError::new(format!(
            "The audio was rendered but '{display}' could not be saved. Nothing was written. Check the workspace folder is writable."
        )));
    }

    let rel = resolved
        .strip_prefix(server.workspace.root())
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
    let frames = (result.duration_sec * result.sample_rate as f64).round() as u64;
    Ok(json!({
        "path": rel,
        "frames": frames,
        "duration_sec": result.duration_sec,
        "sample_rate": result.sample_rate,
        "bit_depth": bit_depth,
        "overwrote": overwrote,
        "notes": notes,
    }))
}
