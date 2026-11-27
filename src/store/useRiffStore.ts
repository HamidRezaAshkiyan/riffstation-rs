import { create } from "zustand";
import { api, isTauriRuntime } from "../lib/tauri";
import type {
  AiModelDownloadProgress,
  AiModelStatus,
  ChordEngineMode,
  ChordEvent,
  ChordQuality,
  ExportAudioRequest,
  ExportAudioResult,
  InstrumentKind,
  IsolateParams,
  JamMasterParams,
  LoadedSessionPayload,
  PlaybackSourceMode,
  PlaybackTelemetry,
  RecentSessionEntry,
  RiffBuilderPreview,
  RiffSlice,
  SavedLoop,
  SpeedTrainerConfig,
  TrackAnalysis,
} from "../types/riff";

export type WorkspaceTab = "chord_viewer" | "jam_master" | "riff_builder";

interface RiffStoreState {
  isLoading: boolean;
  statusMessage: string | null;
  errorMessage: string | null;

  analysis: TrackAnalysis | null;
  jamParams: JamMasterParams;
  savedLoops: SavedLoop[];
  riffSlices: RiffSlice[];
  riffPreview: RiffBuilderPreview | null;
  recentSessions: RecentSessionEntry[];
  telemetry: PlaybackTelemetry;

  activeTab: WorkspaceTab;
  instrument: InstrumentKind;
  voicingIndex: number;
  fretboardViewMode: "diagram" | "neck";
  preferFlats: boolean;
  leftHanded: boolean;
  zoomLevel: number; // 1.0 = full track, up to 8.0x zoom
  inspectedChordId: number | null;
  editingChord: ChordEvent | null;
  exportModalOpen: boolean;
  shortcutsModalOpen: boolean;

  aiModelStatus: AiModelStatus | null;
  aiDownloadProgress: AiModelDownloadProgress | null;
  isDownloadingAi: boolean;
  isReanalyzingChords: boolean;

  // Actions
  initApp: () => Promise<void>;
  loadDemo: () => Promise<void>;
  loadAudioFromPath: (path: string) => Promise<void>;
  openSessionFromPath: (path: string) => Promise<void>;
  saveSessionToPath: (path: string) => Promise<void>;
  exportAudioToPath: (req: ExportAudioRequest) => Promise<ExportAudioResult>;

  togglePlayPause: () => Promise<void>;
  stopPlayback: () => Promise<void>;
  seekTo: (sec: number) => Promise<void>;
  setSourceMode: (mode: PlaybackSourceMode) => Promise<void>;

  patchJamParams: (patch: Partial<JamMasterParams>) => Promise<void>;
  patchIsolate: (patch: Partial<IsolateParams>) => Promise<void>;
  patchSpeedTrainer: (patch: Partial<SpeedTrainerConfig>) => Promise<void>;
  resetJamMaster: () => Promise<void>;

  updateBeatGrid: (
    bpm: number,
    timeSigBeats: number,
    downbeatPhase: number,
    beatOffsetMs: number
  ) => Promise<void>;
  shiftDownbeat: (delta: number) => Promise<void>;

  setLoopRange: (startSec: number, endSec: number, enable?: boolean) => Promise<void>;
  setQuickLoopBars: (bars: number) => Promise<void>;
  shiftLoopByBars: (barDelta: number) => Promise<void>;
  saveLoopSlot: (slot: number, name?: string) => Promise<void>;
  recallLoopSlot: (slot: number) => Promise<void>;
  deleteLoopSlot: (slot: number) => Promise<void>;

  openChordEditor: (chord: ChordEvent | null) => void;
  saveChordEdit: (
    chordId: number,
    root: number,
    quality: ChordQuality,
    bass: number | null
  ) => Promise<void>;
  resetChords: () => Promise<void>;
  refreshAiModelStatus: () => Promise<void>;
  setChordEngine: (mode: ChordEngineMode) => Promise<void>;
  downloadAndEnableAi: () => Promise<void>;

  addCurrentLoopToRiffBuilder: (name?: string) => Promise<void>;
  addBarRangeToRiffBuilder: (startBar: number, endBar: number) => Promise<void>;
  updateRiffSlices: (slices: RiffSlice[]) => Promise<void>;

  setActiveTab: (tab: WorkspaceTab) => void;
  setInstrument: (inst: InstrumentKind) => void;
  setVoicingIndex: (idx: number) => void;
  setFretboardViewMode: (mode: "diagram" | "neck") => void;
  setPreferFlats: (v: boolean) => void;
  setLeftHanded: (v: boolean) => void;
  setZoomLevel: (z: number) => void;
  setInspectedChordId: (id: number | null) => void;
  setExportModalOpen: (open: boolean) => void;
  setShortcutsModalOpen: (open: boolean) => void;
  clearMessages: () => void;
  applyTelemetry: (t: PlaybackTelemetry) => void;
}

const DEFAULT_JAM: JamMasterParams = {
  tempo_ratio: 1.0,
  pitch_semitones: 0,
  fine_tune_cents: 0,
  capo_fret: 0,
  chord_filter: "standard7ths",
  master_volume: 0.9,
  metronome_enabled: false,
  metronome_volume: 0.55,
  metronome_subdivision: 1,
  count_in_enabled: false,
  loop_enabled: false,
  loop_start_sec: 0,
  loop_end_sec: 8,
  snap_to_beat: true,
  speed_trainer: {
    enabled: false,
    start_tempo: 0.65,
    target_tempo: 1.0,
    step_tempo: 0.05,
    loops_per_step: 2,
  },
  isolate: {
    mode: "bypass",
    pan_position: 0,
    width: 0.28,
    separation: 0.88,
    low_hz: 160,
    high_hz: 6500,
  },
};

const DEFAULT_TELEMETRY: PlaybackTelemetry = {
  is_playing: false,
  source_mode: "song",
  position_sec: 0,
  duration_sec: 16,
  active_beat_index: 0,
  active_bar: 0,
  beat_in_bar: 0,
  active_chord_index: 0,
  loop_iteration: 0,
  effective_tempo_ratio: 1.0,
  peak_l: 0,
  peak_r: 0,
  live_azimuth_bins: Array.from({ length: 37 }, () => 0),
  count_in_beats_remaining: 0,
};

const SLICE_COLORS = [
  "#10b981",
  "#06b6d4",
  "#f59e0b",
  "#8b5cf6",
  "#ec4899",
  "#3b82f6",
];

function buildBrowserFallbackPayload(): LoadedSessionPayload {
  const beats = Array.from({ length: 32 }, (_, i) => ({
    index: i,
    time_sec: i * 0.5,
    bar_index: Math.floor(i / 4),
    beat_in_bar: i % 4,
    is_downbeat: i % 4 === 0,
    strength: i % 4 === 0 ? 0.95 : 0.6,
  }));
  const prog: [number, ChordQuality][] = [
    [9, "min"],
    [5, "maj"],
    [0, "maj"],
    [7, "maj"],
    [2, "min7"],
    [4, "dom7"],
    [9, "min"],
    [4, "dom7"],
  ];
  const chords: ChordEvent[] = prog.map(([root, quality], idx) => ({
    id: idx,
    start_sec: idx * 2,
    end_sec: (idx + 1) * 2,
    start_beat: idx * 4,
    end_beat: (idx + 1) * 4,
    root,
    quality,
    bass: null,
    confidence: 0.94,
    user_edited: false,
  }));
  const macroBins = 600;
  const macro_max = Array.from(
    { length: macroBins },
    (_, i) => 0.25 + 0.55 * Math.abs(Math.sin(i * 0.17) * Math.cos(i * 0.03))
  );
  const macro_min = macro_max.map((v) => -v);
  const macro_rms = macro_max.map((v) => v * 0.65);
  const az = Array.from({ length: 37 }, (_, i) => {
    const p = (i / 36) * 2 - 1;
    return (
      Math.exp(-Math.pow((p + 0.58) / 0.16, 2)) * 0.85 +
      Math.exp(-Math.pow(p / 0.14, 2)) * 0.95 +
      Math.exp(-Math.pow((p - 0.58) / 0.16, 2)) * 0.8
    );
  });

  return {
    analysis: {
      title: "Sunset Riff in Am (Demo Session)",
      source_path: null,
      is_demo: true,
      sample_rate: 44100,
      channels: 2,
      duration_sec: 16,
      detected_bpm: 120,
      active_bpm: 120,
      detected_tuning_cents: 0,
      time_sig_beats: 4,
      downbeat_phase: 0,
      beat_offset_ms: 0,
      key: { root: 9, is_minor: true, confidence: 0.92 },
      chord_engine: "fast_dsp",
      beats,
      chords,
      waveform: {
        macro_min,
        macro_max,
        macro_rms,
        zoom_min: macro_min,
        zoom_max: macro_max,
        azimuth_histogram: az,
      },
    },
    jam_params: DEFAULT_JAM,
    saved_loops: [
      {
        slot: 1,
        name: "Verse Groove (Am–F–C–G)",
        start_sec: 0,
        end_sec: 8,
        color: "#10b981",
      },
    ],
    riff_slices: [
      {
        id: "s1",
        name: "Bars 1–4 (Am–F–C–G)",
        color: "#10b981",
        start_sec: 0,
        end_sec: 8,
        start_bar: 1,
        end_bar: 4,
        repeats: 1,
        semitone_offset: 0,
      },
    ],
    riff_preview: null,
  };
}

function snapSecToBeats(
  sec: number,
  analysis: TrackAnalysis | null,
  snapEnabled: boolean
): number {
  if (!analysis || !snapEnabled || analysis.beats.length === 0) return sec;
  let best = analysis.beats[0].time_sec;
  let bestDiff = Math.abs(sec - best);
  for (const b of analysis.beats) {
    const d = Math.abs(sec - b.time_sec);
    if (d < bestDiff) {
      bestDiff = d;
      best = b.time_sec;
    }
  }
  const endDiff = Math.abs(sec - analysis.duration_sec);
  if (endDiff < bestDiff) {
    best = analysis.duration_sec;
  }
  return best;
}

export const useRiffStore = create<RiffStoreState>((set, get) => ({
  isLoading: true,
  statusMessage: null,
  errorMessage: null,

  analysis: null,
  jamParams: DEFAULT_JAM,
  savedLoops: [],
  riffSlices: [],
  riffPreview: null,
  recentSessions: [],
  telemetry: DEFAULT_TELEMETRY,

  activeTab: "chord_viewer",
  instrument: "guitar",
  voicingIndex: 0,
  fretboardViewMode: "diagram",
  preferFlats: false,
  leftHanded: false,
  zoomLevel: 1.0,
  inspectedChordId: null,
  editingChord: null,
  exportModalOpen: false,
  shortcutsModalOpen: false,
  aiModelStatus: null,
  aiDownloadProgress: null,
  isDownloadingAi: false,
  isReanalyzingChords: false,

  initApp: async () => {
    if (isTauriRuntime()) {
      await get().refreshAiModelStatus();
    }
    await get().loadDemo();
    if (isTauriRuntime()) {
      try {
        const recents = await api.listRecentSessions();
        set({ recentSessions: recents });
      } catch {
        // ignore
      }
    }
  },

  loadDemo: async () => {
    set({ isLoading: true, errorMessage: null });
    try {
      const payload = isTauriRuntime()
        ? await api.loadDemoTrack()
        : buildBrowserFallbackPayload();
      set({
        isLoading: false,
        analysis: payload.analysis,
        jamParams: payload.jam_params,
        savedLoops: payload.saved_loops,
        riffSlices: payload.riff_slices,
        riffPreview: payload.riff_preview,
        voicingIndex: 0,
        inspectedChordId: null,
        telemetry: {
          ...DEFAULT_TELEMETRY,
          duration_sec: payload.analysis.duration_sec,
          live_azimuth_bins: payload.analysis.waveform.azimuth_histogram,
        },
        statusMessage: `Loaded "${payload.analysis.title}"`,
      });
    } catch (err) {
      set({ isLoading: false, errorMessage: String(err) });
    }
  },

  loadAudioFromPath: async (path: string) => {
    if (!isTauriRuntime()) return;
    set({ isLoading: true, errorMessage: null });
    try {
      const payload = await api.loadAudioTrack(path);
      const recents = await api.listRecentSessions();
      set({
        isLoading: false,
        analysis: payload.analysis,
        jamParams: payload.jam_params,
        savedLoops: payload.saved_loops,
        riffSlices: payload.riff_slices,
        riffPreview: payload.riff_preview,
        recentSessions: recents,
        voicingIndex: 0,
        inspectedChordId: null,
        statusMessage: `Analyzed "${payload.analysis.title}" (${payload.analysis.chords.length} chord segments @ ${payload.analysis.active_bpm.toFixed(1)} BPM)`,
      });
    } catch (err) {
      set({ isLoading: false, errorMessage: String(err) });
    }
  },

  openSessionFromPath: async (path: string) => {
    if (!isTauriRuntime()) return;
    set({ isLoading: true, errorMessage: null });
    try {
      const payload = await api.openRiffSession(path);
      const recents = await api.listRecentSessions();
      set((state) => ({
        isLoading: false,
        analysis: payload.analysis,
        jamParams: payload.jam_params,
        savedLoops: payload.saved_loops,
        riffSlices: payload.riff_slices,
        riffPreview: payload.riff_preview,
        recentSessions: recents,
        instrument: (payload.instrument as InstrumentKind) || state.instrument,
        preferFlats: payload.prefer_flats ?? state.preferFlats,
        leftHanded: payload.left_handed ?? state.leftHanded,
        statusMessage: `Opened session "${payload.analysis.title}"`,
      }));
    } catch (err) {
      set({ isLoading: false, errorMessage: String(err) });
    }
  },

  saveSessionToPath: async (path: string) => {
    if (!isTauriRuntime()) return;
    const { instrument, preferFlats, leftHanded } = get();
    try {
      await api.saveRiffSession(path, instrument, preferFlats, leftHanded);
      const recents = await api.listRecentSessions();
      set({
        recentSessions: recents,
        statusMessage: `Saved session to ${path.split(/[\\/]/).pop()}`,
      });
    } catch (err) {
      set({ errorMessage: String(err) });
    }
  },

  exportAudioToPath: async (req: ExportAudioRequest) => {
    const res = await api.exportAudio(req);
    set({
      statusMessage: `Exported ${res.duration_sec.toFixed(1)}s WAV (${(
        res.bytes_written /
        (1024 * 1024)
      ).toFixed(2)} MB)`,
    });
    return res;
  },

  togglePlayPause: async () => {
    const { telemetry } = get();
    if (!isTauriRuntime()) {
      set({
        telemetry: { ...telemetry, is_playing: !telemetry.is_playing },
      });
      return;
    }
    if (telemetry.is_playing) {
      await api.transportPause();
    } else {
      await api.transportPlay();
    }
  },

  stopPlayback: async () => {
    if (isTauriRuntime()) {
      await api.transportStop();
    } else {
      set((s) => ({
        telemetry: { ...s.telemetry, is_playing: false, position_sec: 0 },
      }));
    }
  },

  seekTo: async (sec: number) => {
    const maxDur = get().telemetry.duration_sec || get().analysis?.duration_sec || 0;
    const clamped = Math.max(0, Math.min(maxDur, sec));
    set((s) => ({
      inspectedChordId: null,
      telemetry: { ...s.telemetry, position_sec: clamped },
    }));
    if (isTauriRuntime()) {
      await api.transportSeek(clamped);
    }
  },

  setSourceMode: async (mode: PlaybackSourceMode) => {
    set((s) => ({ telemetry: { ...s.telemetry, source_mode: mode, position_sec: 0 } }));
    if (isTauriRuntime()) {
      await api.setPlaybackSourceMode(mode);
    }
  },

  patchJamParams: async (patch: Partial<JamMasterParams>) => {
    const next = { ...get().jamParams, ...patch };
    set({ jamParams: next });
    if (isTauriRuntime()) {
      await api.updateJamParams(next);
    }
  },

  patchIsolate: async (patch: Partial<IsolateParams>) => {
    const nextIsolate = { ...get().jamParams.isolate, ...patch };
    await get().patchJamParams({ isolate: nextIsolate });
  },

  patchSpeedTrainer: async (patch: Partial<SpeedTrainerConfig>) => {
    const nextTrainer = { ...get().jamParams.speed_trainer, ...patch };
    await get().patchJamParams({ speed_trainer: nextTrainer });
  },

  resetJamMaster: async () => {
    const cur = get().jamParams;
    const reset: JamMasterParams = {
      ...DEFAULT_JAM,
      loop_enabled: cur.loop_enabled,
      loop_start_sec: cur.loop_start_sec,
      loop_end_sec: cur.loop_end_sec,
      snap_to_beat: cur.snap_to_beat,
    };
    set({ jamParams: reset, statusMessage: "Reset Jam Master DSP to defaults" });
    if (isTauriRuntime()) {
      await api.updateJamParams(reset);
    }
  },

  updateBeatGrid: async (bpm, timeSigBeats, downbeatPhase, beatOffsetMs) => {
    if (!isTauriRuntime()) return;
    try {
      const updated = await api.updateBeatGrid(
        bpm,
        timeSigBeats,
        downbeatPhase,
        beatOffsetMs
      );
      set({ analysis: updated });
    } catch (err) {
      set({ errorMessage: String(err) });
    }
  },

  shiftDownbeat: async (delta: number) => {
    const { analysis } = get();
    if (!analysis) return;
    const ts = Math.max(2, analysis.time_sig_beats);
    const nextPhase = (((analysis.downbeat_phase + delta) % ts) + ts) % ts;
    await get().updateBeatGrid(
      analysis.active_bpm,
      ts,
      nextPhase,
      analysis.beat_offset_ms
    );
  },

  setLoopRange: async (startSec, endSec, enable) => {
    const { analysis, jamParams } = get();
    const maxDur = analysis?.duration_sec ?? 16;
    let s = snapSecToBeats(
      Math.max(0, Math.min(maxDur, Math.min(startSec, endSec))),
      analysis,
      jamParams.snap_to_beat
    );
    let e = snapSecToBeats(
      Math.max(0, Math.min(maxDur, Math.max(startSec, endSec))),
      analysis,
      jamParams.snap_to_beat
    );
    if (e - s < 0.25) {
      e = Math.min(maxDur, s + 1.0);
      if (e - s < 0.25) s = Math.max(0, e - 1.0);
    }
    await get().patchJamParams({
      loop_start_sec: s,
      loop_end_sec: e,
      loop_enabled: enable ?? jamParams.loop_enabled,
    });
  },

  setQuickLoopBars: async (bars: number) => {
    const { analysis, telemetry } = get();
    if (!analysis) return;
    const barDur = (60 / Math.max(30, analysis.active_bpm)) * analysis.time_sig_beats;
    // Snap loop start to current bar's downbeat
    const downbeat =
      analysis.beats
        .slice()
        .reverse()
        .find((b) => b.is_downbeat && b.time_sec <= telemetry.position_sec + 0.05)
        ?.time_sec ?? telemetry.position_sec;
    const end = Math.min(analysis.duration_sec, downbeat + bars * barDur);
    await get().patchJamParams({
      loop_start_sec: downbeat,
      loop_end_sec: Math.max(downbeat + 0.5, end),
      loop_enabled: true,
    });
  },

  shiftLoopByBars: async (barDelta: number) => {
    const { analysis, jamParams } = get();
    if (!analysis) return;
    const barDur = (60 / Math.max(30, analysis.active_bpm)) * analysis.time_sig_beats;
    const len = jamParams.loop_end_sec - jamParams.loop_start_sec;
    let nextStart = jamParams.loop_start_sec + barDelta * barDur;
    if (nextStart < 0) nextStart = 0;
    if (nextStart + len > analysis.duration_sec) {
      nextStart = Math.max(0, analysis.duration_sec - len);
    }
    await get().patchJamParams({
      loop_start_sec: nextStart,
      loop_end_sec: Math.min(analysis.duration_sec, nextStart + len),
    });
  },

  saveLoopSlot: async (slot: number, name?: string) => {
    const { jamParams, savedLoops } = get();
    const entry: SavedLoop = {
      slot,
      name: name || `Loop ${slot} (${jamParams.loop_start_sec.toFixed(1)}s–${jamParams.loop_end_sec.toFixed(1)}s)`,
      start_sec: jamParams.loop_start_sec,
      end_sec: jamParams.loop_end_sec,
      color: SLICE_COLORS[(slot - 1) % SLICE_COLORS.length],
    };
    const next = [...savedLoops.filter((l) => l.slot !== slot), entry].sort(
      (a, b) => a.slot - b.slot
    );
    set({ savedLoops: next, statusMessage: `Saved riff loop to Slot #${slot}` });
    if (isTauriRuntime()) {
      await api.updateSavedLoops(next);
    }
  },

  recallLoopSlot: async (slot: number) => {
    const found = get().savedLoops.find((l) => l.slot === slot);
    if (!found) return;
    await get().patchJamParams({
      loop_start_sec: found.start_sec,
      loop_end_sec: found.end_sec,
      loop_enabled: true,
    });
    await get().seekTo(found.start_sec);
  },

  deleteLoopSlot: async (slot: number) => {
    const next = get().savedLoops.filter((l) => l.slot !== slot);
    set({ savedLoops: next });
    if (isTauriRuntime()) {
      await api.updateSavedLoops(next);
    }
  },

  openChordEditor: (chord) => set({ editingChord: chord }),

  saveChordEdit: async (chordId, root, quality, bass) => {
    const { analysis } = get();
    if (!analysis) return;
    if (isTauriRuntime()) {
      const chords = await api.editChordEvent(chordId, root, quality, bass);
      set({
        analysis: { ...analysis, chords },
        editingChord: null,
        statusMessage: "Updated chord chart",
      });
    } else {
      const chords = analysis.chords.map((c) =>
        c.id === chordId ? { ...c, root, quality, bass, user_edited: true } : c
      );
      set({ analysis: { ...analysis, chords }, editingChord: null });
    }
  },

  resetChords: async () => {
    const { analysis } = get();
    if (!analysis || !isTauriRuntime()) return;
    const chords = await api.resetDetectedChords();
    set({
      analysis: { ...analysis, chords },
      statusMessage: "Restored automatic chord detection",
    });
  },

  addCurrentLoopToRiffBuilder: async (name?: string) => {
    const { jamParams, riffSlices, analysis } = get();
    const startBar =
      (analysis?.beats.find((b) => b.time_sec >= jamParams.loop_start_sec - 0.05)
        ?.bar_index ?? 0) + 1;
    const endBar =
      (analysis?.beats
        .slice()
        .reverse()
        .find((b) => b.time_sec < jamParams.loop_end_sec - 0.05)?.bar_index ??
        startBar - 1) + 1;

    const newSlice: RiffSlice = {
      id: `slice-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name: name || `Bars ${startBar}–${Math.max(startBar, endBar)}`,
      color: SLICE_COLORS[riffSlices.length % SLICE_COLORS.length],
      start_sec: jamParams.loop_start_sec,
      end_sec: jamParams.loop_end_sec,
      start_bar: startBar,
      end_bar: Math.max(startBar, endBar),
      repeats: 1,
      semitone_offset: 0,
    };
    await get().updateRiffSlices([...riffSlices, newSlice]);
    set({ statusMessage: `Added "${newSlice.name}" to Riff Builder` });
  },

  addBarRangeToRiffBuilder: async (startBar: number, endBar: number) => {
    const { analysis, riffSlices } = get();
    if (!analysis) return;
    const barDur = (60 / Math.max(30, analysis.active_bpm)) * analysis.time_sig_beats;
    const firstDownbeat =
      analysis.beats.find((b) => b.bar_index === startBar - 1 && b.is_downbeat)
        ?.time_sec ?? (startBar - 1) * barDur;
    const endSec = Math.min(
      analysis.duration_sec,
      firstDownbeat + (endBar - startBar + 1) * barDur
    );
    const newSlice: RiffSlice = {
      id: `slice-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name:
        startBar === endBar
          ? `Bar ${startBar}`
          : `Bars ${startBar}–${endBar}`,
      color: SLICE_COLORS[riffSlices.length % SLICE_COLORS.length],
      start_sec: firstDownbeat,
      end_sec: endSec,
      start_bar: startBar,
      end_bar: endBar,
      repeats: 1,
      semitone_offset: 0,
    };
    await get().updateRiffSlices([...riffSlices, newSlice]);
  },

  updateRiffSlices: async (slices: RiffSlice[]) => {
    set({ riffSlices: slices });
    if (isTauriRuntime()) {
      const preview = await api.updateRiffSlices(slices);
      set({ riffPreview: preview });
    }
  },

  setActiveTab: (tab) => set({ activeTab: tab }),
  setInstrument: (instrument) => set({ instrument, voicingIndex: 0 }),
  setVoicingIndex: (voicingIndex) => set({ voicingIndex }),
  setFretboardViewMode: (fretboardViewMode) => set({ fretboardViewMode }),
  setPreferFlats: (preferFlats) => set({ preferFlats }),
  setLeftHanded: (leftHanded) => set({ leftHanded }),
  setZoomLevel: (zoomLevel) =>
    set({ zoomLevel: Math.max(1.0, Math.min(8.0, zoomLevel)) }),
  setInspectedChordId: (inspectedChordId) =>
    set({ inspectedChordId, voicingIndex: 0 }),
  setExportModalOpen: (exportModalOpen) => set({ exportModalOpen }),
  setShortcutsModalOpen: (shortcutsModalOpen) => set({ shortcutsModalOpen }),
  clearMessages: () => set({ statusMessage: null, errorMessage: null }),
  applyTelemetry: (telemetry) => set({ telemetry }),

  refreshAiModelStatus: async () => {
    if (!isTauriRuntime()) return;
    try {
      const status = await api.getAiModelStatus();
      set({ aiModelStatus: status });
    } catch {
      // ignore
    }
  },

  setChordEngine: async (mode: ChordEngineMode) => {
    if (!isTauriRuntime()) return;
    const { aiModelStatus } = get();
    if (mode === "ai_btc" && !aiModelStatus?.installed) {
      await get().downloadAndEnableAi();
      return;
    }
    set({
      isReanalyzingChords: true,
      errorMessage: null,
      statusMessage:
        mode === "ai_btc"
          ? "Re-analyzing chords with on-device BTC Transformer AI..."
          : "Re-analyzing chords with Fast DSP...",
    });
    try {
      const updated = await api.setChordEngine(mode);
      set({
        isReanalyzingChords: false,
        analysis: updated,
        inspectedChordId: null,
        voicingIndex: 0,
        statusMessage:
          updated.chord_engine === "ai_btc"
            ? `AI (BTC) detected ${updated.chords.length} chord segments`
            : `Fast DSP detected ${updated.chords.length} chord segments`,
      });
    } catch (err) {
      set({ isReanalyzingChords: false, errorMessage: String(err) });
    }
  },

  downloadAndEnableAi: async () => {
    if (!isTauriRuntime() || get().isDownloadingAi) return;
    set({
      isDownloadingAi: true,
      aiDownloadProgress: { downloaded: 0, total: 13_069_786, percent: 0 },
      errorMessage: null,
      statusMessage: "Downloading on-device BTC AI chord model (13 MB)...",
    });

    let unlisten: (() => void) | undefined;
    try {
      unlisten = await api.onAiDownloadProgress((progress) => {
        set({ aiDownloadProgress: progress });
      });
      const status = await api.downloadAiModel();
      set({
        aiModelStatus: status,
        isDownloadingAi: false,
        aiDownloadProgress: null,
        statusMessage: "BTC AI model installed & verified (SHA-256). Analyzing track...",
      });
      await get().setChordEngine("ai_btc");
    } catch (err) {
      set({
        isDownloadingAi: false,
        aiDownloadProgress: null,
        errorMessage: `AI model download failed: ${String(err)}`,
      });
    } finally {
      unlisten?.();
    }
  },
}));
