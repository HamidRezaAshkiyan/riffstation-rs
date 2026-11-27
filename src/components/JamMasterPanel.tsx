import { useEffect, useRef } from "react";
import { Gauge, Music, Radar, RotateCcw, Zap } from "lucide-react";
import { formatSongKey } from "../lib/musicTheory";
import { useRiffStore } from "../store/useRiffStore";
import type { IsolateMode } from "../types/riff";
import { StudioSlider } from "./StudioSlider";

const ISOLATE_PRESETS: {
  label: string;
  mode: IsolateMode;
  pan_position: number;
  width: number;
  separation: number;
  low_hz: number;
  high_hz: number;
}[] = [
  {
    label: "Center Lead / Solo",
    mode: "isolate",
    pan_position: 0,
    width: 0.24,
    separation: 0.9,
    low_hz: 220,
    high_hz: 6500,
  },
  {
    label: "Left Guitar (-58%)",
    mode: "isolate",
    pan_position: -0.58,
    width: 0.26,
    separation: 0.92,
    low_hz: 130,
    high_hz: 5800,
  },
  {
    label: "Right Guitar (+58%)",
    mode: "isolate",
    pan_position: 0.58,
    width: 0.26,
    separation: 0.92,
    low_hz: 160,
    high_hz: 6800,
  },
  {
    label: "Mute Guitar (Backing)",
    mode: "mute",
    pan_position: -0.58,
    width: 0.32,
    separation: 0.92,
    low_hz: 150,
    high_hz: 6200,
  },
  {
    label: "Mute Center Vocal/Lead",
    mode: "mute",
    pan_position: 0,
    width: 0.25,
    separation: 0.92,
    low_hz: 190,
    high_hz: 5500,
  },
  {
    label: "Bass Guitar Focus",
    mode: "isolate",
    pan_position: 0,
    width: 0.45,
    separation: 0.95,
    low_hz: 30,
    high_hz: 260,
  },
];

export function JamMasterPanel() {
  const {
    analysis,
    jamParams,
    telemetry,
    preferFlats,
    patchJamParams,
    patchIsolate,
    patchSpeedTrainer,
    resetJamMaster,
  } = useRiffStore();

  const keys = analysis
    ? formatSongKey(
        analysis.key,
        jamParams.pitch_semitones,
        jamParams.capo_fret,
        preferFlats
      )
    : { concertKey: "Am", capoKey: "Am" };

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between chrome-ui">
        <div className="text-xs text-zinc-400">
          Real-time phase-locked WSOLA time-stretching, Hermite pitch/cents
          shifting, and 2048-pt STFT spatial-spectral separation.
        </div>
        <button
          type="button"
          onClick={resetJamMaster}
          className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-900 hover:bg-zinc-800 border border-zinc-800 px-2.5 py-1 text-xs text-zinc-300 transition"
        >
          <RotateCcw className="w-3.5 h-3.5 text-emerald-400" />
          Reset All Jam Master
        </button>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
        {/* Rack 1: Tempo Slow-Downer & Speed Trainer */}
        <div className="lg:col-span-4 rounded-2xl bg-zinc-900/75 border border-zinc-800 p-4 flex flex-col justify-between space-y-4">
          <div className="space-y-3">
            <div className="flex items-center justify-between chrome-ui">
              <div className="flex items-center gap-2">
                <Gauge className="w-4 h-4 text-emerald-400" />
                <h2 className="text-sm font-semibold text-zinc-100">
                  Tempo Control
                </h2>
              </div>
              <span className="font-mono text-xs text-emerald-400">
                {Math.round(telemetry.effective_tempo_ratio * 100)}% (
                {(
                  (analysis?.active_bpm ?? 120) *
                  telemetry.effective_tempo_ratio
                ).toFixed(1)}{" "}
                BPM)
              </span>
            </div>

            <StudioSlider
              label="Playback Speed (Pitch-Locked)"
              min={0.25}
              max={2.0}
              step={0.01}
              defaultValue={1.0}
              value={jamParams.tempo_ratio}
              valueText={`${Math.round(jamParams.tempo_ratio * 100)}%`}
              accentColor="#10b981"
              onChange={(v) => patchJamParams({ tempo_ratio: v })}
            />

            <div className="grid grid-cols-6 gap-1 chrome-ui">
              {[0.5, 0.75, 0.85, 1.0, 1.25, 1.5].map((spd) => (
                <button
                  key={spd}
                  type="button"
                  onClick={() => patchJamParams({ tempo_ratio: spd })}
                  className={`rounded-md py-1 text-[11px] font-mono border transition ${
                    Math.abs(jamParams.tempo_ratio - spd) < 0.008
                      ? "bg-emerald-500/20 border-emerald-500/45 text-emerald-300"
                      : "bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {Math.round(spd * 100)}%
                </button>
              ))}
            </div>
          </div>

          {/* Progressive Speed Trainer */}
          <div className="rounded-xl bg-zinc-950/80 border border-zinc-800/90 p-3 space-y-2.5">
            <div className="flex items-center justify-between chrome-ui">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-zinc-200">
                <Zap className="w-3.5 h-3.5 text-amber-400" />
                Loop Speed Trainer
              </div>
              <button
                type="button"
                onClick={() =>
                  patchSpeedTrainer({
                    enabled: !jamParams.speed_trainer.enabled,
                  })
                }
                className={`rounded-md px-2 py-0.5 text-[11px] font-medium border transition ${
                  jamParams.speed_trainer.enabled
                    ? "bg-amber-500/20 border-amber-500/40 text-amber-300"
                    : "bg-zinc-900 border-zinc-800 text-zinc-400"
                }`}
              >
                {jamParams.speed_trainer.enabled ? "Active" : "Off"}
              </button>
            </div>

            <div className="grid grid-cols-2 gap-2">
              <StudioSlider
                compact
                label="Start"
                min={0.35}
                max={1.2}
                step={0.05}
                value={jamParams.speed_trainer.start_tempo}
                valueText={`${Math.round(
                  jamParams.speed_trainer.start_tempo * 100
                )}%`}
                accentColor="#f59e0b"
                onChange={(v) => patchSpeedTrainer({ start_tempo: v })}
              />
              <StudioSlider
                compact
                label="Target"
                min={0.5}
                max={1.5}
                step={0.05}
                value={jamParams.speed_trainer.target_tempo}
                valueText={`${Math.round(
                  jamParams.speed_trainer.target_tempo * 100
                )}%`}
                accentColor="#f59e0b"
                onChange={(v) => patchSpeedTrainer({ target_tempo: v })}
              />
            </div>

            <div className="flex items-center justify-between text-[11px] text-zinc-400 chrome-ui">
              <span>
                +{Math.round(jamParams.speed_trainer.step_tempo * 100)}% every{" "}
                {jamParams.speed_trainer.loops_per_step} loops
              </span>
              {jamParams.speed_trainer.enabled && (
                <span className="font-mono text-amber-300">
                  Loop #{telemetry.loop_iteration + 1}
                </span>
              )}
            </div>
          </div>
        </div>

        {/* Rack 2: Pitch Transpose, Fine Tune & Metronome Mixer */}
        <div className="lg:col-span-4 rounded-2xl bg-zinc-900/75 border border-zinc-800 p-4 flex flex-col justify-between space-y-4">
          <div className="space-y-3">
            <div className="flex items-center justify-between chrome-ui">
              <div className="flex items-center gap-2">
                <Music className="w-4 h-4 text-cyan-400" />
                <h2 className="text-sm font-semibold text-zinc-100">
                  Key Shift &amp; Fine Tune
                </h2>
              </div>
              <span className="text-xs font-mono text-cyan-300">
                Key: {keys.concertKey}
              </span>
            </div>

            <StudioSlider
              label="Pitch Shift (Semitones)"
              min={-12}
              max={12}
              step={1}
              defaultValue={0}
              value={jamParams.pitch_semitones}
              valueText={
                jamParams.pitch_semitones > 0
                  ? `+${jamParams.pitch_semitones} st`
                  : `${jamParams.pitch_semitones} st`
              }
              accentColor="#06b6d4"
              onChange={(v) => patchJamParams({ pitch_semitones: Math.round(v) })}
            />

            <div className="grid grid-cols-5 gap-1 chrome-ui">
              {[
                [-12, "-1 Oct"],
                [-1, "Eb (-1)"],
                [0, "0 st"],
                [1, "+1 st"],
                [12, "+1 Oct"],
              ].map(([st, lbl]) => (
                <button
                  key={lbl}
                  type="button"
                  onClick={() =>
                    patchJamParams({ pitch_semitones: Number(st) })
                  }
                  className={`rounded-md py-1 text-[11px] font-mono border transition ${
                    jamParams.pitch_semitones === st
                      ? "bg-cyan-500/20 border-cyan-500/45 text-cyan-300"
                      : "bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {lbl}
                </button>
              ))}
            </div>

            <StudioSlider
              label="Fine Tune (Concert Pitch Cents)"
              min={-100}
              max={100}
              step={1}
              defaultValue={0}
              value={jamParams.fine_tune_cents}
              valueText={
                jamParams.fine_tune_cents > 0
                  ? `+${Math.round(jamParams.fine_tune_cents)} c`
                  : `${Math.round(jamParams.fine_tune_cents)} c`
              }
              accentColor="#06b6d4"
              onChange={(v) => patchJamParams({ fine_tune_cents: v })}
            />

            {analysis && (
              <div className="flex items-center justify-between text-[11px] text-zinc-400 chrome-ui">
                <span>
                  Detected A4 offset:{" "}
                  <strong className="font-mono text-zinc-200">
                    {analysis.detected_tuning_cents >= 0 ? "+" : ""}
                    {analysis.detected_tuning_cents.toFixed(1)}c
                  </strong>
                </span>
                <button
                  type="button"
                  onClick={() =>
                    patchJamParams({
                      fine_tune_cents: Math.round(
                        -analysis.detected_tuning_cents
                      ),
                    })
                  }
                  className="rounded bg-zinc-800 hover:bg-zinc-700 px-2 py-0.5 text-zinc-200"
                >
                  Match A=440Hz
                </button>
              </div>
            )}
          </div>

          {/* Beat-Locked Metronome Mixer */}
          <div className="rounded-xl bg-zinc-950/80 border border-zinc-800/90 p-3 space-y-2">
            <div className="flex items-center justify-between text-xs chrome-ui">
              <span className="font-semibold text-zinc-200">
                Beat-Locked Metronome
              </span>
              <div className="flex gap-1">
                {[
                  [1, "1× Quarter"],
                  [2, "2× Eighth"],
                ].map(([sub, lbl]) => (
                  <button
                    key={sub}
                    type="button"
                    onClick={() =>
                      patchJamParams({
                        metronome_subdivision: Number(sub),
                        metronome_enabled: true,
                      })
                    }
                    className={`rounded px-1.5 py-0.5 text-[11px] border ${
                      jamParams.metronome_subdivision === sub &&
                      jamParams.metronome_enabled
                        ? "bg-emerald-500/20 border-emerald-500/40 text-emerald-300"
                        : "bg-zinc-900 border-zinc-800 text-zinc-400"
                    }`}
                  >
                    {lbl}
                  </button>
                ))}
              </div>
            </div>
            <StudioSlider
              compact
              label="Click Level"
              min={0}
              max={1}
              step={0.01}
              defaultValue={0.55}
              value={jamParams.metronome_volume}
              valueText={`${Math.round(jamParams.metronome_volume * 100)}%`}
              accentColor="#10b981"
              onChange={(v) => patchJamParams({ metronome_volume: v })}
            />
          </div>
        </div>

        {/* Rack 3: Isolate / Mute Spatial-Spectral Separator + Stereo Radar */}
        <div className="lg:col-span-4 rounded-2xl bg-zinc-900/75 border border-zinc-800 p-4 space-y-3">
          <div className="flex items-center justify-between chrome-ui">
            <div className="flex items-center gap-2">
              <Radar className="w-4 h-4 text-emerald-400" />
              <h2 className="text-sm font-semibold text-zinc-100">
                Guitar Isolate / Mute
              </h2>
            </div>

            <div className="flex rounded-lg bg-zinc-950 border border-zinc-800 p-0.5 text-xs">
              {(
                [
                  ["bypass", "Bypass"],
                  ["isolate", "Isolate"],
                  ["mute", "Mute"],
                ] as [IsolateMode, string][]
              ).map(([mode, lbl]) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() => patchIsolate({ mode })}
                  className={`px-2 py-0.5 rounded-md font-medium transition ${
                    jamParams.isolate.mode === mode
                      ? mode === "mute"
                        ? "bg-rose-500/25 text-rose-300"
                        : mode === "isolate"
                        ? "bg-emerald-500/25 text-emerald-300"
                        : "bg-zinc-800 text-zinc-200"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {lbl}
                </button>
              ))}
            </div>
          </div>

          {/* Interactive 180-degree Stereo Azimuth Radar */}
          <StereoAzimuthRadar
            bins={telemetry.live_azimuth_bins}
            mode={jamParams.isolate.mode}
            panPosition={jamParams.isolate.pan_position}
            width={jamParams.isolate.width}
            onChangePan={(pan) =>
              patchIsolate({
                pan_position: pan,
                mode:
                  jamParams.isolate.mode === "bypass"
                    ? "isolate"
                    : jamParams.isolate.mode,
              })
            }
          />

          <div className="grid grid-cols-2 gap-2.5">
            <StudioSlider
              compact
              label="Stereo Pan"
              min={-1}
              max={1}
              step={0.01}
              defaultValue={0}
              value={jamParams.isolate.pan_position}
              valueText={
                Math.abs(jamParams.isolate.pan_position) < 0.03
                  ? "Center"
                  : jamParams.isolate.pan_position < 0
                  ? `${Math.round(Math.abs(jamParams.isolate.pan_position) * 100)}L`
                  : `${Math.round(jamParams.isolate.pan_position * 100)}R`
              }
              accentColor="#10b981"
              onChange={(v) => patchIsolate({ pan_position: v })}
            />
            <StudioSlider
              compact
              label="Field Width"
              min={0.05}
              max={1.0}
              step={0.01}
              defaultValue={0.28}
              value={jamParams.isolate.width}
              valueText={`${Math.round(jamParams.isolate.width * 100)}%`}
              accentColor="#06b6d4"
              onChange={(v) => patchIsolate({ width: v })}
            />
            <StudioSlider
              compact
              label="Separation"
              min={0}
              max={1}
              step={0.01}
              defaultValue={0.88}
              value={jamParams.isolate.separation}
              valueText={`${Math.round(jamParams.isolate.separation * 100)}%`}
              accentColor="#10b981"
              onChange={(v) => patchIsolate({ separation: v })}
            />
            <StudioSlider
              compact
              label="Low Cut (HPF)"
              min={20}
              max={1200}
              step={10}
              defaultValue={160}
              value={jamParams.isolate.low_hz}
              valueText={`${Math.round(jamParams.isolate.low_hz)} Hz`}
              accentColor="#f59e0b"
              onChange={(v) => patchIsolate({ low_hz: v })}
            />
          </div>

          <StudioSlider
            compact
            label="High Cut (LPF)"
            min={500}
            max={16000}
            step={50}
            defaultValue={6500}
            value={jamParams.isolate.high_hz}
            valueText={`${(jamParams.isolate.high_hz / 1000).toFixed(1)} kHz`}
            accentColor="#f59e0b"
            onChange={(v) => patchIsolate({ high_hz: v })}
          />

          {/* Quick Riffstation Presets */}
          <div className="flex flex-wrap gap-1 pt-1 chrome-ui">
            {ISOLATE_PRESETS.map((p) => (
              <button
                key={p.label}
                type="button"
                onClick={() =>
                  patchIsolate({
                    mode: p.mode,
                    pan_position: p.pan_position,
                    width: p.width,
                    separation: p.separation,
                    low_hz: p.low_hz,
                    high_hz: p.high_hz,
                  })
                }
                className="rounded-md bg-zinc-950 hover:bg-zinc-800 border border-zinc-800 px-2 py-0.5 text-[11px] text-zinc-300 transition"
              >
                {p.label}
              </button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}

function StereoAzimuthRadar({
  bins,
  mode,
  panPosition,
  width,
  onChangePan,
}: {
  bins: number[];
  mode: IsolateMode;
  panPosition: number;
  width: number;
  onChangePan: (pan: number) => void;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const draggingRef = useRef(false);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    const w = 320;
    const h = 104;
    canvas.width = w * dpr;
    canvas.height = h * dpr;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.scale(dpr, dpr);

    ctx.clearRect(0, 0, w, h);
    const cx = w / 2;
    const cy = h - 8;
    const r = h - 18;

    // Semicircle radar grid
    ctx.strokeStyle = "rgba(255,255,255,0.1)";
    ctx.lineWidth = 1;
    for (const frac of [0.5, 1.0]) {
      ctx.beginPath();
      ctx.arc(cx, cy, r * frac, Math.PI, 0);
      ctx.stroke();
    }

    // Target pan cone
    const panToAngle = (p: number) => Math.PI + ((p + 1) * 0.5) * Math.PI;
    const centerAng = panToAngle(panPosition);
    const halfCone = Math.max(0.08, width * 0.65);

    if (mode !== "bypass") {
      ctx.fillStyle =
        mode === "mute"
          ? "rgba(244, 63, 94, 0.22)"
          : "rgba(16, 185, 129, 0.22)";
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.arc(
        cx,
        cy,
        r,
        Math.max(Math.PI, centerAng - halfCone),
        Math.min(Math.PI * 2, centerAng + halfCone)
      );
      ctx.closePath();
      ctx.fill();
    }

    // Live azimuth energy rays
    const n = bins.length || 37;
    for (let i = 0; i < n; i++) {
      const p = (i / Math.max(1, n - 1)) * 2 - 1;
      const ang = panToAngle(p);
      const val = Math.max(0.06, Math.min(1, bins[i] ?? 0));
      const len = r * val;
      ctx.strokeStyle = "#22d3ee";
      ctx.lineWidth = 2.4;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.lineTo(cx + Math.cos(ang) * len, cy + Math.sin(ang) * len);
      ctx.stroke();
    }

    // Target needle
    ctx.strokeStyle = mode === "mute" ? "#fb7185" : "#34d399";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(cx, cy);
    ctx.lineTo(cx + Math.cos(centerAng) * r, cy + Math.sin(centerAng) * r);
    ctx.stroke();

    ctx.fillStyle = "#a1a1aa";
    ctx.font = "10px ui-monospace, monospace";
    ctx.fillText("L", 10, h - 6);
    ctx.fillText("C", cx - 4, 12);
    ctx.fillText("R", w - 18, h - 6);
  }, [bins, mode, panPosition, width]);

  const updateFromEvent = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    const cx = rect.width / 2;
    const cy = rect.height - 8;
    const ang = Math.atan2(cy - y, x - cx); // [0..PI], PI=left, 0=right
    const pan = 1 - (ang / Math.PI) * 2;
    onChangePan(Math.max(-1, Math.min(1, Math.round(pan * 100) / 100)));
  };

  return (
    <div className="rounded-xl bg-zinc-950 border border-zinc-800/90 px-2 pt-1 flex justify-center chrome-ui">
      <canvas
        ref={canvasRef}
        onPointerDown={(e) => {
          draggingRef.current = true;
          e.currentTarget.setPointerCapture(e.pointerId);
          updateFromEvent(e);
        }}
        onPointerMove={(e) => {
          if (draggingRef.current) updateFromEvent(e);
        }}
        onPointerUp={() => {
          draggingRef.current = false;
        }}
        className="w-full max-w-[320px] h-[104px] cursor-pointer touch-none"
        title="Click or drag inside the stereo field to aim Isolate/Mute"
      />
    </div>
  );
}
