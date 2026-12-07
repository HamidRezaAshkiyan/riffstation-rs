//! Result structs and their rendering. Every command builds one of these structs and
//! `print` renders it either as plain text or as a single JSON document, so the two
//! formats can never disagree. Nothing here ever holds an absolute path.

use serde::Serialize;

pub trait Render: Serialize {
    fn text(&self) -> String;
}

/// Writes the result to stdout, as pretty JSON when `json` is set, else as text. Uses a locked
/// stdout and returns write errors instead of panicking (a closed pipe must not abort).
pub fn print<T: Render>(json: bool, value: &T) -> std::io::Result<()> {
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    if json {
        serde_json::to_writer_pretty(&mut out, value)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", value.text())?;
    }
    out.flush()
}

#[derive(Serialize)]
pub struct InfoOut {
    /// File name only; `null` for the built-in demo.
    pub file: Option<String>,
    pub is_demo: bool,
    pub duration_sec: f64,
    pub bpm: f64,
    pub key: String,
    pub tuning_cents: f32,
    pub time_signature_beats: u8,
    pub chord_count: usize,
    pub chord_engine: String,
}

impl Render for InfoOut {
    fn text(&self) -> String {
        format!(
            "File: {}\nDuration: {:.2} s\nTempo: {:.1} bpm\nKey: {}\nTuning: {:+.1} cents\nTime signature: {} beats per bar\nChords: {} (engine {})\n",
            self.file.as_deref().unwrap_or("demo (built-in demo song)"),
            self.duration_sec,
            self.bpm,
            self.key,
            self.tuning_cents,
            self.time_signature_beats,
            self.chord_count,
            self.chord_engine,
        )
    }
}

#[derive(Serialize)]
pub struct ChordRow {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub name: String,
}

#[derive(Serialize)]
pub struct ChordsOut {
    pub chord_engine: String,
    pub count: usize,
    pub chords: Vec<ChordRow>,
}

impl Render for ChordsOut {
    fn text(&self) -> String {
        let mut s = format!("{} chords (engine {})\n", self.count, self.chord_engine);
        for c in &self.chords {
            s.push_str(&format!("{:>4}  {:>8.2} - {:>8.2} s  {}\n", c.index, c.start_sec, c.end_sec, c.name));
        }
        s
    }
}

#[derive(Serialize)]
pub struct BeatsOut {
    pub bpm: f64,
    pub detected_bpm: f64,
    pub time_signature_beats: u8,
    pub downbeat_phase: u8,
    pub beat_offset_ms: f32,
    pub beat_count: usize,
    pub beat_times_sec: Vec<f64>,
    pub downbeat_times_sec: Vec<f64>,
}

impl Render for BeatsOut {
    fn text(&self) -> String {
        let times = |v: &[f64]| v.iter().map(|t| format!("{t:.3}")).collect::<Vec<_>>().join(" ");
        format!(
            "Tempo: {:.1} bpm (detected {:.1} bpm)\nTime signature: {} beats per bar\nDownbeat phase: {}\nBeat offset: {:.1} ms\nBeats: {}\nBeat times (s): {}\nDownbeat times (s): {}\n",
            self.bpm,
            self.detected_bpm,
            self.time_signature_beats,
            self.downbeat_phase,
            self.beat_offset_ms,
            self.beat_count,
            times(&self.beat_times_sec),
            times(&self.downbeat_times_sec),
        )
    }
}

#[derive(Serialize)]
pub struct ExportOut {
    /// Workspace-relative path of the written file.
    pub path: String,
    pub frames: u64,
    pub duration_sec: f64,
    pub sample_rate: u32,
    pub bit_depth: u16,
    pub overwrote: bool,
    pub notes: Vec<String>,
}

impl Render for ExportOut {
    fn text(&self) -> String {
        let mut s = format!(
            "Wrote {} ({:.2} s, {} Hz, {}-bit)\n",
            self.path, self.duration_sec, self.sample_rate, self.bit_depth
        );
        if self.overwrote {
            s.push_str("overwrote existing file\n");
        }
        for n in &self.notes {
            s.push_str(n);
            s.push('\n');
        }
        s
    }
}
