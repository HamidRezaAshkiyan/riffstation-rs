use std::sync::Arc;

use crate::audio::decoder::{StereoAudioBuffer, INTERNAL_SAMPLE_RATE};
use crate::dsp::stretcher::{sample_hermite_stereo, StereoTimePitchStretcher};
use crate::models::{
    transpose_pitch_class, BeatMarker, ChordEvent, RiffBuilderPreview, RiffSlice,
};

pub struct AssembledRiffTrack {
    pub buffer: StereoAudioBuffer,
    pub beats: Vec<BeatMarker>,
    pub chords: Vec<ChordEvent>,
}

/// Assembles custom Riffstation Riff Builder slices into a continuous stereo backing track
/// with 12ms equal-power crossfades, remapped BeatMarkers, and transposed ChordEvents.
pub fn assemble_riff_arrangement(
    source: &StereoAudioBuffer,
    source_beats: &[BeatMarker],
    source_chords: &[ChordEvent],
    slices: &[RiffSlice],
    time_sig_beats: u8,
) -> Option<AssembledRiffTrack> {
    if slices.is_empty() || source.frames() == 0 {
        return None;
    }

    let sr = source.sample_rate.max(INTERNAL_SAMPLE_RATE);
    let total_src = source.frames();
    let xfade_frames = ((0.012 * sr as f64).round() as usize).max(16);

    let mut out_l = Vec::<f32>::new();
    let mut out_r = Vec::<f32>::new();
    let mut out_beats = Vec::<BeatMarker>::new();
    let mut out_chords = Vec::<ChordEvent>::new();

    for slice in slices {
        let duration = source.duration_sec();
        if !(slice.start_sec < duration) || !slice.end_sec.is_finite() {
            continue;
        }
        let start_sec = slice.start_sec.max(0.0);
        let end_sec = slice.end_sec.max(start_sec + 0.05).min(duration);
        let start_f = ((start_sec * sr as f64).round() as usize).min(total_src.saturating_sub(1));
        let end_f = ((end_sec * sr as f64).round() as usize).min(total_src);
        if end_f <= start_f + 64 {
            continue;
        }

        // Render slice audio (applying per-slice semitone offset if non-zero)
        let (seg_l, seg_r) = if slice.semitone_offset == 0 {
            (
                source.left[start_f..end_f].to_vec(),
                source.right[start_f..end_f].to_vec(),
            )
        } else {
            let mut stretcher = StereoTimePitchStretcher::new();
            let len = end_f - start_f;
            let mut sl = vec![0.0_f32; len];
            let mut sr_buf = vec![0.0_f32; len];
            let mut pos = 0.0_f64;
            stretcher.render_block(
                &source.left[start_f..end_f],
                &source.right[start_f..end_f],
                &mut pos,
                1.0,
                slice.semitone_offset,
                0.0,
                false,
                0,
                len,
                &mut sl,
                &mut sr_buf,
            );
            (sl, sr_buf)
        };

        let seg_len = seg_l.len();
        let repeats = slice.repeats.clamp(1, 32);

        for _rep in 0..repeats {
            let insert_start_frame = if out_l.len() > xfade_frames && seg_len > xfade_frames * 2 {
                out_l.len() - xfade_frames
            } else {
                out_l.len()
            };
            let insert_start_sec = insert_start_frame as f64 / sr as f64;

            if out_l.len() > insert_start_frame {
                let overlap = out_l.len() - insert_start_frame;
                for k in 0..overlap {
                    let t = k as f32 / overlap as f32;
                    let fade_out = (t * std::f32::consts::FRAC_PI_2).cos();
                    let fade_in = (t * std::f32::consts::FRAC_PI_2).sin();
                    let dst = insert_start_frame + k;
                    out_l[dst] = out_l[dst] * fade_out + seg_l[k] * fade_in;
                    out_r[dst] = out_r[dst] * fade_out + seg_r[k] * fade_in;
                }
                out_l.extend_from_slice(&seg_l[overlap..]);
                out_r.extend_from_slice(&seg_r[overlap..]);
            } else {
                // Soft 4ms de-click on very first slice start
                let start_pos = out_l.len();
                out_l.extend_from_slice(&seg_l);
                out_r.extend_from_slice(&seg_r);
                let ramp = (0.004 * sr as f64) as usize;
                for k in 0..ramp.min(seg_len) {
                    let g = k as f32 / ramp as f32;
                    out_l[start_pos + k] *= g;
                    out_r[start_pos + k] *= g;
                }
            }

            let slice_dur_sec = (end_f - start_f) as f64 / sr as f64;

            // Remap beats inside [start_sec, end_sec)
            for b in source_beats {
                if b.time_sec >= start_sec - 0.02 && b.time_sec < end_sec - 0.02 {
                    let rel = (b.time_sec - start_sec).max(0.0);
                    let idx = out_beats.len();
                    let ts = time_sig_beats.max(1) as usize;
                    out_beats.push(BeatMarker {
                        index: idx,
                        time_sec: insert_start_sec + rel,
                        bar_index: idx / ts,
                        beat_in_bar: (idx % ts) as u8,
                        is_downbeat: idx % ts == 0,
                        strength: b.strength,
                    });
                }
            }

            // Remap & transpose chords overlapping [start_sec, end_sec)
            for c in source_chords {
                let ov_start = c.start_sec.max(start_sec);
                let ov_end = c.end_sec.min(end_sec);
                if ov_end > ov_start + 0.03 {
                    let new_start = insert_start_sec + (ov_start - start_sec);
                    let new_end =
                        (insert_start_sec + (ov_end - start_sec)).min(insert_start_sec + slice_dur_sec);
                    let root = transpose_pitch_class(c.root, slice.semitone_offset);
                    let bass = c.bass.map(|b| transpose_pitch_class(b, slice.semitone_offset));

                    out_chords.push(ChordEvent {
                        id: out_chords.len(),
                        start_sec: new_start,
                        end_sec: new_end,
                        start_beat: 0,
                        end_beat: 0,
                        root,
                        quality: c.quality,
                        bass,
                        confidence: c.confidence,
                        user_edited: c.user_edited,
                    });
                }
            }
        }
    }

    if out_l.is_empty() {
        return None;
    }

    // Soft 6ms fade-out at very end
    let ramp = ((0.006 * sr as f64) as usize).min(out_l.len());
    let total_out = out_l.len();
    for k in 0..ramp {
        let g = k as f32 / ramp as f32;
        out_l[total_out - 1 - k] *= g;
        out_r[total_out - 1 - k] *= g;
    }

    let _ = sample_hermite_stereo;
    let buffer = StereoAudioBuffer {
        title: format!("{} (Riff Builder)", source.title),
        source_path: None,
        is_demo: source.is_demo,
        sample_rate: sr,
        original_channels: 2,
        left: Arc::new(out_l),
        right: Arc::new(out_r),
    };

    Some(AssembledRiffTrack {
        buffer,
        beats: out_beats,
        chords: out_chords,
    })
}

pub fn build_preview_summary(assembled: &AssembledRiffTrack) -> RiffBuilderPreview {
    RiffBuilderPreview {
        duration_sec: assembled.buffer.duration_sec(),
        beats: assembled.beats.clone(),
        chords: assembled.chords.clone(),
        waveform: assembled.buffer.compute_waveform_overview(),
    }
}
