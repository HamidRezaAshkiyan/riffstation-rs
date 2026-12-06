---
name: transpose-and-export
description: Use when the user wants a song or a section of it changed in key or speed and saved as a WAV file in the Riffstation workspace folder, for example down two semitones at 80 percent speed.
---

# Transpose and export

## When to use

The user wants the whole song, or a loop region of it, at a different pitch and/or speed, written to a WAV file.

## Tool sequence

1. `load_track` with `path` (inside the workspace folder) or `demo: true`. Note `key` and `bpm` from the result.
2. `set_pitch` with `semitones` (whole number, -12 to 12) and optionally `fine_cents` (-100 to 100).
3. `set_tempo` with `ratio` (0.25 to 2.0, where 0.5 is half speed) or a target `bpm`. Pitch and speed are independent: changing one does not change the other.
4. Optional: `set_isolate` to keep or remove a region of the stereo field. Only use it if the user asked.
5. For a section only: `set_loop` with `start_sec`, `end_sec` and `enabled: true`, and export with `target: "loop"`.
6. `export_audio` with `target` (`full` or `loop`), a `path` such as `out/song-down2.wav` inside the workspace folder, and `bit_depth` 16 or 24. The metronome is not included. A path outside the workspace is refused, and so is `..`.
7. `get_chords` and `get_key_and_tuning` report names after the pitch shift: `sounding_key` is the key after shifting and `transposed_semitones` says by how much. Use them to tell the user the new key and chords.

CLI equivalent: `riffstation export <file> --out out/song-down2.wav --pitch -2 --tempo-ratio 0.8` (add `--target loop --loop-start S --loop-end E` for a section, `--bit-depth 24` for 24 bit).

## Read back to the user

- Original key and tempo, and the new settings: semitones, `tempo_ratio` or `tempo_percent`, and the resulting `bpm`.
- The sounding key after shifting (`sounding_key`).
- The export result: `path` (workspace-relative), `duration_sec`, `sample_rate`, `bit_depth`, `overwrote`.
- Every entry in `notes`, in plain English. If a note says AI chords were requested but the built-in detector ran, tell the user.

## What you cannot judge

You cannot hear the output. Report numbers and file facts only. Do not say the transposed audio sounds clean or natural, or that large shifts will sound fine. The expected length of the file is the original length divided by the tempo ratio, so you can check `duration_sec` against that, but that only confirms length, not quality. The user should listen before relying on the file.
