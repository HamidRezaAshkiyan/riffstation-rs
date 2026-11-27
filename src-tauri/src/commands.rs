use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::analysis::ai_chords;
use crate::analysis::{
    analyze_track_with_engine, recompute_beat_grid_and_chords, redetect_chords_with_engine,
};
use crate::audio::decoder::{decode_audio_file, synthesize_demo_song, StereoAudioBuffer};
use crate::audio::engine::{ActivePlaybackTrack, EngineCommand, RealtimeAudioEngine};
use crate::dsp::export::export_processed_wav;
use crate::dsp::riff_builder::{assemble_riff_arrangement, build_preview_summary, AssembledRiffTrack};
use crate::models::{
    format_pitch_class, AiModelDownloadProgress, AiModelStatus, ChordEngineMode, ChordEvent,
    ChordQuality, ExportAudioRequest, ExportAudioResult, ExportTarget, JamMasterParams,
    PlaybackSourceMode, PlaybackTelemetry, RecentSessionEntry, RiffBuilderPreview,
    RiffSessionFile, RiffSlice, SavedLoop, TrackAnalysis,
};
use crate::storage::{
    load_recent_sessions, load_session_file, record_recent_session, save_session_file,
};

pub struct SessionSnapshot {
    pub buffer: StereoAudioBuffer,
    pub analysis: TrackAnalysis,
    pub original_detected_chords: Vec<ChordEvent>,
    pub jam_params: JamMasterParams,
    pub saved_loops: Vec<SavedLoop>,
    pub riff_slices: Vec<RiffSlice>,
    pub assembled_riff: Option<AssembledRiffTrack>,
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub engine: RealtimeAudioEngine,
    pub session: RwLock<Option<SessionSnapshot>>,
    pub preferred_engine: RwLock<ChordEngineMode>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LoadedSessionPayload {
    pub analysis: TrackAnalysis,
    pub jam_params: JamMasterParams,
    pub saved_loops: Vec<SavedLoop>,
    pub riff_slices: Vec<RiffSlice>,
    pub riff_preview: Option<RiffBuilderPreview>,
    pub instrument: Option<String>,
    pub prefer_flats: Option<bool>,
    pub left_handed: Option<bool>,
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Self {
        let initial_engine = if ai_chords::get_ai_model_status(&data_dir).installed {
            ChordEngineMode::AiBtc
        } else {
            ChordEngineMode::FastDsp
        };
        Self {
            data_dir,
            engine: RealtimeAudioEngine::start(),
            session: RwLock::new(None),
            preferred_engine: RwLock::new(initial_engine),
        }
    }

    pub fn install_buffer(&self, buf: StereoAudioBuffer) -> LoadedSessionPayload {
        let engine_mode = *self.preferred_engine.read();
        let analysis = analyze_track_with_engine(&buf, engine_mode, Some(&self.data_dir));
        let default_loop_end = if analysis.beats.len() >= 16 {
            analysis.beats[16].time_sec
        } else {
            analysis.duration_sec.min(8.0)
        };
        let mut jam_params = JamMasterParams::default();
        jam_params.loop_start_sec = analysis.beats.first().map(|b| b.time_sec).unwrap_or(0.0);
        jam_params.loop_end_sec = default_loop_end;

        // Pre-populate 2 helpful starter Riff Builder slices on the Demo Track so Riff Builder is ready immediately
        let mut riff_slices = Vec::new();
        let mut saved_loops = Vec::new();
        if buf.is_demo && analysis.beats.len() >= 24 {
            let b0 = analysis.beats[0].time_sec;
            let b16 = analysis.beats[16].time_sec;
            let b24 = analysis.beats[24].time_sec;
            saved_loops.push(SavedLoop {
                slot: 1,
                name: "Verse Groove (Am–F–C–G)".into(),
                start_sec: b0,
                end_sec: b16,
                color: "#10b981".into(),
            });
            saved_loops.push(SavedLoop {
                slot: 2,
                name: "Turnaround (Dm7–E7)".into(),
                start_sec: b16,
                end_sec: b24,
                color: "#06b6d4".into(),
            });
            riff_slices.push(RiffSlice {
                id: "demo-slice-1".into(),
                name: "Bars 1–4 (Am–F–C–G)".into(),
                color: "#10b981".into(),
                start_sec: b0,
                end_sec: b16,
                start_bar: 1,
                end_bar: 4,
                repeats: 1,
                semitone_offset: 0,
            });
            riff_slices.push(RiffSlice {
                id: "demo-slice-2".into(),
                name: "Bars 5–6 (Dm7–E7)".into(),
                color: "#06b6d4".into(),
                start_sec: b16,
                end_sec: b24,
                start_bar: 5,
                end_bar: 6,
                repeats: 2,
                semitone_offset: 0,
            });
        }

        let assembled = assemble_riff_arrangement(
            &buf,
            &analysis.beats,
            &analysis.chords,
            &riff_slices,
            analysis.time_sig_beats,
        );
        let riff_preview = assembled.as_ref().map(build_preview_summary);

        self.engine.send(EngineCommand::SetSongTrack(ActivePlaybackTrack {
            buffer: buf.clone(),
            beats: Arc::new(analysis.beats.clone()),
            chords: Arc::new(analysis.chords.clone()),
            bpm: analysis.active_bpm,
            time_sig_beats: analysis.time_sig_beats,
        }));
        self.engine.send(EngineCommand::SetRiffTrack(
            assembled.as_ref().map(|a| ActivePlaybackTrack {
                buffer: a.buffer.clone(),
                beats: Arc::new(a.beats.clone()),
                chords: Arc::new(a.chords.clone()),
                bpm: analysis.active_bpm,
                time_sig_beats: analysis.time_sig_beats,
            }),
        ));
        self.engine
            .send(EngineCommand::SetSourceMode(PlaybackSourceMode::Song));
        self.engine
            .send(EngineCommand::UpdateJamParams(jam_params.clone()));

        let key_label = format!(
            "{}{}",
            format_pitch_class(analysis.key.root, false),
            if analysis.key.is_minor { "m" } else { "" }
        );
        record_recent_session(
            &self.data_dir,
            RecentSessionEntry {
                title: analysis.title.clone(),
                session_path: None,
                audio_path: analysis.source_path.clone(),
                is_demo: analysis.is_demo,
                bpm: analysis.active_bpm,
                key_label,
                updated_at: String::new(),
            },
        );

        let payload = LoadedSessionPayload {
            analysis: analysis.clone(),
            jam_params: jam_params.clone(),
            saved_loops: saved_loops.clone(),
            riff_slices: riff_slices.clone(),
            riff_preview,
            instrument: None,
            prefer_flats: None,
            left_handed: None,
        };

        *self.session.write() = Some(SessionSnapshot {
            buffer: buf,
            original_detected_chords: analysis.chords.clone(),
            analysis,
            jam_params,
            saved_loops,
            riff_slices,
            assembled_riff: assembled,
        });

        payload
    }
}

#[tauri::command]
pub fn load_demo_track(state: State<'_, AppState>) -> Result<LoadedSessionPayload, String> {
    let demo = synthesize_demo_song();
    Ok(state.install_buffer(demo))
}

#[tauri::command]
pub fn load_audio_track(
    path: String,
    state: State<'_, AppState>,
) -> Result<LoadedSessionPayload, String> {
    let decoded = decode_audio_file(Path::new(&path)).map_err(|e| e.to_string())?;
    Ok(state.install_buffer(decoded))
}

#[tauri::command]
pub fn transport_play(state: State<'_, AppState>) {
    state.engine.send(EngineCommand::Play);
}

#[tauri::command]
pub fn transport_pause(state: State<'_, AppState>) {
    state.engine.send(EngineCommand::Pause);
}

#[tauri::command]
pub fn transport_stop(state: State<'_, AppState>) {
    state.engine.send(EngineCommand::Stop);
}

#[tauri::command]
pub fn transport_seek(position_sec: f64, state: State<'_, AppState>) {
    state.engine.send(EngineCommand::Seek(position_sec));
}

#[tauri::command]
pub fn set_playback_source_mode(mode: PlaybackSourceMode, state: State<'_, AppState>) {
    state.engine.send(EngineCommand::SetSourceMode(mode));
}

#[tauri::command]
pub fn update_jam_params(params: JamMasterParams, state: State<'_, AppState>) {
    if let Some(ref mut sess) = *state.session.write() {
        sess.jam_params = params.clone();
    }
    state.engine.send(EngineCommand::UpdateJamParams(params));
}

#[tauri::command]
pub fn get_playback_telemetry(state: State<'_, AppState>) -> PlaybackTelemetry {
    state.engine.telemetry_snapshot()
}

#[tauri::command]
pub fn update_beat_grid(
    bpm: f64,
    time_sig_beats: u8,
    downbeat_phase: u8,
    beat_offset_ms: f32,
    state: State<'_, AppState>,
) -> Result<TrackAnalysis, String> {
    let mut guard = state.session.write();
    let sess = guard
        .as_mut()
        .ok_or_else(|| "No active track loaded".to_string())?;

    let clamped_bpm = bpm.clamp(35.0, 280.0);
    let clamped_ts = time_sig_beats.clamp(2, 12);
    let clamped_phase = downbeat_phase % clamped_ts;

    let engine_mode = *state.preferred_engine.read();
    let (beats, chords, key, active_engine) = recompute_beat_grid_and_chords(
        &sess.buffer,
        clamped_bpm,
        clamped_ts,
        clamped_phase,
        beat_offset_ms,
        sess.analysis.detected_tuning_cents,
        &sess.analysis.chords,
        engine_mode,
        Some(&state.data_dir),
    );

    sess.analysis.active_bpm = clamped_bpm;
    sess.analysis.time_sig_beats = clamped_ts;
    sess.analysis.downbeat_phase = clamped_phase;
    sess.analysis.beat_offset_ms = beat_offset_ms;
    sess.analysis.beats = beats;
    sess.analysis.chords = chords;
    sess.analysis.key = key;
    sess.analysis.chord_engine = active_engine;

    // Update engine's active song & riff tracks
    state
        .engine
        .send(EngineCommand::SetSongTrack(ActivePlaybackTrack {
            buffer: sess.buffer.clone(),
            beats: Arc::new(sess.analysis.beats.clone()),
            chords: Arc::new(sess.analysis.chords.clone()),
            bpm: sess.analysis.active_bpm,
            time_sig_beats: sess.analysis.time_sig_beats,
        }));

    sess.assembled_riff = assemble_riff_arrangement(
        &sess.buffer,
        &sess.analysis.beats,
        &sess.analysis.chords,
        &sess.riff_slices,
        sess.analysis.time_sig_beats,
    );
    state.engine.send(EngineCommand::SetRiffTrack(
        sess.assembled_riff.as_ref().map(|a| ActivePlaybackTrack {
            buffer: a.buffer.clone(),
            beats: Arc::new(a.beats.clone()),
            chords: Arc::new(a.chords.clone()),
            bpm: sess.analysis.active_bpm,
            time_sig_beats: sess.analysis.time_sig_beats,
        }),
    ));

    Ok(sess.analysis.clone())
}

#[tauri::command]
pub fn edit_chord_event(
    chord_id: usize,
    root: u8,
    quality: ChordQuality,
    bass: Option<u8>,
    state: State<'_, AppState>,
) -> Result<Vec<ChordEvent>, String> {
    let mut guard = state.session.write();
    let sess = guard
        .as_mut()
        .ok_or_else(|| "No active track loaded".to_string())?;

    let target = sess
        .analysis
        .chords
        .iter_mut()
        .find(|c| c.id == chord_id)
        .ok_or_else(|| format!("Chord segment #{chord_id} not found"))?;

    target.root = root % 12;
    target.quality = quality;
    target.bass = bass.map(|b| b % 12);
    target.user_edited = true;

    refresh_engine_chords(sess, &state.engine);
    Ok(sess.analysis.chords.clone())
}

#[tauri::command]
pub fn reset_detected_chords(state: State<'_, AppState>) -> Result<Vec<ChordEvent>, String> {
    let mut guard = state.session.write();
    let sess = guard
        .as_mut()
        .ok_or_else(|| "No active track loaded".to_string())?;

    sess.analysis.chords = sess.original_detected_chords.clone();
    refresh_engine_chords(sess, &state.engine);
    Ok(sess.analysis.chords.clone())
}

#[tauri::command]
pub fn get_ai_model_status(state: State<'_, AppState>) -> AiModelStatus {
    ai_chords::get_ai_model_status(&state.data_dir)
}

#[tauri::command]
pub async fn download_ai_model(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AiModelStatus, String> {
    let data_dir = state.data_dir.clone();
    let app_clone = app.clone();
    let status = tauri::async_runtime::spawn_blocking(move || {
        ai_chords::download_btc_model(&data_dir, |downloaded, total| {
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
    .map_err(|e| e.to_string())?;

    Ok(status)
}

#[tauri::command]
pub async fn set_chord_engine(
    mode: ChordEngineMode,
    state: State<'_, AppState>,
) -> Result<TrackAnalysis, String> {
    if mode == ChordEngineMode::AiBtc && !ai_chords::get_ai_model_status(&state.data_dir).installed
    {
        return Err("AI chord model is not installed yet. Download it first.".to_string());
    }

    *state.preferred_engine.write() = mode;

    let (buf, beats, tuning_cents, prev_chords) = {
        let guard = state.session.read();
        let sess = guard
            .as_ref()
            .ok_or_else(|| "No active track loaded".to_string())?;
        (
            sess.buffer.clone(),
            sess.analysis.beats.clone(),
            sess.analysis.detected_tuning_cents,
            sess.analysis.chords.clone(),
        )
    };

    let data_dir = state.data_dir.clone();
    let (chords, key, active_engine) = tauri::async_runtime::spawn_blocking(move || {
        redetect_chords_with_engine(
            &buf,
            &beats,
            tuning_cents,
            &prev_chords,
            mode,
            Some(&data_dir),
        )
    })
    .await
    .map_err(|e| format!("Chord re-analysis failed: {e}"))?;

    let mut guard = state.session.write();
    let sess = guard
        .as_mut()
        .ok_or_else(|| "No active track loaded".to_string())?;

    sess.original_detected_chords = chords.clone();
    sess.analysis.chords = chords;
    sess.analysis.key = key;
    sess.analysis.chord_engine = active_engine;
    refresh_engine_chords(sess, &state.engine);

    Ok(sess.analysis.clone())
}

#[tauri::command]
pub fn update_riff_slices(
    slices: Vec<RiffSlice>,
    state: State<'_, AppState>,
) -> Result<Option<RiffBuilderPreview>, String> {
    let mut guard = state.session.write();
    let sess = guard
        .as_mut()
        .ok_or_else(|| "No active track loaded".to_string())?;

    sess.riff_slices = slices;
    sess.assembled_riff = assemble_riff_arrangement(
        &sess.buffer,
        &sess.analysis.beats,
        &sess.analysis.chords,
        &sess.riff_slices,
        sess.analysis.time_sig_beats,
    );

    let preview = sess.assembled_riff.as_ref().map(build_preview_summary);
    state.engine.send(EngineCommand::SetRiffTrack(
        sess.assembled_riff.as_ref().map(|a| ActivePlaybackTrack {
            buffer: a.buffer.clone(),
            beats: Arc::new(a.beats.clone()),
            chords: Arc::new(a.chords.clone()),
            bpm: sess.analysis.active_bpm,
            time_sig_beats: sess.analysis.time_sig_beats,
        }),
    ));

    Ok(preview)
}

#[tauri::command]
pub fn update_saved_loops(loops: Vec<SavedLoop>, state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.session.write();
    if let Some(ref mut sess) = *guard {
        sess.saved_loops = loops;
    }
    Ok(())
}

#[tauri::command]
pub fn save_riff_session(
    path: String,
    instrument: String,
    prefer_flats: bool,
    left_handed: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let guard = state.session.read();
    let sess = guard
        .as_ref()
        .ok_or_else(|| "No active session to save".to_string())?;

    let file = RiffSessionFile {
        schema_version: 1,
        saved_at: Utc::now().to_rfc3339(),
        track_title: sess.analysis.title.clone(),
        audio_path: sess.analysis.source_path.clone(),
        is_demo: sess.analysis.is_demo,
        bpm: sess.analysis.active_bpm,
        time_sig_beats: sess.analysis.time_sig_beats,
        downbeat_phase: sess.analysis.downbeat_phase,
        beat_offset_ms: sess.analysis.beat_offset_ms,
        chords: sess.analysis.chords.clone(),
        jam_params: sess.jam_params.clone(),
        saved_loops: sess.saved_loops.clone(),
        riff_slices: sess.riff_slices.clone(),
        instrument,
        prefer_flats,
        left_handed,
    };

    save_session_file(Path::new(&path), &file).map_err(|e| e.to_string())?;

    let key_label = format!(
        "{}{}",
        format_pitch_class(sess.analysis.key.root, prefer_flats),
        if sess.analysis.key.is_minor { "m" } else { "" }
    );
    record_recent_session(
        &state.data_dir,
        RecentSessionEntry {
            title: sess.analysis.title.clone(),
            session_path: Some(path),
            audio_path: sess.analysis.source_path.clone(),
            is_demo: sess.analysis.is_demo,
            bpm: sess.analysis.active_bpm,
            key_label,
            updated_at: String::new(),
        },
    );
    Ok(())
}

#[tauri::command]
pub fn open_riff_session(
    path: String,
    state: State<'_, AppState>,
) -> Result<LoadedSessionPayload, String> {
    let file = load_session_file(Path::new(&path)).map_err(|e| e.to_string())?;
    let buf = if file.is_demo || file.audio_path.is_none() {
        synthesize_demo_song()
    } else if let Some(ref audio_p) = file.audio_path {
        decode_audio_file(Path::new(audio_p)).map_err(|e| e.to_string())?
    } else {
        synthesize_demo_song()
    };

    let mut payload = state.install_buffer(buf);

    // Apply saved grid, chords, Jam Master params, saved loops, and Riff Builder slices
    {
        let mut guard = state.session.write();
        if let Some(ref mut sess) = *guard {
            let engine_mode = *state.preferred_engine.read();
            let (beats, _, key, active_engine) = recompute_beat_grid_and_chords(
                &sess.buffer,
                file.bpm,
                file.time_sig_beats,
                file.downbeat_phase,
                file.beat_offset_ms,
                sess.analysis.detected_tuning_cents,
                &[],
                engine_mode,
                Some(&state.data_dir),
            );
            sess.analysis.chord_engine = active_engine;
            sess.analysis.active_bpm = file.bpm;
            sess.analysis.time_sig_beats = file.time_sig_beats;
            sess.analysis.downbeat_phase = file.downbeat_phase;
            sess.analysis.beat_offset_ms = file.beat_offset_ms;
            sess.analysis.beats = beats;
            if !file.chords.is_empty() {
                sess.analysis.chords = file.chords;
            }
            sess.analysis.key = key;
            sess.jam_params = file.jam_params;
            sess.saved_loops = file.saved_loops;
            sess.riff_slices = file.riff_slices;
            sess.assembled_riff = assemble_riff_arrangement(
                &sess.buffer,
                &sess.analysis.beats,
                &sess.analysis.chords,
                &sess.riff_slices,
                sess.analysis.time_sig_beats,
            );

            state
                .engine
                .send(EngineCommand::SetSongTrack(ActivePlaybackTrack {
                    buffer: sess.buffer.clone(),
                    beats: Arc::new(sess.analysis.beats.clone()),
                    chords: Arc::new(sess.analysis.chords.clone()),
                    bpm: sess.analysis.active_bpm,
                    time_sig_beats: sess.analysis.time_sig_beats,
                }));
            state.engine.send(EngineCommand::SetRiffTrack(
                sess.assembled_riff.as_ref().map(|a| ActivePlaybackTrack {
                    buffer: a.buffer.clone(),
                    beats: Arc::new(a.beats.clone()),
                    chords: Arc::new(a.chords.clone()),
                    bpm: sess.analysis.active_bpm,
                    time_sig_beats: sess.analysis.time_sig_beats,
                }),
            ));
            state
                .engine
                .send(EngineCommand::UpdateJamParams(sess.jam_params.clone()));

            payload.analysis = sess.analysis.clone();
            payload.jam_params = sess.jam_params.clone();
            payload.saved_loops = sess.saved_loops.clone();
            payload.riff_slices = sess.riff_slices.clone();
            payload.riff_preview = sess.assembled_riff.as_ref().map(build_preview_summary);
            payload.instrument = Some(file.instrument);
            payload.prefer_flats = Some(file.prefer_flats);
            payload.left_handed = Some(file.left_handed);
        }
    }

    Ok(payload)
}

#[tauri::command]
pub fn list_recent_sessions(state: State<'_, AppState>) -> Vec<RecentSessionEntry> {
    load_recent_sessions(&state.data_dir)
}

#[tauri::command]
pub fn export_audio(
    req: ExportAudioRequest,
    state: State<'_, AppState>,
) -> Result<ExportAudioResult, String> {
    let guard = state.session.read();
    let sess = guard
        .as_ref()
        .ok_or_else(|| "No active session to export".to_string())?;

    match req.target {
        ExportTarget::FullSong => {
            export_processed_wav(&sess.buffer, &sess.analysis.beats, &sess.jam_params, &req, None)
                .map_err(|e| e.to_string())
        }
        ExportTarget::CurrentLoop => {
            let start = sess.jam_params.loop_start_sec.max(0.0);
            let end = sess
                .jam_params
                .loop_end_sec
                .clamp(start + 0.1, sess.buffer.duration_sec());
            export_processed_wav(
                &sess.buffer,
                &sess.analysis.beats,
                &sess.jam_params,
                &req,
                Some((start, end)),
            )
            .map_err(|e| e.to_string())
        }
        ExportTarget::RiffBuilder => {
            let riff = sess
                .assembled_riff
                .as_ref()
                .ok_or_else(|| "Riff Builder timeline is empty — add at least one slice first".to_string())?;
            export_processed_wav(&riff.buffer, &riff.beats, &sess.jam_params, &req, None)
                .map_err(|e| e.to_string())
        }
    }
}

fn refresh_engine_chords(sess: &mut SessionSnapshot, engine: &RealtimeAudioEngine) {
    engine.send(EngineCommand::SetSongTrack(ActivePlaybackTrack {
        buffer: sess.buffer.clone(),
        beats: Arc::new(sess.analysis.beats.clone()),
        chords: Arc::new(sess.analysis.chords.clone()),
        bpm: sess.analysis.active_bpm,
        time_sig_beats: sess.analysis.time_sig_beats,
    }));
    sess.assembled_riff = assemble_riff_arrangement(
        &sess.buffer,
        &sess.analysis.beats,
        &sess.analysis.chords,
        &sess.riff_slices,
        sess.analysis.time_sig_beats,
    );
    engine.send(EngineCommand::SetRiffTrack(
        sess.assembled_riff.as_ref().map(|a| ActivePlaybackTrack {
            buffer: a.buffer.clone(),
            beats: Arc::new(a.beats.clone()),
            chords: Arc::new(a.chords.clone()),
            bpm: sess.analysis.active_bpm,
            time_sig_beats: sess.analysis.time_sig_beats,
        }),
    ));
}
