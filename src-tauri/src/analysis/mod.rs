pub mod beats;
pub mod chords;
pub mod tuning;

use crate::audio::decoder::StereoAudioBuffer;
use crate::models::{ChordEvent, TrackAnalysis};

/// Full initial MIR analysis of a decoded stereo buffer (Tuning + Beat/Downbeat Grid + Chords + Key + Mipmaps).
pub fn analyze_track(buf: &StereoAudioBuffer) -> TrackAnalysis {
    let mono = mix_to_mono(&buf.left, &buf.right);
    let tuning_cents = tuning::estimate_tuning_cents(&mono, buf.sample_rate);
    let beat_analysis = beats::detect_beats_and_tempo(&mono, buf.sample_rate, 4);
    let (chords, key) = chords::detect_chords_and_key_stereo(
        &buf.left,
        &buf.right,
        buf.sample_rate,
        &beat_analysis.beats,
        buf.duration_sec(),
        tuning_cents,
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
        beats: beat_analysis.beats,
        chords,
        waveform,
    }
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
) -> (Vec<crate::models::BeatMarker>, Vec<ChordEvent>, crate::models::SongKey) {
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
    let (mut detected_chords, key) = chords::detect_chords_and_key_stereo(
        &buf.left,
        &buf.right,
        buf.sample_rate,
        &beats,
        buf.duration_sec(),
        tuning_cents,
    );

    // Re-apply user-edited chords by midpoint timestamp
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

    (beats, detected_chords, key)
}

pub fn mix_to_mono(left: &[f32], right: &[f32]) -> Vec<f32> {
    let n = left.len().min(right.len());
    let mut mono = Vec::with_capacity(n);
    for i in 0..n {
        mono.push(0.5 * (left[i] + right[i]));
    }
    mono
}
