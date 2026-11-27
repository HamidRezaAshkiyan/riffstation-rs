use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use hound::{SampleFormat, WavSpec, WavWriter};

use crate::audio::decoder::StereoAudioBuffer;
use crate::dsp::isolate::IsolateProcessor;
use crate::dsp::metronome::MetronomeSynth;
use crate::dsp::stretcher::StereoTimePitchStretcher;
use crate::models::{BeatMarker, ExportAudioRequest, ExportAudioResult, JamMasterParams};

/// Renders processed audio (Tempo WSOLA + Pitch/Fine-Tune + Isolate/Mute + optional Metronome)
/// faster-than-realtime to a 16-bit or 24-bit PCM stereo WAV file.
pub fn export_processed_wav(
    source: &StereoAudioBuffer,
    beats: &[BeatMarker],
    jam: &JamMasterParams,
    req: &ExportAudioRequest,
    range_override: Option<(f64, f64)>,
) -> Result<ExportAudioResult> {
    let total_frames = source.frames();
    if total_frames == 0 {
        bail!("No audio loaded to export");
    }

    let sr = source.sample_rate;
    let (start_sec, end_sec) = range_override.unwrap_or((0.0, source.duration_sec()));
    let start_f = ((start_sec.max(0.0) * sr as f64).round() as usize).min(total_frames - 1);
    let end_f = ((end_sec * sr as f64).round() as usize).clamp(start_f + 1, total_frames);

    let slice_l = &source.left[start_f..end_f];
    let slice_r = &source.right[start_f..end_f];
    let shifted_beats: Vec<BeatMarker> = beats
        .iter()
        .filter(|b| b.time_sec >= start_sec - 0.01 && b.time_sec <= end_sec + 0.01)
        .enumerate()
        .map(|(idx, b)| BeatMarker {
            index: idx,
            time_sec: (b.time_sec - start_sec).max(0.0),
            ..*b
        })
        .collect();

    let out_path = Path::new(&req.output_path);
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let bits = if req.bit_depth == 24 { 24 } else { 16 };
    let spec = WavSpec {
        channels: 2,
        sample_rate: sr,
        bits_per_sample: bits,
        sample_format: SampleFormat::Int,
    };

    let mut writer = WavWriter::create(out_path, spec)
        .with_context(|| format!("Failed to create WAV file at {}", out_path.display()))?;

    let mut stretcher = StereoTimePitchStretcher::new();
    let mut isolate = IsolateProcessor::new(sr);
    let mut metro = MetronomeSynth::new(sr);

    let block_size = 1024_usize;
    let mut buf_l = vec![0.0_f32; block_size];
    let mut buf_r = vec![0.0_f32; block_size];
    let mut playhead = 0.0_f64;
    let mut out_frames_written = 0_usize;

    // Pre-prime STFT latency if Isolate/Mute is active
    let stft_latency = if jam.isolate.mode != crate::models::IsolateMode::Bypass {
        2048 - 512
    } else {
        0
    };
    let mut latency_skipped = 0_usize;

    loop {
        let block_song_sec = playhead / sr as f64;
        let (done, _) = stretcher.render_block(
            slice_l,
            slice_r,
            &mut playhead,
            jam.tempo_ratio,
            jam.pitch_semitones,
            jam.fine_tune_cents,
            false,
            0,
            slice_l.len(),
            &mut buf_l,
            &mut buf_r,
        );

        isolate.process_in_place(&mut buf_l, &mut buf_r, &jam.isolate);

        if req.include_metronome {
            metro.mix_block(
                &mut buf_l,
                &mut buf_r,
                block_song_sec,
                jam.tempo_ratio,
                &shifted_beats,
                jam.metronome_subdivision,
                jam.metronome_volume,
            );
        }

        for i in 0..block_size {
            if latency_skipped < stft_latency {
                latency_skipped += 1;
                continue;
            }
            let l = (buf_l[i] * jam.master_volume).clamp(-1.0, 1.0);
            let r = (buf_r[i] * jam.master_volume).clamp(-1.0, 1.0);
            if bits == 24 {
                let scale = 8_388_607.0_f32;
                writer.write_sample((l * scale).round() as i32)?;
                writer.write_sample((r * scale).round() as i32)?;
            } else {
                let scale = 32_767.0_f32;
                writer.write_sample((l * scale).round() as i16)?;
                writer.write_sample((r * scale).round() as i16)?;
            }
            out_frames_written += 1;
        }

        if done {
            break;
        }
    }

    // Flush remaining STFT tail frames if Isolate/Mute was active
    if stft_latency > 0 {
        let mut tail_l = vec![0.0_f32; stft_latency];
        let mut tail_r = vec![0.0_f32; stft_latency];
        isolate.process_in_place(&mut tail_l, &mut tail_r, &jam.isolate);
        for i in 0..stft_latency {
            let l = (tail_l[i] * jam.master_volume).clamp(-1.0, 1.0);
            let r = (tail_r[i] * jam.master_volume).clamp(-1.0, 1.0);
            if bits == 24 {
                let scale = 8_388_607.0_f32;
                writer.write_sample((l * scale).round() as i32)?;
                writer.write_sample((r * scale).round() as i32)?;
            } else {
                let scale = 32_767.0_f32;
                writer.write_sample((l * scale).round() as i16)?;
                writer.write_sample((r * scale).round() as i16)?;
            }
            out_frames_written += 1;
        }
    }

    writer.finalize()?;
    let bytes_written = fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);

    Ok(ExportAudioResult {
        output_path: out_path.to_string_lossy().into_owned(),
        duration_sec: out_frames_written as f64 / sr as f64,
        sample_rate: sr,
        bytes_written,
    })
}
