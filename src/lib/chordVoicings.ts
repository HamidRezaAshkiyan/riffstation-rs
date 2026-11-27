import type { ChordQuality, InstrumentKind } from "../types/riff";
import { mod12 } from "./musicTheory";

export interface FrettedVoicing {
  label: string;
  /** Per string (low-to-high): -1 = muted (X), 0 = open (O), >=1 = fret number */
  frets: number[];
  /** Optional finger numbers (0 = none/open, 1=index, 2=middle, 3=ring, 4=pinky) */
  fingers?: number[];
  baseFret: number;
}

export const INSTRUMENT_TUNINGS: Record<
  Exclude<InstrumentKind, "piano">,
  { name: string; strings: string[]; pitchClasses: number[] }
> = {
  guitar: {
    name: "Guitar (Standard EADGBE)",
    strings: ["E", "A", "D", "G", "B", "E"],
    pitchClasses: [4, 9, 2, 7, 11, 4],
  },
  ukulele: {
    name: "Ukulele (GCEA)",
    strings: ["G", "C", "E", "A"],
    pitchClasses: [7, 0, 4, 9],
  },
  mandolin: {
    name: "Mandolin (GDAE)",
    strings: ["G", "D", "A", "E"],
    pitchClasses: [7, 2, 9, 4],
  },
  bass: {
    name: "4-String Bass (EADG)",
    strings: ["E", "A", "D", "G"],
    pitchClasses: [4, 9, 2, 7],
  },
};

export function chordIntervals(quality: ChordQuality): number[] {
  switch (quality) {
    case "maj":
      return [0, 4, 7];
    case "min":
      return [0, 3, 7];
    case "dom7":
      return [0, 4, 7, 10];
    case "maj7":
      return [0, 4, 7, 11];
    case "min7":
      return [0, 3, 7, 10];
    case "power5":
      return [0, 7];
    case "sus2":
      return [0, 2, 7];
    case "sus4":
      return [0, 5, 7];
    case "dim":
      return [0, 3, 6];
    case "aug":
      return [0, 4, 8];
    case "no_chord":
      return [];
  }
}

/** Curated iconic open guitar chord shapes (root:quality -> frets low-E to high-E) */
const OPEN_GUITAR_SHAPES: Record<string, { frets: number[]; fingers: number[] }> = {
  "0:maj": { frets: [-1, 3, 2, 0, 1, 0], fingers: [0, 3, 2, 0, 1, 0] }, // C
  "0:maj7": { frets: [-1, 3, 2, 0, 0, 0], fingers: [0, 3, 2, 0, 0, 0] }, // Cmaj7
  "0:dom7": { frets: [-1, 3, 2, 3, 1, 0], fingers: [0, 3, 2, 4, 1, 0] }, // C7
  "2:maj": { frets: [-1, -1, 0, 2, 3, 2], fingers: [0, 0, 0, 1, 3, 2] }, // D
  "2:min": { frets: [-1, -1, 0, 2, 3, 1], fingers: [0, 0, 0, 2, 3, 1] }, // Dm
  "2:dom7": { frets: [-1, -1, 0, 2, 1, 2], fingers: [0, 0, 0, 2, 1, 3] }, // D7
  "2:maj7": { frets: [-1, -1, 0, 2, 2, 2], fingers: [0, 0, 0, 1, 1, 1] }, // Dmaj7
  "2:min7": { frets: [-1, -1, 0, 2, 1, 1], fingers: [0, 0, 0, 2, 1, 1] }, // Dm7
  "2:sus2": { frets: [-1, -1, 0, 2, 3, 0], fingers: [0, 0, 0, 1, 3, 0] }, // Dsus2
  "2:sus4": { frets: [-1, -1, 0, 2, 3, 3], fingers: [0, 0, 0, 1, 3, 4] }, // Dsus4
  "4:maj": { frets: [0, 2, 2, 1, 0, 0], fingers: [0, 2, 3, 1, 0, 0] }, // E
  "4:min": { frets: [0, 2, 2, 0, 0, 0], fingers: [0, 2, 3, 0, 0, 0] }, // Em
  "4:dom7": { frets: [0, 2, 0, 1, 0, 0], fingers: [0, 2, 0, 1, 0, 0] }, // E7
  "4:maj7": { frets: [0, 2, 1, 1, 0, 0], fingers: [0, 3, 1, 2, 0, 0] }, // Emaj7
  "4:min7": { frets: [0, 2, 0, 0, 0, 0], fingers: [0, 2, 0, 0, 0, 0] }, // Em7
  "4:sus4": { frets: [0, 2, 2, 2, 0, 0], fingers: [0, 2, 3, 4, 0, 0] }, // Esus4
  "5:maj7": { frets: [-1, -1, 3, 2, 1, 0], fingers: [0, 0, 3, 2, 1, 0] }, // Fmaj7
  "7:maj": { frets: [3, 2, 0, 0, 0, 3], fingers: [2, 1, 0, 0, 0, 3] }, // G
  "7:dom7": { frets: [3, 2, 0, 0, 0, 1], fingers: [3, 2, 0, 0, 0, 1] }, // G7
  "7:maj7": { frets: [3, 2, 0, 0, 0, 2], fingers: [3, 2, 0, 0, 0, 1] }, // Gmaj7
  "9:maj": { frets: [-1, 0, 2, 2, 2, 0], fingers: [0, 0, 1, 2, 3, 0] }, // A
  "9:min": { frets: [-1, 0, 2, 2, 1, 0], fingers: [0, 0, 2, 3, 1, 0] }, // Am
  "9:dom7": { frets: [-1, 0, 2, 0, 2, 0], fingers: [0, 0, 2, 0, 3, 0] }, // A7
  "9:maj7": { frets: [-1, 0, 2, 1, 2, 0], fingers: [0, 0, 2, 1, 3, 0] }, // Amaj7
  "9:min7": { frets: [-1, 0, 2, 0, 1, 0], fingers: [0, 0, 2, 0, 1, 0] }, // Am7
  "9:sus2": { frets: [-1, 0, 2, 2, 0, 0], fingers: [0, 0, 2, 3, 0, 0] }, // Asus2
  "9:sus4": { frets: [-1, 0, 2, 2, 3, 0], fingers: [0, 0, 1, 2, 4, 0] }, // Asus4
  "11:dom7": { frets: [-1, 2, 1, 2, 0, 2], fingers: [0, 2, 1, 3, 0, 4] }, // B7
};

function computeBaseFret(frets: number[]): number {
  const active = frets.filter((f) => f > 0);
  if (active.length === 0) return 1;
  const maxF = Math.max(...active);
  const minF = Math.min(...active);
  return maxF <= 4 ? 1 : minF;
}

/**
 * Generates authentic movable E-shape (6th-string root) & A-shape (5th-string root) guitar voicings
 * for every root & quality, combined with curated Open Position voicings when available!
 */
export function getGuitarVoicings(
  root: number,
  quality: ChordQuality
): FrettedVoicing[] {
  if (quality === "no_chord") return [];
  const r = mod12(root);
  const list: FrettedVoicing[] = [];

  const openKey = `${r}:${quality}`;
  if (OPEN_GUITAR_SHAPES[openKey]) {
    const o = OPEN_GUITAR_SHAPES[openKey];
    list.push({
      label: "Open Position",
      frets: o.frets,
      fingers: o.fingers,
      baseFret: computeBaseFret(o.frets),
    });
  }

  // 6th-string root (E-shape barre)
  const eFret = mod12(r - 4); // 0..11
  const eRootFret = eFret === 0 ? 12 : eFret;
  const eRel: Record<Exclude<ChordQuality, "no_chord">, number[]> = {
    maj: [0, 2, 2, 1, 0, 0],
    min: [0, 2, 2, 0, 0, 0],
    dom7: [0, 2, 0, 1, 0, 0],
    maj7: [0, -1, 1, 1, 0, -1],
    min7: [0, 2, 0, 0, 0, 0],
    power5: [0, 2, 2, -1, -1, -1],
    sus2: [0, 2, 4, 4, 0, 0],
    sus4: [0, 2, 2, 2, 0, 0],
    dim: [0, -1, 2, 0, -1, -1], // adjusted below
    aug: [0, -1, 2, 1, 1, -1],
  };

  const eOffsets =
    quality === "dim"
      ? [0, 1, 2, 0, -1, -1]
      : eRel[quality];
  const eShape = eOffsets.map((off) => (off < 0 ? -1 : eRootFret + off));
  if (
    !list.some((v) => v.frets.join(",") === eShape.join(",")) &&
    Math.max(...eShape) <= 15
  ) {
    list.push({
      label: `6th-String Barre (Fret ${eRootFret})`,
      frets: eShape,
      baseFret: computeBaseFret(eShape),
    });
  }

  // 5th-string root (A-shape barre)
  const aFret = mod12(r - 9);
  const aRootFret = aFret === 0 ? 12 : aFret;
  const aRel: Record<Exclude<ChordQuality, "no_chord">, number[]> = {
    maj: [-1, 0, 2, 2, 2, 0],
    min: [-1, 0, 2, 2, 1, 0],
    dom7: [-1, 0, 2, 0, 2, 0],
    maj7: [-1, 0, 2, 1, 2, 0],
    min7: [-1, 0, 2, 0, 1, 0],
    power5: [-1, 0, 2, 2, -1, -1],
    sus2: [-1, 0, 2, 2, 0, 0],
    sus4: [-1, 0, 2, 2, 3, 0],
    dim: [-1, 0, 1, 2, 1, -1],
    aug: [-1, 0, 3, 2, 2, -1],
  };
  const aShape = aRel[quality].map((off) => (off < 0 ? -1 : aRootFret + off));
  if (
    !list.some((v) => v.frets.join(",") === aShape.join(",")) &&
    Math.max(...aShape) <= 15
  ) {
    list.push({
      label: `5th-String Barre (Fret ${aRootFret})`,
      frets: aShape,
      baseFret: computeBaseFret(aShape),
    });
  }

  // Compact upper-triad voicing (strings D-G-B-E)
  const triadVoicing = solveCompactFrettedVoicing(
    [2, 7, 11, 4],
    r,
    quality,
    0,
    5
  );
  const fourStr = [-1, -1, ...triadVoicing];
  if (!list.some((v) => v.frets.join(",") === fourStr.join(","))) {
    list.push({
      label: "Compact Triad / Upper Neck",
      frets: fourStr,
      baseFret: computeBaseFret(fourStr),
    });
  }

  return list;
}

function solveCompactFrettedVoicing(
  stringPitches: number[],
  root: number,
  quality: ChordQuality,
  minFret: number,
  maxSpan: number
): number[] {
  const intervals = chordIntervals(quality);
  const allowed = new Set(intervals.map((i) => mod12(root + i)));

  return stringPitches.map((openPc) => {
    for (let f = minFret; f <= minFret + maxSpan; f++) {
      if (allowed.has(mod12(openPc + f))) {
        return f;
      }
    }
    return -1;
  });
}

export function getInstrumentVoicings(
  instrument: Exclude<InstrumentKind, "piano">,
  root: number,
  quality: ChordQuality
): FrettedVoicing[] {
  if (quality === "no_chord") return [];
  if (instrument === "guitar") {
    return getGuitarVoicings(root, quality);
  }

  const tuning = INSTRUMENT_TUNINGS[instrument].pitchClasses;
  const r = mod12(root);

  if (instrument === "bass") {
    // Bass: Root on E or A string + 5th + octave/3rd/7th
    const eRoot = mod12(r - 4);
    const aRoot = mod12(r - 9);
    const third = quality === "min" || quality === "min7" || quality === "dim" ? 3 : 4;
    const v1 = [eRoot, eRoot + 2 > 12 ? -1 : -1, -1, -1];
    // Clean playable 3-note bass arpeggio shape
    const vE = [eRoot, eRoot + (third === 3 ? -2 : -1), eRoot + 2, -1].map((f) =>
      f < 0 ? -1 : f
    );
    const vA = [-1, aRoot, aRoot + 2, aRoot + 2];
    void v1;
    return [
      {
        label: "Root + Arpeggio (E-String)",
        frets: vE[1] >= 0 ? vE : [eRoot, aRoot, -1, -1],
        baseFret: computeBaseFret(vE[1] >= 0 ? vE : [eRoot, aRoot]),
      },
      {
        label: "Power / Octave (A-String)",
        frets: vA,
        baseFret: computeBaseFret(vA),
      },
    ];
  }

  // Ukulele & Mandolin: generate Open Position (0..4) + Mid-Neck (3..7) + Upper (5..9)
  const vOpen = solveCompactFrettedVoicing(tuning, r, quality, 0, 4);
  const vMid = solveCompactFrettedVoicing(tuning, r, quality, 2, 4);
  const vHigh = solveCompactFrettedVoicing(tuning, r, quality, 5, 4);

  const out: FrettedVoicing[] = [
    { label: "Position I (Open)", frets: vOpen, baseFret: computeBaseFret(vOpen) },
  ];
  if (vMid.join(",") !== vOpen.join(",")) {
    out.push({
      label: "Position II (Mid Neck)",
      frets: vMid,
      baseFret: computeBaseFret(vMid),
    });
  }
  if (vHigh.join(",") !== vMid.join(",")) {
    out.push({
      label: "Position III (Upper)",
      frets: vHigh,
      baseFret: computeBaseFret(vHigh),
    });
  }
  return out;
}

/** Returns MIDI-relative key indices (0..23 across two octaves C3..B4) highlighted on Piano */
export function getPianoChordKeys(
  root: number,
  quality: ChordQuality,
  bass: number | null
): { keyIndex: number; isRoot: boolean; isBass: boolean }[] {
  if (quality === "no_chord") return [];
  const r = mod12(root);
  const intervals = chordIntervals(quality);
  const keys: { keyIndex: number; isRoot: boolean; isBass: boolean }[] = [];

  if (bass !== null && mod12(bass) !== r) {
    keys.push({ keyIndex: mod12(bass), isRoot: false, isBass: true });
  }

  for (const iv of intervals) {
    const idx = r + iv;
    if (idx < 24) {
      keys.push({ keyIndex: idx, isRoot: iv === 0, isBass: false });
    } else {
      keys.push({ keyIndex: idx - 12, isRoot: iv === 0, isBass: false });
    }
  }
  return keys;
}
