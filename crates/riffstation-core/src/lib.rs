//! Tauri-free core engine for Riffstation: audio, DSP, chord analysis, storage and the `Service` action layer.

pub mod analysis;
pub mod audio;
pub mod cache;
pub mod dsp;
pub mod error;
pub mod models;
pub mod service;
pub mod storage;
pub mod temp_file;
pub mod workspace;
