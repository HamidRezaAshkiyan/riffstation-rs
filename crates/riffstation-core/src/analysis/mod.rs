pub mod ai_chords;
pub mod beats;
pub mod chords;
pub mod tuning;

use std::path::Path;

use crate::audio::decoder::StereoAudioBuffer;
use crate::models::{BeatMarker, ChordEngineMode, ChordEvent, SongKey, TrackAnalysis};

/// Full initial MIR analysis of a decoded stereo buffer (Tuning + Beat/Downbeat Grid + Chords + Key + Mipmaps).
/// Uses the default FastDsp engine when no AI model directory is supplied.
pub fn analyze_track(buf: &StereoAudioBuffer) -> TrackAnalysis {
    analyze_track_with_engine(buf, ChordEngineMode::FastDsp, None)
}

/// Full MIR analysis using the requested chord recognition engine (`FastDsp` or `AiBtc`).
/// Gracefully falls back to `FastDsp` if `AiBtc` is requested but the model is missing or fails.
pub fn analyze_track_with_engine(
    buf: &StereoAudioBuffer,
    requested_engine: ChordEngineMode,
    data_dir: Option<&Path>,
) -> TrackAnalysis {
    let mono = mix_to_mono(&buf.left, &buf.right);
    let tuning_cents = tuning::estimate_tuning_cents(&mono, buf.sample_rate);
    let beat_analysis = beats::detect_beats_and_tempo(&mono, buf.sample_rate, 4);

    let (chords, key, active_engine) = detect_chords_dispatch(
        buf,
        &beat_analysis.beats,
        tuning_cents,
        requested_engine,
        data_dir,
    );
    let waveform = buf.compute_waveform_overview();

    TrackAnalysis {
        title: buf.title.clone(),
        source_path: buf.source_path.clone(),
        is_demo: buf.is_demo,
        sample_rate: buf.sample_rate,
        channels: buf.original_channels,
        duration_sec: buf.duration_sec(),
        detected_bpm: beat_analysis.bpm,
        active_bpm: beat_analysis.bpm,
        detected_tuning_cents: tuning_cents,
        time_sig_beats: 4,
        downbeat_phase: beat_analysis.downbeat_phase,
        beat_offset_ms: 0.0,
        key,
        chord_engine: active_engine,
        beats: beat_analysis.beats,
        chords,
        waveform,
    }
}

/// Re-detects chords on an existing beat grid with the chosen engine while preserving user edits.
pub fn redetect_chords_with_engine(
    buf: &StereoAudioBuffer,
    beats: &[BeatMarker],
    tuning_cents: f32,
    previous_chords: &[ChordEvent],
    requested_engine: ChordEngineMode,
    data_dir: Option<&Path>,
) -> (Vec<ChordEvent>, SongKey, ChordEngineMode) {
    let (mut detected_chords, key, active_engine) =
        detect_chords_dispatch(buf, beats, tuning_cents, requested_engine, data_dir);

    reapply_user_edits(&mut detected_chords, previous_chords);
    (detected_chords, key, active_engine)
}

/// Rebuilds the beat/bar grid when the user edits BPM, shifts Downbeat (`Beat 1`), nudges offset, or changes meter,
/// and re-aligns automatic chords while preserving any manual user chord edits overlapping the beat span.
pub fn recompute_beat_grid_and_chords(
    buf: &StereoAudioBuffer,
    bpm: f64,
    time_sig_beats: u8,
    downbeat_phase: u8,
    beat_offset_ms: f32,
    tuning_cents: f32,
    previous_chords: &[ChordEvent],
    requested_engine: ChordEngineMode,
    data_dir: Option<&Path>,
) -> (Vec<BeatMarker>, Vec<ChordEvent>, SongKey, ChordEngineMode) {
    let mono = mix_to_mono(&buf.left, &buf.right);
    let beats = beats::build_manual_beat_grid(
        &mono,
        buf.sample_rate,
        buf.duration_sec(),
        bpm,
        time_sig_beats,
        downbeat_phase,
        beat_offset_ms,
    );
    let (mut detected_chords, key, active_engine) =
        detect_chords_dispatch(buf, &beats, tuning_cents, requested_engine, data_dir);

    reapply_user_edits(&mut detected_chords, previous_chords);
    (beats, detected_chords, key, active_engine)
}

fn detect_chords_dispatch(
    buf: &StereoAudioBuffer,
    beats: &[BeatMarker],
    tuning_cents: f32,
    requested_engine: ChordEngineMode,
    data_dir: Option<&Path>,
) -> (Vec<ChordEvent>, SongKey, ChordEngineMode) {
    if requested_engine == ChordEngineMode::AiBtc {
        if let Some(dir) = data_dir {
            if let Ok((chords, key)) = ai_chords::detect_chords_and_key_ai(
                &buf.left,
                &buf.right,
                buf.sample_rate,
                beats,
                buf.duration_sec(),
                tuning_cents,
                dir,
            ) {
                return (chords, key, ChordEngineMode::AiBtc);
            }
        }
    }

    let (chords, key) = chords::detect_chords_and_key_stereo(
        &buf.left,
        &buf.right,
        buf.sample_rate,
        beats,
        buf.duration_sec(),
        tuning_cents,
    );
    (chords, key, ChordEngineMode::FastDsp)
}

fn reapply_user_edits(detected_chords: &mut [ChordEvent], previous_chords: &[ChordEvent]) {
    for prev in previous_chords.iter().filter(|c| c.user_edited) {
        let mid = 0.5 * (prev.start_sec + prev.end_sec);
        if let Some(target) = detected_chords
            .iter_mut()
            .find(|c| mid >= c.start_sec && mid < c.end_sec)
        {
            target.root = prev.root;
            target.quality = prev.quality;
            target.bass = prev.bass;
            target.user_edited = true;
        }
    }
}

pub fn mix_to_mono(left: &[f32], right: &[f32]) -> Vec<f32> {
    let n = left.len().min(right.len());
    let mut mono = Vec::with_capacity(n);
    for i in 0..n {
        mono.push(0.5 * (left[i] + right[i]));
    }
    mono
}
