# Riffstation for AI agents

Riffstation has two agent-facing front ends on the same engine:

- `riffstation-mcp`: a Model Context Protocol server that talks JSON-RPC over stdio (26 tools).
- `riffstation`: a one-shot command line tool (`info`, `chords`, `beats`, `export`, `export-session`).

Both work on files inside one workspace folder and never open a network listener.

## Run it

From the repository root:

```bash
cargo run -p riffstation-mcp                    # MCP server on stdin/stdout
cargo run -p riffstation-cli -- info demo       # CLI: tempo, key and chord count of the demo song
```

Build once with `cargo build --release -p riffstation-mcp -p riffstation-cli`; the binaries are then `target/release/riffstation-mcp` and `target/release/riffstation`.

## MCP client configuration

Most MCP clients take a command and environment. Replace the placeholder paths:

```json
{
  "mcpServers": {
    "riffstation": {
      "command": "/path/to/riffstation-rs/target/release/riffstation-mcp",
      "args": [],
      "env": {
        "RIFFSTATION_WORKSPACE": "/path/to/your/riffstation-workspace"
      }
    }
  }
}
```

Tried with one real client so far: a non-interactive Claude Code session (`claude -p` with `--mcp-config`) loaded the demo track, read back tempo, key and chords, set tempo and pitch, exported a WAV inside the workspace, and had an export to a path outside the workspace refused. Other clients have not been tried. The scripted stdio test (`crates/riffstation-mcp/tests/e2e_stdio.rs`) sends hand-written requests and runs with `cargo test`.

## Environment variables

| Variable | Effect |
|---|---|
| `RIFFSTATION_WORKSPACE` | The workspace folder. Default `~/riffstation-workspace`, created if missing. If this is unset, `HOME` must be set, or the server will not start. The CLI also accepts `--workspace <DIR>`, which wins over the variable. |
| `RIFFSTATION_ALLOW_DIRS` | Extra folders the agent may read audio from, separated by `:`. Empty segments are ignored. Read only: writes always go to the workspace. Folders that do not exist are ignored. |
| `RIFFSTATION_AUDIO` | MCP server only. `speakers` lets `play` produce sound on the machine running the server. Anything else, or unset, is offline: nothing plays. The CLI ignores it. |
| `RIFFSTATION_ALLOW_MODEL_DOWNLOAD` | MCP server only. `1` allows the AI chord detector (`ai_btc`) to be selected. Unset, AI chords are off and the built-in detector (`fast_dsp`) is used. The server never downloads a model and no tool can install one. AI chords need a copy of the model placed by the user, outside the agent, at `.riffstation-data/models/btc_chords.onnx` inside the workspace. The CLI never uses AI chords. |

## Workspace rules

- Every file path an agent supplies is checked against the workspace folder. Relative paths resolve against its root.
- `..` in a path is refused. Absolute paths are accepted only if they land inside the workspace (or, for reading, inside an `RIFFSTATION_ALLOW_DIRS` folder).
- Symbolic links are followed before the check, so a link that points outside the workspace is refused, and so is a link that cannot be resolved.
- Writes (exports, saved sessions) are allowed only inside the workspace root.
- `.riffstation-data` inside the workspace is reserved for the analysis cache and app state. Agents cannot read or write it, and the server refuses to start if it is a symbolic link.
- Results report workspace-relative paths, never absolute ones. Export results give a workspace-relative `path`. Session and track results (`save_session`, `open_session`, `get_state`, `list_recent`) give a bare file name such as `song.rfs`, without its folder.
- Loading an audio file that the built-in decoder cannot read runs the `ffmpeg` found on the `PATH` of the server process. The run is limited to 60 seconds and only `file` and `pipe` inputs are allowed (network protocols are not).

## Safety defaults

- Audio is offline unless `RIFFSTATION_AUDIO=speakers` is set.
- AI chord detection is off unless `RIFFSTATION_ALLOW_MODEL_DOWNLOAD=1` is set, and even then needs the model file placed by the user at `.riffstation-data/models/btc_chords.onnx` in the workspace. No tool installs it, so AI chords are not available through the agent unless that file is there.
- The MCP server reads requests from stdin and writes replies to stdout. There is no network listener.
- Tool results carry a `notes` list in plain English. When AI chords were the preferred engine but the built-in detector ran, a note says so (`load_track`, `get_state`, `get_chords`, `set_chord_engine`). Agents should relay notes to the user.

## MCP tools

Session and track:
`load_track`, `get_state`, `save_session`, `open_session`, `list_recent`

Analysis:
`get_chords`, `get_beats`, `get_key_and_tuning`, `edit_chord`, `set_beat_grid`, `set_chord_engine`

Jam Master (tempo, pitch, isolate, metronome):
`set_tempo`, `set_pitch`, `set_isolate`, `set_metronome`, `reset_jam`

Transport and loops:
`play`, `pause`, `stop`, `seek`, `set_loop`, `get_telemetry`

Riff Builder and saved loops:
`set_riff_slices`, `get_riff_preview`, `set_saved_loops`

Export:
`export_audio`

Call `tools/list` for the full schema and description of each.

## CLI

```text
riffstation [--json] [--workspace <DIR>] <COMMAND>

info <INPUT>             duration, tempo, key, tuning, time signature, chord count
chords <INPUT>           chords in time order
beats <INPUT>            beat grid: tempo, time signature, downbeats, beat times
export <INPUT> --out <PATH> [--target full|loop] [--tempo-ratio R] [--pitch N] [--fine C]
       [--isolate] [--loop-start SEC --loop-end SEC] [--bit-depth 16|24]
export-session <SESSION> --target riff|full --out <PATH> [--bit-depth 16|24]
```

`<INPUT>` is an audio file inside the workspace, or the word `demo` for the built-in demo song. Run `riffstation --help` for the full text.

Exit codes: `0` success, `1` failure (message on stderr), `2` usage error (unknown command, missing or malformed arguments). With `--json`, stdout is one JSON document; warnings and errors still go to stderr as plain text.

## Skills

Ready-made instructions for agents live in `agent/skills/`:

- `learn-a-song`: chords with times, tempo and key, plus a practice loop.
- `make-a-backing-track`: build a Riff Builder arrangement and export it as WAV.
- `transpose-and-export`: change key and speed and export as WAV.

Each skill lists the exact tool sequence, what to read back to the user, and what an agent cannot judge (it cannot hear the audio).
