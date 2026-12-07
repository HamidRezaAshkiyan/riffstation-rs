pub mod commands;

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use riffstation_core::audio::engine::OutputMode;
use riffstation_core::service::Service;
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

            let state = Service::new(data_dir, OutputMode::Speakers, true);
            app.manage(Arc::new(state));

            // 30 Hz background telemetry emitter for smooth 60fps UI playhead & live stereo radar
            let app_handle = app.handle().clone();
            let _ = thread::Builder::new()
                .name("riffstation-telemetry".into())
                .spawn(move || loop {
                    thread::sleep(Duration::from_millis(33));
                    let st = app_handle.state::<Arc<Service>>();
                    let snap = st.telemetry();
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
