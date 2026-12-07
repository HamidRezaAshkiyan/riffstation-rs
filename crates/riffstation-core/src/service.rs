//! The `Service` layer: the one place every Riffstation action lives.
//! The desktop app, and later the MCP and CLI adapters, are thin wrappers over it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::Utc;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::analysis::ai_chords;
use crate::analysis::{
    analyze_track_with_engine, recompute_beat_grid_and_chords, redetect_chords_with_engine,
};
use crate::cache::{hash_file, AnalysisCache, CacheKey};
use crate::audio::decoder::{decode_audio_file, synthesize_demo_song, StereoAudioBuffer};
use crate::audio::engine::{ActivePlaybackTrack, EngineCommand, OutputMode, RealtimeAudioEngine};
use crate::dsp::export::export_processed_wav;
use crate::dsp::riff_builder::{assemble_riff_arrangement, build_preview_summary, AssembledRiffTrack};
use crate::error::ServiceError;
use crate::models::{
    format_pitch_class, AiModelStatus, ChordEngineMode, ChordEvent, ChordQuality,
    ExportAudioRequest, ExportAudioResult, ExportTarget, JamMasterParams, PlaybackSourceMode,
    PlaybackTelemetry, RecentSessionEntry, RiffBuilderPreview, RiffSessionFile, RiffSlice,
    SavedLoop, TrackAnalysis,
};
use crate::storage::{
    load_recent_sessions, load_session_file, record_recent_session, save_session_file,
};

fn check_range(name: &str, unit: &str, value: f64, min: f64, max: f64) -> Result<(), ServiceError> {
    if value.is_finite() && value >= min && value <= max {
        return Ok(());
    }
    let shown = if value.is_finite() { format!("{value}") } else { "not a finite number".to_string() };
    Err(ServiceError::InvalidParam(format!(
        "{name} must be between {min} and {max}{unit} (got {shown})."
    )))
}

fn check_finite(name: &str, value: f64) -> Result<(), ServiceError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(ServiceError::InvalidParam(format!("{name} must be a finite number.")))
    }
}

/// Range check for an f32 field. The comparison is done in f32 against f32 bounds, so a
/// slider endpoint such as 0.35 or 1.2 (the nearest f32 to the literal) is accepted exactly.
fn check_range32(name: &str, unit: &str, value: f32, min: f32, max: f32) -> Result<(), ServiceError> {
    if value.is_finite() && value >= min && value <= max {
        return Ok(());
    }
    let shown = if value.is_finite() { format!("{value}") } else { "not a finite number".to_string() };
    Err(ServiceError::InvalidParam(format!(
        "{name} must be between {min} and {max}{unit} (got {shown})."
    )))
}

/// Validates every numeric Jam Master field, naming the first bad one. Ranges are the
/// desktop app's own slider ranges (tempo 25 to 200 percent, pitch -12 to 12 semitones,
/// fine tune -100 to 100 cents, and so on). Nothing is applied here.
pub fn validate_jam_params(p: &JamMasterParams) -> Result<(), ServiceError> {
    let t = p.tempo_ratio;
    if !(t.is_finite() && t >= 0.25_f32 && t <= 2.0_f32) {
        let got = if t.is_finite() {
            format!("{t}, which is {} percent", (t as f64 * 100.0).round())
        } else {
            "not a finite number".to_string()
        };
        return Err(ServiceError::InvalidParam(format!(
            "Tempo must be 25 to 200 percent of the original speed, as a ratio from 0.25 to 2.0 (got {got})."
        )));
    }
    check_range("Pitch semitones", " semitones", p.pitch_semitones as f64, -12.0, 12.0)?;
    check_range32("Fine tune", " cents", p.fine_tune_cents, -100.0, 100.0)?;
    check_range("Capo fret", "", p.capo_fret as f64, 0.0, 11.0)?;
    check_range32("Master volume", " (1.0 is full scale)", p.master_volume, 0.0, 1.25)?;
    check_range32("Metronome level", "", p.metronome_volume, 0.0, 1.0)?;
    check_range("Metronome subdivision", " (1 is quarter notes, 2 is eighth notes)", p.metronome_subdivision as f64, 1.0, 2.0)?;
    check_finite("Loop start", p.loop_start_sec)?;
    check_finite("Loop end", p.loop_end_sec)?;
    check_range32("Speed trainer start tempo", " as a ratio", p.speed_trainer.start_tempo, 0.35, 1.2)?;
    check_range32("Speed trainer target tempo", " as a ratio", p.speed_trainer.target_tempo, 0.5, 1.5)?;
    check_finite("Speed trainer step", p.speed_trainer.step_tempo as f64)?;
    let iso = &p.isolate;
    check_range32("Isolate pan", " (-1 is hard left, 0 center, 1 hard right)", iso.pan_position, -1.0, 1.0)?;
    check_range32("Isolate width", "", iso.width, 0.05, 1.0)?;
    check_range32("Isolate separation", "", iso.separation, 0.0, 1.0)?;
    check_range32("Isolate low cut", " Hz", iso.low_hz, 20.0, 1200.0)?;
    check_range32("Isolate high cut", " Hz", iso.high_hz, 500.0, 16000.0)?;
    Ok(())
}

/// Brings every out-of-range or non-finite saved Jam Master value into range (a
/// non-finite value becomes the default) so an old or hand-edited session still opens
/// and cannot poison later updates.
fn sanitize_jam_params(p: &mut JamMasterParams) {
    let d = JamMasterParams::default();
    fn c32(v: &mut f32, min: f32, max: f32, default: f32) {
        *v = if v.is_finite() { v.clamp(min, max) } else { default };
    }
    c32(&mut p.tempo_ratio, 0.25, 2.0, d.tempo_ratio);
    p.pitch_semitones = p.pitch_semitones.clamp(-12, 12);
    c32(&mut p.fine_tune_cents, -100.0, 100.0, 0.0);
    p.capo_fret = p.capo_fret.min(11);
    c32(&mut p.master_volume, 0.0, 1.25, d.master_volume);
    c32(&mut p.metronome_volume, 0.0, 1.0, d.metronome_volume);
    p.metronome_subdivision = p.metronome_subdivision.clamp(1, 2);
    if !p.loop_start_sec.is_finite() {
        p.loop_start_sec = d.loop_start_sec;
    }
    if !p.loop_end_sec.is_finite() {
        p.loop_end_sec = d.loop_end_sec;
    }
    c32(&mut p.speed_trainer.start_tempo, 0.35, 1.2, d.speed_trainer.start_tempo);
    c32(&mut p.speed_trainer.target_tempo, 0.5, 1.5, d.speed_trainer.target_tempo);
    if !p.speed_trainer.step_tempo.is_finite() {
        p.speed_trainer.step_tempo = d.speed_trainer.step_tempo;
    }
    let i = &mut p.isolate;
    c32(&mut i.pan_position, -1.0, 1.0, d.isolate.pan_position);
    c32(&mut i.width, 0.05, 1.0, d.isolate.width);
    c32(&mut i.separation, 0.0, 1.0, d.isolate.separation);
    c32(&mut i.low_hz, 20.0, 1200.0, d.isolate.low_hz);
    c32(&mut i.high_hz, 500.0, 16000.0, d.isolate.high_hz);
}

/// Validates beat grid inputs (the desktop app's BPM box accepts 35 to 280).
pub fn validate_beat_grid(
    bpm: f64,
    time_sig_beats: u8,
    downbeat_phase: u8,
    beat_offset_ms: f32,
) -> Result<(), ServiceError> {
    check_range("Beat grid bpm", " bpm", bpm, 35.0, 280.0)?;
    check_range("Time signature beats per bar", "", time_sig_beats as f64, 2.0, 12.0)?;
    if downbeat_phase >= time_sig_beats {
        return Err(ServiceError::InvalidParam(format!(
            "Downbeat phase must be 0 to {} for {time_sig_beats} beats per bar (got {downbeat_phase}).",
            time_sig_beats - 1
        )));
    }
    check_finite("Beat offset", beat_offset_ms as f64)?;
    Ok(())
}

/// The desktop app has four saved-loop slots (buttons #1 to #4, keys 1 to 4).
pub const MAX_SAVED_LOOPS: usize = 4;

/// Rejects only what could never have worked: non-finite times. Everything else the app can
/// send is accepted as before (the riff assembler clamps times to the track and repeats to
/// 1..32 itself; names, ids and colours are free text). Nothing is applied here.
/// Agent-facing limits (name length, slice count, total length, strict ranges) live in the
/// MCP adapter, not here.
pub fn validate_riff_slices(slices: &[RiffSlice]) -> Result<(), ServiceError> {
    for (i, s) in slices.iter().enumerate() {
        check_finite(&format!("slices[{i}].start_sec"), s.start_sec)?;
        check_finite(&format!("slices[{i}].end_sec"), s.end_sec)?;
    }
    Ok(())
}

/// Validates saved-loop slots (the app has slots 1 to 4, each used once) and normalises the
/// times into the track: start into 0..duration, end no later than the duration, as the old
/// riff builder clamped. Non-finite times are rejected. Nothing is applied here.
pub fn validate_saved_loops(loops: &mut [SavedLoop], duration: f64) -> Result<(), ServiceError> {
    if loops.len() > MAX_SAVED_LOOPS {
        return Err(ServiceError::InvalidParam(format!(
            "loops can hold at most {MAX_SAVED_LOOPS} entries, one per slot 1 to {MAX_SAVED_LOOPS} (got {}).",
            loops.len()
        )));
    }
    let mut seen = [false; MAX_SAVED_LOOPS + 1];
    for (i, l) in loops.iter().enumerate() {
        let p = format!("loops[{i}]");
        check_range(&format!("{p}.slot"), "", l.slot as f64, 1.0, MAX_SAVED_LOOPS as f64)?;
        if std::mem::replace(&mut seen[l.slot as usize], true) {
            return Err(ServiceError::InvalidParam(format!("{p}.slot: slot {} is used more than once; each slot may appear once.", l.slot)));
        }
        check_finite(&format!("{p}.start_sec"), l.start_sec)?;
        check_finite(&format!("{p}.end_sec"), l.end_sec)?;
    }
    for l in loops.iter_mut() {
        l.start_sec = l.start_sec.clamp(0.0, duration.max(0.0));
        l.end_sec = l.end_sec.min(duration);
    }
    Ok(())
}

pub struct SessionSnapshot {
    pub buffer: StereoAudioBuffer,
    pub analysis: TrackAnalysis,
    pub original_detected_chords: Vec<ChordEvent>,
    pub jam_params: JamMasterParams,
    pub saved_loops: Vec<SavedLoop>,
    pub riff_slices: Vec<RiffSlice>,
    pub assembled_riff: Option<AssembledRiffTrack>,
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

pub struct Service {
    data_dir: PathBuf,
    engine: RealtimeAudioEngine,
    session: RwLock<Option<SessionSnapshot>>,
    preferred_engine: RwLock<ChordEngineMode>,
    allow_ai: bool,
    cache: Option<AnalysisCache>,
    analysis_runs: AtomicUsize,
    riff_mode: AtomicBool,
}

/// The chord engine chosen at start: AI only when allowed and a verified model is installed.
pub(crate) fn initial_chord_engine(allow_ai: bool, model_installed: bool) -> ChordEngineMode {
    if allow_ai && model_installed {
        ChordEngineMode::AiBtc
    } else {
        ChordEngineMode::FastDsp
    }
}

impl Service {
    /// `allow_ai` gates the AI chord engine: it is selected at start only when
    /// allowed and the model is installed, and `download_ai_model` and
    /// `set_chord_engine(AiBtc)` return `ServiceError::AiDisabled` when it is false.
    pub fn new(data_dir: PathBuf, mode: OutputMode, allow_ai: bool) -> Self {
        let initial_engine =
            initial_chord_engine(allow_ai, ai_chords::get_ai_model_status(&data_dir).installed);
        Self {
            data_dir,
            engine: RealtimeAudioEngine::start_with(mode),
            session: RwLock::new(None),
            preferred_engine: RwLock::new(initial_engine),
            riff_mode: AtomicBool::new(false),
            allow_ai,
            cache: None,
            analysis_runs: AtomicUsize::new(0),
        }
    }

    /// Enables the on-disk analysis cache for `load_audio_track`. Off by default (the desktop
    /// app never sets it).
    pub fn with_cache(mut self, cache: AnalysisCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Diagnostic: how many times the beat/chord/key analyser has actually run on this service
    /// (a cache hit does not count).
    pub fn analysis_runs(&self) -> usize {
        self.analysis_runs.load(Ordering::Relaxed)
    }

    /// Run `f` over the loaded session, or `NoSession` when none is loaded.
    pub fn with_session<R>(
        &self,
        f: impl FnOnce(&SessionSnapshot) -> R,
    ) -> Result<R, ServiceError> {
        let guard = self.session.read();
        guard.as_ref().map(f).ok_or(ServiceError::NoSession)
    }

    /// Mutable variant of `with_session`.
    pub fn with_session_mut<R>(
        &self,
        f: impl FnOnce(&mut SessionSnapshot) -> R,
    ) -> Result<R, ServiceError> {
        let mut guard = self.session.write();
        guard.as_mut().map(f).ok_or(ServiceError::NoSession)
    }

    fn install_buffer(&self, buf: StereoAudioBuffer) -> LoadedSessionPayload {
        self.install_buffer_with(buf, None)
    }

    /// Installs `buf`, using `precomputed` analysis (a validated cache hit) instead of analysing.
    fn install_buffer_with(
        &self,
        buf: StereoAudioBuffer,
        precomputed: Option<TrackAnalysis>,
    ) -> LoadedSessionPayload {
        let analysis = match precomputed {
            Some(a) => a,
            None => {
                let engine_mode = *self.preferred_engine.read();
                self.analysis_runs.fetch_add(1, Ordering::Relaxed);
                analyze_track_with_engine(&buf, engine_mode, Some(&self.data_dir))
            }
        };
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
        self.riff_mode.store(false, Ordering::Relaxed);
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

    pub fn load_demo_track(&self) -> Result<LoadedSessionPayload, ServiceError> {
        let demo = synthesize_demo_song();
        Ok(self.install_buffer(demo))
    }

    pub fn load_audio_track(&self, path: &Path) -> Result<LoadedSessionPayload, ServiceError> {
        let decoded = decode_audio_file(path).map_err(|e| ServiceError::Audio(e.to_string()))?;
        let Some(cache) = &self.cache else {
            return Ok(self.install_buffer(decoded));
        };
        let hash = match hash_file(path) {
            Ok(h) => Some(h),
            Err(e) => {
                eprintln!("riffstation: analysis cache skipped, cannot hash the audio file: {e}");
                None
            }
        };
        // Look up under the engine that would be requested now. An entry only ever holds an
        // analysis produced by the engine in its key, so a built-in-detector fallback is stored
        // under the built-in key and never served as an AI result (a later AI request misses
        // and re-analyses rather than trusting the fallback).
        let requested = *self.preferred_engine.read();
        if let Some(hash) = &hash {
            if let Some(mut hit) = cache.get(&CacheKey::new(hash.clone(), requested)) {
                let same_audio = hit.sample_rate == decoded.sample_rate
                    && hit.channels == decoded.original_channels
                    && (hit.duration_sec - decoded.duration_sec()).abs() < 0.01;
                if same_audio {
                    hit.title = decoded.title.clone();
                    hit.source_path = decoded.source_path.clone();
                    hit.is_demo = decoded.is_demo;
                    return Ok(self.install_buffer_with(decoded, Some(hit)));
                }
            }
        }
        let payload = self.install_buffer(decoded);
        if let Some(hash) = hash {
            let cache_key = CacheKey::new(hash, payload.analysis.chord_engine);
            if let Err(e) = cache.put(&cache_key, &payload.analysis) {
                eprintln!("riffstation: analysis cache write failed (continuing): {e}");
            }
        }
        Ok(payload)
    }

    pub fn play(&self) {
        self.engine.send(EngineCommand::Play);
    }

    pub fn pause(&self) {
        self.engine.send(EngineCommand::Pause);
    }

    pub fn stop(&self) {
        self.engine.send(EngineCommand::Stop);
    }

    /// Moves the playhead. Only finite, non-negative seconds are accepted. The engine clamps
    /// the position to the active track (the song, or the riff arrangement in Riff Builder
    /// mode); the position returned is that clamp as seen from the current source mode.
    pub fn seek(&self, position_sec: f64) -> Result<f64, ServiceError> {
        if !position_sec.is_finite() {
            return Err(ServiceError::InvalidParam(
                "seconds must be a finite number (not NaN or infinity)".into(),
            ));
        }
        if position_sec < 0.0 {
            return Err(ServiceError::InvalidParam(
                "seconds must not be negative; use 0 for the start of the track".into(),
            ));
        }
        let riff_mode = self.riff_mode.load(Ordering::Relaxed);
        let max_sec = self.with_session(|s| match (&s.assembled_riff, riff_mode) {
            (Some(riff), true) => riff.buffer.duration_sec(),
            _ => s.analysis.duration_sec,
        })?;
        self.engine.send(EngineCommand::Seek(position_sec));
        Ok(position_sec.min(max_sec))
    }

    /// True when this service was created with AI features allowed.
    pub fn ai_allowed(&self) -> bool {
        self.allow_ai
    }

    /// The chord engine requested for new analyses (the engine actually used is
    /// `TrackAnalysis::chord_engine`; they differ when AI fell back to the built-in detector).
    pub fn preferred_chord_engine(&self) -> ChordEngineMode {
        *self.preferred_engine.read()
    }

    pub fn set_source_mode(&self, mode: PlaybackSourceMode) {
        self.riff_mode.store(mode == PlaybackSourceMode::RiffBuilder, Ordering::Relaxed);
        self.engine.send(EngineCommand::SetSourceMode(mode));
    }

    /// Replaces the Jam Master settings. Every numeric field is checked first
    /// (`InvalidParam` naming the field and its range); nothing is applied on failure.
    pub fn update_jam_params(&self, params: JamMasterParams) -> Result<(), ServiceError> {
        validate_jam_params(&params)?;
        if let Some(ref mut sess) = *self.session.write() {
            sess.jam_params = params.clone();
        }
        self.engine.send(EngineCommand::UpdateJamParams(params));
        Ok(())
    }

    pub fn telemetry(&self) -> PlaybackTelemetry {
        self.engine.telemetry_snapshot()
    }

    pub fn update_beat_grid(
        &self,
        bpm: f64,
        time_sig_beats: u8,
        downbeat_phase: u8,
        beat_offset_ms: f32,
    ) -> Result<TrackAnalysis, ServiceError> {
        // As before: a phase past the bar length wraps around it (4 beats to 3 with phase 3 gives 0).
        let downbeat_phase = if time_sig_beats >= 2 { downbeat_phase % time_sig_beats } else { downbeat_phase };
        validate_beat_grid(bpm, time_sig_beats, downbeat_phase, beat_offset_ms)?;
        let engine_mode = *self.preferred_engine.read();
        self.with_session_mut(|sess| {
            let clamped_bpm = bpm;
            let clamped_ts = time_sig_beats;
            let clamped_phase = downbeat_phase;

            let (beats, chords, key, active_engine) = recompute_beat_grid_and_chords(
                &sess.buffer,
                clamped_bpm,
                clamped_ts,
                clamped_phase,
                beat_offset_ms,
                sess.analysis.detected_tuning_cents,
                &sess.analysis.chords,
                engine_mode,
                Some(&self.data_dir),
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
            self.engine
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
            self.engine.send(EngineCommand::SetRiffTrack(
                sess.assembled_riff.as_ref().map(|a| ActivePlaybackTrack {
                    buffer: a.buffer.clone(),
                    beats: Arc::new(a.beats.clone()),
                    chords: Arc::new(a.chords.clone()),
                    bpm: sess.analysis.active_bpm,
                    time_sig_beats: sess.analysis.time_sig_beats,
                }),
            ));

            sess.analysis.clone()
        })
    }

    pub fn edit_chord_event(
        &self,
        chord_id: usize,
        root: u8,
        quality: ChordQuality,
        bass: Option<u8>,
    ) -> Result<Vec<ChordEvent>, ServiceError> {
        if root > 11 || bass.map_or(false, |b| b > 11) {
            return Err(ServiceError::InvalidParam(
                "Chord root and bass must be pitch classes 0 to 11 (0 is C, 1 is C#, ... 11 is B).".into(),
            ));
        }
        self.with_session_mut(|sess| {
            let target = sess
                .analysis
                .chords
                .iter_mut()
                .find(|c| c.id == chord_id)
                .ok_or_else(|| {
                    ServiceError::InvalidParam(format!("Chord segment #{chord_id} not found"))
                })?;

            target.root = root;
            target.quality = quality;
            target.bass = bass;
            target.user_edited = true;

            refresh_engine_chords(sess, &self.engine);
            Ok(sess.analysis.chords.clone())
        })?
    }

    pub fn reset_detected_chords(&self) -> Result<Vec<ChordEvent>, ServiceError> {
        self.with_session_mut(|sess| {
            sess.analysis.chords = sess.original_detected_chords.clone();
            refresh_engine_chords(sess, &self.engine);
            sess.analysis.chords.clone()
        })
    }

    pub fn ai_model_status(&self) -> AiModelStatus {
        ai_chords::get_ai_model_status(&self.data_dir)
    }

    /// Downloads the AI chord model, reporting `(downloaded, total)` bytes through
    /// `on_progress`. Blocks until done. Returns `AiDisabled` when AI is not allowed.
    pub fn download_ai_model(
        &self,
        on_progress: impl FnMut(u64, u64),
    ) -> Result<AiModelStatus, ServiceError> {
        if !self.allow_ai {
            return Err(ServiceError::AiDisabled);
        }
        ai_chords::download_btc_model(&self.data_dir, on_progress)
            .map_err(|e| ServiceError::Io(e.to_string()))
    }

    /// Switches the chord engine and re-detects chords. Blocks while analysing.
    /// `AiBtc` returns `AiDisabled` when AI is not allowed.
    pub fn set_chord_engine(&self, mode: ChordEngineMode) -> Result<TrackAnalysis, ServiceError> {
        if mode == ChordEngineMode::AiBtc {
            if !self.allow_ai {
                return Err(ServiceError::AiDisabled);
            }
            if !ai_chords::get_ai_model_status(&self.data_dir).installed {
                let msg = if ai_chords::btc_model_path(&self.data_dir).is_file() {
                    "The AI chord model file failed its integrity check. Delete it and download it again."
                } else {
                    "AI chord model is not installed yet. Download it first."
                };
                return Err(ServiceError::InvalidParam(msg.to_string()));
            }
        }

        *self.preferred_engine.write() = mode;

        let (buf, beats, tuning_cents, prev_chords) = self.with_session(|sess| {
            (
                sess.buffer.clone(),
                sess.analysis.beats.clone(),
                sess.analysis.detected_tuning_cents,
                sess.analysis.chords.clone(),
            )
        })?;

        let (chords, key, active_engine) = redetect_chords_with_engine(
            &buf,
            &beats,
            tuning_cents,
            &prev_chords,
            mode,
            Some(&self.data_dir),
        );

        self.with_session_mut(|sess| {
            sess.original_detected_chords = chords.clone();
            sess.analysis.chords = chords;
            sess.analysis.key = key;
            sess.analysis.chord_engine = active_engine;
            refresh_engine_chords(sess, &self.engine);
            sess.analysis.clone()
        })
    }

    pub fn update_riff_slices(
        &self,
        slices: Vec<RiffSlice>,
    ) -> Result<Option<RiffBuilderPreview>, ServiceError> {
        self.with_session_mut(|sess| {
            validate_riff_slices(&slices)?;
            sess.riff_slices = slices;
            sess.assembled_riff = assemble_riff_arrangement(
                &sess.buffer,
                &sess.analysis.beats,
                &sess.analysis.chords,
                &sess.riff_slices,
                sess.analysis.time_sig_beats,
            );

            let preview = sess.assembled_riff.as_ref().map(build_preview_summary);
            self.engine.send(EngineCommand::SetRiffTrack(
                sess.assembled_riff.as_ref().map(|a| ActivePlaybackTrack {
                    buffer: a.buffer.clone(),
                    beats: Arc::new(a.beats.clone()),
                    chords: Arc::new(a.chords.clone()),
                    bpm: sess.analysis.active_bpm,
                    time_sig_beats: sess.analysis.time_sig_beats,
                }),
            ));

            Ok(preview)
        })?
    }

    /// No-op when no track is loaded (same as the app always did). Loops are checked and clamped to the track
    /// before any is applied.
    pub fn update_saved_loops(&self, mut loops: Vec<SavedLoop>) -> Result<(), ServiceError> {
        if let Some(ref mut sess) = *self.session.write() {
            validate_saved_loops(&mut loops, sess.buffer.duration_sec())?;
            sess.saved_loops = loops;
        }
        Ok(())
    }

    pub fn save_session(
        &self,
        path: &Path,
        instrument: &str,
        prefer_flats: bool,
        left_handed: bool,
    ) -> Result<(), ServiceError> {
        self.with_session(|sess| {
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
                instrument: instrument.to_string(),
                prefer_flats,
                left_handed,
            };

            save_session_file(path, &file).map_err(|e| ServiceError::Io(e.to_string()))?;

            let key_label = format!(
                "{}{}",
                format_pitch_class(sess.analysis.key.root, prefer_flats),
                if sess.analysis.key.is_minor { "m" } else { "" }
            );
            record_recent_session(
                &self.data_dir,
                RecentSessionEntry {
                    title: sess.analysis.title.clone(),
                    session_path: Some(path.to_string_lossy().into_owned()),
                    audio_path: sess.analysis.source_path.clone(),
                    is_demo: sess.analysis.is_demo,
                    bpm: sess.analysis.active_bpm,
                    key_label,
                    updated_at: String::new(),
                },
            );
            Ok(())
        })?
    }

    pub fn open_session(&self, path: &Path) -> Result<LoadedSessionPayload, ServiceError> {
        self.open_session_inner(path, None)
    }

    /// Like `open_session`, but decodes exactly `audio_path` instead of the (possibly
    /// relative) path stored in the session file. Used by adapters that have already
    /// validated and canonicalised the audio location.
    pub fn open_session_with_audio(
        &self,
        session_file: &Path,
        audio_path: &Path,
    ) -> Result<LoadedSessionPayload, ServiceError> {
        self.open_session_inner(session_file, Some(audio_path))
    }

    fn open_session_inner(
        &self,
        path: &Path,
        audio_override: Option<&Path>,
    ) -> Result<LoadedSessionPayload, ServiceError> {
        let mut file = load_session_file(path).map_err(|e| ServiceError::Io(e.to_string()))?;
        // Saved values outside the app's ranges are clamped, never an error, so old sessions open.
        sanitize_jam_params(&mut file.jam_params);
        file.bpm = if file.bpm.is_finite() { file.bpm.clamp(35.0, 280.0) } else { 120.0 };
        file.time_sig_beats = file.time_sig_beats.clamp(2, 12);
        file.downbeat_phase %= file.time_sig_beats;
        if !file.beat_offset_ms.is_finite() {
            file.beat_offset_ms = 0.0;
        }
        let buf = if file.is_demo || file.audio_path.is_none() {
            synthesize_demo_song()
        } else if let Some(ref audio_p) = file.audio_path {
            let target = audio_override.unwrap_or_else(|| Path::new(audio_p));
            decode_audio_file(target).map_err(|e| ServiceError::Audio(e.to_string()))?
        } else {
            synthesize_demo_song()
        };

        let mut payload = self.install_buffer(buf);

        // Apply saved grid, chords, Jam Master params, saved loops, and Riff Builder slices.
        // Everything is built from the saved file first (clamped to the new audio's length, so
        // a session saved from a longer track cannot point past the end), and only then
        // committed under the one write lock, so a failure part way never leaves the
        // snapshot and the engine out of step.
        {
            let mut guard = self.session.write();
            if let Some(ref mut sess) = *guard {
                let duration = sess.buffer.duration_sec();
                let engine_mode = *self.preferred_engine.read();
                let (beats, _, key, active_engine) = recompute_beat_grid_and_chords(
                    &sess.buffer,
                    file.bpm,
                    file.time_sig_beats,
                    file.downbeat_phase,
                    file.beat_offset_ms,
                    sess.analysis.detected_tuning_cents,
                    &[],
                    engine_mode,
                    Some(&self.data_dir),
                );
                let saved_chords = clamp_chords_to_duration(file.chords, duration);
                let chords = if saved_chords.is_empty() {
                    sess.analysis.chords.clone()
                } else {
                    saved_chords
                };
                let mut jam_params = file.jam_params;
                clamp_loop_to_duration(&mut jam_params, duration);
                let saved_loops: Vec<SavedLoop> = file
                    .saved_loops
                    .into_iter()
                    .filter(|l| l.start_sec < duration)
                    .map(|mut l| {
                        l.end_sec = l.end_sec.min(duration);
                        l
                    })
                    .filter(|l| l.end_sec > l.start_sec)
                    .collect();
                let riff_slices: Vec<RiffSlice> = file
                    .riff_slices
                    .into_iter()
                    .filter(|sl| sl.start_sec < duration)
                    .map(|mut sl| {
                        sl.end_sec = sl.end_sec.min(duration);
                        sl
                    })
                    .filter(|sl| sl.end_sec > sl.start_sec)
                    .collect();
                let assembled_riff = assemble_riff_arrangement(
                    &sess.buffer,
                    &beats,
                    &chords,
                    &riff_slices,
                    file.time_sig_beats,
                );

                sess.analysis.chord_engine = active_engine;
                sess.analysis.active_bpm = file.bpm;
                sess.analysis.time_sig_beats = file.time_sig_beats;
                sess.analysis.downbeat_phase = file.downbeat_phase;
                sess.analysis.beat_offset_ms = file.beat_offset_ms;
                sess.analysis.beats = beats;
                sess.analysis.chords = chords;
                sess.analysis.key = key;
                sess.jam_params = jam_params;
                sess.saved_loops = saved_loops;
                sess.riff_slices = riff_slices;
                sess.assembled_riff = assembled_riff;

                self.engine
                    .send(EngineCommand::SetSongTrack(ActivePlaybackTrack {
                        buffer: sess.buffer.clone(),
                        beats: Arc::new(sess.analysis.beats.clone()),
                        chords: Arc::new(sess.analysis.chords.clone()),
                        bpm: sess.analysis.active_bpm,
                        time_sig_beats: sess.analysis.time_sig_beats,
                    }));
                self.engine.send(EngineCommand::SetRiffTrack(
                    sess.assembled_riff.as_ref().map(|a| ActivePlaybackTrack {
                        buffer: a.buffer.clone(),
                        beats: Arc::new(a.beats.clone()),
                        chords: Arc::new(a.chords.clone()),
                        bpm: sess.analysis.active_bpm,
                        time_sig_beats: sess.analysis.time_sig_beats,
                    }),
                ));
                self.engine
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

    pub fn recent_sessions(&self) -> Vec<RecentSessionEntry> {
        load_recent_sessions(&self.data_dir)
    }

    /// Snapshots what the render needs under a short read lock (the audio buffers are
    /// reference counted, so this copies pointers, not samples), releases the lock, then
    /// renders and writes the WAV. Other actions, including loading a track, are not
    /// blocked while a long export runs.
    pub fn export_audio(&self, req: ExportAudioRequest) -> Result<ExportAudioResult, ServiceError> {
        let (buffer, beats, jam, range) = self.with_session(|sess| {
            Ok::<_, ServiceError>(match req.target {
                ExportTarget::FullSong => {
                    (sess.buffer.clone(), sess.analysis.beats.clone(), sess.jam_params.clone(), None)
                }
                ExportTarget::CurrentLoop => {
                    let start = sess.jam_params.loop_start_sec.max(0.0);
                    let end = sess
                        .jam_params
                        .loop_end_sec
                        .max(start + 0.1)
                        .min(sess.buffer.duration_sec());
                    (
                        sess.buffer.clone(),
                        sess.analysis.beats.clone(),
                        sess.jam_params.clone(),
                        Some((start, end)),
                    )
                }
                ExportTarget::RiffBuilder => {
                    let riff = sess.assembled_riff.as_ref().ok_or_else(|| {
                        ServiceError::InvalidParam(
                            "Riff Builder timeline is empty \u{2014} add at least one slice first"
                                .to_string(),
                        )
                    })?;
                    (riff.buffer.clone(), riff.beats.clone(), sess.jam_params.clone(), None)
                }
            })
        })??;
        export_processed_wav(&buffer, &beats, &jam, &req, range)
            .map_err(|e| ServiceError::Audio(e.to_string()))
    }
}

/// Drops chords that start at or after `duration` and trims the last one to it.
fn clamp_chords_to_duration(chords: Vec<ChordEvent>, duration: f64) -> Vec<ChordEvent> {
    chords
        .into_iter()
        .filter(|c| c.start_sec < duration)
        .map(|mut c| {
            c.end_sec = c.end_sec.min(duration);
            c
        })
        .filter(|c| c.end_sec > c.start_sec)
        .collect()
}

/// Keeps the saved loop region inside the audio; falls back to the whole track.
fn clamp_loop_to_duration(p: &mut JamMasterParams, duration: f64) {
    if !(p.loop_start_sec >= 0.0 && p.loop_start_sec < duration) {
        p.loop_start_sec = 0.0;
    }
    p.loop_end_sec = p.loop_end_sec.min(duration);
    if !(p.loop_end_sec > p.loop_start_sec) {
        p.loop_end_sec = duration;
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

#[cfg(test)]
mod tests {
    use super::initial_chord_engine;
    use crate::models::ChordEngineMode::{AiBtc, FastDsp};

    #[test]
    fn initial_engine_truth_table() {
        assert_eq!(initial_chord_engine(false, true), FastDsp, "AI not allowed, model installed");
        assert_eq!(initial_chord_engine(true, true), AiBtc);
        assert_eq!(initial_chord_engine(true, false), FastDsp);
        assert_eq!(initial_chord_engine(false, false), FastDsp);
    }

    #[test]
    fn fallback_engine_analysis_is_not_served_as_ai() {
        use super::Service;
        use crate::audio::engine::OutputMode;
        use crate::cache::{hash_file, AnalysisCache, CacheKey};

        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let wav = dir.path().join("a.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 22_050,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for i in 0..(22_050 * 5) {
            let t = i as f32 / 22_050.0;
            let click = if i % 11_025 < 300 { 0.6 } else { 0.0 };
            w.write_sample((((t * 220.0 * std::f32::consts::TAU).sin() * 0.3 + click) * 30_000.0) as i16)
                .unwrap();
        }
        w.finalize().unwrap();

        let cache = AnalysisCache::new(&data).unwrap();
        let svc = Service::new(data.clone(), OutputMode::Offline, true).with_cache(cache);
        // AI requested but no model installed: the analyser falls back to the built-in detector.
        *svc.preferred_engine.write() = AiBtc;
        let loaded = svc.load_audio_track(&wav).unwrap();
        assert_eq!(loaded.analysis.chord_engine, FastDsp, "fell back");

        let cache = AnalysisCache::new(&data).unwrap();
        let hash = hash_file(&wav).unwrap();
        assert!(cache.get(&CacheKey::new(hash.clone(), AiBtc)).is_none(), "not stored as AI");
        assert!(cache.get(&CacheKey::new(hash, FastDsp)).is_some(), "stored as built-in");

        // Asking for AI again must re-analyse, not serve the fallback entry.
        let again = svc.load_audio_track(&wav).unwrap();
        assert_eq!(svc.analysis_runs(), 2);
        assert_eq!(again.analysis.chord_engine, FastDsp);
    }
}
