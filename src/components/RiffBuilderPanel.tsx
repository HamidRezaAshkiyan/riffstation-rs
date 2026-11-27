import { useMemo } from "react";
import {
  ArrowLeft,
  ArrowRight,
  Copy,
  Download,
  Layers,
  Play,
  Plus,
  Trash2,
} from "lucide-react";
import { resolveDisplayedChord } from "../lib/musicTheory";
import { useRiffStore } from "../store/useRiffStore";
import type { RiffSlice } from "../types/riff";

export function RiffBuilderPanel() {
  const {
    analysis,
    jamParams,
    riffSlices,
    riffPreview,
    telemetry,
    preferFlats,
    addCurrentLoopToRiffBuilder,
    addBarRangeToRiffBuilder,
    updateRiffSlices,
    setSourceMode,
    togglePlayPause,
    setExportModalOpen,
  } = useRiffStore();

  // Compute per-bar chord labels from the analyzed song so user can click any bar to slice it!
  const songBars = useMemo(() => {
    if (!analysis) return [];
    const downbeats = analysis.beats.filter((b) => b.is_downbeat);
    return downbeats.map((db, idx) => {
      const nextDb = downbeats[idx + 1];
      const endSec = nextDb ? nextDb.time_sec : analysis.duration_sec;
      const mid = 0.5 * (db.time_sec + endSec);
      const ch = analysis.chords.find(
        (c) => mid >= c.start_sec && mid < c.end_sec
      );
      const label = ch
        ? resolveDisplayedChord(
            ch,
            jamParams.pitch_semitones,
            jamParams.capo_fret,
            jamParams.chord_filter,
            preferFlats
          ).shapeLabel
        : "—";
      return {
        barNumber: idx + 1,
        startSec: db.time_sec,
        endSec,
        chordLabel: label,
      };
    });
  }, [
    analysis,
    jamParams.pitch_semitones,
    jamParams.capo_fret,
    jamParams.chord_filter,
    preferFlats,
  ]);

  const mutateSlice = async (id: string, patch: Partial<RiffSlice>) => {
    const next = riffSlices.map((s) => (s.id === id ? { ...s, ...patch } : s));
    await updateRiffSlices(next);
  };

  const moveSlice = async (index: number, delta: number) => {
    const target = index + delta;
    if (target < 0 || target >= riffSlices.length) return;
    const copy = [...riffSlices];
    const [item] = copy.splice(index, 1);
    copy.splice(target, 0, item);
    await updateRiffSlices(copy);
  };

  const duplicateSlice = async (slice: RiffSlice, index: number) => {
    const dup: RiffSlice = {
      ...slice,
      id: `slice-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name: `${slice.name} (Copy)`,
    };
    const copy = [...riffSlices];
    copy.splice(index + 1, 0, dup);
    await updateRiffSlices(copy);
  };

  const removeSlice = async (id: string) => {
    await updateRiffSlices(riffSlices.filter((s) => s.id !== id));
  };

  const handleAuditionRiff = async () => {
    if (telemetry.source_mode !== "riff_builder") {
      await setSourceMode("riff_builder");
    }
    if (!telemetry.is_playing) {
      await togglePlayPause();
    }
  };

  return (
    <div className="space-y-4">
      {/* Top Riff Builder Header & Actions */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl bg-zinc-900/75 border border-zinc-800 px-4 py-3 chrome-ui">
        <div className="flex items-center gap-2.5">
          <Layers className="w-4 h-4 text-cyan-400" />
          <div>
            <h2 className="text-sm font-semibold text-zinc-100">
              Riff Builder — Custom Backing Track &amp; Lick Sequencer
            </h2>
            <p className="text-xs text-zinc-400">
              Slice bars from the song, rearrange chords or tricky solos with
              12ms equal-power crossfades, and loop or export as WAV.
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => addCurrentLoopToRiffBuilder()}
            className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-950 hover:bg-zinc-800 border border-zinc-700 px-3 py-1.5 text-xs font-medium text-zinc-200 transition"
          >
            <Plus className="w-3.5 h-3.5 text-emerald-400" />
            Add Active A–B Loop
          </button>

          <button
            type="button"
            disabled={riffSlices.length === 0}
            onClick={handleAuditionRiff}
            className="inline-flex items-center gap-1.5 rounded-lg bg-cyan-500 hover:bg-cyan-400 disabled:opacity-40 px-3 py-1.5 text-xs font-semibold text-zinc-950 transition"
          >
            <Play className="w-3.5 h-3.5 fill-current" />
            Play Arrangement (
            {riffPreview ? `${riffPreview.duration_sec.toFixed(1)}s` : "0.0s"})
          </button>

          <button
            type="button"
            disabled={riffSlices.length === 0}
            onClick={() => setExportModalOpen(true)}
            className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 disabled:opacity-40 border border-emerald-500/40 px-3 py-1.5 text-xs font-medium text-emerald-300 transition"
          >
            <Download className="w-3.5 h-3.5" />
            Export Riff WAV
          </button>
        </div>
      </div>

      {/* Song Bar Palette: One-Click Bar Capture */}
      <div className="rounded-2xl bg-zinc-900/60 border border-zinc-800/90 p-4 space-y-2.5 chrome-ui">
        <div className="flex items-center justify-between text-xs">
          <span className="font-semibold text-zinc-300">
            Song Bar Palette (Click any bar to append to Riff Builder)
          </span>
          <span className="text-zinc-500">{songBars.length} bars detected</span>
        </div>

        <div className="grid grid-cols-4 sm:grid-cols-8 md:grid-cols-12 gap-1.5 max-h-32 overflow-y-auto pr-1">
          {songBars.map((b) => (
            <button
              key={b.barNumber}
              type="button"
              onClick={() =>
                addBarRangeToRiffBuilder(b.barNumber, b.barNumber)
              }
              className="group rounded-lg bg-zinc-950 hover:bg-emerald-500/15 border border-zinc-800 hover:border-emerald-500/40 px-2 py-1.5 text-left transition"
              title={`Append Bar ${b.barNumber} (${b.chordLabel})`}
            >
              <div className="text-[10px] font-mono text-zinc-500 group-hover:text-emerald-400">
                Bar {b.barNumber}
              </div>
              <div className="text-xs font-bold text-zinc-200 truncate">
                {b.chordLabel}
              </div>
            </button>
          ))}
        </div>
      </div>

      {/* Custom Arrangement Timeline */}
      <div className="rounded-2xl bg-zinc-900/75 border border-zinc-800 p-4 space-y-3">
        <div className="flex items-center justify-between chrome-ui">
          <span className="text-xs font-semibold uppercase tracking-wider text-cyan-400">
            Arrangement Sequence ({riffSlices.length} Slices)
          </span>
          {riffSlices.length > 0 && (
            <button
              type="button"
              onClick={() => updateRiffSlices([])}
              className="text-xs text-rose-400 hover:text-rose-300"
            >
              Clear All
            </button>
          )}
        </div>

        {riffSlices.length === 0 ? (
          <div className="rounded-xl border border-dashed border-zinc-800 py-10 text-center text-xs text-zinc-400">
            No slices in your custom arrangement yet. Click any bar above or
            click <strong>Add Active A–B Loop</strong> to build a custom jam
            routine!
          </div>
        ) : (
          <div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-3">
            {riffSlices.map((slice, idx) => (
              <div
                key={slice.id}
                className="rounded-xl bg-zinc-950 border border-zinc-800 p-3 flex flex-col justify-between gap-2.5"
                style={{ borderLeftWidth: 4, borderLeftColor: slice.color }}
              >
                <div className="flex items-center justify-between gap-2">
                  <input
                    type="text"
                    aria-label="Riff slice name"
                    value={slice.name}
                    onChange={(e) =>
                      mutateSlice(slice.id, { name: e.currentTarget.value })
                    }
                    className="bg-transparent text-xs font-semibold text-zinc-100 border-b border-transparent focus:border-emerald-500 focus:outline-none w-full"
                  />
                  <span className="text-[11px] font-mono text-zinc-400 shrink-0">
                    {(slice.end_sec - slice.start_sec).toFixed(1)}s
                  </span>
                </div>

                <div className="flex items-center justify-between gap-2 text-xs chrome-ui">
                  <label className="flex items-center gap-1 text-zinc-400">
                    Repeats
                    <select
                      value={slice.repeats}
                      onChange={(e) =>
                        mutateSlice(slice.id, {
                          repeats: Number(e.currentTarget.value),
                        })
                      }
                      className="rounded bg-zinc-900 border border-zinc-700 px-1.5 py-0.5 font-mono text-zinc-100"
                    >
                      {[1, 2, 3, 4, 6, 8, 12, 16].map((r) => (
                        <option key={r} value={r}>
                          ×{r}
                        </option>
                      ))}
                    </select>
                  </label>

                  <label className="flex items-center gap-1 text-zinc-400">
                    Transpose
                    <select
                      value={slice.semitone_offset}
                      onChange={(e) =>
                        mutateSlice(slice.id, {
                          semitone_offset: Number(e.currentTarget.value),
                        })
                      }
                      className="rounded bg-zinc-900 border border-zinc-700 px-1.5 py-0.5 font-mono text-zinc-100"
                    >
                      {Array.from({ length: 25 }, (_, i) => i - 12).map(
                        (st) => (
                          <option key={st} value={st}>
                            {st > 0 ? `+${st} st` : `${st} st`}
                          </option>
                        )
                      )}
                    </select>
                  </label>
                </div>

                <div className="flex items-center justify-between pt-2 border-t border-zinc-900 chrome-ui">
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      aria-label="Move slice earlier"
                      disabled={idx === 0}
                      onClick={() => moveSlice(idx, -1)}
                      className="p-1 rounded bg-zinc-900 hover:bg-zinc-800 disabled:opacity-30 text-zinc-300"
                    >
                      <ArrowLeft className="w-3.5 h-3.5" />
                    </button>
                    <button
                      type="button"
                      aria-label="Move slice later"
                      disabled={idx === riffSlices.length - 1}
                      onClick={() => moveSlice(idx, 1)}
                      className="p-1 rounded bg-zinc-900 hover:bg-zinc-800 disabled:opacity-30 text-zinc-300"
                    >
                      <ArrowRight className="w-3.5 h-3.5" />
                    </button>
                  </div>

                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      aria-label="Duplicate slice"
                      onClick={() => duplicateSlice(slice, idx)}
                      className="p-1 rounded bg-zinc-900 hover:bg-zinc-800 text-zinc-300"
                      title="Duplicate slice"
                    >
                      <Copy className="w-3.5 h-3.5" />
                    </button>
                    <button
                      type="button"
                      aria-label="Remove slice"
                      onClick={() => removeSlice(slice.id)}
                      className="p-1 rounded bg-zinc-900 hover:bg-rose-500/20 text-rose-400"
                      title="Remove slice"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
