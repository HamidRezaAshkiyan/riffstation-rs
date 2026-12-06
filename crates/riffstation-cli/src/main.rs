//! `riffstation`: one-shot command line access to the Riffstation engine.
//!
//! A third adapter on `riffstation_core::Service`, next to the desktop app and the MCP
//! server. No daemon: each command loads, does its work and exits.

mod commands;
mod output;

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Parser, Subcommand, ValueEnum};
use std::io::Write;
use std::path::PathBuf;

const LONG_ABOUT: &str = "\
Analyse and export audio with the Riffstation engine from the shell.

Input: every command that takes <INPUT> accepts the word `demo` for the built-in demo song, \
or the path of an audio file (mp3, ogg, flac, wav, m4a/aac) inside the workspace folder. \
To address a real file that is literally named demo, write ./demo.

Workspace: all files the CLI reads or writes must be inside the workspace folder. It is \
--workspace <DIR> if given, otherwise the RIFFSTATION_WORKSPACE environment variable, \
otherwise ~/riffstation-workspace (created if missing). RIFFSTATION_ALLOW_DIRS (colon \
separated) adds extra read-only folders. '..' is refused, and so is the reserved \
.riffstation-data folder inside the workspace (it holds the analysis cache). Output paths \
are printed relative to the workspace, never absolute.

Environment: RIFFSTATION_AUDIO is ignored (the CLI never plays audio). \
RIFFSTATION_ALLOW_MODEL_DOWNLOAD is not honoured by the CLI: AI chord detection is always \
off and the built-in detector is used.

Output: text by default, or one JSON document on stdout with --json. Warnings and errors \
always go to stderr as plain text (also with --json).

Exit codes: 0 success, 1 failure (message on stderr), 2 usage error (unknown command, \
missing or malformed arguments).";

#[derive(Parser)]
#[command(name = "riffstation", version, about = "Analyse and export audio with the Riffstation engine", long_about = LONG_ABOUT)]
struct Cli {
    /// Print the result as one JSON document on stdout instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// Workspace folder (default: RIFFSTATION_WORKSPACE, else ~/riffstation-workspace). Created if missing.
    #[arg(long, global = true, value_name = "DIR")]
    workspace: Option<PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Show duration, tempo, key, tuning, time signature and chord count.
    Info {
        /// An audio file in the workspace, or `demo` for the built-in demo song (`./demo` for a file named demo).
        input: String,
    },
    /// List the detected chords in time order.
    Chords {
        /// An audio file in the workspace, or `demo` for the built-in demo song (`./demo` for a file named demo).
        input: String,
    },
    /// Show the beat grid: tempo, time signature, downbeats and beat times.
    Beats {
        /// An audio file in the workspace, or `demo` for the built-in demo song (`./demo` for a file named demo).
        input: String,
    },
    /// Render a track to a stereo WAV file inside the workspace.
    Export(ExportArgs),
    /// Open a saved session and render its riff arrangement or full song at its saved settings.
    ExportSession {
        /// Session file inside the workspace. Its audio must be inside the workspace too.
        session: String,
        /// riff is the Riff Builder arrangement (needs slices saved in the session); full is the whole song.
        #[arg(long, value_enum)]
        target: SessionTarget,
        /// Output .wav file inside the workspace. A name with no extension gets .wav added.
        #[arg(long, value_name = "PATH")]
        out: String,
        /// WAV sample size in bits.
        #[arg(long, default_value = "16", value_parser = bit_depth_parser())]
        bit_depth: u16,
    },
}

fn bit_depth_parser() -> impl TypedValueParser<Value = u16> {
    PossibleValuesParser::new(["16", "24"]).map(|s| s.parse::<u16>().unwrap_or(16))
}

#[derive(clap::Args)]
pub struct ExportArgs {
    /// An audio file in the workspace, or `demo` for the built-in demo song (`./demo` for a file named demo).
    pub input: String,
    /// Output .wav file inside the workspace; sub-folders are created. A name with no extension
    /// gets .wav added, any other extension is refused. An existing file is overwritten and reported.
    #[arg(long, value_name = "PATH")]
    pub out: String,
    /// full renders the whole song; loop renders only the region given by --loop-start and --loop-end.
    #[arg(long, value_enum, default_value = "full")]
    pub target: ExportTargetArg,
    /// Tempo as a ratio of the original speed, 0.25 to 2.0 (0.5 is half speed).
    #[arg(long, value_name = "R")]
    pub tempo_ratio: Option<f32>,
    /// Pitch shift in semitones, -12 to 12.
    #[arg(long, value_name = "N", allow_negative_numbers = true)]
    pub pitch: Option<i32>,
    /// Fine tune in cents, -100 to 100.
    #[arg(long, value_name = "C", allow_negative_numbers = true)]
    pub fine: Option<f32>,
    /// Turn on the Isolate filter with the engine defaults: mode isolate (keep only the chosen
    /// region), pan 0 (center), width 0.28, separation 0.88, low cut 160 Hz, high cut 6500 Hz.
    #[arg(long)]
    pub isolate: bool,
    /// Start of the loop region in seconds (required with --target loop).
    #[arg(long, value_name = "SEC")]
    pub loop_start: Option<f64>,
    /// End of the loop region in seconds (required with --target loop).
    #[arg(long, value_name = "SEC")]
    pub loop_end: Option<f64>,
    /// WAV sample size in bits.
    #[arg(long, default_value = "16", value_parser = bit_depth_parser())]
    pub bit_depth: u16,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportTargetArg {
    Full,
    Loop,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SessionTarget {
    Riff,
    Full,
}

fn main() {
    // clap exits with code 2 on a usage error and prints the message itself.
    let cli = Cli::parse();
    // Panic text can carry source or absolute paths; commands report their own plain messages.
    std::panic::set_hook(Box::new(|_| {}));
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        commands::run(cli.workspace, cli.json, cli.command)
    }));
    let code = match outcome {
        Ok(Ok(())) => 0,
        // The reader of stdout closed early (for example `| head`): not a failure.
        Ok(Err(commands::CliError::BrokenPipe)) => 0,
        Ok(Err(commands::CliError::Message(m))) => {
            let _ = writeln!(std::io::stderr(), "riffstation: {m}");
            1
        }
        Err(_) => {
            let _ = writeln!(std::io::stderr(), "riffstation: internal error");
            1
        }
    };
    std::process::exit(code);
}
