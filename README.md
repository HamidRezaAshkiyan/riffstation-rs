# Riffstation-rs

**Modern cross-platform guitar practice, chord recognition, and audio isolation studio for macOS & Windows — 1:1 feature parity with Riffstation Pro 1.6.**

Built with **Rust** (`cpal` CoreAudio/WASAPI real-time audio, `symphonia` multi-codec decoder, `rustfft` MIR & STFT spatial DSP, `hound` WAV renderer), **Tauri v2**, and **React 19 + TypeScript + Tailwind CSS 4**.

- **Website & Live Preview**: [hamidrezaashkiyan.github.io/riffstation-rs](https://hamidrezaashkiyan.github.io/riffstation-rs/)
- **Latest Installers (macOS `.dmg` & Windows `-setup.exe` / `.msi`)**: [GitHub Releases](https://github.com/HamidRezaAshkiyan/riffstation-rs/releases/latest)

---

## Quick Install

### macOS (Apple Silicon & Intel)
```bash
curl -fsSL https://raw.githubusercontent.com/HamidRezaAshkiyan/riffstation-rs/main/scripts/install.sh | bash
```

### Windows (PowerShell 7+)
```powershell
irm https://raw.githubusercontent.com/HamidRezaAshkiyan/riffstation-rs/main/scripts/install.ps1 | iex
```

---

## 1:1 Riffstation Pro 1.6 Feature Set

### 1. Automatic Chord Recognition & Chord Viewer
- **Beat-Synchronous Chord Detection**: Tuning-compensated 12-bin harmonic + bass-register chromagrams decoded via a **Viterbi Hidden Markov Model (HMM)** across Major, Minor, Dominant 7th (`7`), Major 7th (`maj7`), Minor 7th (`m7`), Power (`5`), `sus2`, `sus4`, `dim`, `aug`, slash-bass inversions, and `N.C.`.
- **Automatic Key & Concert Tuning Estimation**: Krumhansl-Schmuckler key detection (`Am`, `C`, etc.) and sub-bin parabolic `A4 = 440 Hz` cent offset detection.
- **Multi-Instrument Chord Diagrams & Full Fretboard**: Interactive SVG chord boxes (with multiple voicings) and 12-fret neck maps for **Guitar**, **Ukulele**, **Mandolin**, **Bass**, plus a 2-octave **Piano** view, Left-Handed flip, and `♯`/`♭` enharmonic toggle.
- **Virtual Capo (`Frets 0–11` + Auto-Suggest)**: Recalculates displayed chord shapes relative to any capo fret while keeping concert audio untouched—plus **Auto Capo** to find the fret with maximum open-position chords.
- **Manual Chord Editing & Complexity Filter**: Click/right-click any chord block on the scrolling Chord Highway to edit root, quality, or slash bass, or filter between *Basic Maj/Min*, *Maj/Min + 7ths*, and *Full Extended*.

### 2. Jam Master Real-Time Audio DSP
- **Tempo Slow-Downer (`25% – 200%`) + Speed Trainer**: Stereo phase-locked WSOLA time-stretching slows down fast solos or speeds up practice with zero pitch shift, paired with an automatic **Loop Speed Trainer** (`+step%` every $N$ loops).
- **Key Shift & Fine Tune**: Independent transposition (`-12` to `+12` semitones) and micro-pitch **Fine Tune** (`-100` to `+100` cents + 1-click `Match A=440Hz`), dynamically updating all chord charts in real time.
- **Guitar Isolate & Mute (Spatial-Spectral STFT)**: 2048-point 4× overlap-add STFT processor targeting any slice of the stereo pan field (`-100L .. Center .. +100R`) with adjustable **Field Width**, **Separation Depth**, and **Low Cut (HPF) / High Cut (LPF)** frequency bounds—visualized on an interactive **180° Live Stereo Azimuth Radar**.
- **Beat-Locked Metronome & Seamless `A–B` Loops**: Sample-accurate beat/downbeat click track (`1×` quarter or `2×` eighth notes) with optional **1-Bar Count-In**, beat-snapped `A–B` loop handles, `1B/2B/4B/8B` quick loops, bar-shifter, and Saved Loop Slots `#1–#4`.

### 3. Riff Builder, `.rfs` Sessions & Studio WAV Export
- **Riff Builder**: Slice any bars or loops from a song, arrange custom jam tracks with repeat counters (`×1..×16`) and per-slice semitone transposition, and audition seamlessly with `12ms` equal-power crossfades.
- **Project Sessions & Offline WAV Export**: Save/load `.rfs` session files and export processed **Full Song**, **Active Loop**, or **Riff Builder Arrangement** to **16-bit or 24-bit PCM `.wav`**.

---

## Keyboard Shortcuts

| Key | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `L` | Toggle `A–B` Beat-Snapped Loop |
| `[` / `]` | Set Loop Start (`A`) / Loop End (`B`) at Playhead |
| `Shift + Drag` | Draw new Beat-Snapped Loop on Waveform |
| `M` | Toggle Beat-Locked Metronome |
| `I` | Cycle Guitar Isolate → Mute → Bypass |
| `←` / `→` | Seek `-2s` / `+2s` |
| `↑` / `↓` | Tempo `+5%` / `-5%` |
| `1` – `4` | Recall Saved Riff Loop Slot `#1` – `#4` |
| `?` | Open Keyboard Shortcuts Reference |

---

## Development

```bash
# Install frontend dependencies
npm install

# Run frontend typecheck + production Vite bundle
npm run build

# Run Rust MIR & DSP unit tests
cargo test --workspace

# Launch desktop studio in dev mode
./scripts/dev.sh          # macOS / Linux
pwsh ./scripts/dev.ps1    # Windows (PowerShell 7+)

# Build native installers (.dmg/.app on macOS, .exe/.msi on Windows)
./scripts/build-release.sh
pwsh ./scripts/build-release.ps1
```

Build output: `npm run tauri build -- --bundles app` produces `target/release/bundle/macos/Riffstation-rs.app` (workspace `target/` at the repo root).

## Agents and command line

An MCP server (`riffstation-mcp`), a command line tool (`riffstation`) and ready-made agent skills are documented in [agent/README.md](agent/README.md).

---

## License

MIT © [HamidReza Ashkiyan](https://github.com/HamidRezaAshkiyan)
