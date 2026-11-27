import type {
  ChordEvent,
  ChordFilterMode,
  ChordQuality,
  SongKey,
} from "../types/riff";

export const NOTE_SHARPS = [
  "C",
  "C#",
  "D",
  "D#",
  "E",
  "F",
  "F#",
  "G",
  "G#",
  "A",
  "A#",
  "B",
] as const;

export const NOTE_FLATS = [
  "C",
  "Db",
  "D",
  "Eb",
  "E",
  "F",
  "Gb",
  "G",
  "Ab",
  "A",
  "Bb",
  "B",
] as const;

export const ALL_QUALITIES: { value: ChordQuality; label: string; suffix: string }[] = [
  { value: "maj", label: "Major", suffix: "" },
  { value: "min", label: "Minor", suffix: "m" },
  { value: "dom7", label: "Dominant 7th", suffix: "7" },
  { value: "maj7", label: "Major 7th", suffix: "maj7" },
  { value: "min7", label: "Minor 7th", suffix: "m7" },
  { value: "power5", label: "Power (5th)", suffix: "5" },
  { value: "sus2", label: "Suspended 2nd", suffix: "sus2" },
  { value: "sus4", label: "Suspended 4th", suffix: "sus4" },
  { value: "dim", label: "Diminished", suffix: "dim" },
  { value: "aug", label: "Augmented", suffix: "aug" },
  { value: "no_chord", label: "No Chord (N.C.)", suffix: "N.C." },
];

export function mod12(n: number): number {
  return ((Math.round(n) % 12) + 12) % 12;
}

export function noteName(pc: number, preferFlats: boolean): string {
  const idx = mod12(pc);
  return preferFlats ? NOTE_FLATS[idx] : NOTE_SHARPS[idx];
}

export function qualitySuffix(q: ChordQuality): string {
  switch (q) {
    case "maj":
      return "";
    case "min":
      return "m";
    case "dom7":
      return "7";
    case "maj7":
      return "maj7";
    case "min7":
      return "m7";
    case "power5":
      return "5";
    case "sus2":
      return "sus2";
    case "sus4":
      return "sus4";
    case "dim":
      return "dim";
    case "aug":
      return "aug";
    case "no_chord":
      return "N.C.";
  }
}

export function simplifyQuality(
  q: ChordQuality,
  filter: ChordFilterMode
): ChordQuality {
  if (filter === "full_extended") return q;
  if (filter === "standard7ths") {
    if (q === "sus2" || q === "sus4" || q === "aug") return "maj";
    if (q === "dim") return "min";
    return q;
  }
  // triads_only
  switch (q) {
    case "min":
    case "min7":
    case "dim":
      return "min";
    case "no_chord":
      return "no_chord";
    default:
      return "maj";
  }
}

export interface DisplayedChord {
  concertRoot: number;
  shapeRoot: number;
  quality: ChordQuality;
  shapeBass: number | null;
  shapeLabel: string;
  concertLabel: string;
}

/**
 * Riffstation Transposition & Virtual Capo Math:
 * - Pitch Shift (`pitchSemitones`) raises/lowers the sounding concert pitch.
 * - Virtual Capo at fret `capoFret` means the guitarist clamps fret `capoFret`,
 *   so to sound `concertRoot`, they play the open chord shape `concertRoot - capoFret`!
 */
export function resolveDisplayedChord(
  chord: Pick<ChordEvent, "root" | "quality" | "bass">,
  pitchSemitones: number,
  capoFret: number,
  filter: ChordFilterMode,
  preferFlats: boolean
): DisplayedChord {
  const q = simplifyQuality(chord.quality, filter);
  if (q === "no_chord") {
    return {
      concertRoot: 0,
      shapeRoot: 0,
      quality: "no_chord",
      shapeBass: null,
      shapeLabel: "N.C.",
      concertLabel: "N.C.",
    };
  }

  const concertRoot = mod12(chord.root + pitchSemitones);
  const shapeRoot = mod12(concertRoot - capoFret);
  const concertBass =
    chord.bass !== null ? mod12(chord.bass + pitchSemitones) : null;
  const shapeBass =
    concertBass !== null ? mod12(concertBass - capoFret) : null;

  const suf = qualitySuffix(q);
  const shapeBassStr =
    shapeBass !== null && shapeBass !== shapeRoot
      ? `/${noteName(shapeBass, preferFlats)}`
      : "";
  const concertBassStr =
    concertBass !== null && concertBass !== concertRoot
      ? `/${noteName(concertBass, preferFlats)}`
      : "";

  return {
    concertRoot,
    shapeRoot,
    quality: q,
    shapeBass,
    shapeLabel: `${noteName(shapeRoot, preferFlats)}${suf}${shapeBassStr}`,
    concertLabel: `${noteName(concertRoot, preferFlats)}${suf}${concertBassStr}`,
  };
}

export function formatSongKey(
  key: SongKey,
  pitchSemitones: number,
  capoFret: number,
  preferFlats: boolean
): { concertKey: string; capoKey: string } {
  const cRoot = mod12(key.root + pitchSemitones);
  const sRoot = mod12(cRoot - capoFret);
  const modeSuffix = key.is_minor ? "m" : "";
  return {
    concertKey: `${noteName(cRoot, preferFlats)}${modeSuffix}`,
    capoKey: `${noteName(sRoot, preferFlats)}${modeSuffix}`,
  };
}

const EASY_OPEN_SHAPES = new Set([
  "0:maj", // C
  "2:maj", // D
  "2:min", // Dm
  "2:dom7", // D7
  "4:maj", // E
  "4:min", // Em
  "4:dom7", // E7
  "7:maj", // G
  "7:dom7", // G7
  "9:maj", // A
  "9:min", // Am
  "9:dom7", // A7
  "9:min7", // Am7
  "4:min7", // Em7
  "0:maj7", // Cmaj7
]);

/**
 * Scores Capo frets 0..11 by duration-weighted open-chord playability on Guitar.
 */
export function suggestBestCapo(
  chords: ChordEvent[],
  pitchSemitones: number
): { bestFret: number; openRatio: number } {
  if (chords.length === 0) return { bestFret: 0, openRatio: 1 };

  let bestFret = 0;
  let bestScore = -1;
  let totalDur = 0;

  for (const c of chords) {
    if (c.quality !== "no_chord") {
      totalDur += Math.max(0.05, c.end_sec - c.start_sec);
    }
  }
  if (totalDur <= 0) return { bestFret: 0, openRatio: 1 };

  for (let fret = 0; fret <= 11; fret++) {
    let openDur = 0;
    for (const c of chords) {
      if (c.quality === "no_chord") continue;
      const dur = Math.max(0.05, c.end_sec - c.start_sec);
      const shapeRoot = mod12(c.root + pitchSemitones - fret);
      const triadic = simplifyQuality(c.quality, "standard7ths");
      if (
        EASY_OPEN_SHAPES.has(`${shapeRoot}:${triadic}`) ||
        EASY_OPEN_SHAPES.has(`${shapeRoot}:${simplifyQuality(c.quality, "triads_only")}`)
      ) {
        openDur += dur;
      }
    }
    // Slight preference for lower capo frets when tied
    const score = openDur / totalDur - fret * 0.008;
    if (score > bestScore) {
      bestScore = score;
      bestFret = fret;
    }
  }

  return {
    bestFret,
    openRatio: Math.max(0, Math.min(1, bestScore + bestFret * 0.008)),
  };
}

export function formatTimecode(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "0:00.0";
  const mins = Math.floor(sec / 60);
  const rem = sec - mins * 60;
  const whole = Math.floor(rem);
  const tenths = Math.floor((rem - whole) * 10);
  return `${mins}:${whole.toString().padStart(2, "0")}.${tenths}`;
}
