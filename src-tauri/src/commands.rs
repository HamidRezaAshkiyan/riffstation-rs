//! Thin Tauri wrappers over `riffstation_core::service::Service`.
//! Command names, argument names and return types are what the React frontend calls.

use std::path::Path;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};

use riffstation_core::models::{
    AiModelDownloadProgress, AiModelStatus, ChordEngineMode, ChordEvent, ChordQuality,
    ExportAudioRequest, ExportAudioResult, JamMasterParams, PlaybackSourceMode,
    PlaybackTelemetry, RecentSessionEntry, RiffBuilderPreview, RiffSlice, SavedLoop,
    TrackAnalysis,
};
use riffstation_core::service::{LoadedSessionPayload, Service};

#[tauri::command]
pub fn load_demo_track(state: State<'_, Arc<Service>>) -> Result<LoadedSessionPayload, String> {
    state.load_demo_track().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn load_audio_track(
    path: String,
    state: State<'_, Arc<Service>>,
) -> Result<LoadedSessionPayload, String> {
    state.load_audio_track(Path::new(&path)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn transport_play(state: State<'_, Arc<Service>>) {
    state.play();
}

#[tauri::command]
pub fn transport_pause(state: State<'_, Arc<Service>>) {
    state.pause();
}

#[tauri::command]
pub fn transport_stop(state: State<'_, Arc<Service>>) {
    state.stop();
}

#[tauri::command]
pub fn transport_seek(position_sec: f64, state: State<'_, Arc<Service>>) {
    // Desktop behaviour: positions past the end clamp to the duration; with no track loaded (or an invalid value) the seek is silently dropped.
    let _ = state.seek(position_sec);
}

#[tauri::command]
pub fn set_playback_source_mode(mode: PlaybackSourceMode, state: State<'_, Arc<Service>>) {
    state.set_source_mode(mode);
}

#[tauri::command]
pub fn update_jam_params(params: JamMasterParams, state: State<'_, Arc<Service>>) -> Result<(), String> {
    state.update_jam_params(params).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_playback_telemetry(state: State<'_, Arc<Service>>) -> PlaybackTelemetry {
    state.telemetry()
}

#[tauri::command]
pub fn update_beat_grid(
    bpm: f64,
    time_sig_beats: u8,
    downbeat_phase: u8,
    beat_offset_ms: f32,
    state: State<'_, Arc<Service>>,
) -> Result<TrackAnalysis, String> {
    state
        .update_beat_grid(bpm, time_sig_beats, downbeat_phase, beat_offset_ms)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn edit_chord_event(
    chord_id: usize,
    root: u8,
    quality: ChordQuality,
    bass: Option<u8>,
    state: State<'_, Arc<Service>>,
) -> Result<Vec<ChordEvent>, String> {
    state
        .edit_chord_event(chord_id, root, quality, bass)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reset_detected_chords(state: State<'_, Arc<Service>>) -> Result<Vec<ChordEvent>, String> {
    state.reset_detected_chords().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_ai_model_status(state: State<'_, Arc<Service>>) -> AiModelStatus {
    state.ai_model_status()
}

#[tauri::command]
pub async fn download_ai_model(
    app: AppHandle,
    state: State<'_, Arc<Service>>,
) -> Result<AiModelStatus, String> {
    let service = Arc::clone(state.inner());
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.download_ai_model(|downloaded, total| {
            let percent = if total > 0 {
                (downloaded as f32 / total as f32 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            let _ = app_clone.emit(
                "ai-model-download-progress",
                AiModelDownloadProgress {
                    downloaded,
                    total,
                    percent,
                },
            );
        })
    })
    .await
    .map_err(|e| format!("Download task failed: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_chord_engine(
    mode: ChordEngineMode,
    state: State<'_, Arc<Service>>,
) -> Result<TrackAnalysis, String> {
    let service = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || service.set_chord_engine(mode))
        .await
        .map_err(|e| format!("Chord re-analysis failed: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_riff_slices(
    slices: Vec<RiffSlice>,
    state: State<'_, Arc<Service>>,
) -> Result<Option<RiffBuilderPreview>, String> {
    state.update_riff_slices(slices).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_saved_loops(loops: Vec<SavedLoop>, state: State<'_, Arc<Service>>) -> Result<(), String> {
    state.update_saved_loops(loops).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_riff_session(
    path: String,
    instrument: String,
    prefer_flats: bool,
    left_handed: bool,
    state: State<'_, Arc<Service>>,
) -> Result<(), String> {
    state
        .save_session(Path::new(&path), &instrument, prefer_flats, left_handed)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_riff_session(
    path: String,
    state: State<'_, Arc<Service>>,
) -> Result<LoadedSessionPayload, String> {
    state.open_session(Path::new(&path)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_recent_sessions(state: State<'_, Arc<Service>>) -> Vec<RecentSessionEntry> {
    state.recent_sessions()
}

#[tauri::command]
pub fn export_audio(
    req: ExportAudioRequest,
    state: State<'_, Arc<Service>>,
) -> Result<ExportAudioResult, String> {
    state.export_audio(req).map_err(|e| e.to_string())
}
