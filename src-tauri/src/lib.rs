pub mod analysis;
pub mod audio;
pub mod commands;
pub mod dsp;
pub mod models;
pub mod storage;

use std::thread;
use std::time::Duration;

use commands::AppState;
use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("riffstation-rs"));

            let state = AppState::new(data_dir);
            app.manage(state);

            // 30 Hz background telemetry emitter for smooth 60fps UI playhead & live stereo radar
            let app_handle = app.handle().clone();
            let _ = thread::Builder::new()
                .name("riffstation-telemetry".into())
                .spawn(move || loop {
                    thread::sleep(Duration::from_millis(33));
                    let st = app_handle.state::<AppState>();
                    let snap = st.engine.telemetry_snapshot();
                    let _ = app_handle.emit("playback-telemetry", snap);
                });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::load_demo_track,
            commands::load_audio_track,
            commands::transport_play,
            commands::transport_pause,
            commands::transport_stop,
            commands::transport_seek,
            commands::set_playback_source_mode,
            commands::update_jam_params,
            commands::get_playback_telemetry,
            commands::update_beat_grid,
            commands::edit_chord_event,
            commands::reset_detected_chords,
            commands::get_ai_model_status,
            commands::download_ai_model,
            commands::set_chord_engine,
            commands::update_riff_slices,
            commands::update_saved_loops,
            commands::save_riff_session,
            commands::open_riff_session,
            commands::list_recent_sessions,
            commands::export_audio,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Riffstation-rs");
}

#[cfg(test)]
mod tests {
    use rustfft::{num_complex::Complex, FftPlanner};
    use tempfile::tempdir;

    use crate::analysis::analyze_track;
    use crate::audio::decoder::{
        decode_audio_file, synthesize_demo_song, StereoAudioBuffer, INTERNAL_SAMPLE_RATE,
    };
    use crate::dsp::export::export_processed_wav;
    use crate::dsp::isolate::process_buffer_offline;
    use crate::dsp::riff_builder::assemble_riff_arrangement;
    use crate::dsp::stretcher::StereoTimePitchStretcher;
    use crate::models::{
        format_pitch_class, ChordFilterMode, ChordQuality, ExportAudioRequest, ExportTarget,
        IsolateMode, IsolateParams, JamMasterParams, RiffSessionFile, RiffSlice,
    };
    use crate::storage::{load_session_file, save_session_file};

    fn dominant_frequency_hz(signal: &[f32], sample_rate: u32) -> f32 {
        let n = 8192_usize.min(signal.len());
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(n);
        let offset = (signal.len() - n) / 2;
        let mut buf: Vec<Complex<f32>> = (0..n)
            .map(|i| {
                let w = 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / n as f32).cos());
                Complex::new(signal[offset + i] * w, 0.0)
            })
            .collect();
        fft.process(&mut buf);

        let mut best_k = 1_usize;
        let mut best_mag = 0.0_f32;
        for k in 1..(n / 2) {
            let m = buf[k].norm();
            if m > best_mag {
                best_mag = m;
                best_k = k;
            }
        }
        best_k as f32 * sample_rate as f32 / n as f32
    }

    #[test]
    fn test_demo_song_bpm_key_and_chord_detection() {
        let demo = synthesize_demo_song();
        assert_eq!(demo.sample_rate, INTERNAL_SAMPLE_RATE);
        assert!((demo.duration_sec() - 16.0).abs() < 0.05);

        let analysis = analyze_track(&demo);
        // Demo song is synthesized at 120.0 BPM in A minor (Am - F - C - G - Dm7 - E7 - Am - E7)
        assert!(
            (analysis.detected_bpm - 120.0).abs() <= 1.5,
            "Expected ~120 BPM, got {}",
            analysis.detected_bpm
        );
        assert_eq!(analysis.beats.len(), 32, "8 bars in 4/4 should yield 32 beats");

        // Key should be A minor (root = 9, minor) or its relative C major (root = 0, major)
        let is_am_or_c = (analysis.key.root == 9 && analysis.key.is_minor)
            || (analysis.key.root == 0 && !analysis.key.is_minor);
        assert!(
            is_am_or_c,
            "Expected A minor / C major key, got root={} minor={}",
            analysis.key.root,
            analysis.key.is_minor
        );

        // Verify detected chords at bar midpoints (Bars 1..4: Am, F, C, G)
        let chord_at = |sec: f64| {
            analysis
                .chords
                .iter()
                .find(|c| sec >= c.start_sec && sec < c.end_sec)
                .expect("Chord must cover timestamp")
        };

        let c_bar1 = chord_at(1.0); // Am  (root = 9, Min)
        let c_bar2 = chord_at(3.0); // F   (root = 5, Maj)
        let c_bar3 = chord_at(5.0); // C   (root = 0, Maj)
        let c_bar4 = chord_at(7.0); // G   (root = 7, Maj)
        let c_bar5 = chord_at(9.0); // Dm7 (root = 2, Min7)
        let c_bar6 = chord_at(11.0); // E7 (root = 4, Dom7)
        let c_bar7 = chord_at(13.0); // Am (root = 9, Min)
        let c_bar8 = chord_at(15.0); // E7 (root = 4, Dom7)

        assert_eq!(format_pitch_class(c_bar1.root, false), "A");
        assert_eq!(c_bar1.quality.simplify(ChordFilterMode::TriadsOnly), ChordQuality::Min);
        assert_eq!(format_pitch_class(c_bar2.root, false), "F");
        assert_eq!(format_pitch_class(c_bar3.root, false), "C");
        assert_eq!(format_pitch_class(c_bar4.root, false), "G");
        assert_eq!(format_pitch_class(c_bar5.root, false), "D");
        assert_eq!(c_bar5.quality.simplify(ChordFilterMode::TriadsOnly), ChordQuality::Min);
        assert_eq!(format_pitch_class(c_bar6.root, false), "E");
        assert_eq!(c_bar6.quality.simplify(ChordFilterMode::TriadsOnly), ChordQuality::Maj);
        assert_eq!(format_pitch_class(c_bar7.root, false), "A");
        assert_eq!(c_bar7.quality.simplify(ChordFilterMode::TriadsOnly), ChordQuality::Min);
        assert_eq!(format_pitch_class(c_bar8.root, false), "E");
        assert_eq!(c_bar8.quality.simplify(ChordFilterMode::TriadsOnly), ChordQuality::Maj);
    }

    #[test]
    fn test_wsola_time_stretch_preserves_pitch_and_pitch_shift_scales_frequency() {
        let sr = INTERNAL_SAMPLE_RATE;
        let frames = sr as usize * 2; // 2.0 seconds of 440 Hz stereo tone
        let tone: Vec<f32> = (0..frames)
            .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin() * 0.6)
            .collect();

        // 1. Half-speed time stretch (0.5x tempo, 0 semitones): output is 4.0s, pitch stays 440 Hz!
        let mut stretcher = StereoTimePitchStretcher::new();
        let out_len = frames * 2;
        let mut out_l = vec![0.0_f32; out_len];
        let mut out_r = vec![0.0_f32; out_len];
        let mut pos = 0.0_f64;
        stretcher.render_block(
            &tone,
            &tone,
            &mut pos,
            0.5,
            0,
            0.0,
            false,
            0,
            frames,
            &mut out_l,
            &mut out_r,
        );
        let freq_half_speed = dominant_frequency_hz(&out_l, sr);
        assert!(
            (freq_half_speed - 440.0).abs() < 8.0,
            "0.5x time-stretch changed pitch: got {freq_half_speed} Hz"
        );

        // 2. Pitch shift +12 semitones at 1.0x tempo: frequency doubles to ~880 Hz!
        let mut stretcher_up = StereoTimePitchStretcher::new();
        let mut up_l = vec![0.0_f32; frames];
        let mut up_r = vec![0.0_f32; frames];
        let mut pos_up = 0.0_f64;
        stretcher_up.render_block(
            &tone,
            &tone,
            &mut pos_up,
            1.0,
            12,
            0.0,
            false,
            0,
            frames,
            &mut up_l,
            &mut up_r,
        );
        let freq_octave_up = dominant_frequency_hz(&up_l, sr);
        assert!(
            (freq_octave_up - 880.0).abs() < 12.0,
            "+12 st pitch shift expected ~880 Hz, got {freq_octave_up} Hz"
        );
    }

    #[test]
    fn test_stft_isolate_and_mute_spatial_bandpass_separation() {
        let sr = INTERNAL_SAMPLE_RATE;
        let n = sr as usize; // 1.0 second
        let mut left = vec![0.0_f32; n];
        let mut right = vec![0.0_f32; n];

        // Mix:
        // - 80 Hz Center Bass
        // - 660 Hz Hard-Left Guitar (pan = -0.80)
        // - 1100 Hz Hard-Right Guitar (pan = +0.80)
        let pan_gains = |pan: f32| -> (f32, f32) {
            let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            (a.cos(), a.sin())
        };
        let (gl_l, gl_r) = pan_gains(-0.80);
        let (gr_l, gr_r) = pan_gains(0.80);

        for i in 0..n {
            let t = i as f32 / sr as f32;
            let bass = (std::f32::consts::TAU * 80.0 * t).sin() * 0.30;
            let g_left = (std::f32::consts::TAU * 660.0 * t).sin() * 0.35;
            let g_right = (std::f32::consts::TAU * 1100.0 * t).sin() * 0.35;
            left[i] = bass + g_left * gl_l + g_right * gr_l;
            right[i] = bass + g_left * gl_r + g_right * gr_r;
        }

        // Mute the Left Guitar (-0.80) above 200 Hz while keeping Bass (80 Hz) & Right Guitar (1100 Hz)
        let mute_left = IsolateParams {
            mode: IsolateMode::Mute,
            pan_position: -0.80,
            width: 0.22,
            separation: 0.98,
            low_hz: 220.0,
            high_hz: 4000.0,
        };
        let (muted_l, _muted_r) = process_buffer_offline(&left, &right, sr, &mute_left);

        let band_energy = |sig: &[f32], target_hz: f32| -> f32 {
            // Goertzel-like single-bin DFT magnitude over middle 0.5s
            let slice = &sig[sr as usize / 4..3 * sr as usize / 4];
            let mut re = 0.0_f64;
            let mut im = 0.0_f64;
            for (i, &s) in slice.iter().enumerate() {
                let ang = std::f64::consts::TAU * target_hz as f64 * i as f64 / sr as f64;
                re += s as f64 * ang.cos();
                im -= s as f64 * ang.sin();
            }
            ((re * re + im * im).sqrt() / slice.len() as f64) as f32
        };

        let orig_660 = band_energy(&left, 660.0);
        let muted_660 = band_energy(&muted_l, 660.0);
        let orig_80 = band_energy(&left, 80.0);
        let muted_80 = band_energy(&muted_l, 80.0);

        // 660 Hz Left guitar must drop by > 85% (> 16 dB), while 80 Hz Bass stays > 90% intact!
        assert!(
            muted_660 < orig_660 * 0.12,
            "Expected strong attenuation of muted 660 Hz guitar: orig={orig_660}, muted={muted_660}"
        );
        assert!(
            muted_80 > orig_80 * 0.90,
            "Expected <220 Hz bass preservation in Mute mode: orig={orig_80}, muted={muted_80}"
        );
    }

    #[test]
    fn test_riff_builder_wav_export_and_session_roundtrip() {
        let dir = tempdir().expect("tempdir");
        let demo = synthesize_demo_song();
        let analysis = analyze_track(&demo);

        let slices = vec![
            RiffSlice {
                id: "s1".into(),
                name: "Bar 1".into(),
                color: "#10b981".into(),
                start_sec: 0.0,
                end_sec: 2.0,
                start_bar: 1,
                end_bar: 1,
                repeats: 2,
                semitone_offset: 0,
            },
            RiffSlice {
                id: "s2".into(),
                name: "Bar 3 (+2 st)".into(),
                color: "#06b6d4".into(),
                start_sec: 4.0,
                end_sec: 6.0,
                start_bar: 3,
                end_bar: 3,
                repeats: 1,
                semitone_offset: 2,
            },
        ];

        let assembled = assemble_riff_arrangement(
            &demo,
            &analysis.beats,
            &analysis.chords,
            &slices,
            analysis.time_sig_beats,
        )
        .expect("Assembled riff track");

        // 2s * 2 + 2s * 1 ≈ 6.0s (minus two 12ms crossfades)
        assert!((assembled.buffer.duration_sec() - 5.976).abs() < 0.08);
        assert!(!assembled.chords.is_empty());

        let wav_path = dir.path().join("exported_riff.wav");
        let mut jam = JamMasterParams::default();
        jam.tempo_ratio = 0.85;
        let res = export_processed_wav(
            &assembled.buffer,
            &assembled.beats,
            &jam,
            &ExportAudioRequest {
                output_path: wav_path.to_string_lossy().into_owned(),
                target: ExportTarget::RiffBuilder,
                bit_depth: 24,
                include_metronome: true,
            },
            None,
        )
        .expect("WAV export succeeded");

        assert!(res.bytes_written > 100_000);
        // Verify Symphonia decodes our exported 24-bit WAV cleanly
        let redecoded: StereoAudioBuffer =
            decode_audio_file(&wav_path).expect("Symphonia re-decoded 24-bit WAV");
        assert!((redecoded.duration_sec() - res.duration_sec).abs() < 0.1);

        // Verify .rfs session JSON round-trip
        let rfs_path = dir.path().join("test_project.rfs");
        let session = RiffSessionFile {
            schema_version: 1,
            saved_at: "2026-11-27T00:00:00Z".into(),
            track_title: analysis.title.clone(),
            audio_path: None,
            is_demo: true,
            bpm: analysis.active_bpm,
            time_sig_beats: 4,
            downbeat_phase: 0,
            beat_offset_ms: 0.0,
            chords: analysis.chords.clone(),
            jam_params: jam,
            saved_loops: Vec::new(),
            riff_slices: slices,
            instrument: "guitar".into(),
            prefer_flats: false,
            left_handed: false,
        };
        save_session_file(&rfs_path, &session).expect("Save .rfs");
        let loaded = load_session_file(&rfs_path).expect("Load .rfs");
        assert_eq!(loaded.track_title, analysis.title);
        assert_eq!(loaded.riff_slices.len(), 2);
    }
}
