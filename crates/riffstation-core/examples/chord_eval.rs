//! Chord detector evaluation harness (built-in `fast_dsp` engine).
//!
//! Run:
//!   RIFFSTATION_EVAL_MP3=/path/song.mp3 cargo run --release -p riffstation-core --example chord_eval
//!
//! Environment:
//!   RIFFSTATION_EVAL_MP3   audio file to analyse (required; any format the decoder supports)
//!   RIFFSTATION_EVAL_REF   optional triad reference JSON, see examples/eval/README.md
//!   RIFFSTATION_EVAL_OUT   JSON output path (default ./target/chord-eval.json)

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use riffstation_core::analysis::analyze_track_with_engine;
use riffstation_core::analysis::beats::{tempo_landscape, TempoLandscape, TempoScore};
use riffstation_core::analysis::mix_to_mono;
use riffstation_core::audio::decoder::decode_audio_file;
use riffstation_core::models::{
    chord_display_name, parse_pitch_class, ChordEngineMode, ChordEvent, ChordQuality,
};
use serde::{Deserialize, Serialize};

/// Time step for reference comparison, seconds.
const GRID_STEP_SEC: f64 = 0.01;
/// A duration counts as a beat multiple when it is within this fraction of a beat.
const BEAT_MULTIPLE_TOLERANCE: f64 = 0.02;
const TOP_CONFUSIONS: usize = 10;
const TOP_TEMPO_CANDIDATES: usize = 5;
const QUALITY_BUCKETS: [&str; 8] = ["maj", "min", "sus2", "sus4", "power5", "7ths", "dim", "aug"];

#[derive(Deserialize)]
struct ReferenceFile {
    segments: Vec<RefSegment>,
}

#[derive(Deserialize)]
struct RefSegment {
    start: f64,
    end: f64,
    chord: String,
}

/// Reference segment with its chord parsed to a root pitch class and major/minor flag.
#[derive(Clone, Debug, PartialEq)]
struct ParsedSegment {
    start: f64,
    end: f64,
    label: String,
    root: u8,
    is_minor: bool,
}

#[derive(Serialize)]
struct Report {
    file: String,
    engine: &'static str,
    duration_sec: f64,
    tempo: TempoReport,
    reference_free: FreeMetrics,
    reference: Option<RefMetrics>,
    events: Vec<EventRow>,
}

#[derive(Serialize)]
struct TempoReport {
    detected_bpm: f64,
    beat_period_sec: f64,
    /// Scores at the detected tempo and at the alternatives. `None` means outside the search range.
    alternatives: Vec<TempoAlternative>,
    top_candidates: Vec<TempoScore>,
}

#[derive(Serialize)]
struct TempoAlternative {
    label: &'static str,
    bpm: f64,
    score: Option<f64>,
    prior_free_score: Option<f64>,
}

#[derive(Serialize)]
struct FreeMetrics {
    chord_events: usize,
    no_chord_events: usize,
    events_under_1s: usize,
    events_under_half_sec: usize,
    median_duration_sec: f64,
    fraction_beat_multiple: f64,
    distinct_qualities: usize,
    quality_seconds: Vec<QualityBucket>,
}

#[derive(Serialize)]
struct QualityBucket {
    name: &'static str,
    seconds: f64,
}

#[derive(Serialize)]
struct RefMetrics {
    segments: usize,
    reference_seconds: f64,
    root_agreement: f64,
    triad_agreement: f64,
    confusions: Vec<Confusion>,
}

#[derive(Serialize)]
struct Confusion {
    start_sec: f64,
    end_sec: f64,
    duration_sec: f64,
    reference: String,
    detected: String,
}

#[derive(Serialize)]
struct EventRow {
    start_sec: f64,
    end_sec: f64,
    name: String,
    confidence: f32,
}

/// Raw counts from comparing detected chords against the reference on a time grid.
#[derive(Debug, Default, PartialEq)]
struct Agreement {
    reference_samples: usize,
    root_hits: usize,
    triad_hits: usize,
}

fn main() -> Result<()> {
    let mp3 = std::env::var("RIFFSTATION_EVAL_MP3")
        .context("set RIFFSTATION_EVAL_MP3 to the audio file to analyse")?;
    let mp3 = PathBuf::from(mp3);
    let out_path = std::env::var("RIFFSTATION_EVAL_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("target/chord-eval.json"));
    let ref_path = std::env::var("RIFFSTATION_EVAL_REF").ok().map(PathBuf::from);

    let buf = decode_audio_file(&mp3).context("could not decode audio")?;
    let analysis = analyze_track_with_engine(&buf, ChordEngineMode::FastDsp, None);
    let beat_period = 60.0 / analysis.detected_bpm;

    let mono = mix_to_mono(&buf.left, &buf.right);
    let landscape = tempo_landscape(&mono, buf.sample_rate)
        .context("audio too short for the tempo landscape")?;
    let tempo = tempo_report(&landscape, analysis.detected_bpm, beat_period);

    let free = free_metrics(&analysis.chords, beat_period);
    let reference = match ref_path {
        Some(path) => {
            let parsed = load_reference(&path)?;
            Some(reference_metrics(&parsed, &analysis.chords, analysis.duration_sec))
        }
        None => None,
    };

    let report = Report {
        file: mp3
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        engine: "fast_dsp",
        duration_sec: analysis.duration_sec,
        tempo,
        reference_free: free,
        reference,
        events: analysis
            .chords
            .iter()
            .map(|c| EventRow {
                start_sec: c.start_sec,
                end_sec: c.end_sec,
                name: chord_display_name(c.root, c.quality, c.bass, 0),
                confidence: c.confidence,
            })
            .collect(),
    };

    print_report(&report);
    write_json(&out_path, &report)?;
    println!("\nJSON written to {}", out_path.display());
    Ok(())
}

fn tempo_report(landscape: &TempoLandscape, detected_bpm: f64, beat_period: f64) -> TempoReport {
    let specs: [(&'static str, f64); 5] = [
        ("detected", detected_bpm),
        ("x3/4", detected_bpm * 0.75),
        ("x4/3", detected_bpm * 4.0 / 3.0),
        ("x2", detected_bpm * 2.0),
        ("/2", detected_bpm * 0.5),
    ];
    let alternatives = specs
        .iter()
        .map(|&(label, bpm)| {
            let at = landscape.score_at(bpm);
            TempoAlternative {
                label,
                bpm,
                score: at.map(|t| t.score),
                prior_free_score: at.map(|t| t.prior_free_score),
            }
        })
        .collect();
    TempoReport {
        detected_bpm,
        beat_period_sec: beat_period,
        alternatives,
        top_candidates: landscape.top(TOP_TEMPO_CANDIDATES),
    }
}

/// Bucket name used in the quality breakdown.
fn quality_bucket(q: ChordQuality) -> &'static str {
    match q {
        ChordQuality::Maj => "maj",
        ChordQuality::Min => "min",
        ChordQuality::Sus2 => "sus2",
        ChordQuality::Sus4 => "sus4",
        ChordQuality::Power5 => "power5",
        ChordQuality::Dom7 | ChordQuality::Maj7 | ChordQuality::Min7 => "7ths",
        ChordQuality::Dim => "dim",
        ChordQuality::Aug => "aug",
        ChordQuality::NoChord => "none",
    }
}

/// Collapses a detected quality to a triad by its third. Returns `true` for minor.
/// Minor-third qualities (min, min7, dim) are minor. Everything else is major, including
/// sus2/sus4 (per the reference convention), power5 (no third, a convention) and aug.
pub fn collapse_to_triad_is_minor(quality: ChordQuality) -> bool {
    matches!(quality, ChordQuality::Min | ChordQuality::Min7 | ChordQuality::Dim)
}

/// Parses a triad reference label such as "D" or "Am" (also "Bb", "F#m").
fn parse_reference_chord(label: &str) -> std::result::Result<(u8, bool), String> {
    let s = label.trim();
    if !s.is_ascii() || s.is_empty() {
        return Err(format!("unsupported chord label '{label}'"));
    }
    let root_len = match s.as_bytes().get(1) {
        Some(b'#') | Some(b'b') => 2,
        _ => 1,
    };
    let (root_part, suffix) = s.split_at(root_len);
    let root = parse_pitch_class(root_part)
        .ok_or_else(|| format!("unsupported chord root in '{label}'"))?;
    match suffix {
        "" => Ok((root, false)),
        "m" => Ok((root, true)),
        _ => Err(format!("'{label}' is not a triad (only root or root+m supported)")),
    }
}

fn load_reference(path: &Path) -> Result<Vec<ParsedSegment>> {
    let raw = fs::read_to_string(path).with_context(|| format!("could not read reference {}", path.display()))?;
    let file: ReferenceFile = serde_json::from_str(&raw).context("reference JSON must have a 'segments' array")?;
    let mut out = Vec::with_capacity(file.segments.len());
    for seg in file.segments {
        if seg.end <= seg.start {
            bail!("reference segment '{}' has end <= start", seg.chord);
        }
        let (root, is_minor) = parse_reference_chord(&seg.chord).map_err(anyhow::Error::msg)?;
        out.push(ParsedSegment {
            start: seg.start,
            end: seg.end,
            label: seg.chord,
            root,
            is_minor,
        });
    }
    Ok(out)
}

fn free_metrics(events: &[ChordEvent], beat_period: f64) -> FreeMetrics {
    let chords: Vec<&ChordEvent> = events
        .iter()
        .filter(|c| c.quality != ChordQuality::NoChord)
        .collect();

    let mut durations: Vec<f64> = chords.iter().map(|c| c.end_sec - c.start_sec).collect();
    durations.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = match durations.len() {
        0 => 0.0,
        n if n % 2 == 1 => durations[n / 2],
        n => 0.5 * (durations[n / 2 - 1] + durations[n / 2]),
    };

    let beat_multiples = chords
        .iter()
        .filter(|c| {
            let beats = (c.end_sec - c.start_sec) / beat_period;
            let nearest = beats.round();
            nearest >= 1.0 && (beats - nearest).abs() <= BEAT_MULTIPLE_TOLERANCE
        })
        .count();
    let fraction_beat_multiple = if chords.is_empty() {
        0.0
    } else {
        beat_multiples as f64 / chords.len() as f64
    };

    let mut distinct: Vec<ChordQuality> = Vec::new();
    for c in &chords {
        if !distinct.contains(&c.quality) {
            distinct.push(c.quality);
        }
    }

    let quality_seconds = QUALITY_BUCKETS
        .iter()
        .map(|&name| QualityBucket {
            name,
            seconds: chords
                .iter()
                .filter(|c| quality_bucket(c.quality) == name)
                .map(|c| c.end_sec - c.start_sec)
                .fold(0.0_f64, |acc, d| acc + d),
        })
        .collect();

    FreeMetrics {
        chord_events: chords.len(),
        no_chord_events: events.len() - chords.len(),
        events_under_1s: durations.iter().filter(|d| **d < 1.0).count(),
        events_under_half_sec: durations.iter().filter(|d| **d < 0.5).count(),
        median_duration_sec: median,
        fraction_beat_multiple,
        distinct_qualities: distinct.len(),
        quality_seconds,
    }
}

/// Detected chord sounding at `t`, or `None` for silence/no-chord or gaps.
fn detected_at(events: &[ChordEvent], t: f64) -> Option<&ChordEvent> {
    let idx = events.partition_point(|e| e.end_sec <= t);
    let event = events.get(idx)?;
    if event.start_sec <= t && event.quality != ChordQuality::NoChord {
        Some(event)
    } else {
        None
    }
}

fn reference_at(segments: &[ParsedSegment], t: f64) -> Option<&ParsedSegment> {
    segments.iter().find(|s| s.start <= t && t < s.end)
}

fn detected_label(event: Option<&ChordEvent>) -> String {
    match event {
        Some(e) => chord_display_name(e.root, e.quality, None, 0),
        None => "none".to_string(),
    }
}

/// Grid samples at midpoints over the reference span, counting root and triad hits.
fn agreement(segments: &[ParsedSegment], events: &[ChordEvent], duration: f64, step: f64) -> Agreement {
    let mut out = Agreement::default();
    let samples = (duration / step).floor() as usize;
    for i in 0..samples {
        let t = (i as f64 + 0.5) * step;
        let Some(seg) = reference_at(segments, t) else { continue };
        out.reference_samples += 1;
        if let Some(e) = detected_at(events, t) {
            if e.root == seg.root {
                out.root_hits += 1;
                if collapse_to_triad_is_minor(e.quality) == seg.is_minor {
                    out.triad_hits += 1;
                }
            }
        }
    }
    out
}

/// Maximal runs of grid samples where triad comparison disagrees with a fixed (reference, detected) pair.
fn disagreement_runs(segments: &[ParsedSegment], events: &[ChordEvent], duration: f64, step: f64) -> Vec<Confusion> {
    struct Run {
        first: usize,
        last: usize,
        reference: String,
        detected: String,
    }
    let mut runs: Vec<Run> = Vec::new();
    let mut current: Option<Run> = None;
    let samples = (duration / step).floor() as usize;

    for i in 0..samples {
        let t = (i as f64 + 0.5) * step;
        let Some(seg) = reference_at(segments, t) else {
            continue;
        };
        let event = detected_at(events, t);
        let agrees = event.is_some_and(|e| {
            e.root == seg.root && collapse_to_triad_is_minor(e.quality) == seg.is_minor
        });
        if agrees {
            if let Some(run) = current.take() {
                runs.push(run);
            }
            continue;
        }
        let det = detected_label(event);
        match current.as_mut() {
            Some(run) if run.reference == seg.label && run.detected == det && run.last + 1 == i => {
                run.last = i;
            }
            _ => {
                if let Some(run) = current.take() {
                    runs.push(run);
                }
                current = Some(Run {
                    first: i,
                    last: i,
                    reference: seg.label.clone(),
                    detected: det,
                });
            }
        }
    }
    if let Some(run) = current.take() {
        runs.push(run);
    }

    let mut confusions: Vec<Confusion> = runs
        .into_iter()
        .map(|r| {
            let start_sec = r.first as f64 * step;
            let end_sec = (r.last + 1) as f64 * step;
            Confusion {
                start_sec,
                end_sec,
                duration_sec: end_sec - start_sec,
                reference: r.reference,
                detected: r.detected,
            }
        })
        .collect();
    confusions.sort_by(|a, b| b.duration_sec.partial_cmp(&a.duration_sec).unwrap_or(std::cmp::Ordering::Equal));
    confusions.truncate(TOP_CONFUSIONS);
    confusions
}

fn reference_metrics(segments: &[ParsedSegment], events: &[ChordEvent], duration: f64) -> RefMetrics {
    let counts = agreement(segments, events, duration, GRID_STEP_SEC);
    let (root_agreement, triad_agreement) = if counts.reference_samples == 0 {
        (0.0, 0.0)
    } else {
        let n = counts.reference_samples as f64;
        (counts.root_hits as f64 / n, counts.triad_hits as f64 / n)
    };
    RefMetrics {
        segments: segments.len(),
        reference_seconds: counts.reference_samples as f64 * GRID_STEP_SEC,
        root_agreement,
        triad_agreement,
        confusions: disagreement_runs(segments, events, duration, GRID_STEP_SEC),
    }
}

fn print_report(r: &Report) {
    println!("Chord eval: {} (engine {}, {:.2} s)", r.file, r.engine, r.duration_sec);

    println!("\nTempo");
    println!("  detected {:.2} BPM, beat period {:.4} s", r.tempo.detected_bpm, r.tempo.beat_period_sec);
    println!("  {:<9} {:>8}  {:>10}  {:>10}", "candidate", "BPM", "score", "prior-free");
    for a in &r.tempo.alternatives {
        match (a.score, a.prior_free_score) {
            (Some(s), Some(p)) => println!("  {:<9} {:>8.2}  {:>10.3e}  {:>10.3e}", a.label, a.bpm, s, p),
            _ => println!("  {:<9} {:>8.2}  {:>10}  {:>10}", a.label, a.bpm, "outside", "-"),
        }
    }
    println!("  top {} autocorrelation peaks (prior-weighted):", r.tempo.top_candidates.len());
    for t in &r.tempo.top_candidates {
        println!("    {:>8.2} BPM  score {:.3e}  prior-free {:.3e}", t.bpm, t.score, t.prior_free_score);
    }

    let f = &r.reference_free;
    println!("\nReference-free");
    println!("  chord events: {} (no-chord events excluded: {})", f.chord_events, f.no_chord_events);
    println!("  events < 1.0 s: {}   events < 0.5 s: {}", f.events_under_1s, f.events_under_half_sec);
    println!("  median duration: {:.3} s", f.median_duration_sec);
    println!("  duration is a beat multiple (within {:.0}% of a beat): {:.1}%", BEAT_MULTIPLE_TOLERANCE * 100.0, f.fraction_beat_multiple * 100.0);
    println!("  distinct qualities: {}", f.distinct_qualities);
    for b in &f.quality_seconds {
        println!("    {:<7} {:>8.2} s", b.name, b.seconds);
    }

    match &r.reference {
        None => println!("\nReference-based: skipped (set RIFFSTATION_EVAL_REF to score)"),
        Some(m) => {
            println!("\nReference-based ({} segments, {:.2} s scored)", m.segments, m.reference_seconds);
            println!("  root agreement:            {:.1}%", m.root_agreement * 100.0);
            println!("  triad-collapsed agreement: {:.1}%", m.triad_agreement * 100.0);
            if m.confusions.is_empty() {
                println!("  no disagreeing stretches");
            } else {
                println!("  longest disagreeing stretches (triad level):");
                for c in &m.confusions {
                    println!(
                        "    {:>7.2}-{:>7.2} s  {:>6.2} s  ref {:<4} det {}",
                        c.start_sec, c.end_sec, c.duration_sec, c.reference, c.detected
                    );
                }
            }
        }
    }
}

fn write_json(path: &Path, report: &Report) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).with_context(|| format!("could not create {}", parent.display()))?;
        }
    }
    let json = serde_json::to_string_pretty(report)?;
    fs::write(path, json).with_context(|| format!("could not write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(start: f64, end: f64, root: u8, quality: ChordQuality) -> ChordEvent {
        ChordEvent {
            id: 0,
            start_sec: start,
            end_sec: end,
            start_beat: 0,
            end_beat: 0,
            root,
            quality,
            bass: None,
            confidence: 1.0,
            user_edited: false,
        }
    }

    fn seg(start: f64, end: f64, label: &str) -> ParsedSegment {
        let (root, is_minor) = parse_reference_chord(label).expect("valid test label");
        ParsedSegment {
            start,
            end,
            label: label.to_string(),
            root,
            is_minor,
        }
    }

    #[test]
    fn collapse_maps_each_quality_to_its_triad() {
        use ChordQuality::*;
        let cases = [
            (Maj, false),
            (Min, true),
            (Dom7, false),
            (Maj7, false),
            (Min7, true),
            (Power5, false),
            (Sus2, false),
            (Sus4, false),
            (Dim, true),
            (Aug, false),
        ];
        for (quality, minor) in cases {
            assert_eq!(collapse_to_triad_is_minor(quality), minor, "{quality:?}");
        }
    }

    #[test]
    fn reference_labels_parse_to_root_and_mode() {
        assert_eq!(parse_reference_chord("D"), Ok((2, false)));
        assert_eq!(parse_reference_chord("Am"), Ok((9, true)));
        assert_eq!(parse_reference_chord("Bb"), Ok((10, false)));
        assert_eq!(parse_reference_chord("F#m"), Ok((6, true)));
        assert!(parse_reference_chord("C7").is_err());
        assert!(parse_reference_chord("Cmaj7").is_err());
        assert!(parse_reference_chord("").is_err());
    }

    #[test]
    fn agreement_counts_root_and_triad_hits_on_synthetic_input() {
        // Reference: D for 0-2 s, A minor for 2-4 s.
        let segments = vec![seg(0.0, 2.0, "D"), seg(2.0, 4.0, "Am")];
        // Detected: D major (root and triad hit), then C major (root miss).
        let events = vec![
            event(0.0, 2.0, 2, ChordQuality::Maj),
            event(2.0, 4.0, 0, ChordQuality::Maj),
        ];
        let counts = agreement(&segments, &events, 4.0, 0.01);
        assert_eq!(counts.reference_samples, 400);
        assert_eq!(counts.root_hits, 200);
        assert_eq!(counts.triad_hits, 200);

        // Detected: D minor 7 for the whole span. Root hits only over the D reference (0-2 s),
        // and the minor-7 collapses to minor, so it misses the major D triad there.
        let events = vec![event(0.0, 4.0, 2, ChordQuality::Min7)];
        let counts = agreement(&segments, &events, 4.0, 0.01);
        assert_eq!(counts.root_hits, 200);
        assert_eq!(counts.triad_hits, 0);
    }

    #[test]
    fn no_chord_gaps_and_sus_chords_are_scored_correctly() {
        let segments = vec![seg(0.0, 2.0, "D")];
        // First second is a D sus4 (triad hit for D major), second second is no-chord (miss).
        let events = vec![
            event(0.0, 1.0, 2, ChordQuality::Sus4),
            event(1.0, 2.0, 2, ChordQuality::NoChord),
        ];
        let counts = agreement(&segments, &events, 2.0, 0.01);
        assert_eq!(counts.reference_samples, 200);
        assert_eq!(counts.root_hits, 100);
        assert_eq!(counts.triad_hits, 100);
    }

    #[test]
    fn disagreement_runs_group_contiguous_mismatches() {
        // Reference D (0-1 s), G (1-3 s). Detected A minor throughout.
        let segments = vec![seg(0.0, 1.0, "D"), seg(1.0, 3.0, "G")];
        let events = vec![event(0.0, 3.0, 9, ChordQuality::Min)];
        let runs = disagreement_runs(&segments, &events, 3.0, 0.01);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].reference, "G");
        assert!((runs[0].duration_sec - 2.0).abs() < 1e-9);
        assert_eq!(runs[0].detected, "Am");
        assert_eq!(runs[1].reference, "D");
        assert!((runs[1].duration_sec - 1.0).abs() < 1e-9);
    }
}
