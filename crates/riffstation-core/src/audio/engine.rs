use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SampleRate, StreamConfig};
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::RwLock;

use crate::audio::decoder::{StereoAudioBuffer, AZIMUTH_BINS, INTERNAL_SAMPLE_RATE};
use crate::dsp::isolate::IsolateProcessor;
use crate::dsp::metronome::MetronomeSynth;
use crate::dsp::stretcher::StereoTimePitchStretcher;
use crate::models::{
    BeatMarker, ChordEvent, JamMasterParams, PlaybackSourceMode, PlaybackTelemetry,
};

const RENDER_CHUNK_FRAMES: usize = 512;

pub struct StereoChunk {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

#[derive(Clone)]
pub struct ActivePlaybackTrack {
    pub buffer: StereoAudioBuffer,
    pub beats: Arc<Vec<BeatMarker>>,
    pub chords: Arc<Vec<ChordEvent>>,
    pub bpm: f64,
    pub time_sig_beats: u8,
}

pub enum EngineCommand {
    SetSongTrack(ActivePlaybackTrack),
    SetRiffTrack(Option<ActivePlaybackTrack>),
    SetSourceMode(PlaybackSourceMode),
    UpdateJamParams(JamMasterParams),
    Play,
    Pause,
    Stop,
    Seek(f64),
    Shutdown,
}

/// Thread-safe handle to the real-time DSP + `cpal` playback subsystem.
pub struct RealtimeAudioEngine {
    cmd_tx: Sender<EngineCommand>,
    telemetry: Arc<RwLock<PlaybackTelemetry>>,
    shutdown: Arc<AtomicBool>,
}

/// Where rendered audio goes: the default hardware device, or a paced in-process sink (no device needed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputMode {
    Speakers,
    Offline,
}

impl RealtimeAudioEngine {
    pub fn start() -> Self {
        Self::start_with(OutputMode::Speakers)
    }

    pub fn start_with(mode: OutputMode) -> Self {
        let (cmd_tx, cmd_rx) = bounded::<EngineCommand>(128);
        let (audio_tx, audio_rx) = bounded::<StereoChunk>(6);
        let (flush_tx, flush_rx) = bounded::<()>(8);

        let initial_telemetry = PlaybackTelemetry {
            is_playing: false,
            source_mode: PlaybackSourceMode::Song,
            position_sec: 0.0,
            duration_sec: 0.0,
            active_beat_index: 0,
            active_bar: 0,
            beat_in_bar: 0,
            active_chord_index: None,
            loop_iteration: 0,
            effective_tempo_ratio: 1.0,
            peak_l: 0.0,
            peak_r: 0.0,
            live_azimuth_bins: vec![0.0; AZIMUTH_BINS],
            count_in_beats_remaining: 0,
        };
        let telemetry = Arc::new(RwLock::new(initial_telemetry));
        let shutdown = Arc::new(AtomicBool::new(false));

        // Spawn dedicated OS audio output host thread (owns `!Send` cpal::Stream)
        let device_rate = Arc::new(RwLock::new(INTERNAL_SAMPLE_RATE));
        let device_rate_clone = Arc::clone(&device_rate);
        let shutdown_audio = Arc::clone(&shutdown);

        match mode {
            OutputMode::Speakers => {
                let _ = thread::Builder::new()
                    .name("riffstation-cpal-host".into())
                    .spawn(move || {
                        run_cpal_output_thread(
                            audio_rx,
                            flush_rx,
                            device_rate_clone,
                            shutdown_audio,
                        );
                    });

                // Brief yield so cpal reports actual hardware sample rate (e.g. 48000 Hz on macOS/Windows)
                thread::sleep(Duration::from_millis(25));
            }
            OutputMode::Offline => {
                *device_rate_clone.write() = INTERNAL_SAMPLE_RATE;
                let _ = thread::Builder::new()
                    .name("riffstation-offline-sink".into())
                    .spawn(move || {
                        run_offline_sink_thread(audio_rx, flush_rx, shutdown_audio);
                    });
            }
        }

        let telemetry_dsp = Arc::clone(&telemetry);
        let shutdown_dsp = Arc::clone(&shutdown);
        let _ = thread::Builder::new()
            .name("riffstation-dsp-worker".into())
            .spawn(move || {
                run_dsp_worker(
                    cmd_rx,
                    audio_tx,
                    flush_tx,
                    device_rate,
                    telemetry_dsp,
                    shutdown_dsp,
                );
            });

        Self {
            cmd_tx,
            telemetry,
            shutdown,
        }
    }

    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn telemetry_snapshot(&self) -> PlaybackTelemetry {
        self.telemetry.read().clone()
    }
}

impl Drop for RealtimeAudioEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.try_send(EngineCommand::Shutdown);
    }
}

/// Drains rendered chunks at real-time pace (no audio device). Exits when the engine is dropped.
fn run_offline_sink_thread(
    audio_rx: Receiver<StereoChunk>,
    flush_rx: Receiver<()>,
    shutdown: Arc<AtomicBool>,
) {
    let mut next_due = Instant::now();
    while !shutdown.load(Ordering::Relaxed) {
        if flush_rx.try_recv().is_ok() {
            while flush_rx.try_recv().is_ok() {}
            while audio_rx.try_recv().is_ok() {}
            next_due = Instant::now();
        }
        match audio_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(chunk) => {
                let now = Instant::now();
                if next_due < now {
                    next_due = now;
                }
                next_due += Duration::from_secs_f64(chunk.left.len() as f64 / INTERNAL_SAMPLE_RATE as f64);
                // Sleep in short slices so shutdown and flush stay responsive
                while !shutdown.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    if now >= next_due {
                        break;
                    }
                    thread::sleep((next_due - now).min(Duration::from_millis(5)));
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
            Err(_) => {}
        }
    }
}

fn run_cpal_output_thread(
    audio_rx: Receiver<StereoChunk>,
    flush_rx: Receiver<()>,
    device_rate_out: Arc<RwLock<u32>>,
    shutdown: Arc<AtomicBool>,
) {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        // Headless fallback: drain chunks at real-time pace so UI playhead still works even without speakers
        while !shutdown.load(Ordering::Relaxed) {
            let _ = flush_rx.try_recv();
            if audio_rx.recv_timeout(Duration::from_millis(20)).is_ok() {
                thread::sleep(Duration::from_millis(11));
            }
        }
        return;
    };

    let Ok(supported) = device.default_output_config() else {
        return;
    };

    let sample_format = supported.sample_format();
    let hw_rate = supported.sample_rate().0.max(8_000);
    let channels = supported.channels() as usize;
    *device_rate_out.write() = hw_rate;

    let config = StreamConfig {
        channels: supported.channels(),
        sample_rate: SampleRate(hw_rate),
        buffer_size: cpal::BufferSize::Default,
    };

    let mut cur_chunk: Option<StereoChunk> = None;
    let mut cur_idx: usize = 0;

    let mut next_stereo = move || -> (f32, f32) {
        // Check flush signal on pause/seek to drop queued latency immediately
        if flush_rx.try_recv().is_ok() {
            while flush_rx.try_recv().is_ok() {}
            while audio_rx.try_recv().is_ok() {}
            cur_chunk = None;
            cur_idx = 0;
        }

        if cur_chunk
            .as_ref()
            .map(|c| cur_idx >= c.left.len())
            .unwrap_or(true)
        {
            match audio_rx.try_recv() {
                Ok(chunk) => {
                    cur_chunk = Some(chunk);
                    cur_idx = 0;
                }
                Err(_) => return (0.0, 0.0),
            }
        }

        if let Some(ref c) = cur_chunk {
            let l = c.left[cur_idx];
            let r = c.right[cur_idx];
            cur_idx += 1;
            (l, r)
        } else {
            (0.0, 0.0)
        }
    };

    let err_fn = |_err| {};
    let stream_res = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            &config,
            move |data: &mut [f32], _| {
                if channels == 0 {
                    return;
                }
                for frame in data.chunks_mut(channels) {
                    let (l, r) = next_stereo();
                    if channels == 1 {
                        frame[0] = 0.5 * (l + r);
                    } else {
                        frame[0] = l;
                        frame[1] = r;
                        for extra in &mut frame[2..] {
                            *extra = 0.0;
                        }
                    }
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_output_stream(
            &config,
            move |data: &mut [i16], _| {
                if channels == 0 {
                    return;
                }
                for frame in data.chunks_mut(channels) {
                    let (l, r) = next_stereo();
                    let to_i16 = |v: f32| (v.clamp(-1.0, 1.0) * 32_767.0) as i16;
                    if channels == 1 {
                        frame[0] = to_i16(0.5 * (l + r));
                    } else {
                        frame[0] = to_i16(l);
                        frame[1] = to_i16(r);
                        for extra in &mut frame[2..] {
                            *extra = 0;
                        }
                    }
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_output_stream(
            &config,
            move |data: &mut [u16], _| {
                if channels == 0 {
                    return;
                }
                for frame in data.chunks_mut(channels) {
                    let (l, r) = next_stereo();
                    let to_u16 = |v: f32| ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65_535.0) as u16;
                    if channels == 1 {
                        frame[0] = to_u16(0.5 * (l + r));
                    } else {
                        frame[0] = to_u16(l);
                        frame[1] = to_u16(r);
                        for extra in &mut frame[2..] {
                            *extra = 32_768;
                        }
                    }
                }
            },
            err_fn,
            None,
        ),
        _ => return,
    };

    if let Ok(stream) = stream_res {
        let _ = stream.play();
        while !shutdown.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn run_dsp_worker(
    cmd_rx: Receiver<EngineCommand>,
    audio_tx: Sender<StereoChunk>,
    flush_tx: Sender<()>,
    device_rate: Arc<RwLock<u32>>,
    telemetry: Arc<RwLock<PlaybackTelemetry>>,
    shutdown: Arc<AtomicBool>,
) {
    let mut song_track: Option<ActivePlaybackTrack> = None;
    let mut riff_track: Option<ActivePlaybackTrack> = None;
    let mut source_mode = PlaybackSourceMode::Song;
    let mut jam = JamMasterParams::default();

    let mut is_playing = false;
    let mut playhead_frame = 0.0_f64;
    let mut loop_iteration = 0_u32;
    let mut count_in_frames_left = 0_usize;
    let mut count_in_beat_interval = 22_050_usize;
    let mut count_in_beats_total = 4_u8;

    let mut stretcher = StereoTimePitchStretcher::new();
    let mut isolate = IsolateProcessor::new(INTERNAL_SAMPLE_RATE);
    let mut metro = MetronomeSynth::new(INTERNAL_SAMPLE_RATE);
    let mut count_in_metro = MetronomeSynth::new(INTERNAL_SAMPLE_RATE);

    let mut work_l = vec![0.0_f32; RENDER_CHUNK_FRAMES];
    let mut work_r = vec![0.0_f32; RENDER_CHUNK_FRAMES];

    while !shutdown.load(Ordering::Relaxed) {
        // Drain pending commands immediately
        loop {
            let next_cmd = if is_playing {
                cmd_rx.try_recv().ok()
            } else {
                cmd_rx.recv_timeout(Duration::from_millis(25)).ok()
            };
            let Some(cmd) = next_cmd else { break };

            match cmd {
                EngineCommand::SetSongTrack(track) => {
                    playhead_frame = 0.0;
                    loop_iteration = 0;
                    is_playing = false;
                    stretcher.reset();
                    isolate.reset();
                    metro.reset();
                    let _ = flush_tx.try_send(());
                    song_track = Some(track);
                }
                EngineCommand::SetRiffTrack(track) => {
                    if source_mode == PlaybackSourceMode::RiffBuilder {
                        playhead_frame = 0.0;
                        stretcher.reset();
                        metro.reset();
                        let _ = flush_tx.try_send(());
                    }
                    riff_track = track;
                }
                EngineCommand::SetSourceMode(mode) => {
                    if source_mode != mode {
                        source_mode = mode;
                        playhead_frame = 0.0;
                        loop_iteration = 0;
                        stretcher.reset();
                        isolate.reset();
                        metro.reset();
                        let _ = flush_tx.try_send(());
                    }
                }
                EngineCommand::UpdateJamParams(new_jam) => {
                    if !new_jam.speed_trainer.enabled && jam.speed_trainer.enabled {
                        loop_iteration = 0;
                    }
                    if new_jam.speed_trainer.enabled && !jam.speed_trainer.enabled {
                        loop_iteration = 0;
                    }
                    jam = new_jam;
                }
                EngineCommand::Play => {
                    if let Some(active) = active_track(&song_track, &riff_track, source_mode) {
                        let total = active.buffer.frames();
                        if playhead_frame >= total.saturating_sub(64) as f64 {
                            playhead_frame = if jam.loop_enabled && source_mode == PlaybackSourceMode::Song {
                                (jam.loop_start_sec * INTERNAL_SAMPLE_RATE as f64)
                                    .clamp(0.0, total.saturating_sub(1) as f64)
                            } else {
                                0.0
                            };
                        }
                        if jam.count_in_enabled && !is_playing {
                            let eff_bpm =
                                (active.bpm * effective_tempo(&jam, loop_iteration) as f64).max(30.0);
                            let beat_frames =
                                ((60.0 / eff_bpm) * INTERNAL_SAMPLE_RATE as f64).round() as usize;
                            count_in_beat_interval = beat_frames.max(2048);
                            count_in_beats_total = active.time_sig_beats.max(2);
                            count_in_frames_left =
                                count_in_beat_interval * count_in_beats_total as usize;
                            count_in_metro.reset();
                        } else {
                            count_in_frames_left = 0;
                        }
                        is_playing = true;
                    }
                }
                EngineCommand::Pause => {
                    is_playing = false;
                    count_in_frames_left = 0;
                    let _ = flush_tx.try_send(());
                }
                EngineCommand::Stop => {
                    is_playing = false;
                    count_in_frames_left = 0;
                    loop_iteration = 0;
                    playhead_frame = if jam.loop_enabled && source_mode == PlaybackSourceMode::Song {
                        jam.loop_start_sec.max(0.0) * INTERNAL_SAMPLE_RATE as f64
                    } else {
                        0.0
                    };
                    stretcher.reset();
                    isolate.reset();
                    metro.reset();
                    let _ = flush_tx.try_send(());
                }
                EngineCommand::Seek(sec) => {
                    if let Some(active) = active_track(&song_track, &riff_track, source_mode) {
                        let max_sec = active.buffer.duration_sec();
                        playhead_frame =
                            (sec.clamp(0.0, max_sec) * INTERNAL_SAMPLE_RATE as f64).max(0.0);
                        count_in_frames_left = 0;
                        stretcher.reset();
                        metro.reset();
                        let _ = flush_tx.try_send(());
                    }
                }
                EngineCommand::Shutdown => return,
            }

            update_telemetry(
                &telemetry,
                active_track(&song_track, &riff_track, source_mode),
                source_mode,
                is_playing,
                playhead_frame,
                loop_iteration,
                effective_tempo(&jam, loop_iteration),
                0.0,
                0.0,
                isolate.live_azimuth_bins(),
                count_in_beats_remaining(count_in_frames_left, count_in_beat_interval),
            );
        }

        if !is_playing {
            continue;
        }

        let Some(active) = active_track(&song_track, &riff_track, source_mode).cloned() else {
            is_playing = false;
            continue;
        };

        let eff_tempo = effective_tempo(&jam, loop_iteration);

        // Handle 1-Bar Count-In pre-roll if active
        if count_in_frames_left > 0 {
            let chunk_n = RENDER_CHUNK_FRAMES.min(count_in_frames_left);
            work_l.fill(0.0);
            work_r.fill(0.0);
            let total_ci = count_in_beat_interval * count_in_beats_total as usize;
            for i in 0..chunk_n {
                let elapsed = total_ci - count_in_frames_left + i;
                if elapsed % count_in_beat_interval == 0 {
                    let beat_num = elapsed / count_in_beat_interval;
                    count_in_metro.trigger(beat_num == 0, false);
                }
                let s = count_in_metro.next_sample() * jam.metronome_volume.max(0.45) * 0.5;
                work_l[i] = s;
                work_r[i] = s;
            }
            count_in_frames_left -= chunk_n;

            let hw_rate = *device_rate.read();
            let chunk = resample_chunk_for_device(&work_l, &work_r, INTERNAL_SAMPLE_RATE, hw_rate);
            let _ = audio_tx.send(chunk);

            update_telemetry(
                &telemetry,
                Some(&active),
                source_mode,
                is_playing,
                playhead_frame,
                loop_iteration,
                eff_tempo,
                0.25,
                0.25,
                isolate.live_azimuth_bins(),
                count_in_beats_remaining(count_in_frames_left, count_in_beat_interval),
            );
            continue;
        }

        let total_frames = active.buffer.frames();
        let (loop_on, loop_start_f, loop_end_f) = match source_mode {
            PlaybackSourceMode::Song => {
                let s = (jam.loop_start_sec.max(0.0) * INTERNAL_SAMPLE_RATE as f64).round() as usize;
                let e = (jam.loop_end_sec.max(0.0) * INTERNAL_SAMPLE_RATE as f64)
                    .round()
                    .min(total_frames as f64) as usize;
                (jam.loop_enabled && e > s + 2048, s, e)
            }
            PlaybackSourceMode::RiffBuilder => {
                // Riff Builder loops seamlessly across the whole custom arrangement when loop_enabled is true
                (jam.loop_enabled && total_frames > 2048, 0, total_frames)
            }
        };

        let block_start_sec = playhead_frame / INTERNAL_SAMPLE_RATE as f64;
        let (reached_end, wraps) = stretcher.render_block(
            &active.buffer.left,
            &active.buffer.right,
            &mut playhead_frame,
            eff_tempo,
            jam.pitch_semitones,
            jam.fine_tune_cents,
            loop_on,
            loop_start_f,
            loop_end_f,
            &mut work_l,
            &mut work_r,
        );

        if wraps > 0 {
            loop_iteration = loop_iteration.saturating_add(wraps);
        }

        // Spatial-Spectral Isolate / Mute
        isolate.process_in_place(&mut work_l, &mut work_r, &jam.isolate);

        // Beat-Locked Metronome
        if jam.metronome_enabled {
            metro.mix_block(
                &mut work_l,
                &mut work_r,
                block_start_sec,
                eff_tempo,
                &active.beats,
                jam.metronome_subdivision,
                jam.metronome_volume,
            );
        }

        // Master volume + peak metering + soft limiter
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        let gain = jam.master_volume.clamp(0.0, 1.5);
        for i in 0..RENDER_CHUNK_FRAMES {
            let l = soft_limit(work_l[i] * gain);
            let r = soft_limit(work_r[i] * gain);
            work_l[i] = l;
            work_r[i] = r;
            peak_l = peak_l.max(l.abs());
            peak_r = peak_r.max(r.abs());
        }

        let hw_rate = *device_rate.read();
        let chunk = resample_chunk_for_device(&work_l, &work_r, INTERNAL_SAMPLE_RATE, hw_rate);

        // Blocking send naturally paces the DSP worker to real-time hardware audio consumption!
        let _ = audio_tx.send(chunk);

        if reached_end {
            is_playing = false;
            playhead_frame = 0.0;
            loop_iteration = 0;
            stretcher.reset();
        }

        update_telemetry(
            &telemetry,
            Some(&active),
            source_mode,
            is_playing,
            playhead_frame,
            loop_iteration,
            effective_tempo(&jam, loop_iteration),
            peak_l,
            peak_r,
            isolate.live_azimuth_bins(),
            0,
        );
    }
}

fn active_track<'a>(
    song: &'a Option<ActivePlaybackTrack>,
    riff: &'a Option<ActivePlaybackTrack>,
    mode: PlaybackSourceMode,
) -> Option<&'a ActivePlaybackTrack> {
    match mode {
        PlaybackSourceMode::Song => song.as_ref(),
        PlaybackSourceMode::RiffBuilder => riff.as_ref().or(song.as_ref()),
    }
}

fn effective_tempo(jam: &JamMasterParams, loop_iteration: u32) -> f32 {
    if jam.loop_enabled && jam.speed_trainer.enabled {
        let steps = loop_iteration / jam.speed_trainer.loops_per_step.max(1);
        let ramped = jam.speed_trainer.start_tempo + steps as f32 * jam.speed_trainer.step_tempo;
        ramped
            .min(jam.speed_trainer.target_tempo.max(jam.speed_trainer.start_tempo))
            .clamp(0.25, 2.0)
    } else {
        jam.tempo_ratio.clamp(0.25, 2.0)
    }
}

fn count_in_beats_remaining(frames_left: usize, beat_interval: usize) -> u8 {
    if frames_left == 0 || beat_interval == 0 {
        0
    } else {
        ((frames_left + beat_interval - 1) / beat_interval).min(16) as u8
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if x.abs() <= 0.92 {
        x
    } else {
        x.signum() * (0.92 + 0.08 * ((x.abs() - 0.92) * 8.0).tanh())
    }
}

fn resample_chunk_for_device(
    left: &[f32],
    right: &[f32],
    src_rate: u32,
    dst_rate: u32,
) -> StereoChunk {
    if src_rate == dst_rate || dst_rate == 0 {
        return StereoChunk {
            left: left.to_vec(),
            right: right.to_vec(),
        };
    }
    let out_len = ((left.len() as f64 * dst_rate as f64) / src_rate as f64).round() as usize;
    let mut out_l = Vec::with_capacity(out_len);
    let mut out_r = Vec::with_capacity(out_len);
    let ratio = (left.len() - 1).max(1) as f32 / out_len.saturating_sub(1).max(1) as f32;
    for i in 0..out_len {
        let p = i as f32 * ratio;
        let idx = p.floor() as usize;
        let frac = p - idx as f32;
        let next = (idx + 1).min(left.len() - 1);
        out_l.push(left[idx] * (1.0 - frac) + left[next] * frac);
        out_r.push(right[idx] * (1.0 - frac) + right[next] * frac);
    }
    StereoChunk {
        left: out_l,
        right: out_r,
    }
}

#[allow(clippy::too_many_arguments)]
fn update_telemetry(
    telemetry: &Arc<RwLock<PlaybackTelemetry>>,
    track: Option<&ActivePlaybackTrack>,
    source_mode: PlaybackSourceMode,
    is_playing: bool,
    playhead_frame: f64,
    loop_iteration: u32,
    effective_tempo_ratio: f32,
    peak_l: f32,
    peak_r: f32,
    live_azimuth_bins: Vec<f32>,
    count_in_beats_remaining: u8,
) {
    let mut guard = telemetry.write();
    guard.is_playing = is_playing;
    guard.source_mode = source_mode;
    guard.loop_iteration = loop_iteration;
    guard.effective_tempo_ratio = effective_tempo_ratio;
    guard.peak_l = peak_l;
    guard.peak_r = peak_r;
    guard.live_azimuth_bins = live_azimuth_bins;
    guard.count_in_beats_remaining = count_in_beats_remaining;

    if let Some(tr) = track {
        let pos_sec = (playhead_frame / INTERNAL_SAMPLE_RATE as f64).clamp(0.0, tr.buffer.duration_sec());
        guard.position_sec = pos_sec;
        guard.duration_sec = tr.buffer.duration_sec();

        // Binary-search active beat
        let beat_idx = match tr.beats.binary_search_by(|b| {
            b.time_sec
                .partial_cmp(&pos_sec)
                .unwrap_or(std::cmp::Ordering::Equal)
        }) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        };
        if let Some(b) = tr.beats.get(beat_idx) {
            guard.active_beat_index = b.index;
            guard.active_bar = b.bar_index;
            guard.beat_in_bar = b.beat_in_bar;
        } else {
            guard.active_beat_index = 0;
            guard.active_bar = 0;
            guard.beat_in_bar = 0;
        }

        // Find active chord
        guard.active_chord_index = tr
            .chords
            .iter()
            .position(|c| pos_sec >= c.start_sec && pos_sec < c.end_sec);
    } else {
        guard.position_sec = 0.0;
        guard.duration_sec = 0.0;
        guard.active_beat_index = 0;
        guard.active_bar = 0;
        guard.beat_in_bar = 0;
        guard.active_chord_index = None;
    }
}
