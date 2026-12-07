---
name: learn-a-song
description: Use when the user wants to learn or play along with a song in Riffstation and needs its chords with timings, tempo and key read back, optionally with a slower practice loop. Works from an audio file in the Riffstation workspace folder or the built-in demo song.
---

# Learn a song

## When to use

The user has a song (an audio file in the workspace folder, or the demo song) and wants to know what chords it uses, when they change, how fast it is and what key it is in. Also use it when they want a slowed-down loop to practise a hard part.

## Tool sequence

1. `load_track` with `path` (a file inside the workspace folder) or `demo: true`. Read the result: `bpm`, `key`, `duration_sec`, `chord_count`, `chord_engine`.
2. `get_chords` for the chord list. Each chord has `start_sec`, `end_sec` and `name`.
3. `get_key_and_tuning` for the key and `tuning_offset_cents`.
4. `get_beats` if the user wants bars or beats. It gives `bpm`, `time_signature_beats` and `downbeat_times_sec`.
5. If a chord is wrong according to the user, fix it with `edit_chord` (use the `index` from `get_chords`), then call `get_chords` again.
6. For a practice loop: `set_loop` with `start_sec`, `end_sec` and `enabled: true`, then `set_tempo` with a `ratio` such as 0.7 (or a target `bpm`). `play` and `pause` control playback on the machine running the server only when it was started with `RIFFSTATION_AUDIO` set to speakers; otherwise audio is offline and nothing is heard.

CLI equivalent for the chord list: `riffstation chords <file>` (or `riffstation chords demo`), and `riffstation info <file>` for tempo and key.

## Read back to the user

- Tempo (`bpm`) and key.
- The chords as a time-ordered list: name with `start_sec` to `end_sec` in seconds, for example "Am from 0.0 s to 2.0 s".
- `tuning_offset_cents` only if it is far from 0.
- Any entry in `notes`, word for word in plain English. In particular, if a note says AI chord detection was requested but the built-in detector ran, tell the user that. Do not hide it.
- If you changed chords or set a loop, say exactly what you changed.

## What you cannot judge

You cannot hear the audio. You only have measurements from the analysis. Do not say a chord is correct, that the detection is accurate, or that anything sounds good or bad. Say "the detector reports" and let the user check by ear. Chord lists are a starting point; the user can ask you to correct them with `edit_chord`. If `chord_engine` is `fast_dsp`, the built-in detector produced the chords. The AI detector (`ai_btc`) only runs when the server was started with `RIFFSTATION_ALLOW_MODEL_DOWNLOAD=1` and the model is already installed.
