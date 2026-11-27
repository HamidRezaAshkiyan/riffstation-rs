import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AiModelDownloadProgress,
  AiModelStatus,
  ChordEngineMode,
  ChordEvent,
  ChordQuality,
  ExportAudioRequest,
  ExportAudioResult,
  JamMasterParams,
  LoadedSessionPayload,
  PlaybackSourceMode,
  PlaybackTelemetry,
  RecentSessionEntry,
  RiffBuilderPreview,
  RiffSlice,
  SavedLoop,
  TrackAnalysis,
} from "../types/riff";

export const isTauriRuntime = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const api = {
  loadDemoTrack: () => invoke<LoadedSessionPayload>("load_demo_track"),
  loadAudioTrack: (path: string) =>
    invoke<LoadedSessionPayload>("load_audio_track", { path }),
  transportPlay: () => invoke<void>("transport_play"),
  transportPause: () => invoke<void>("transport_pause"),
  transportStop: () => invoke<void>("transport_stop"),
  transportSeek: (positionSec: number) =>
    invoke<void>("transport_seek", { positionSec }),
  setPlaybackSourceMode: (mode: PlaybackSourceMode) =>
    invoke<void>("set_playback_source_mode", { mode }),
  updateJamParams: (params: JamMasterParams) =>
    invoke<void>("update_jam_params", { params }),
  getPlaybackTelemetry: () => invoke<PlaybackTelemetry>("get_playback_telemetry"),
  updateBeatGrid: (
    bpm: number,
    timeSigBeats: number,
    downbeatPhase: number,
    beatOffsetMs: number
  ) =>
    invoke<TrackAnalysis>("update_beat_grid", {
      bpm,
      timeSigBeats,
      downbeatPhase,
      beatOffsetMs,
    }),
  editChordEvent: (
    chordId: number,
    root: number,
    quality: ChordQuality,
    bass: number | null
  ) =>
    invoke<ChordEvent[]>("edit_chord_event", {
      chordId,
      root,
      quality,
      bass,
    }),
  resetDetectedChords: () => invoke<ChordEvent[]>("reset_detected_chords"),
  getAiModelStatus: () => invoke<AiModelStatus>("get_ai_model_status"),
  downloadAiModel: () => invoke<AiModelStatus>("download_ai_model"),
  setChordEngine: (mode: ChordEngineMode) =>
    invoke<TrackAnalysis>("set_chord_engine", { mode }),
  updateRiffSlices: (slices: RiffSlice[]) =>
    invoke<RiffBuilderPreview | null>("update_riff_slices", { slices }),
  updateSavedLoops: (loops: SavedLoop[]) =>
    invoke<void>("update_saved_loops", { loops }),
  saveRiffSession: (
    path: string,
    instrument: string,
    preferFlats: boolean,
    leftHanded: boolean
  ) =>
    invoke<void>("save_riff_session", {
      path,
      instrument,
      preferFlats,
      leftHanded,
    }),
  openRiffSession: (path: string) =>
    invoke<LoadedSessionPayload>("open_riff_session", { path }),
  listRecentSessions: () => invoke<RecentSessionEntry[]>("list_recent_sessions"),
  exportAudio: (req: ExportAudioRequest) =>
    invoke<ExportAudioResult>("export_audio", { req }),
  onTelemetry: (cb: (telemetry: PlaybackTelemetry) => void): Promise<UnlistenFn> =>
    listen<PlaybackTelemetry>("playback-telemetry", (ev) => cb(ev.payload)),
  onAiDownloadProgress: (
    cb: (progress: AiModelDownloadProgress) => void
  ): Promise<UnlistenFn> =>
    listen<AiModelDownloadProgress>("ai-model-download-progress", (ev) =>
      cb(ev.payload)
    ),
};
