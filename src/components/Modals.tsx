import { useEffect, useId, useRef, useState } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { Download, X } from "lucide-react";
import { isTauriRuntime } from "../lib/tauri";
import { ALL_QUALITIES, mod12, noteName } from "../lib/musicTheory";
import { useRiffStore } from "../store/useRiffStore";
import type { ChordQuality, ExportTarget } from "../types/riff";

/**
 * Reusable accessible native `<dialog>` wrapper obeying `modern-web-guidance: dialog`:
 * - Uses native `showModal()` / `close()` with `aria-labelledby` (no redundant `role="dialog"` or `aria-modal`).
 * - Resets `dialog.returnValue = ''` on close.
 * - Attaches pointer-coordinate light-dismiss fallback when `closedBy` is unsupported (e.g. Safari/WKWebView).
 */
function NativeModal({
  open,
  title,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  children: React.ReactNode;
}) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const titleId = useId();

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    if (open && !dialog.open) {
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    const handleClose = () => {
      dialog.returnValue = "";
      onClose();
    };
    dialog.addEventListener("close", handleClose);

    // Light-dismiss fallback for engines without native HTMLDialogElement.prototype.closedBy
    let cleanupFallback: (() => void) | undefined;
    if (!("closedBy" in HTMLDialogElement.prototype)) {
      let pressedOutside = false;
      const isOutside = (e: PointerEvent) => {
        const r = dialog.getBoundingClientRect();
        return (
          e.clientX < r.left ||
          e.clientX > r.right ||
          e.clientY < r.top ||
          e.clientY > r.bottom
        );
      };
      const onDown = (e: PointerEvent) => {
        pressedOutside = isOutside(e);
      };
      const onUp = (e: PointerEvent) => {
        if (pressedOutside && isOutside(e)) {
          dialog.close();
        }
      };
      dialog.addEventListener("pointerdown", onDown);
      dialog.addEventListener("pointerup", onUp);
      cleanupFallback = () => {
        dialog.removeEventListener("pointerdown", onDown);
        dialog.removeEventListener("pointerup", onUp);
      };
    }

    return () => {
      dialog.removeEventListener("close", handleClose);
      cleanupFallback?.();
    };
  }, [onClose]);

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={titleId}
      {...({ closedby: "any" } as Record<string, string>)}
    >
      <div className="p-5 space-y-4">
        <div className="flex items-center justify-between border-b border-zinc-800 pb-3">
          <h1 id={titleId} className="text-base font-semibold text-zinc-100">
            {title}
          </h1>
          <button
            type="button"
            aria-label="Close dialog"
            onClick={() => dialogRef.current?.close()}
            className="rounded-lg p-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
        {children}
      </div>
    </dialog>
  );
}

export function ChordEditorDialog() {
  const {
    editingChord,
    jamParams,
    preferFlats,
    openChordEditor,
    saveChordEdit,
  } = useRiffStore();

  const [shapeRoot, setShapeRoot] = useState(0);
  const [quality, setQuality] = useState<ChordQuality>("maj");
  const [shapeBass, setShapeBass] = useState<number>(-1);

  useEffect(() => {
    if (!editingChord) return;
    const displayedShapeRoot = mod12(
      editingChord.root + jamParams.pitch_semitones - jamParams.capo_fret
    );
    const displayedBass =
      editingChord.bass !== null
        ? mod12(
            editingChord.bass + jamParams.pitch_semitones - jamParams.capo_fret
          )
        : -1;
    setShapeRoot(displayedShapeRoot);
    setQuality(editingChord.quality);
    setShapeBass(displayedBass);
  }, [editingChord, jamParams.pitch_semitones, jamParams.capo_fret]);

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editingChord) return;
    // Convert displayed Capo/Transposed shape root back to underlying track root
    const rawRoot = mod12(
      shapeRoot - jamParams.pitch_semitones + jamParams.capo_fret
    );
    const rawBass =
      shapeBass >= 0
        ? mod12(shapeBass - jamParams.pitch_semitones + jamParams.capo_fret)
        : null;
    await saveChordEdit(editingChord.id, rawRoot, quality, rawBass);
  };

  return (
    <NativeModal
      open={Boolean(editingChord)}
      title="Edit Chord Segment"
      onClose={() => openChordEditor(null)}
    >
      {editingChord && (
        <form onSubmit={handleSave} className="space-y-4 text-xs">
          <div className="text-zinc-400">
            Segment time:{" "}
            <span className="font-mono text-zinc-200">
              {editingChord.start_sec.toFixed(2)}s –{" "}
              {editingChord.end_sec.toFixed(2)}s
            </span>
          </div>

          <div className="space-y-1.5">
            <div className="font-medium text-zinc-300">Root Note</div>
            <div className="grid grid-cols-6 gap-1.5">
              {Array.from({ length: 12 }, (_, pc) => (
                <button
                  key={pc}
                  type="button"
                  onClick={() => setShapeRoot(pc)}
                  className={`rounded-lg py-1.5 font-semibold border transition ${
                    shapeRoot === pc
                      ? "bg-emerald-500 text-zinc-950 border-emerald-400"
                      : "bg-zinc-950 text-zinc-200 border-zinc-800 hover:bg-zinc-800"
                  }`}
                >
                  {noteName(pc, preferFlats)}
                </button>
              ))}
            </div>
          </div>

          <div className="space-y-1.5">
            <label htmlFor="chord-qual-select" className="font-medium text-zinc-300 block">
              Chord Quality
            </label>
            <select
              id="chord-qual-select"
              value={quality}
              onChange={(e) => setQuality(e.currentTarget.value as ChordQuality)}
              className="w-full rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2 text-zinc-100"
            >
              {ALL_QUALITIES.map((q) => (
                <option key={q.value} value={q.value}>
                  {q.label} {q.suffix ? `(${q.suffix})` : ""}
                </option>
              ))}
            </select>
          </div>

          <div className="space-y-1.5">
            <label htmlFor="chord-bass-select" className="font-medium text-zinc-300 block">
              Slash Bass Note (Optional)
            </label>
            <select
              id="chord-bass-select"
              value={shapeBass}
              onChange={(e) => setShapeBass(Number(e.currentTarget.value))}
              className="w-full rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2 text-zinc-100"
            >
              <option value={-1}>None (Root in Bass)</option>
              {Array.from({ length: 12 }, (_, pc) => (
                <option key={pc} value={pc}>
                  /{noteName(pc, preferFlats)}
                </option>
              ))}
            </select>
          </div>

          <div className="flex justify-end gap-2 pt-2">
            <button
              type="button"
              onClick={() => openChordEditor(null)}
              className="rounded-lg bg-zinc-800 hover:bg-zinc-700 px-3.5 py-1.5 text-zinc-200"
            >
              Cancel
            </button>
            <button
              type="submit"
              autoFocus
              className="rounded-lg bg-emerald-500 hover:bg-emerald-400 px-4 py-1.5 font-semibold text-zinc-950"
            >
              Apply Chord
            </button>
          </div>
        </form>
      )}
    </NativeModal>
  );
}

export function ExportAudioDialog() {
  const {
    exportModalOpen,
    analysis,
    riffSlices,
    setExportModalOpen,
    exportAudioToPath,
  } = useRiffStore();

  const [target, setTarget] = useState<ExportTarget>("full_song");
  const [bitDepth, setBitDepth] = useState<number>(24);
  const [includeMetronome, setIncludeMetronome] = useState<boolean>(false);
  const [busy, setBusy] = useState(false);

  const handleExport = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!isTauriRuntime() || !analysis) return;

    const baseName = analysis.title.replace(/[^a-z0-9_-]+/gi, "_");
    const suffix =
      target === "riff_builder"
        ? "riff_builder"
        : target === "current_loop"
        ? "loop"
        : "processed";

    const outPath = await save({
      title: "Export Processed WAV Audio",
      defaultPath: `${baseName}_${suffix}.wav`,
      filters: [{ name: "WAV Audio", extensions: ["wav"] }],
    });
    if (typeof outPath !== "string") return;

    setBusy(true);
    try {
      await exportAudioToPath({
        output_path: outPath,
        target,
        bit_depth: bitDepth,
        include_metronome: includeMetronome,
      });
      setExportModalOpen(false);
    } finally {
      setBusy(false);
    }
  };

  return (
    <NativeModal
      open={exportModalOpen}
      title="Save Processed Audio / Export Riff (WAV)"
      onClose={() => setExportModalOpen(false)}
    >
      <form onSubmit={handleExport} className="space-y-4 text-xs">
        <p className="text-zinc-400">
          Renders your active Jam Master DSP settings (Tempo Slow-Downer, Key
          Shift, Fine Tune, and Guitar Isolate/Mute) directly into a studio PCM
          WAV file.
        </p>

        <div className="space-y-1.5">
          <span className="font-medium text-zinc-300 block">Export Source</span>
          <div className="grid grid-cols-3 gap-2">
            {(
              [
                ["full_song", "Full Song"],
                ["current_loop", "Active A–B Loop"],
                ["riff_builder", `Riff Builder (${riffSlices.length})`],
              ] as [ExportTarget, string][]
            ).map(([val, lbl]) => (
              <button
                key={val}
                type="button"
                disabled={val === "riff_builder" && riffSlices.length === 0}
                onClick={() => setTarget(val)}
                className={`rounded-lg py-2 px-2 font-medium border transition disabled:opacity-40 ${
                  target === val
                    ? "bg-emerald-500/20 border-emerald-500/45 text-emerald-300"
                    : "bg-zinc-950 border-zinc-800 text-zinc-300"
                }`}
              >
                {lbl}
              </button>
            ))}
          </div>
        </div>

        <div className="grid grid-cols-2 gap-3">
          <div className="space-y-1">
            <label htmlFor="wav-depth" className="font-medium text-zinc-300 block">
              Bit Depth
            </label>
            <select
              id="wav-depth"
              value={bitDepth}
              onChange={(e) => setBitDepth(Number(e.currentTarget.value))}
              className="w-full rounded-lg bg-zinc-950 border border-zinc-800 px-2.5 py-2 text-zinc-100"
            >
              <option value={24}>24-bit Studio PCM</option>
              <option value={16}>16-bit Standard CD PCM</option>
            </select>
          </div>

          <div className="flex items-end pb-1">
            <label className="flex items-center gap-2 cursor-pointer text-zinc-200">
              <input
                type="checkbox"
                checked={includeMetronome}
                onChange={(e) => setIncludeMetronome(e.currentTarget.checked)}
                className="accent-emerald-500"
              />
              Bake Metronome Click Track
            </label>
          </div>
        </div>

        <div className="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onClick={() => setExportModalOpen(false)}
            className="rounded-lg bg-zinc-800 hover:bg-zinc-700 px-3.5 py-1.5 text-zinc-200"
          >
            Cancel
          </button>
          <button
            type="submit"
            autoFocus
            disabled={busy}
            className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500 hover:bg-emerald-400 disabled:opacity-50 px-4 py-1.5 font-semibold text-zinc-950"
          >
            <Download className="w-3.5 h-3.5" />
            {busy ? "Rendering WAV..." : "Choose File & Export"}
          </button>
        </div>
      </form>
    </NativeModal>
  );
}

export function ShortcutsDialog() {
  const { shortcutsModalOpen, setShortcutsModalOpen } = useRiffStore();

  const shortcuts = [
    ["Space", "Play / Pause audio"],
    ["L", "Toggle A–B Beat-Snapped Loop"],
    ["[  /  ]", "Set Loop Start (A) / Loop End (B) at Playhead"],
    ["Shift + Drag", "Draw new Beat-Snapped Loop directly on Waveform"],
    ["M", "Toggle Beat-Locked Metronome Click"],
    ["I", "Cycle Guitar Isolate / Mute / Bypass"],
    ["←  /  →", "Seek backward / forward by 2 seconds"],
    ["↑  /  ↓", "Adjust Tempo Speed +5% / -5%"],
    ["1 – 4", "Recall Saved Riff Loop Slot #1 – #4"],
    ["Double-Click Slider", "Reset any Tempo, Pitch, or Isolate slider"],
  ];

  return (
    <NativeModal
      open={shortcutsModalOpen}
      title="Keyboard Shortcuts & Studio Workflow"
      onClose={() => setShortcutsModalOpen(false)}
    >
      <div className="divide-y divide-zinc-800/80 text-xs">
        {shortcuts.map(([key, desc]) => (
          <div key={key} className="py-2 flex items-center justify-between gap-4">
            <span className="text-zinc-300">{desc}</span>
            <kbd className="rounded bg-zinc-950 border border-zinc-700 px-2 py-0.5 font-mono text-[11px] text-emerald-300 shrink-0">
              {key}
            </kbd>
          </div>
        ))}
      </div>
    </NativeModal>
  );
}
