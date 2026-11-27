import { useEffect, useRef } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Guitar, Layers, Sliders, SplitSquareHorizontal } from "lucide-react";
import { ChordViewerPanel } from "./components/ChordViewerPanel";
import { JamMasterPanel } from "./components/JamMasterPanel";
import {
  ChordEditorDialog,
  ExportAudioDialog,
  ShortcutsDialog,
} from "./components/Modals";
import { RiffBuilderPanel } from "./components/RiffBuilderPanel";
import { TopTransportBar } from "./components/TopTransportBar";
import { WaveformTimeline } from "./components/WaveformTimeline";
import { api, isTauriRuntime } from "./lib/tauri";
import { useRiffStore, type WorkspaceTab } from "./store/useRiffStore";
import { useState } from "react";

const TABS: { id: WorkspaceTab; label: string; icon: typeof Guitar }[] = [
  { id: "chord_viewer", label: "Chord Viewer", icon: Guitar },
  { id: "jam_master", label: "Jam Master (Tempo · Pitch · Isolate)", icon: Sliders },
  { id: "riff_builder", label: "Riff Builder", icon: Layers },
];

export default function App() {
  const {
    activeTab,
    statusMessage,
    errorMessage,
    jamParams,
    telemetry,
    initApp,
    loadAudioFromPath,
    openSessionFromPath,
    togglePlayPause,
    seekTo,
    patchJamParams,
    patchIsolate,
    setLoopRange,
    recallLoopSlot,
    setActiveTab,
    setShortcutsModalOpen,
    clearMessages,
    applyTelemetry,
  } = useRiffStore();

  const [splitStudioView, setSplitStudioView] = useState(false);
  const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);

  // Initialize demo session + subscribe to 30Hz native DSP telemetry + file drag-drop
  useEffect(() => {
    void initApp();

    if (!isTauriRuntime()) return;

    let unlistenTelemetry: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;

    void api.onTelemetry((snap) => {
      applyTelemetry(snap);
    }).then((fn) => {
      unlistenTelemetry = fn;
    });

    try {
      void getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === "drop" && event.payload.paths.length > 0) {
            const first = event.payload.paths[0];
            if (first.toLowerCase().endsWith(".rfs")) {
              void openSessionFromPath(first);
            } else {
              void loadAudioFromPath(first);
            }
          }
        })
        .then((fn) => {
          unlistenDrop = fn;
        });
    } catch {
      // ignore outside Tauri webview
    }

    return () => {
      unlistenTelemetry?.();
      unlistenDrop?.();
    };
  }, [initApp, applyTelemetry, loadAudioFromPath, openSessionFromPath]);

  // Studio keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "SELECT" ||
          target.tagName === "TEXTAREA" ||
          target.isContentEditable)
      ) {
        return;
      }

      if (e.code === "Space") {
        e.preventDefault();
        void togglePlayPause();
      } else if (e.key === "l" || e.key === "L") {
        e.preventDefault();
        void patchJamParams({ loop_enabled: !jamParams.loop_enabled });
      } else if (e.key === "[") {
        e.preventDefault();
        void setLoopRange(
          telemetry.position_sec,
          Math.max(telemetry.position_sec + 1.0, jamParams.loop_end_sec),
          true
        );
      } else if (e.key === "]") {
        e.preventDefault();
        void setLoopRange(
          Math.min(jamParams.loop_start_sec, telemetry.position_sec - 0.5),
          telemetry.position_sec,
          true
        );
      } else if (e.key === "m" || e.key === "M") {
        e.preventDefault();
        void patchJamParams({
          metronome_enabled: !jamParams.metronome_enabled,
        });
      } else if (e.key === "i" || e.key === "I") {
        e.preventDefault();
        const order = ["bypass", "isolate", "mute"] as const;
        const next =
          order[(order.indexOf(jamParams.isolate.mode) + 1) % order.length];
        void patchIsolate({ mode: next });
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        void seekTo(telemetry.position_sec - 2.0);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        void seekTo(telemetry.position_sec + 2.0);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        void patchJamParams({
          tempo_ratio: Math.min(2.0, +(jamParams.tempo_ratio + 0.05).toFixed(2)),
        });
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        void patchJamParams({
          tempo_ratio: Math.max(
            0.25,
            +(jamParams.tempo_ratio - 0.05).toFixed(2)
          ),
        });
      } else if (["1", "2", "3", "4"].includes(e.key)) {
        void recallLoopSlot(Number(e.key));
      } else if (e.key === "?") {
        setShortcutsModalOpen(true);
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    jamParams,
    telemetry.position_sec,
    togglePlayPause,
    patchJamParams,
    patchIsolate,
    setLoopRange,
    seekTo,
    recallLoopSlot,
    setShortcutsModalOpen,
  ]);

  const handleTabKeyDown = (e: React.KeyboardEvent, idx: number) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const dir = e.key === "ArrowRight" ? 1 : -1;
    const nextIdx = (idx + dir + TABS.length) % TABS.length;
    setActiveTab(TABS[nextIdx].id);
    tabRefs.current[nextIdx]?.focus();
  };

  return (
    <div className="min-h-screen flex flex-col bg-zinc-950 text-zinc-100">
      <TopTransportBar />
      <WaveformTimeline />

      {/* Workspace Tab Navigation Bar (modern-web-guidance: tabs) */}
      <div className="border-b border-zinc-800/90 bg-zinc-950 px-4 flex items-center justify-between chrome-ui">
        <div
          role="tablist"
          aria-label="Riffstation Studio Workspaces"
          {...({ focusgroup: "tablist nomemory" } as Record<string, string>)}
          className="flex items-center gap-1 overflow-x-auto"
        >
          {TABS.map((t, idx) => {
            const Icon = t.icon;
            const selected = !splitStudioView && activeTab === t.id;
            return (
              <button
                key={t.id}
                ref={(el) => {
                  tabRefs.current[idx] = el;
                }}
                type="button"
                role="tab"
                id={`tab-${t.id}`}
                aria-selected={selected}
                tabIndex={selected ? 0 : -1}
                onKeyDown={(e) => handleTabKeyDown(e, idx)}
                onClick={() => {
                  setSplitStudioView(false);
                  setActiveTab(t.id);
                }}
                className="studio-tab flex-none inline-flex items-center gap-2 px-4 py-2.5 text-xs font-semibold text-zinc-400 hover:text-zinc-200 transition cursor-pointer"
              >
                <Icon className="w-3.5 h-3.5" />
                <span>{t.label}</span>
              </button>
            );
          })}
        </div>

        {/* All-in-One Studio Split View Toggle */}
        <button
          type="button"
          onClick={() => setSplitStudioView(!splitStudioView)}
          className={`hidden lg:inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium border transition ${
            splitStudioView
              ? "bg-emerald-500/20 border-emerald-500/40 text-emerald-300"
              : "bg-zinc-900 border-zinc-800 text-zinc-400 hover:text-zinc-200"
          }`}
          title="Show Chord Viewer + Jam Master simultaneously"
        >
          <SplitSquareHorizontal className="w-3.5 h-3.5" />
          Combined View
        </button>
      </div>

      {/* Main Workspace Stage */}
      <main className="flex-1 overflow-y-auto">
        {splitStudioView ? (
          <div className="p-4 space-y-5 max-w-[1600px] mx-auto">
            <ChordViewerPanel />
            <JamMasterPanel />
          </div>
        ) : (
          <div className="max-w-[1600px] mx-auto">
            <div
              role="tabpanel"
              aria-labelledby="tab-chord_viewer"
              hidden={activeTab !== "chord_viewer"}
            >
              <div className="p-4">
                <ChordViewerPanel />
              </div>
            </div>

            <div
              role="tabpanel"
              aria-labelledby="tab-jam_master"
              hidden={activeTab !== "jam_master"}
            >
              <div className="p-4">
                <JamMasterPanel />
              </div>
            </div>

            <div
              role="tabpanel"
              aria-labelledby="tab-riff_builder"
              hidden={activeTab !== "riff_builder"}
            >
              <div className="p-4">
                <RiffBuilderPanel />
              </div>
            </div>
          </div>
        )}
      </main>

      {/* Bottom Studio Status Bar */}
      <footer className="border-t border-zinc-900 bg-zinc-950 px-4 py-1.5 flex items-center justify-between text-[11px] text-zinc-400 chrome-ui">
        <div className="flex items-center gap-3 truncate">
          {errorMessage ? (
            <span className="text-rose-400 font-medium">{errorMessage}</span>
          ) : statusMessage ? (
            <span className="text-emerald-400">{statusMessage}</span>
          ) : (
            <span>
              Drop any MP3, WAV, FLAC, M4A, OGG, or .rfs session anywhere in the
              window
            </span>
          )}
          {(statusMessage || errorMessage) && (
            <button
              type="button"
              onClick={clearMessages}
              className="text-zinc-500 hover:text-zinc-300 underline"
            >
              dismiss
            </button>
          )}
        </div>

        <div className="hidden sm:flex items-center gap-4 font-mono text-zinc-500">
          <span>DSP: 44.1kHz Stereo WSOLA + 2048-pt STFT</span>
          <span>Space: Play · L: Loop · M: Click · I: Isolate · ?: Help</span>
          <span className="text-zinc-400">v{__APP_VERSION__}</span>
        </div>
      </footer>

      <ChordEditorDialog />
      <ExportAudioDialog />
      <ShortcutsDialog />
    </div>
  );
}
