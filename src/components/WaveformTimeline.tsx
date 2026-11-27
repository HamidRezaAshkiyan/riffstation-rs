import { useEffect, useMemo, useRef, useState } from "react";
import {
  Bookmark,
  ChevronLeft,
  ChevronRight,
  Edit3,
  Magnet,
  Plus,
  Repeat,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { resolveDisplayedChord } from "../lib/musicTheory";
import { useRiffStore } from "../store/useRiffStore";
import type { ChordEvent } from "../types/riff";

export function WaveformTimeline() {
  const {
    analysis,
    jamParams,
    savedLoops,
    riffPreview,
    telemetry,
    preferFlats,
    zoomLevel,
    seekTo,
    patchJamParams,
    setLoopRange,
    setQuickLoopBars,
    shiftLoopByBars,
    saveLoopSlot,
    recallLoopSlot,
    openChordEditor,
    addCurrentLoopToRiffBuilder,
    setZoomLevel,
    setInspectedChordId,
  } = useRiffStore();

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [dragMode, setDragMode] = useState<
    null | "seek" | "loop_start" | "loop_end" | "new_loop"
  >(null);
  const dragAnchorSecRef = useRef<number>(0);

  const isRiffMode = telemetry.source_mode === "riff_builder" && riffPreview;
  const activeDuration = isRiffMode
    ? riffPreview.duration_sec
    : analysis?.duration_sec ?? 16;
  const activeBeats = isRiffMode ? riffPreview.beats : analysis?.beats ?? [];
  const activeChords = isRiffMode ? riffPreview.chords : analysis?.chords ?? [];
  const activeWave = isRiffMode ? riffPreview.waveform : analysis?.waveform;

  // Visible time window centered intelligently around playhead when zoomed in
  const viewWindow = useMemo(() => {
    if (zoomLevel <= 1.01 || activeDuration <= 0) {
      return { start: 0, end: Math.max(0.1, activeDuration) };
    }
    const span = activeDuration / zoomLevel;
    let start = telemetry.position_sec - span * 0.35;
    if (start < 0) start = 0;
    if (start + span > activeDuration) {
      start = Math.max(0, activeDuration - span);
    }
    return { start, end: start + span };
  }, [zoomLevel, activeDuration, telemetry.position_sec]);

  // Draw HiDPI waveform + beat/bar grid + loop region + playhead
  useEffect(() => {
    const canvas = canvasRef.current;
    const container = containerRef.current;
    if (!canvas || !container || !activeWave) return;

    const dpr = window.devicePixelRatio || 1;
    const width = container.clientWidth;
    const height = 138;
    canvas.width = Math.floor(width * dpr);
    canvas.height = Math.floor(height * dpr);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;

    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.scale(dpr, dpr);

    // Background
    ctx.fillStyle = "#09090b";
    ctx.fillRect(0, 0, width, height);

    const span = Math.max(0.05, viewWindow.end - viewWindow.start);
    const secToX = (s: number) => ((s - viewWindow.start) / span) * width;

    // Beat & Bar vertical grid lines
    for (const b of activeBeats) {
      if (b.time_sec < viewWindow.start || b.time_sec > viewWindow.end) continue;
      const x = secToX(b.time_sec);
      ctx.strokeStyle = b.is_downbeat
        ? "rgba(255, 255, 255, 0.16)"
        : "rgba(255, 255, 255, 0.05)";
      ctx.lineWidth = b.is_downbeat ? 1.2 : 1;
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, height);
      ctx.stroke();

      if (b.is_downbeat) {
        ctx.fillStyle = "rgba(161, 161, 170, 0.75)";
        ctx.font = "600 10px ui-monospace, SFMono-Regular, Menlo, monospace";
        ctx.fillText(`${b.bar_index + 1}`, x + 4, 12);
      }
    }

    // Center zero line
    const midY = height * 0.56;
    ctx.strokeStyle = "rgba(255, 255, 255, 0.07)";
    ctx.beginPath();
    ctx.moveTo(0, midY);
    ctx.lineTo(width, midY);
    ctx.stroke();

    // Waveform peaks (use high-res zoom bins when zoomed in)
    const minArr =
      zoomLevel > 1.8 ? activeWave.zoom_min : activeWave.macro_min;
    const maxArr =
      zoomLevel > 1.8 ? activeWave.zoom_max : activeWave.macro_max;
    const nBins = minArr.length;

    if (nBins > 0 && activeDuration > 0) {
      const ampH = height * 0.4;
      const playX = secToX(telemetry.position_sec);

      for (let px = 0; px < width; px += 2) {
        const t0 = viewWindow.start + (px / width) * span;
        const t1 = viewWindow.start + ((px + 2) / width) * span;
        const b0 = Math.max(0, Math.floor((t0 / activeDuration) * nBins));
        const b1 = Math.min(
          nBins - 1,
          Math.max(b0, Math.ceil((t1 / activeDuration) * nBins))
        );

        let mn = 0;
        let mx = 0;
        for (let b = b0; b <= b1; b++) {
          if (minArr[b] < mn) mn = minArr[b];
          if (maxArr[b] > mx) mx = maxArr[b];
        }

        const top = midY - mx * ampH;
        const bot = midY - mn * ampH;
        const barH = Math.max(1.5, bot - top);

        const inLoop =
          jamParams.loop_enabled &&
          !isRiffMode &&
          t0 >= jamParams.loop_start_sec &&
          t0 <= jamParams.loop_end_sec;

        if (inLoop) {
          ctx.fillStyle = px <= playX ? "#34d399" : "rgba(16, 185, 129, 0.52)";
        } else {
          ctx.fillStyle = px <= playX ? "#22d3ee" : "rgba(113, 113, 122, 0.55)";
        }
        ctx.fillRect(px, top, 1.5, barH);
      }
    }

    // Active A-B Loop Overlay & Handles (Song mode)
    if (!isRiffMode) {
      const lx1 = secToX(jamParams.loop_start_sec);
      const lx2 = secToX(jamParams.loop_end_sec);
      if (lx2 > 0 && lx1 < width) {
        ctx.fillStyle = jamParams.loop_enabled
          ? "rgba(16, 185, 129, 0.13)"
          : "rgba(161, 161, 170, 0.06)";
        ctx.fillRect(lx1, 0, Math.max(2, lx2 - lx1), height);

        const handleColor = jamParams.loop_enabled ? "#10b981" : "#71717a";
        ctx.strokeStyle = handleColor;
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.moveTo(lx1, 0);
        ctx.lineTo(lx1, height);
        ctx.moveTo(lx2, 0);
        ctx.lineTo(lx2, height);
        ctx.stroke();

        // Loop flags A & B
        ctx.fillStyle = handleColor;
        ctx.fillRect(lx1, 0, 16, 16);
        ctx.fillRect(lx2 - 16, 0, 16, 16);
        ctx.fillStyle = "#09090b";
        ctx.font = "bold 10px sans-serif";
        ctx.fillText("A", lx1 + 4, 12);
        ctx.fillText("B", lx2 - 12, 12);
      }
    }

    // Playhead cursor
    const playX = secToX(telemetry.position_sec);
    if (playX >= 0 && playX <= width) {
      ctx.strokeStyle = "#f4f4f5";
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(playX, 0);
      ctx.lineTo(playX, height);
      ctx.stroke();

      ctx.fillStyle = "#10b981";
      ctx.beginPath();
      ctx.moveTo(playX - 6, 0);
      ctx.lineTo(playX + 6, 0);
      ctx.lineTo(playX, 9);
      ctx.closePath();
      ctx.fill();
    }
  }, [
    activeWave,
    activeBeats,
    activeDuration,
    viewWindow,
    zoomLevel,
    telemetry.position_sec,
    jamParams.loop_enabled,
    jamParams.loop_start_sec,
    jamParams.loop_end_sec,
    isRiffMode,
  ]);

  const clientXToSec = (clientX: number): number => {
    const rect = canvasRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    return viewWindow.start + ratio * (viewWindow.end - viewWindow.start);
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const span = Math.max(0.05, viewWindow.end - viewWindow.start);
    const secToX = (s: number) => ((s - viewWindow.start) / span) * rect.width;

    const lx1 = secToX(jamParams.loop_start_sec);
    const lx2 = secToX(jamParams.loop_end_sec);
    const clickedSec = clientXToSec(e.clientX);

    e.currentTarget.setPointerCapture(e.pointerId);

    if (!isRiffMode && Math.abs(x - lx1) <= 10) {
      setDragMode("loop_start");
    } else if (!isRiffMode && Math.abs(x - lx2) <= 10) {
      setDragMode("loop_end");
    } else if (!isRiffMode && e.shiftKey) {
      dragAnchorSecRef.current = clickedSec;
      setDragMode("new_loop");
    } else {
      setDragMode("seek");
      void seekTo(clickedSec);
    }
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!dragMode) return;
    const sec = clientXToSec(e.clientX);
    if (dragMode === "seek") {
      void seekTo(sec);
    } else if (dragMode === "loop_start") {
      void setLoopRange(sec, jamParams.loop_end_sec, true);
    } else if (dragMode === "loop_end") {
      void setLoopRange(jamParams.loop_start_sec, sec, true);
    } else if (dragMode === "new_loop") {
      void setLoopRange(dragAnchorSecRef.current, sec, true);
    }
  };

  const handlePointerUp = () => {
    setDragMode(null);
  };

  const span = Math.max(0.05, viewWindow.end - viewWindow.start);

  return (
    <section className="border-b border-zinc-800/90 bg-zinc-950 px-4 py-2.5 space-y-2 chrome-ui">
      {/* Loop, Riff Bookmark & Zoom Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() =>
              patchJamParams({ loop_enabled: !jamParams.loop_enabled })
            }
            className={`inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 font-medium border transition ${
              jamParams.loop_enabled
                ? "bg-emerald-500/20 text-emerald-300 border-emerald-500/40"
                : "bg-zinc-900 text-zinc-400 border-zinc-800 hover:text-zinc-200"
            }`}
            title="Toggle A-B Loop (L) — Tip: Shift+Drag on waveform to draw a new loop"
          >
            <Repeat className="w-3.5 h-3.5" />
            Loop {jamParams.loop_enabled ? "ON" : "OFF"}
          </button>

          <button
            type="button"
            onClick={() =>
              patchJamParams({ snap_to_beat: !jamParams.snap_to_beat })
            }
            className={`inline-flex items-center gap-1 rounded-lg px-2 py-1 border transition ${
              jamParams.snap_to_beat
                ? "bg-cyan-500/15 text-cyan-300 border-cyan-500/35"
                : "bg-zinc-900 text-zinc-400 border-zinc-800"
            }`}
            title="Snap loop handles to detected beats"
          >
            <Magnet className="w-3.5 h-3.5" />
            Snap
          </button>

          <div className="flex items-center rounded-lg bg-zinc-900 border border-zinc-800 p-0.5">
            {[1, 2, 4, 8].map((bars) => (
              <button
                key={bars}
                type="button"
                onClick={() => setQuickLoopBars(bars)}
                className="px-2 py-0.5 rounded hover:bg-zinc-800 text-zinc-300 font-mono text-[11px]"
                title={`Set ${bars}-bar beat-locked loop`}
              >
                {bars}B
              </button>
            ))}
          </div>

          <div className="flex items-center rounded-lg bg-zinc-900 border border-zinc-800 p-0.5">
            <button
              type="button"
              aria-label="Shift loop back 1 bar"
              onClick={() => shiftLoopByBars(-1)}
              className="p-1 hover:bg-zinc-800 rounded text-zinc-300"
              title="Move loop 1 bar earlier"
            >
              <ChevronLeft className="w-3.5 h-3.5" />
            </button>
            <span className="px-1.5 text-[11px] text-zinc-400">Move</span>
            <button
              type="button"
              aria-label="Shift loop forward 1 bar"
              onClick={() => shiftLoopByBars(1)}
              className="p-1 hover:bg-zinc-800 rounded text-zinc-300"
              title="Move loop 1 bar later"
            >
              <ChevronRight className="w-3.5 h-3.5" />
            </button>
          </div>

          <button
            type="button"
            onClick={() => addCurrentLoopToRiffBuilder()}
            className="inline-flex items-center gap-1 rounded-lg bg-cyan-500/15 hover:bg-cyan-500/25 border border-cyan-500/35 px-2.5 py-1 text-cyan-300 font-medium transition"
            title="Send current A-B loop slice to Riff Builder"
          >
            <Plus className="w-3.5 h-3.5" />
            Send Loop to Riff Builder
          </button>
        </div>

        {/* Saved Loop Slots 1..5 & Zoom Controls */}
        <div className="flex items-center gap-2">
          <div className="hidden md:flex items-center gap-1">
            <Bookmark className="w-3.5 h-3.5 text-zinc-500" />
            {[1, 2, 3, 4].map((slot) => {
              const saved = savedLoops.find((l) => l.slot === slot);
              return (
                <button
                  key={slot}
                  type="button"
                  onClick={() =>
                    saved ? recallLoopSlot(slot) : saveLoopSlot(slot)
                  }
                  onContextMenu={(e) => {
                    e.preventDefault();
                    void saveLoopSlot(slot);
                  }}
                  className={`px-2 py-0.5 rounded border text-[11px] font-mono transition ${
                    saved
                      ? "bg-emerald-500/15 border-emerald-500/40 text-emerald-300"
                      : "bg-zinc-900 border-zinc-800 text-zinc-500 hover:text-zinc-300"
                  }`}
                  title={
                    saved
                      ? `${saved.name} — Click to recall (Key ${slot}), Right-click to overwrite`
                      : `Click to save current loop into Slot ${slot}`
                  }
                >
                  #{slot}
                </button>
              );
            })}
          </div>

          <div className="flex items-center gap-1 rounded-lg bg-zinc-900 border border-zinc-800 px-1.5 py-0.5">
            <button
              type="button"
              aria-label="Zoom out waveform"
              onClick={() => setZoomLevel(zoomLevel / 1.4)}
              className="p-0.5 text-zinc-400 hover:text-zinc-100"
            >
              <ZoomOut className="w-3.5 h-3.5" />
            </button>
            <span className="font-mono text-[11px] text-zinc-300 w-9 text-center">
              {zoomLevel.toFixed(1)}x
            </span>
            <button
              type="button"
              aria-label="Zoom in waveform"
              onClick={() => setZoomLevel(zoomLevel * 1.4)}
              className="p-0.5 text-zinc-400 hover:text-zinc-100"
            >
              <ZoomIn className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      </div>

      {/* Synchronized Riffstation Scrolling Chord Highway */}
      <div className="relative h-10 w-full rounded-t-xl bg-zinc-900/90 border border-b-0 border-zinc-800 overflow-hidden">
        {activeChords.map((c: ChordEvent) => {
          if (c.end_sec < viewWindow.start || c.start_sec > viewWindow.end) {
            return null;
          }
          const leftPct =
            ((Math.max(c.start_sec, viewWindow.start) - viewWindow.start) /
              span) *
            100;
          const rightPct =
            ((Math.min(c.end_sec, viewWindow.end) - viewWindow.start) / span) *
            100;
          const widthPct = Math.max(0.6, rightPct - leftPct);

          const displayed = resolveDisplayedChord(
            c,
            jamParams.pitch_semitones,
            jamParams.capo_fret,
            jamParams.chord_filter,
            preferFlats
          );
          const isCurrent =
            telemetry.position_sec >= c.start_sec &&
            telemetry.position_sec < c.end_sec;

          return (
            <div
              key={c.id}
              style={{ left: `${leftPct}%`, width: `${widthPct}%` }}
              onClick={() => {
                setInspectedChordId(c.id);
                void seekTo(c.start_sec + 0.01);
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                if (!isRiffMode) openChordEditor(c);
              }}
              title={`${displayed.shapeLabel} (${c.start_sec.toFixed(
                2
              )}s–${c.end_sec.toFixed(
                2
              )}s) — Click to jump, Right-click or click pencil to edit`}
              className={`group absolute top-0 bottom-0 border-r border-zinc-800/90 px-2 flex items-center justify-between cursor-pointer transition-colors ${
                isCurrent
                  ? "bg-emerald-500/25 text-emerald-200 font-bold"
                  : c.user_edited
                  ? "bg-amber-500/12 text-amber-200 hover:bg-amber-500/20"
                  : "hover:bg-zinc-800/80 text-zinc-200"
              }`}
            >
              <span className="truncate text-xs tracking-tight">
                {displayed.shapeLabel}
              </span>
              {!isRiffMode && widthPct > 4 && (
                <button
                  type="button"
                  aria-label={`Edit chord ${displayed.shapeLabel}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    openChordEditor(c);
                  }}
                  className="opacity-0 group-hover:opacity-100 p-0.5 rounded hover:bg-zinc-700/80 text-zinc-300 transition"
                >
                  <Edit3 className="w-3 h-3" />
                </button>
              )}
            </div>
          );
        })}
      </div>

      {/* Interactive Waveform Canvas */}
      <div
        ref={containerRef}
        className="w-full rounded-b-xl border border-zinc-800 overflow-hidden bg-zinc-950 -mt-2"
      >
        <canvas
          ref={canvasRef}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerCancel={handlePointerUp}
          className="block w-full cursor-crosshair touch-none"
        />
      </div>
    </section>
  );
}
