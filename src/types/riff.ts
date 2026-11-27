export type ChordQuality =
  | "maj"
  | "min"
  | "dom7"
  | "maj7"
  | "min7"
  | "power5"
  | "sus2"
  | "sus4"
  | "dim"
  | "aug"
  | "no_chord";

export type ChordEngineMode = "fast_dsp" | "ai_btc";

export interface AiModelStatus {
  installed: boolean;
  model_name: string;
  size_bytes: number;
  path: string | null;
}

export interface AiModelDownloadProgress {
  downloaded: number;
  total: number;
  percent: number;
}

export type ChordFilterMode = "triads_only" | "standard7ths" | "full_extended";

export type IsolateMode = "bypass" | "isolate" | "mute";

export type PlaybackSourceMode = "song" | "riff_builder";

export type InstrumentKind = "guitar" | "ukulele" | "mandolin" | "bass" | "piano";

export type ExportTarget = "full_song" | "current_loop" | "riff_builder";

export interface ChordEvent {
  id: number;
  start_sec: number;
  end_sec: number;
  start_beat: number;
  end_beat: number;
  root: number;
  quality: ChordQuality;
  bass: number | null;
  confidence: number;
  user_edited: boolean;
}

export interface BeatMarker {
  index: number;
  time_sec: number;
  bar_index: number;
  beat_in_bar: number;
  is_downbeat: boolean;
  strength: number;
}

export interface SongKey {
  root: number;
  is_minor: boolean;
  confidence: number;
}

export interface WaveformOverview {
  macro_min: number[];
  macro_max: number[];
  macro_rms: number[];
  zoom_min: number[];
  zoom_max: number[];
  azimuth_histogram: number[];
}

export interface TrackAnalysis {
  title: string;
  source_path: string | null;
  is_demo: boolean;
  sample_rate: number;
  channels: number;
  duration_sec: number;
  detected_bpm: number;
  active_bpm: number;
  detected_tuning_cents: number;
  time_sig_beats: number;
  downbeat_phase: number;
  beat_offset_ms: number;
  key: SongKey;
  chord_engine: ChordEngineMode;
  beats: BeatMarker[];
  chords: ChordEvent[];
  waveform: WaveformOverview;
}

export interface IsolateParams {
  mode: IsolateMode;
  pan_position: number;
  width: number;
  separation: number;
  low_hz: number;
  high_hz: number;
}

export interface SpeedTrainerConfig {
  enabled: boolean;
  start_tempo: number;
  target_tempo: number;
  step_tempo: number;
  loops_per_step: number;
}

export interface JamMasterParams {
  tempo_ratio: number;
  pitch_semitones: number;
  fine_tune_cents: number;
  capo_fret: number;
  chord_filter: ChordFilterMode;
  master_volume: number;
  metronome_enabled: boolean;
  metronome_volume: number;
  metronome_subdivision: number;
  count_in_enabled: boolean;
  loop_enabled: boolean;
  loop_start_sec: number;
  loop_end_sec: number;
  snap_to_beat: boolean;
  speed_trainer: SpeedTrainerConfig;
  isolate: IsolateParams;
}

export interface SavedLoop {
  slot: number;
  name: string;
  start_sec: number;
  end_sec: number;
  color: string;
}

export interface RiffSlice {
  id: string;
  name: string;
  color: string;
  start_sec: number;
  end_sec: number;
  start_bar: number;
  end_bar: number;
  repeats: number;
  semitone_offset: number;
}

export interface RiffBuilderPreview {
  duration_sec: number;
  beats: BeatMarker[];
  chords: ChordEvent[];
  waveform: WaveformOverview;
}

export interface PlaybackTelemetry {
  is_playing: boolean;
  source_mode: PlaybackSourceMode;
  position_sec: number;
  duration_sec: number;
  active_beat_index: number;
  active_bar: number;
  beat_in_bar: number;
  active_chord_index: number | null;
  loop_iteration: number;
  effective_tempo_ratio: number;
  peak_l: number;
  peak_r: number;
  live_azimuth_bins: number[];
  count_in_beats_remaining: number;
}

export interface LoadedSessionPayload {
  analysis: TrackAnalysis;
  jam_params: JamMasterParams;
  saved_loops: SavedLoop[];
  riff_slices: RiffSlice[];
  riff_preview: RiffBuilderPreview | null;
  instrument?: string | null;
  prefer_flats?: boolean | null;
  left_handed?: boolean | null;
}

export interface RecentSessionEntry {
  title: string;
  session_path: string | null;
  audio_path: string | null;
  is_demo: boolean;
  bpm: number;
  key_label: string;
  updated_at: string;
}

export interface ExportAudioRequest {
  output_path: string;
  target: ExportTarget;
  bit_depth: number;
  include_metronome: boolean;
}

export interface ExportAudioResult {
  output_path: string;
  duration_sec: number;
  sample_rate: number;
  bytes_written: number;
}
