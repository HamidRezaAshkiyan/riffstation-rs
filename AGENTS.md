# AGENTS.md — Riffstation-rs

## Overview

**Riffstation-rs** (`v1.0.0`) is a native cross-platform (**macOS & Windows**) guitar practice, chord recognition, audio slow-downer/isolator, and custom backing-track builder achieving **1:1 feature parity with Riffstation Pro 1.6**. It pairs a pure-Rust MIR & real-time audio DSP backend (`cpal`, `symphonia`, `rustfft`, `hound`) with a Tauri v2 + React 19 + TypeScript + Tailwind CSS 4 studio UI.

## Tech Stack & Requirements

- **Backend (`src-tauri/`, Rust edition 2021)**: Tauri `2` (`image-png`), `tauri-plugin-dialog`, `tauri-plugin-opener`, `cpal 0.15`, `symphonia 0.5` (`all` codecs/containers), `rustfft 6.2`, `hound 3.5`, `crossbeam-channel 0.5`, `parking_lot 0.12`, `serde` / `serde_json`, `chrono`, `anyhow`, `thiserror`.
- **Frontend (`src/`)**: React `19.1`, TypeScript `5.8`, Vite `6.3` (`port: 1420`), Tailwind CSS `4.1` (`@tailwindcss/vite`), Zustand `5`, `lucide-react`.
- **Scripts (`scripts/`)**: Paired macOS Bash (`.sh`) and Windows PowerShell 7 (`.ps1` with `#Requires -Version 7.0`) scripts (`dev`, `build-release`, `install`).
- **Browser / WebView Support Policy**: Targets modern Tauri WebViews (`WKWebView` on macOS `>=11.0`, Chromium `WebView2` on Windows 10/11) and evergreen browsers for `docs/index.html`; uses native `<dialog>`, `<input type="range">`, and accessible `[role="tablist"]` patterns with lightweight progressive-enhancement fallbacks (`<= 20` lines, zero external polyfill dependencies).

## Repository Structure

```text
riffstation-rs/
├── index.html / package.json / vite.config.ts / tsconfig.json
├── docs/                              # GitHub Pages static showcase & interactive preview
├── scripts/                           # Cross-platform .sh & PowerShell 7 .ps1 scripts
│   ├── dev.{sh,ps1}
│   ├── build-release.{sh,ps1}
│   └── install.{sh,ps1}
├── src/                               # React 19 + TypeScript + Tailwind 4 Studio UI
│   ├── App.tsx                        # Main studio shell, drag-drop, shortcuts, workspace tabs
│   ├── types/riff.ts                  # TypeScript interfaces mirroring Rust models
│   ├── lib/                           # tauri.ts IPC wrapper, musicTheory.ts, chordVoicings.ts
│   ├── store/useRiffStore.ts          # Zustand global state & actions
│   └── components/                    # TopTransportBar, WaveformTimeline, ChordViewerPanel,
│                                      # JamMasterPanel, RiffBuilderPanel, StudioSlider, Modals
└── src-tauri/
    ├── Cargo.toml / tauri.conf.json
    └── src/
        ├── lib.rs / main.rs           # Tauri v2 setup, 30Hz telemetry emitter & DSP unit tests
        ├── models.rs                  # Shared serde data structures
        ├── commands.rs                # 18 typed #[tauri::command] handlers
        ├── storage.rs                 # .rfs JSON session persistence & recent library
        ├── audio/
        │   ├── decoder.rs             # Symphonia + FFmpeg fallback + Demo Song synthesizer
        │   └── engine.rs              # Lock-free crossbeam DSP worker + cpal output thread
        ├── analysis/
        │   ├── tuning.rs              # Sub-bin A4=440Hz concert pitch offset estimator
        │   ├── beats.rs               # Spectral-flux onset, tempogram BPM & downbeat detector
        │   └── chords.rs              # Harmonic+bass chromagrams, Viterbi HMM & Key finder
        └── dsp/
            ├── stretcher.rs           # Stereo phase-locked WSOLA time-stretcher & Hermite pitch
            ├── isolate.rs             # 2048-pt 4x COLA STFT stereo-azimuth & bandpass separator
            ├── metronome.rs           # Sample-accurate beat/downbeat click & Count-In synth
            ├── riff_builder.rs        # 12ms equal-power crossfaded custom slice assembler
            └── export.rs              # Offline 16/24-bit PCM WAV renderer
```

## Development & Verification Commands

```bash
# Type-check & build frontend bundle
npm run build

# Run Rust MIR & DSP unit/integration tests
cd src-tauri && cargo test

# Launch in development mode
npm run tauri:dev

# Build native release bundles (.dmg/.app on macOS, .exe/.msi on Windows)
npm run tauri:build
```

## Conventions & Gotchas

- **Audio Thread Isolation**: `cpal::Stream` is `!Send` on macOS/Windows; keep it strictly owned inside `riffstation-cpal-host` (`src-tauri/src/audio/engine.rs`) fed via bounded `crossbeam_channel` chunks from `riffstation-dsp-worker`.
- **IPC Contract Sync**: Any changes to `src-tauri/src/models.rs` or `commands.rs` must stay synchronized with `src/types/riff.ts` and `src/lib/tauri.ts`.
- **Capo vs Pitch Math**: `pitch_semitones` shifts the sounding concert pitch (`concert = raw + pitch_semitones`), whereas `capo_fret` shifts displayed chord shapes *down* (`shape = concert - capo_fret`) so `shape + capo_fret == concert`.
