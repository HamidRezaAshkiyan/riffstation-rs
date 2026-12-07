# Chord detector evaluation harness

Scores the built-in `fast_dsp` chord detector on one audio file. Use it to compare detector changes on the same song.

## Run

```
RIFFSTATION_EVAL_MP3=/path/song.mp3 cargo run --release -p riffstation-core --example chord_eval
```

Optional environment variables:

| Variable | Default | Purpose |
|---|---|---|
| `RIFFSTATION_EVAL_MP3` | (required) | Audio file to analyse. Any format the decoder supports. |
| `RIFFSTATION_EVAL_REF` | (none) | Triad reference JSON. Enables reference-based metrics. |
| `RIFFSTATION_EVAL_OUT` | `./target/chord-eval.json` | Where the JSON report is written. |

The plain text report goes to stdout. The JSON report holds the same numbers plus the full event list. It records the file name only, not the full path.

Unit tests for the metric code:

```
cargo test -p riffstation-core --example chord_eval
cargo test -p riffstation-core --lib analysis::beats
```

## Reference file format

```json
{"segments":[{"start":0.0,"end":12.3,"chord":"D"}, {"start":12.3,"end":20.0,"chord":"Am"}]}
```

Triads only: a root (`C`, `Bb`, `F#`) with an optional `m`. Anything else, such as `7`, `maj7` or slash chords, is rejected with an error.

## Metric definitions

Chord events are the detector's events with quality `NoChord` removed. No-chord events are counted separately.

Reference-free:

- **Chord events**: count of chord events, and the count of no-chord events excluded.
- **Events under 1.0 s / under 0.5 s**: chord events shorter than the threshold.
- **Median duration**: median of chord event durations, in seconds.
- **Beat multiple fraction**: share of chord events whose duration is within 2% of a beat (0.02 beats) of an integer number of beats, and at least 1 beat. The beat period comes from the detected tempo.
- **Distinct qualities**: count of distinct detector qualities used.
- **Seconds per quality**: total seconds in maj, min, sus2, sus4, power5, 7ths (dom7, maj7, min7), dim and aug.
- **Tempo and alternatives**: the detected tempo and beat period. The alternatives are scored on the detector's own tempogram. Score is the comb-filtered autocorrelation with the 120 BPM prior applied, which is the value the detector maximises. Prior-free score is the same without the prior. Tempos outside the detector's search range (62 to 196 BPM) show as "outside range". The harness also lists the top 5 autocorrelation peaks. The detector's selected tempo is not changed.

Reference-based (requires `RIFFSTATION_EVAL_REF`). The comparison runs on a 10 ms grid over the reference span, sampled at midpoints. Grid points where the detector has no chord count as misses.

- **Root agreement**: fraction of reference seconds where the detected root equals the reference root.
- **Triad-collapsed agreement**: the detected chord is collapsed to a major or minor triad on its root, and must match the reference root and mode. Minor qualities (min, min7, dim) are minor. Everything else is major, including sus2 and sus4 (so Dsus counts as D major), power5 (no third, a convention) and aug. Dom7 and maj7 are major.
- **Longest disagreeing stretches**: the 10 longest runs where the triad-collapsed comparison disagrees with a constant (reference, detected) pair, listed with start, end, duration and both labels.

## Caveat

Reference-based scores measure closeness to the reference file, not musical truth. The bundled `sample.ref.json` is an approximate chord strip read from a screenshot of the original Riffstation app. Its order is the reliable part, and its boundaries are best guesses. Treat its scores as a regression signal against that app's approximate output, not as accuracy against the recording.
