use serde::{Deserialize, Serialize};

pub const PITCH_NAMES_SHARP: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub const PITCH_NAMES_FLAT: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
];

pub fn transpose_pitch_class(pc: u8, semitones: i32) -> u8 {
    ((pc as i32 + semitones).rem_euclid(12)) as u8
}

pub fn format_pitch_class(pc: u8, prefer_flats: bool) -> &'static str {
    let idx = (pc % 12) as usize;
    if prefer_flats {
        PITCH_NAMES_FLAT[idx]
    } else {
        PITCH_NAMES_SHARP[idx]
    }
}

/// Chord name as it sounds after a pitch shift of `semis` semitones (for example "Am", "C/E", "N.C.").
/// Shared by the MCP and CLI adapters so both name and transpose chords identically.
pub fn chord_display_name(root: u8, quality: ChordQuality, bass: Option<u8>, semis: i32) -> String {
    if quality == ChordQuality::NoChord {
        return quality.suffix().to_string();
    }
    let r = format_pitch_class(transpose_pitch_class(root, semis), false);
    match bass {
        Some(b) if b % 12 != root % 12 => {
            format!("{r}{}/{}", quality.suffix(), format_pitch_class(transpose_pitch_class(b, semis), false))
        }
        _ => format!("{r}{}", quality.suffix()),
    }
}

/// Parses a note name such as "A", "C#", "Db" or "e" into a pitch class 0 to 11.
pub fn parse_pitch_class(name: &str) -> Option<u8> {
    let mut chars = name.trim().chars();
    let base: i32 = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let shift: i32 = match chars.as_str() {
        "" => 0,
        "#" | "\u{266f}" => 1,
        "b" | "\u{266d}" => -1,
        _ => return None,
    };
    Some((base + shift).rem_euclid(12) as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChordQuality {
    Maj,
    Min,
    Dom7,
    Maj7,
    Min7,
    Power5,
    Sus2,
    Sus4,
    Dim,
    Aug,
    NoChord,
}

impl ChordQuality {
    pub fn suffix(self) -> &'static str {
        match self {
            ChordQuality::Maj => "",
            ChordQuality::Min => "m",
            ChordQuality::Dom7 => "7",
            ChordQuality::Maj7 => "maj7",
            ChordQuality::Min7 => "m7",
            ChordQuality::Power5 => "5",
            ChordQuality::Sus2 => "sus2",
            ChordQuality::Sus4 => "sus4",
            ChordQuality::Dim => "dim",
            ChordQuality::Aug => "aug",
            ChordQuality::NoChord => "N.C.",
        }
    }

    pub fn simplify(self, filter: ChordFilterMode) -> Self {
        match filter {
            ChordFilterMode::FullExtended => self,
            ChordFilterMode::Standard7ths => match self {
                ChordQuality::Sus2 | ChordQuality::Sus4 | ChordQuality::Aug => ChordQuality::Maj,
                ChordQuality::Dim => ChordQuality::Min,
                other => other,
            },
            ChordFilterMode::TriadsOnly => match self {
                ChordQuality::Maj
                | ChordQuality::Dom7
                | ChordQuality::Maj7
                | ChordQuality::Power5
                | ChordQuality::Sus2
                | ChordQuality::Sus4
                | ChordQuality::Aug => ChordQuality::Maj,
                ChordQuality::Min | ChordQuality::Min7 | ChordQuality::Dim => ChordQuality::Min,
                ChordQuality::NoChord => ChordQuality::NoChord,
            },
        }
    }

    /// Semitone intervals included in this chord quality relative to root = 0.
    pub fn intervals(self) -> &'static [(u8, f32)] {
        match self {
            ChordQuality::Maj => &[(0, 1.0), (4, 0.9), (7, 0.95)],
            ChordQuality::Min => &[(0, 1.0), (3, 0.9), (7, 0.95)],
            ChordQuality::Dom7 => &[(0, 1.0), (4, 0.85), (7, 0.85), (10, 0.82)],
            ChordQuality::Maj7 => &[(0, 1.0), (4, 0.85), (7, 0.85), (11, 0.82)],
            ChordQuality::Min7 => &[(0, 1.0), (3, 0.85), (7, 0.85), (10, 0.82)],
            ChordQuality::Power5 => &[(0, 1.0), (7, 1.0)],
            ChordQuality::Sus2 => &[(0, 1.0), (2, 0.88), (7, 0.92)],
            ChordQuality::Sus4 => &[(0, 1.0), (5, 0.88), (7, 0.92)],
            ChordQuality::Dim => &[(0, 1.0), (3, 0.9), (6, 0.9)],
            ChordQuality::Aug => &[(0, 1.0), (4, 0.9), (8, 0.9)],
            ChordQuality::NoChord => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChordEngineMode {
    FastDsp,
    AiBtc,
}

impl Default for ChordEngineMode {
    fn default() -> Self {
        Self::FastDsp
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModelStatus {
    pub installed: bool,
    pub model_name: String,
    pub size_bytes: u64,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModelDownloadProgress {
    pub downloaded: u64,
    pub total: u64,
    pub percent: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChordFilterMode {
    TriadsOnly,
    Standard7ths,
    FullExtended,
}

impl Default for ChordFilterMode {
    fn default() -> Self {
        Self::Standard7ths
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChordEvent {
    pub id: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub start_beat: usize,
    pub end_beat: usize,
    pub root: u8,
    pub quality: ChordQuality,
    pub bass: Option<u8>,
    pub confidence: f32,
    pub user_edited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeatMarker {
    pub index: usize,
    pub time_sec: f64,
    pub bar_index: usize,
    pub beat_in_bar: u8,
    pub is_downbeat: bool,
    pub strength: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SongKey {
    pub root: u8,
    pub is_minor: bool,
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaveformOverview {
    pub macro_min: Vec<f32>,
    pub macro_max: Vec<f32>,
    pub macro_rms: Vec<f32>,
    pub zoom_min: Vec<f32>,
    pub zoom_max: Vec<f32>,
    /// 37-bin stereo pan energy distribution from -1.0 (Left) to +1.0 (Right)
    pub azimuth_histogram: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackAnalysis {
    pub title: String,
    pub source_path: Option<String>,
    pub is_demo: bool,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_sec: f64,
    pub detected_bpm: f64,
    pub active_bpm: f64,
    pub detected_tuning_cents: f32,
    pub time_sig_beats: u8,
    pub downbeat_phase: u8,
    pub beat_offset_ms: f32,
    pub key: SongKey,
    #[serde(default)]
    pub chord_engine: ChordEngineMode,
    pub beats: Vec<BeatMarker>,
    pub chords: Vec<ChordEvent>,
    pub waveform: WaveformOverview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolateMode {
    Bypass,
    Isolate,
    Mute,
}

impl Default for IsolateMode {
    fn default() -> Self {
        Self::Bypass
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct IsolateParams {
    pub mode: IsolateMode,
    /// -1.0 (Hard Left) .. 0.0 (Center) .. +1.0 (Hard Right)
    pub pan_position: f32,
    /// 0.05 (Narrow) .. 1.0 (Wide)
    pub width: f32,
    /// 0.0 (0%) .. 1.0 (100% attenuation)
    pub separation: f32,
    /// High-pass cutoff for isolated/muted target region (20..2500 Hz)
    pub low_hz: f32,
    /// Low-pass cutoff for isolated/muted target region (400..20000 Hz)
    pub high_hz: f32,
}

impl Default for IsolateParams {
    fn default() -> Self {
        Self {
            mode: IsolateMode::Bypass,
            pan_position: 0.0,
            width: 0.28,
            separation: 0.88,
            low_hz: 160.0,
            high_hz: 6500.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SpeedTrainerConfig {
    pub enabled: bool,
    pub start_tempo: f32,
    pub target_tempo: f32,
    pub step_tempo: f32,
    pub loops_per_step: u32,
}

impl Default for SpeedTrainerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            start_tempo: 0.65,
            target_tempo: 1.00,
            step_tempo: 0.05,
            loops_per_step: 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JamMasterParams {
    pub tempo_ratio: f32,
    pub pitch_semitones: i32,
    pub fine_tune_cents: f32,
    pub capo_fret: u8,
    pub chord_filter: ChordFilterMode,
    pub master_volume: f32,
    pub metronome_enabled: bool,
    pub metronome_volume: f32,
    pub metronome_subdivision: u8,
    pub count_in_enabled: bool,
    pub loop_enabled: bool,
    pub loop_start_sec: f64,
    pub loop_end_sec: f64,
    pub snap_to_beat: bool,
    pub speed_trainer: SpeedTrainerConfig,
    pub isolate: IsolateParams,
}

impl Default for JamMasterParams {
    fn default() -> Self {
        Self {
            tempo_ratio: 1.0,
            pitch_semitones: 0,
            fine_tune_cents: 0.0,
            capo_fret: 0,
            chord_filter: ChordFilterMode::Standard7ths,
            master_volume: 0.9,
            metronome_enabled: false,
            metronome_volume: 0.55,
            metronome_subdivision: 1,
            count_in_enabled: false,
            loop_enabled: false,
            loop_start_sec: 0.0,
            loop_end_sec: 8.0,
            snap_to_beat: true,
            speed_trainer: SpeedTrainerConfig::default(),
            isolate: IsolateParams::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedLoop {
    pub slot: u8,
    pub name: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiffSlice {
    pub id: String,
    pub name: String,
    pub color: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub start_bar: usize,
    pub end_bar: usize,
    pub repeats: u32,
    pub semitone_offset: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackSourceMode {
    Song,
    RiffBuilder,
}

impl Default for PlaybackSourceMode {
    fn default() -> Self {
        Self::Song
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackTelemetry {
    pub is_playing: bool,
    pub source_mode: PlaybackSourceMode,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub active_beat_index: usize,
    pub active_bar: usize,
    pub beat_in_bar: u8,
    pub active_chord_index: Option<usize>,
    pub loop_iteration: u32,
    pub effective_tempo_ratio: f32,
    pub peak_l: f32,
    pub peak_r: f32,
    pub live_azimuth_bins: Vec<f32>,
    pub count_in_beats_remaining: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiffBuilderPreview {
    pub duration_sec: f64,
    pub beats: Vec<BeatMarker>,
    pub chords: Vec<ChordEvent>,
    pub waveform: WaveformOverview,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiffSessionFile {
    pub schema_version: u32,
    pub saved_at: String,
    pub track_title: String,
    pub audio_path: Option<String>,
    pub is_demo: bool,
    pub bpm: f64,
    pub time_sig_beats: u8,
    pub downbeat_phase: u8,
    pub beat_offset_ms: f32,
    pub chords: Vec<ChordEvent>,
    pub jam_params: JamMasterParams,
    pub saved_loops: Vec<SavedLoop>,
    pub riff_slices: Vec<RiffSlice>,
    pub instrument: String,
    pub prefer_flats: bool,
    pub left_handed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentSessionEntry {
    pub title: String,
    pub session_path: Option<String>,
    pub audio_path: Option<String>,
    pub is_demo: bool,
    pub bpm: f64,
    pub key_label: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportTarget {
    FullSong,
    CurrentLoop,
    RiffBuilder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportAudioRequest {
    pub output_path: String,
    pub target: ExportTarget,
    pub bit_depth: u16,
    pub include_metronome: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportAudioResult {
    pub output_path: String,
    pub duration_sec: f64,
    pub sample_rate: u32,
    pub bytes_written: u64,
}
