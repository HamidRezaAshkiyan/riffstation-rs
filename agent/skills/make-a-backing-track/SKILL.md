---
name: make-a-backing-track
description: Use when the user wants a custom backing track built from sections of a song, for example a repeated chorus or a verse plus bridge, and exported as a WAV file in the Riffstation workspace folder.
---

# Make a backing track

## When to use

The user wants to rearrange a song into a practice or backing track: pick sections, repeat some, optionally change speed or key, and get a WAV file back.

## Tool sequence

1. `load_track` with `path` (inside the workspace folder) or `demo: true`.
2. `get_beats` and `get_chords` to find section boundaries in seconds. Use `downbeat_times_sec` so slices start on the first beat of a bar.
3. `set_riff_slices` with the full ordered list. Each slice needs `start_sec` and `end_sec`; optional `name`, `repeats` (1 to 32) and `semitone_offset` (-12 to 12). The list replaces any earlier arrangement. A slice's `end_sec` must be no later than `duration_sec` (from `get_state`).
4. `get_riff_preview` to read the arrangement back: `slice_count`, `duration_sec`, and each slice with `start_bar`, `end_bar` and `repeats`.
5. Optional: `set_tempo` (`ratio` 0.25 to 2.0, or a target `bpm`) and `set_pitch` (`semitones` -12 to 12). These apply to the export.
6. `export_audio` with `target: "riff"`, a `path` inside the workspace folder such as `out/backing.wav`, and `bit_depth` 16 or 24. The path must be relative to the workspace or an absolute path inside it. Anything outside is refused.
7. If the user wants to keep the arrangement, `save_session` with a `path` such as `sessions/backing.rfs`.

CLI equivalent: `riffstation export-session <session file> --target riff --out out/backing.wav` renders an arrangement that was saved in a session. For a single section of the original song, `riffstation export <file> --out out/part.wav --target loop --loop-start 10 --loop-end 30`.

## Read back to the user

- The arrangement: each slice with its start and end time in seconds, bars and repeats, and the total `duration_sec` from `get_riff_preview`.
- Tempo and pitch settings you applied.
- The export result: `path` (workspace-relative), `duration_sec`, `sample_rate`, `bit_depth`, and `overwrote` if an existing file was replaced.
- Every entry in `notes`, in plain English. If a note says AI chords were requested but the built-in detector ran, pass that on.

## What you cannot judge

You cannot hear the result. Report only measurable facts: slice times, bars, durations, file path and format. Do not claim the joins sound smooth, the track sounds good, or the sections suit each other musically. Slices are joined with short crossfades, but you cannot verify how that sounds. Ask the user to listen and say what to change. Boundaries come from the detected beat grid, which can be off; if the user says a slice starts in the wrong place, adjust the times or the grid with `set_beat_grid` and rebuild the slices.
