import { useMemo } from "react";
import {
  ChevronLeft,
  ChevronRight,
  Cpu,
  Download,
  Edit3,
  FlipHorizontal,
  Loader2,
  RotateCcw,
  Sparkles,
} from "lucide-react";
import {
  chordIntervals,
  getInstrumentVoicings,
  getPianoChordKeys,
  INSTRUMENT_TUNINGS,
  type FrettedVoicing,
} from "../lib/chordVoicings";
import {
  mod12,
  noteName,
  resolveDisplayedChord,
} from "../lib/musicTheory";
import { useRiffStore } from "../store/useRiffStore";
import type {
  ChordEvent,
  ChordFilterMode,
  ChordQuality,
  InstrumentKind,
} from "../types/riff";

export function ChordViewerPanel() {
  const {
    analysis,
    jamParams,
    riffPreview,
    telemetry,
    instrument,
    voicingIndex,
    fretboardViewMode,
    preferFlats,
    leftHanded,
    inspectedChordId,
    setInstrument,
    setVoicingIndex,
    setFretboardViewMode,
    setPreferFlats,
    setLeftHanded,
    setInspectedChordId,
    patchJamParams,
    openChordEditor,
    resetChords,
    seekTo,
    aiModelStatus,
    aiDownloadProgress,
    isDownloadingAi,
    isReanalyzingChords,
    setChordEngine,
  } = useRiffStore();

  const activeEngine = analysis?.chord_engine ?? "fast_dsp";
  const aiInstalled = aiModelStatus?.installed ?? false;

  const isRiffMode = telemetry.source_mode === "riff_builder" && riffPreview;
  const chords = isRiffMode ? riffPreview.chords : analysis?.chords ?? [];

  const { currentChord, nextChord } = useMemo(() => {
    if (chords.length === 0) {
      return { currentChord: null, nextChord: null };
    }
    if (inspectedChordId !== null) {
      const idx = chords.findIndex((c) => c.id === inspectedChordId);
      if (idx >= 0) {
        return {
          currentChord: chords[idx],
          nextChord: chords[idx + 1] ?? null,
        };
      }
    }
    const activeIdx = chords.findIndex(
      (c) =>
        telemetry.position_sec >= c.start_sec &&
        telemetry.position_sec < c.end_sec
    );
    const safeIdx = activeIdx >= 0 ? activeIdx : 0;
    return {
      currentChord: chords[safeIdx] ?? null,
      nextChord: chords[safeIdx + 1] ?? null,
    };
  }, [chords, inspectedChordId, telemetry.position_sec]);

  const currentDisplayed = currentChord
    ? resolveDisplayedChord(
        currentChord,
        jamParams.pitch_semitones,
        jamParams.capo_fret,
        jamParams.chord_filter,
        preferFlats
      )
    : null;

  const nextDisplayed = nextChord
    ? resolveDisplayedChord(
        nextChord,
        jamParams.pitch_semitones,
        jamParams.capo_fret,
        jamParams.chord_filter,
        preferFlats
      )
    : null;

  const voicings = useMemo(() => {
    if (!currentDisplayed || instrument === "piano") return [];
    return getInstrumentVoicings(
      instrument,
      currentDisplayed.shapeRoot,
      currentDisplayed.quality
    );
  }, [currentDisplayed, instrument]);

  const activeVoicing =
    voicings.length > 0 ? voicings[voicingIndex % voicings.length] : null;

  // Unique chords in song for quick Riffstation Chord Palette
  const uniqueSongChords = useMemo(() => {
    const map = new Map<string, { event: ChordEvent; label: string }>();
    for (const c of chords) {
      if (c.quality === "no_chord") continue;
      const disp = resolveDisplayedChord(
        c,
        jamParams.pitch_semitones,
        jamParams.capo_fret,
        jamParams.chord_filter,
        preferFlats
      );
      if (!map.has(disp.shapeLabel)) {
        map.set(disp.shapeLabel, { event: c, label: disp.shapeLabel });
      }
    }
    return Array.from(map.values());
  }, [
    chords,
    jamParams.pitch_semitones,
    jamParams.capo_fret,
    jamParams.chord_filter,
    preferFlats,
  ]);

  const hasEditedChords = chords.some((c) => c.user_edited);

  return (
    <div className="space-y-4">
      {/* Instrument, Complexity Filter & Display Controls */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-zinc-900/70 border border-zinc-800/90 px-3.5 py-2.5 chrome-ui">
        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              ["guitar", "Guitar"],
              ["ukulele", "Ukulele"],
              ["mandolin", "Mandolin"],
              ["bass", "Bass"],
              ["piano", "Piano"],
            ] as [InstrumentKind, string][]
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setInstrument(id)}
              className={`rounded-lg px-2.5 py-1 text-xs font-medium transition ${
                instrument === id
                  ? "bg-emerald-500/20 text-emerald-300 border border-emerald-500/40"
                  : "bg-zinc-950 text-zinc-400 border border-zinc-800 hover:text-zinc-200"
              }`}
            >
              {label}
            </button>
          ))}

          {instrument !== "piano" && (
            <div className="flex rounded-lg bg-zinc-950 border border-zinc-800 p-0.5 ml-1 text-xs">
              <button
                type="button"
                onClick={() => setFretboardViewMode("diagram")}
                className={`px-2 py-0.5 rounded-md transition ${
                  fretboardViewMode === "diagram"
                    ? "bg-zinc-800 text-zinc-100"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                Chord Box
              </button>
              <button
                type="button"
                onClick={() => setFretboardViewMode("neck")}
                className={`px-2 py-0.5 rounded-md transition ${
                  fretboardViewMode === "neck"
                    ? "bg-zinc-800 text-zinc-100"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                Full Fretboard
              </button>
            </div>
          )}
        </div>

        {/* Chord Engine (Fast DSP vs AI BTC) + Complexity Filter + Flats/Lefty + Reset */}
        <div className="flex flex-wrap items-center gap-2 text-xs">
          {!isRiffMode && (
            <div
              className="flex items-center rounded-lg bg-zinc-950 border border-zinc-800 p-0.5"
              role="group"
              aria-label="Chord Recognition Engine"
            >
              <button
                type="button"
                disabled={isDownloadingAi || isReanalyzingChords}
                onClick={() => setChordEngine("fast_dsp")}
                className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md font-medium transition cursor-pointer disabled:opacity-60 ${
                  activeEngine === "fast_dsp"
                    ? "bg-zinc-800 text-zinc-100"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
                title="Built-in pure-Rust DSP detector (instant, offline, zero download)"
              >
                <Cpu className="w-3 h-3 text-cyan-400" />
                Fast DSP
              </button>
              <button
                type="button"
                disabled={isDownloadingAi || isReanalyzingChords}
                onClick={() => setChordEngine("ai_btc")}
                className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-md font-medium transition cursor-pointer disabled:opacity-60 ${
                  activeEngine === "ai_btc"
                    ? "bg-emerald-500/20 text-emerald-300 border border-emerald-500/40"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
                title={
                  aiInstalled
                    ? "On-device BTC Transformer AI (ISMIR 2019, 170 chord classes, local CPU inference)"
                    : "Download 13 MB BTC Transformer AI model (one-time, SHA-256 verified, runs locally offline)"
                }
              >
                {isDownloadingAi || isReanalyzingChords ? (
                  <Loader2 className="w-3 h-3 animate-spin text-emerald-400" />
                ) : aiInstalled ? (
                  <Sparkles className="w-3 h-3 text-emerald-400" />
                ) : (
                  <Download className="w-3 h-3 text-emerald-400" />
                )}
                {isDownloadingAi
                  ? `AI · ${Math.round(aiDownloadProgress?.percent ?? 0)}%`
                  : isReanalyzingChords
                    ? "Analyzing…"
                    : aiInstalled
                      ? "AI · BTC"
                      : "AI · BTC (13 MB)"}
              </button>
            </div>
          )}

          <div className="flex items-center gap-1">
            <label htmlFor="chord-complexity" className="text-zinc-400">
              Chords:
            </label>
            <select
              id="chord-complexity"
              value={jamParams.chord_filter}
              onChange={(e) =>
                patchJamParams({
                  chord_filter: e.currentTarget.value as ChordFilterMode,
                })
              }
              className="rounded-lg bg-zinc-950 border border-zinc-800 px-2 py-1 text-xs text-zinc-200"
            >
              <option value="triads_only">Basic Maj / Min</option>
              <option value="standard7ths">Maj / Min + 7ths</option>
              <option value="full_extended">Full (Sus / Dim / Aug / 7th)</option>
            </select>
          </div>

          <button
            type="button"
            onClick={() => setPreferFlats(!preferFlats)}
            className="rounded-lg bg-zinc-950 hover:bg-zinc-800 border border-zinc-800 px-2.5 py-1 font-mono text-zinc-300"
            title="Toggle Sharps (#) vs Flats (b)"
          >
            {preferFlats ? "♭ Flats" : "♯ Sharps"}
          </button>

          {instrument !== "piano" && (
            <button
              type="button"
              onClick={() => setLeftHanded(!leftHanded)}
              className={`inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 transition ${
                leftHanded
                  ? "bg-cyan-500/20 border-cyan-500/40 text-cyan-300"
                  : "bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200"
              }`}
              title="Flip chord diagrams & neck for left-handed players"
            >
              <FlipHorizontal className="w-3.5 h-3.5" />
              Lefty
            </button>
          )}

          {hasEditedChords && !isRiffMode && (
            <button
              type="button"
              onClick={resetChords}
              className="inline-flex items-center gap-1 rounded-lg bg-amber-500/15 hover:bg-amber-500/25 border border-amber-500/35 px-2.5 py-1 text-amber-300"
              title="Revert manual chord edits to automatic recognition"
            >
              <RotateCcw className="w-3.5 h-3.5" />
              Reset Edits
            </button>
          )}
        </div>
      </div>

      {/* Main Riffstation Chord Stage: Current Chord + Diagram + Next Chord */}
      <div className="grid grid-cols-1 lg:grid-cols-12 gap-4">
        {/* Left: Current & Next Chord Readouts */}
        <div className="lg:col-span-4 flex flex-col justify-between rounded-2xl bg-zinc-900/75 border border-zinc-800 p-5">
          <div>
            <div className="flex items-center justify-between">
              <span className="text-xs font-semibold uppercase tracking-wider text-emerald-400">
                {inspectedChordId !== null ? "Inspected Chord" : "Current Chord"}
              </span>
              {currentChord && !isRiffMode && (
                <button
                  type="button"
                  onClick={() => openChordEditor(currentChord)}
                  className="inline-flex items-center gap-1 rounded-md bg-zinc-800 hover:bg-zinc-700 px-2 py-1 text-[11px] text-zinc-200 chrome-ui"
                >
                  <Edit3 className="w-3 h-3" />
                  Edit Chord
                </button>
              )}
            </div>

            <div className="mt-3 flex items-baseline gap-3">
              <div className="text-6xl font-extrabold tracking-tight text-zinc-50">
                {currentDisplayed?.shapeLabel ?? "—"}
              </div>
              {jamParams.capo_fret > 0 && currentDisplayed && (
                <div className="text-sm text-amber-300 font-medium">
                  Capo {jamParams.capo_fret} → Sounds{" "}
                  <span className="font-bold">{currentDisplayed.concertLabel}</span>
                </div>
              )}
            </div>

            {/* Beat Pulse Dots */}
            <div className="mt-4 flex items-center gap-2 chrome-ui">
              {Array.from(
                { length: analysis?.time_sig_beats ?? 4 },
                (_, bIdx) => {
                  const active = telemetry.beat_in_bar === bIdx;
                  return (
                    <div
                      key={bIdx}
                      className={`h-2.5 flex-1 rounded-full transition-all ${
                        active
                          ? bIdx === 0
                            ? "bg-emerald-400 shadow-[0_0_10px_rgba(16,185,129,0.7)]"
                            : "bg-cyan-400"
                          : "bg-zinc-800"
                      }`}
                    />
                  );
                }
              )}
            </div>
          </div>

          {/* Next Upcoming Chord Card */}
          <div className="mt-6 pt-4 border-t border-zinc-800/90 flex items-center justify-between">
            <div>
              <div className="text-[11px] uppercase tracking-wider text-zinc-400">
                Up Next
              </div>
              <div className="text-2xl font-bold text-zinc-200 mt-0.5">
                {nextDisplayed?.shapeLabel ?? "End of Track"}
              </div>
            </div>
            {inspectedChordId !== null && (
              <button
                type="button"
                onClick={() => setInspectedChordId(null)}
                className="rounded-lg bg-emerald-500/15 border border-emerald-500/35 px-2.5 py-1 text-xs text-emerald-300 chrome-ui"
              >
                Follow Playhead
              </button>
            )}
          </div>
        </div>

        {/* Center/Right: Interactive Instrument Diagram or Full Fretboard */}
        <div className="lg:col-span-8 rounded-2xl bg-zinc-900/75 border border-zinc-800 p-5 flex flex-col justify-between">
          <div className="flex items-center justify-between mb-2 chrome-ui">
            <div className="text-xs font-medium text-zinc-300">
              {instrument === "piano"
                ? "2-Octave Keyboard Voicing"
                : fretboardViewMode === "neck"
                ? `${INSTRUMENT_TUNINGS[instrument].name} — Full Neck Chord Tones`
                : activeVoicing?.label ?? INSTRUMENT_TUNINGS[instrument].name}
            </div>

            {instrument !== "piano" &&
              fretboardViewMode === "diagram" &&
              voicings.length > 1 && (
                <div className="flex items-center gap-1.5 text-xs">
                  <button
                    type="button"
                    aria-label="Previous voicing"
                    onClick={() =>
                      setVoicingIndex(
                        (voicingIndex - 1 + voicings.length) % voicings.length
                      )
                    }
                    className="rounded-md bg-zinc-800 hover:bg-zinc-700 p-1 text-zinc-200"
                  >
                    <ChevronLeft className="w-3.5 h-3.5" />
                  </button>
                  <span className="font-mono text-zinc-300">
                    Voicing {(voicingIndex % voicings.length) + 1}/{voicings.length}
                  </span>
                  <button
                    type="button"
                    aria-label="Next voicing"
                    onClick={() =>
                      setVoicingIndex((voicingIndex + 1) % voicings.length)
                    }
                    className="rounded-md bg-zinc-800 hover:bg-zinc-700 p-1 text-zinc-200"
                  >
                    <ChevronRight className="w-3.5 h-3.5" />
                  </button>
                </div>
              )}
          </div>

          <div className="flex-1 flex items-center justify-center min-h-[210px]">
            {!currentDisplayed || currentDisplayed.quality === "no_chord" ? (
              <div className="text-sm text-zinc-500">
                No Chord (N.C.) — Rest / Percussive Passage
              </div>
            ) : instrument === "piano" ? (
              <PianoChordDiagram
                root={currentDisplayed.shapeRoot}
                quality={currentDisplayed.quality}
                bass={currentDisplayed.shapeBass}
                preferFlats={preferFlats}
              />
            ) : fretboardViewMode === "neck" ? (
              <FullNeckDiagram
                instrument={instrument}
                root={currentDisplayed.shapeRoot}
                quality={currentDisplayed.quality}
                capoFret={jamParams.capo_fret}
                leftHanded={leftHanded}
                preferFlats={preferFlats}
              />
            ) : activeVoicing ? (
              <FrettedChordBox
                instrument={instrument}
                voicing={activeVoicing}
                root={currentDisplayed.shapeRoot}
                leftHanded={leftHanded}
                preferFlats={preferFlats}
              />
            ) : null}
          </div>

          {/* Song Chord Summary Palette */}
          {uniqueSongChords.length > 0 && (
            <div className="mt-3 pt-3 border-t border-zinc-800/80 flex items-center gap-1.5 flex-wrap chrome-ui">
              <span className="text-[11px] text-zinc-400 mr-1">
                Song Chords:
              </span>
              {uniqueSongChords.map(({ event, label }) => {
                const selected = currentDisplayed?.shapeLabel === label;
                return (
                  <button
                    key={label}
                    type="button"
                    onClick={() => {
                      setInspectedChordId(event.id);
                      void seekTo(event.start_sec + 0.01);
                    }}
                    className={`rounded-lg px-2.5 py-1 text-xs font-semibold transition ${
                      selected
                        ? "bg-emerald-500 text-zinc-950"
                        : "bg-zinc-950 hover:bg-zinc-800 text-zinc-200 border border-zinc-800"
                    }`}
                  >
                    {label}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function FrettedChordBox({
  instrument,
  voicing,
  root,
  leftHanded,
  preferFlats,
}: {
  instrument: Exclude<InstrumentKind, "piano">;
  voicing: FrettedVoicing;
  root: number;
  leftHanded: boolean;
  preferFlats: boolean;
}) {
  const tuning = INSTRUMENT_TUNINGS[instrument];
  const nStrings = tuning.strings.length;
  const fretsShown = 5;

  const indices = Array.from({ length: nStrings }, (_, i) =>
    leftHanded ? nStrings - 1 - i : i
  );

  const width = 300;
  const height = 205;
  const padLeft = 48;
  const padRight = 32;
  const padTop = 34;
  const padBottom = 30;
  const gridW = width - padLeft - padRight;
  const gridH = height - padTop - padBottom;
  const strStep = gridW / Math.max(1, nStrings - 1);
  const fretStep = gridH / fretsShown;

  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      className="w-full max-w-[340px] h-auto select-none"
      role="img"
      aria-label={`Chord diagram: ${voicing.label}`}
    >
      {/* Nut or base fret label */}
      {voicing.baseFret === 1 ? (
        <line
          x1={padLeft}
          y1={padTop}
          x2={padLeft + gridW}
          y2={padTop}
          stroke="#e4e4e7"
          strokeWidth={5}
          strokeLinecap="round"
        />
      ) : (
        <text
          x={padLeft - 12}
          y={padTop + fretStep * 0.65}
          textAnchor="end"
          fill="#34d399"
          fontSize="12"
          fontWeight="700"
          fontFamily="ui-monospace, monospace"
        >
          {voicing.baseFret}fr
        </text>
      )}

      {/* Horizontal frets */}
      {Array.from({ length: fretsShown + 1 }, (_, f) => (
        <line
          key={f}
          x1={padLeft}
          y1={padTop + f * fretStep}
          x2={padLeft + gridW}
          y2={padTop + f * fretStep}
          stroke="#3f3f46"
          strokeWidth={f === 0 && voicing.baseFret > 1 ? 2 : 1.3}
        />
      ))}

      {/* Vertical strings & finger dots */}
      {indices.map((strIdx, visualCol) => {
        const x = padLeft + visualCol * strStep;
        const fret = voicing.frets[strIdx];
        const openPc = tuning.pitchClasses[strIdx];
        const soundedPc = fret >= 0 ? mod12(openPc + fret) : -1;
        const isRoot = soundedPc === mod12(root);

        return (
          <g key={strIdx}>
            <line
              x1={x}
              y1={padTop}
              x2={x}
              y2={padTop + gridH}
              stroke="#71717a"
              strokeWidth={1.2 + (nStrings - 1 - strIdx) * 0.25}
            />

            {/* Muted X or Open O above nut */}
            {fret === -1 && (
              <text
                x={x}
                y={padTop - 10}
                textAnchor="middle"
                fill="#ef4444"
                fontSize="13"
                fontWeight="700"
              >
                ×
              </text>
            )}
            {fret === 0 && (
              <circle
                cx={x}
                cy={padTop - 14}
                r={5.5}
                fill="none"
                stroke={isRoot ? "#10b981" : "#a1a1aa"}
                strokeWidth={2}
              />
            )}

            {/* Fretted note dot */}
            {fret > 0 && (
              <g>
                <circle
                  cx={x}
                  cy={
                    padTop +
                    (fret - voicing.baseFret + 0.5) * fretStep
                  }
                  r={10.5}
                  fill={isRoot ? "#10b981" : "#06b6d4"}
                />
                <text
                  x={x}
                  y={
                    padTop +
                    (fret - voicing.baseFret + 0.5) * fretStep +
                    3.8
                  }
                  textAnchor="middle"
                  fill="#09090b"
                  fontSize="10"
                  fontWeight="800"
                >
                  {noteName(soundedPc, preferFlats)}
                </text>
              </g>
            )}

            {/* String tuning label at bottom */}
            <text
              x={x}
              y={height - 8}
              textAnchor="middle"
              fill="#a1a1aa"
              fontSize="11"
              fontFamily="ui-monospace, monospace"
            >
              {tuning.strings[strIdx]}
            </text>
          </g>
        );
      })}
    </svg>
  );
}

function FullNeckDiagram({
  instrument,
  root,
  quality,
  capoFret,
  leftHanded,
  preferFlats,
}: {
  instrument: Exclude<InstrumentKind, "piano">;
  root: number;
  quality: ChordQuality;
  capoFret: number;
  leftHanded: boolean;
  preferFlats: boolean;
}) {
  const tuning = INSTRUMENT_TUNINGS[instrument];
  const nStrings = tuning.strings.length;
  const totalFrets = 12;
  const intervals = chordIntervals(quality);
  const allowed = new Set(intervals.map((i) => mod12(root + i)));

  const width = 640;
  const height = 185;
  const padX = 36;
  const padY = 26;
  const neckW = width - padX * 2;
  const neckH = height - padY * 2;
  const fretW = neckW / totalFrets;
  const strH = neckH / Math.max(1, nStrings - 1);

  const fretX = (f: number) =>
    leftHanded ? width - padX - f * fretW : padX + f * fretW;

  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      className="w-full h-auto select-none"
      role="img"
      aria-label="12-fret chord tone neck map"
    >
      <rect
        x={padX}
        y={padY - 6}
        width={neckW}
        height={neckH + 12}
        rx={6}
        fill="#141419"
      />

      {/* Fret wires & markers */}
      {Array.from({ length: totalFrets + 1 }, (_, f) => {
        const x = fretX(f);
        return (
          <g key={f}>
            <line
              x1={x}
              y1={padY - 4}
              x2={x}
              y2={padY + neckH + 4}
              stroke={f === 0 ? "#e4e4e7" : "#3f3f46"}
              strokeWidth={f === 0 ? 4 : 1.5}
            />
            {f > 0 && (
              <text
                x={(fretX(f - 1) + x) / 2}
                y={height - 4}
                textAnchor="middle"
                fill={[3, 5, 7, 9, 12].includes(f) ? "#a1a1aa" : "#52525b"}
                fontSize="10"
                fontFamily="ui-monospace, monospace"
              >
                {f}
              </text>
            )}
          </g>
        );
      })}

      {/* Virtual Capo Clamp Indicator */}
      {capoFret > 0 && capoFret <= totalFrets && (
        <rect
          x={Math.min(fretX(capoFret - 1), fretX(capoFret)) + fretW * 0.3}
          y={padY - 8}
          width={fretW * 0.4}
          height={neckH + 16}
          rx={4}
          fill="rgba(245, 158, 11, 0.35)"
          stroke="#f59e0b"
        />
      )}

      {/* Strings + Chord Tone Dots (top = highest string like standard guitar tab/neck view) */}
      {Array.from({ length: nStrings }, (_, row) => {
        const strIdx = nStrings - 1 - row;
        const y = padY + row * strH;
        const openPc = tuning.pitchClasses[strIdx];

        return (
          <g key={strIdx}>
            <line
              x1={padX}
              y1={y}
              x2={padX + neckW}
              y2={y}
              stroke="#71717a"
              strokeWidth={1.1 + row * 0.22}
            />
            {Array.from({ length: totalFrets + 1 }, (_, f) => {
              const pc = mod12(openPc + f);
              if (!allowed.has(pc)) return null;
              const isRoot = pc === mod12(root);
              const cx =
                f === 0
                  ? leftHanded
                    ? width - padX + 14
                    : padX - 14
                  : (fretX(f - 1) + fretX(f)) / 2;
              return (
                <g key={f}>
                  <circle
                    cx={cx}
                    cy={y}
                    r={8.5}
                    fill={isRoot ? "#10b981" : "#27272a"}
                    stroke={isRoot ? "#34d399" : "#06b6d4"}
                    strokeWidth={1.5}
                  />
                  <text
                    x={cx}
                    y={y + 3.2}
                    textAnchor="middle"
                    fill={isRoot ? "#09090b" : "#e4e4e7"}
                    fontSize="9"
                    fontWeight="700"
                  >
                    {noteName(pc, preferFlats)}
                  </text>
                </g>
              );
            })}
          </g>
        );
      })}
    </svg>
  );
}

function PianoChordDiagram({
  root,
  quality,
  bass,
  preferFlats,
}: {
  root: number;
  quality: ChordQuality;
  bass: number | null;
  preferFlats: boolean;
}) {
  const activeKeys = getPianoChordKeys(root, quality, bass);
  const activeMap = new Map(activeKeys.map((k) => [k.keyIndex, k]));

  const whiteSemis = [0, 2, 4, 5, 7, 9, 11];
  const blackOffsets: { semi: number; xOffset: number }[] = [
    { semi: 1, xOffset: 0.68 },
    { semi: 3, xOffset: 1.68 },
    { semi: 6, xOffset: 3.68 },
    { semi: 8, xOffset: 4.68 },
    { semi: 10, xOffset: 5.68 },
  ];

  const keyW = 34;
  const whiteH = 155;
  const blackW = 21;
  const blackH = 96;
  const totalWhites = 14;
  const svgW = totalWhites * keyW + 8;

  return (
    <svg
      viewBox={`0 0 ${svgW} ${whiteH + 16}`}
      className="w-full max-w-[520px] h-auto select-none"
      role="img"
      aria-label="Piano chord keys"
    >
      {/* White keys across 2 octaves */}
      {[0, 1].flatMap((oct) =>
        whiteSemis.map((semi, idx) => {
          const kIdx = oct * 12 + semi;
          const x = 4 + (oct * 7 + idx) * keyW;
          const hit = activeMap.get(kIdx);
          const fill = hit
            ? hit.isRoot
              ? "#10b981"
              : hit.isBass
              ? "#f59e0b"
              : "#22d3ee"
            : "#f4f4f5";
          return (
            <g key={kIdx}>
              <rect
                x={x}
                y={4}
                width={keyW - 2}
                height={whiteH}
                rx={4}
                fill={fill}
                stroke="#18181b"
                strokeWidth={1.5}
              />
              {hit && (
                <text
                  x={x + (keyW - 2) / 2}
                  y={whiteH - 12}
                  textAnchor="middle"
                  fill="#09090b"
                  fontSize="11"
                  fontWeight="800"
                >
                  {noteName(semi, preferFlats)}
                </text>
              )}
            </g>
          );
        })
      )}

      {/* Black keys across 2 octaves */}
      {[0, 1].flatMap((oct) =>
        blackOffsets.map(({ semi, xOffset }) => {
          const kIdx = oct * 12 + semi;
          const x = 4 + (oct * 7 + xOffset) * keyW;
          const hit = activeMap.get(kIdx);
          const fill = hit
            ? hit.isRoot
              ? "#10b981"
              : hit.isBass
              ? "#f59e0b"
              : "#06b6d4"
            : "#18181b";
          return (
            <g key={kIdx}>
              <rect
                x={x}
                y={4}
                width={blackW}
                height={blackH}
                rx={3}
                fill={fill}
                stroke="#09090b"
                strokeWidth={1.5}
              />
              {hit && (
                <text
                  x={x + blackW / 2}
                  y={blackH - 10}
                  textAnchor="middle"
                  fill="#09090b"
                  fontSize="9"
                  fontWeight="800"
                >
                  {noteName(semi, preferFlats)}
                </text>
              )}
            </g>
          );
        })
      )}
    </svg>
  );
}
