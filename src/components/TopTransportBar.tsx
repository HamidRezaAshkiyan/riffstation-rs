import { useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  ChevronLeft,
  ChevronRight,
  Download,
  FolderOpen,
  HelpCircle,
  Music2,
  Pause,
  Play,
  RotateCcw,
  Save,
  Sparkles,
  Square,
  Timer,
  Volume2,
} from "lucide-react";
import { isTauriRuntime } from "../lib/tauri";
import {
  formatSongKey,
  formatTimecode,
  suggestBestCapo,
} from "../lib/musicTheory";
import { useRiffStore } from "../store/useRiffStore";

export function TopTransportBar() {
  const {
    analysis,
    jamParams,
    telemetry,
    preferFlats,
    loadAudioFromPath,
    loadDemo,
    openSessionFromPath,
    saveSessionToPath,
    togglePlayPause,
    stopPlayback,
    setSourceMode,
    patchJamParams,
    updateBeatGrid,
    shiftDownbeat,
    setExportModalOpen,
    setShortcutsModalOpen,
  } = useRiffStore();

  const tapTimesRef = useRef<number[]>([]);
  const [editingBpm, setEditingBpm] = useState(false);
  const [bpmDraft, setBpmDraft] = useState("");

  const handleOpenAudio = async () => {
    if (!isTauriRuntime()) return;
    const selected = await open({
      multiple: false,
      title: "Open Audio Track",
      filters: [
        {
          name: "Audio Files",
          extensions: ["mp3", "m4a", "aac", "wav", "flac", "ogg", "aiff", "mp4"],
        },
      ],
    });
    if (typeof selected === "string") {
      await loadAudioFromPath(selected);
    }
  };

  const handleOpenSession = async () => {
    if (!isTauriRuntime()) return;
    const selected = await open({
      multiple: false,
      title: "Open Riffstation-rs Session (.rfs)",
      filters: [{ name: "Riffstation Session", extensions: ["rfs", "json"] }],
    });
    if (typeof selected === "string") {
      await openSessionFromPath(selected);
    }
  };

  const handleSaveSession = async () => {
    if (!isTauriRuntime() || !analysis) return;
    const suggested = `${analysis.title.replace(/[^a-z0-9_-]+/gi, "_")}.rfs`;
    const dest = await save({
      title: "Save Riffstation-rs Session",
      defaultPath: suggested,
      filters: [{ name: "Riffstation Session", extensions: ["rfs"] }],
    });
    if (typeof dest === "string") {
      await saveSessionToPath(dest);
    }
  };

  const handleTapTempo = async () => {
    if (!analysis) return;
    const now = performance.now();
    const taps = tapTimesRef.current.filter((t) => now - t < 3000);
    taps.push(now);
    tapTimesRef.current = taps;
    if (taps.length >= 3) {
      let sum = 0;
      for (let i = 1; i < taps.length; i++) {
        sum += taps[i] - taps[i - 1];
      }
      const avgMs = sum / (taps.length - 1);
      const tappedBpm = Math.min(
        280,
        Math.max(35, Math.round((60000 / avgMs) * 10) / 10)
      );
      await updateBeatGrid(
        tappedBpm,
        analysis.time_sig_beats,
        analysis.downbeat_phase,
        analysis.beat_offset_ms
      );
    }
  };

  const handleAutoCapo = async () => {
    if (!analysis) return;
    const { bestFret } = suggestBestCapo(
      analysis.chords,
      jamParams.pitch_semitones
    );
    await patchJamParams({ capo_fret: bestFret });
  };

  const keys = analysis
    ? formatSongKey(
        analysis.key,
        jamParams.pitch_semitones,
        jamParams.capo_fret,
        preferFlats
      )
    : { concertKey: "Am", capoKey: "Am" };

  const effectiveBpm = analysis
    ? (analysis.active_bpm * telemetry.effective_tempo_ratio).toFixed(1)
    : "120.0";

  return (
    <header className="chrome-ui border-b border-zinc-800/90 bg-zinc-950/95 px-4 py-2.5 flex flex-wrap items-center justify-between gap-3">
      {/* Brand + File / Session Actions */}
      <div className="flex items-center gap-2">
        <div className="flex items-center gap-2 pr-2 border-r border-zinc-800">
          <div className="h-8 w-8 rounded-lg bg-gradient-to-br from-emerald-500/25 to-cyan-500/20 border border-emerald-500/40 flex items-center justify-center text-emerald-400">
            <Music2 className="w-4 h-4" />
          </div>
          <div>
            <div className="flex items-center gap-1.5 leading-none">
              <span className="text-sm font-semibold tracking-tight text-zinc-100">
                Riffstation<span className="text-emerald-400">-rs</span>
              </span>
              <span
                className="rounded bg-zinc-900 border border-zinc-800 px-1.5 py-0.5 font-mono text-[10px] font-medium text-zinc-400"
                title={`Riffstation-rs v${__APP_VERSION__}`}
              >
                v{__APP_VERSION__}
              </span>
            </div>
            <div
              className="text-[11px] text-zinc-400 max-w-[190px] truncate mt-0.5"
              title={analysis?.title ?? "No track"}
            >
              {analysis?.title ?? "Loading..."}
            </div>
          </div>
        </div>

        <button
          type="button"
          onClick={handleOpenAudio}
          className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500/15 hover:bg-emerald-500/25 border border-emerald-500/40 px-2.5 py-1.5 text-xs font-medium text-emerald-300 transition"
          title="Open MP3, WAV, FLAC, M4A, AAC, OGG"
        >
          <FolderOpen className="w-3.5 h-3.5" />
          Open Song
        </button>

        <button
          type="button"
          onClick={loadDemo}
          className="inline-flex items-center gap-1 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 px-2.5 py-1.5 text-xs font-medium text-zinc-300 transition"
          title="Load built-in multi-guitar stereo Demo Track"
        >
          <RotateCcw className="w-3.5 h-3.5 text-cyan-400" />
          Demo
        </button>

        <div className="hidden xl:flex items-center gap-1">
          <button
            type="button"
            onClick={handleOpenSession}
            className="rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 px-2 py-1.5 text-xs text-zinc-300 transition"
            title="Open .rfs Session"
          >
            Load .rfs
          </button>
          <button
            type="button"
            onClick={handleSaveSession}
            className="inline-flex items-center gap-1 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 px-2 py-1.5 text-xs text-zinc-300 transition"
            title="Save .rfs Session"
          >
            <Save className="w-3.5 h-3.5" />
            Save
          </button>
        </div>

        <button
          type="button"
          onClick={() => setExportModalOpen(true)}
          className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-zinc-700 px-2.5 py-1.5 text-xs font-medium text-zinc-200 transition"
          title="Save Processed Audio / Export Riff WAV"
        >
          <Download className="w-3.5 h-3.5 text-emerald-400" />
          Export WAV
        </button>
      </div>

      {/* Center Transport + Timecode + Playback Source */}
      <div className="flex items-center gap-2.5 bg-zinc-900/90 border border-zinc-800 rounded-xl px-3 py-1.5">
        <button
          type="button"
          onClick={togglePlayPause}
          aria-label={telemetry.is_playing ? "Pause playback" : "Start playback"}
          className="h-9 w-9 rounded-lg bg-emerald-500 hover:bg-emerald-400 text-zinc-950 flex items-center justify-center shadow-sm transition cursor-pointer"
        >
          {telemetry.is_playing ? (
            <Pause className="w-4 h-4 fill-current" />
          ) : (
            <Play className="w-4 h-4 fill-current ml-0.5" />
          )}
        </button>

        <button
          type="button"
          onClick={stopPlayback}
          aria-label="Stop playback"
          className="h-8 w-8 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-200 flex items-center justify-center transition"
        >
          <Square className="w-3.5 h-3.5 fill-current" />
        </button>

        {/* Timecode + Bar.Beat */}
        <div className="px-2 border-x border-zinc-800 font-mono text-xs tabular-nums">
          <div className="text-zinc-100 font-semibold">
            {telemetry.count_in_beats_remaining > 0 ? (
              <span className="text-amber-400">
                COUNT-IN: {telemetry.count_in_beats_remaining}
              </span>
            ) : (
              <>
                {formatTimecode(telemetry.position_sec)}{" "}
                <span className="text-zinc-500">
                  / {formatTimecode(telemetry.duration_sec)}
                </span>
              </>
            )}
          </div>
          <div className="text-[11px] text-emerald-400">
            Bar {telemetry.active_bar + 1} · Beat {telemetry.beat_in_bar + 1}
          </div>
        </div>

        {/* Playback Source Toggle: Song vs Riff Builder */}
        <div className="flex rounded-lg bg-zinc-950 p-0.5 border border-zinc-800 text-[11px]">
          <button
            type="button"
            onClick={() => setSourceMode("song")}
            className={`px-2 py-1 rounded-md font-medium transition ${
              telemetry.source_mode === "song"
                ? "bg-emerald-500/20 text-emerald-300 border border-emerald-500/40"
                : "text-zinc-400 hover:text-zinc-200"
            }`}
          >
            Full Song
          </button>
          <button
            type="button"
            onClick={() => setSourceMode("riff_builder")}
            className={`px-2 py-1 rounded-md font-medium transition ${
              telemetry.source_mode === "riff_builder"
                ? "bg-cyan-500/20 text-cyan-300 border border-cyan-500/40"
                : "text-zinc-400 hover:text-zinc-200"
            }`}
          >
            Riff Builder
          </button>
        </div>
      </div>

      {/* Right Musical Grid, Key, Capo, Metronome & Master Volume */}
      <div className="flex items-center gap-2 flex-wrap">
        {/* Song Key Readout */}
        <div className="rounded-lg bg-zinc-900 border border-zinc-800 px-2.5 py-1 text-xs">
          <span className="text-zinc-400 mr-1.5">Key</span>
          <span className="font-semibold text-emerald-400">{keys.capoKey}</span>
          {jamParams.capo_fret > 0 && (
            <span className="text-[11px] text-zinc-400 ml-1">
              (Sound: {keys.concertKey})
            </span>
          )}
        </div>

        {/* BPM + Tap + Downbeat Shift */}
        <div className="flex items-center gap-1 rounded-lg bg-zinc-900 border border-zinc-800 px-2 py-1 text-xs">
          {editingBpm && analysis ? (
            <form
              onSubmit={async (e) => {
                e.preventDefault();
                const val = Number(bpmDraft);
                if (Number.isFinite(val) && val >= 35 && val <= 280) {
                  await updateBeatGrid(
                    val,
                    analysis.time_sig_beats,
                    analysis.downbeat_phase,
                    analysis.beat_offset_ms
                  );
                }
                setEditingBpm(false);
              }}
            >
              <input
                type="number"
                step="0.1"
                min={35}
                max={280}
                autoFocus
                aria-label="Song BPM"
                value={bpmDraft}
                onChange={(e) => setBpmDraft(e.target.value)}
                onBlur={() => setEditingBpm(false)}
                className="w-16 rounded bg-zinc-950 border border-emerald-500 px-1 py-0.5 font-mono text-xs text-zinc-100"
              />
            </form>
          ) : (
            <button
              type="button"
              onClick={() => {
                if (!analysis) return;
                setBpmDraft(String(analysis.active_bpm));
                setEditingBpm(true);
              }}
              className="font-mono font-semibold text-zinc-100 hover:text-emerald-400 tabular-nums"
              title="Click to edit base BPM"
            >
              {effectiveBpm} <span className="text-zinc-400 font-sans">BPM</span>
            </button>
          )}

          <button
            type="button"
            onClick={handleTapTempo}
            className="ml-1 rounded bg-zinc-800 hover:bg-zinc-700 px-1.5 py-0.5 text-[11px] text-zinc-300"
            title="Tap 3+ times to set tempo"
          >
            Tap
          </button>

          <div className="flex items-center ml-1 pl-1 border-l border-zinc-800" title="Shift Bar-1 Downbeat">
            <button
              type="button"
              aria-label="Shift downbeat earlier"
              onClick={() => shiftDownbeat(-1)}
              className="p-0.5 hover:text-emerald-400 text-zinc-400"
            >
              <ChevronLeft className="w-3.5 h-3.5" />
            </button>
            <span className="text-[10px] text-zinc-400 font-mono">Beat 1</span>
            <button
              type="button"
              aria-label="Shift downbeat later"
              onClick={() => shiftDownbeat(1)}
              className="p-0.5 hover:text-emerald-400 text-zinc-400"
            >
              <ChevronRight className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>

        {/* Virtual Capo Selector + Auto */}
        <div className="flex items-center gap-1 rounded-lg bg-zinc-900 border border-zinc-800 px-2 py-1 text-xs">
          <label htmlFor="capo-select" className="text-zinc-400">
            Capo
          </label>
          <select
            id="capo-select"
            value={jamParams.capo_fret}
            onChange={(e) =>
              patchJamParams({ capo_fret: Number(e.currentTarget.value) })
            }
            className="bg-zinc-950 border border-zinc-700 rounded px-1.5 py-0.5 text-xs font-mono text-zinc-100"
          >
            <option value={0}>Off</option>
            {Array.from({ length: 11 }, (_, i) => i + 1).map((f) => (
              <option key={f} value={f}>
                Fret {f}
              </option>
            ))}
          </select>
          <button
            type="button"
            onClick={handleAutoCapo}
            className="inline-flex items-center gap-0.5 rounded bg-amber-500/15 hover:bg-amber-500/25 border border-amber-500/30 px-1.5 py-0.5 text-[11px] text-amber-300"
            title="Auto-suggest easiest open-chord Capo fret"
          >
            <Sparkles className="w-3 h-3" />
            Auto
          </button>
        </div>

        {/* Beat-Locked Metronome + Count-In */}
        <div className="flex items-center gap-1 rounded-lg bg-zinc-900 border border-zinc-800 px-2 py-1 text-xs">
          <button
            type="button"
            onClick={() =>
              patchJamParams({ metronome_enabled: !jamParams.metronome_enabled })
            }
            className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 font-medium transition ${
              jamParams.metronome_enabled
                ? "bg-emerald-500/25 text-emerald-300 border border-emerald-500/40"
                : "text-zinc-400 hover:text-zinc-200"
            }`}
            title="Toggle Beat-Locked Metronome (M)"
          >
            <Timer className="w-3.5 h-3.5" />
            Click
          </button>
          <button
            type="button"
            onClick={() =>
              patchJamParams({ count_in_enabled: !jamParams.count_in_enabled })
            }
            className={`rounded px-1.5 py-0.5 text-[11px] transition ${
              jamParams.count_in_enabled
                ? "bg-amber-500/20 text-amber-300 border border-amber-500/40"
                : "text-zinc-400 hover:text-zinc-200"
            }`}
            title="1-Bar Count-In before playback starts"
          >
            1-Bar In
          </button>
        </div>

        {/* Master Volume + Peak Meter */}
        <div className="flex items-center gap-1.5 rounded-lg bg-zinc-900 border border-zinc-800 px-2.5 py-1">
          <Volume2 className="w-3.5 h-3.5 text-zinc-400 shrink-0" />
          <input
            type="range"
            aria-label="Master Volume"
            min={0}
            max={1.25}
            step={0.01}
            value={jamParams.master_volume}
            onChange={(e) =>
              patchJamParams({ master_volume: Number(e.currentTarget.value) })
            }
            className="w-16 accent-emerald-500 cursor-pointer"
          />
          {/* Stereo VU mini-bars */}
          <div className="flex flex-col gap-0.5 w-6">
            <div className="h-1 rounded-full bg-zinc-800 overflow-hidden">
              <div
                className="h-full bg-emerald-400 transition-all duration-75"
                style={{ width: `${Math.min(100, telemetry.peak_l * 105)}%` }}
              />
            </div>
            <div className="h-1 rounded-full bg-zinc-800 overflow-hidden">
              <div
                className="h-full bg-cyan-400 transition-all duration-75"
                style={{ width: `${Math.min(100, telemetry.peak_r * 105)}%` }}
              />
            </div>
          </div>
        </div>

        <button
          type="button"
          aria-label="Keyboard shortcuts"
          onClick={() => setShortcutsModalOpen(true)}
          className="rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 p-1.5 text-zinc-400 hover:text-zinc-200"
          title="Keyboard Shortcuts (?)"
        >
          <HelpCircle className="w-4 h-4" />
        </button>
      </div>
    </header>
  );
}
