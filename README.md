# Playford

An open-source desktop notation editor (scorewriter) in Rust, with AI analysis, AI generation and accessibility at its core.

Status: early development. Milestone 1 (the core) is complete; milestone 2 (theory and AI) is under way. Milestone 3 compiles the engine to WebAssembly for a demo on playford.app; the desktop app is milestone 4. See [docs/DESIGN.md](docs/DESIGN.md) for the design and the decisions so far.

## Layout

| Crate | Purpose |
|---|---|
| `playford-core` | Data model, stable IDs, commands, validation, transactions, undo and previews |
| `playford-theory` | Music theory engine: slices, chords, keys, voice-leading and range checks |
| `playford-io` | Text format, MusicXML, MIDI, native file format |
| `playford-session` | A score being worked on, and what Playford says about it (shared by the CLI and the browser) |
| `playford-render` | Engraving: a score laid out as positioned glyphs, lines and curves with the IDs they draw, and SVG |
| `playford-fonts` | Fonts for text in any script: found on the computer, or downloaded once from Playford's font mirror |
| `playford-wasm` | The engine as WebAssembly, for the demo on playford.app (not published) |
| `playford-ai` | AI provider adapters and feature pipelines (M2) |
| `playford` (in `crates/playford-cli`) | Command-line tool and MCP server |
| `playford-app` | The desktop app, early: a window per score, keyboard and screen reader first (not published) |

Each crate may depend only on crates above it in this table.

## Building

```sh
cargo test --workspace
```

## Trying it out

Install the `playford` binary (it goes into `~/.cargo/bin`, which should be on your `PATH`; it needs Rust 1.94.1 or later):

```sh
cargo install --locked playford
```

Or, from a clone of this repository, `cargo install --locked --path crates/playford-cli` (`--locked` builds with the versions in `Cargo.lock`, the ones tested; without it, Cargo picks the newest of each and may note some that need a newer Rust).

Write a score that has only chord symbols, as `prog.ptf`:

```
ptf 1
title "Try me"
part pno "Piano" clefs treble bass

global 1-4: | time 4/4 key C major | | | |
harmony 1-4: | C:2 Am:2 | Dm7:2 G7:2 | Em:2 A7:2 | Dm:1 |
```

Then voice it, check it, and look at it:

```sh
playford voice prog.ptf --part Piano      # write the chords out as notes in the piano part
playford analyze prog.ptf                 # the key, the chord labels, the voice-leading checks
playford describe prog.ptf --full         # every note in sentences, a bar to a line
playford export prog.ptf -o prog.musicxml # open in MuseScore, Dorico and so on, to see and hear it
playford shell prog.ptf                   # edit it interactively, with undo; type `help`, or `type 5 c d e` to write notes
```

`--part` takes the part's name ("Piano"), not its short ID. Commands that change a score also take `--dry-run` (show the change, save nothing) and `-o other.ptf` (save elsewhere), so you can try things freely. None of this calls an AI model or costs anything; for that, see [AI features](#ai-features).

## Using the command-line tool

Scores are PTF files ([crates/playford-cli/docs/PTF.md](crates/playford-cli/docs/PTF.md)); commands are JSON, the same commands AI models use (`playford schema` prints them).

```sh
cargo run -p playford -- new song.ptf --part Flute --part "Piano:treble,bass" --bars 8 --time 3/4 --key "G major"
cargo run -p playford -- show song.ptf --bars 1-4 --part Flute
cargo run -p playford -- run song.ptf commands.json      # a transaction, a command, or a list
cargo run -p playford -- apply song.ptf chunk.ptf --dry-run
cargo run -p playford -- check song.ptf
cargo run -p playford -- describe song.ptf --bars 1-4    # in words, for screen readers
cargo run -p playford -- analyze song.ptf                # key, chords, voice-leading and range checks
cargo run -p playford -- export song.ptf                 # MusicXML 4.0, as song.musicxml (or -o FILE)
cargo run -p playford -- export song.ptf -o song.mid     # MIDI
cargo run -p playford -- export song.ptf -o song.svg     # a drawing, with Playford's own engraving
cargo run -p playford -- import score.musicxml           # MusicXML to PTF, listing anything lost
cargo run -p playford -- analyze song.ptf --write        # save the chords as harmony spans
cargo run -p playford -- voice song.ptf --part Piano     # voice the harmony as piano chords (or --style chorale)
cargo run -p playford -- voice q.ptf --part Oboe --part Horn --part Bassoon --rest "Bassoon: 5-8"
                                                             # voice into several parts, one sitting out for bars 5-8
cargo run -p playford -- voice song.ptf --part Piano --pattern "alberti 8"   # or repeated 4, broken 16, broken down 8
cargo run -p playford -- instruments                     # ranges and transpositions
cargo run -p playford -- shell song.ptf                  # interactive: undo, previews, save; `help` inside
```

Commands that change a score print what changed and save in place, or to `-o FILE`; `--dry-run` only prints, `--json` prints the semantic diff as JSON, and `--words` says it in sentences.

`analyze` names the key and key regions, the chord at each change (with alternatives and Roman numerals), and checks the part-writing against common-practice rules and each instrument's range. `--rules` lists the checks, `--off RULE` turns one off, `--slices` lists every change in what sounds, and `--json` gives everything with the IDs of the notes involved.

`export` lets you open a score in another notation program (MuseScore, Dorico, Finale, Sibelius) to see it engraved. Pitches are written as the players read them, so transposing parts appear transposed. Accidentals and simple beaming by beat are worked out for the export. `export song.ptf -o song.svg` (or `--format svg`) draws the score with Playford's own engraving: one long strip, still plain.

## Using Playford from an AI agent (MCP)

`playford mcp` is a Model Context Protocol server over standard input and output, so any MCP client (Claude Code, Claude Desktop, Codex, Antigravity, Cursor and others) can read, edit, analyze and voice scores through the same validated commands.

Install the `playford` binary (it goes into `~/.cargo/bin`):

```sh
cargo install --locked playford
```

Then register it with your client, pointing `--root` at the folder that holds your scores. For Claude Code:

```sh
claude mcp add playford -- playford mcp --root ~/scores
```

For Codex:

```sh
codex mcp add playford -- playford mcp --root ~/scores
```

or, in `~/.codex/config.toml`:

```toml
[mcp_servers.playford]
command = "/Users/you/.cargo/bin/playford"
args = ["mcp", "--root", "/Users/you/scores"]
```

For the Antigravity CLI (the `--` keeps `agy` from reading `--root` as its own option; `agy mcp list` or `/mcp` shows whether it connected):

```sh
agy mcp add playford -- ~/.cargo/bin/playford mcp --root ~/scores
```

This goes in `~/.gemini/config/mcp_config.json`, for every project; for one project only, put the JSON below in its `.agents/mcp_config.json`.

For clients configured with JSON (Claude Desktop's `claude_desktop_config.json`, Cursor's `mcp.json` and similar), use the full path to the binary:

```json
{
  "mcpServers": {
    "playford": {
      "command": "/Users/you/.cargo/bin/playford",
      "args": ["mcp", "--root", "/Users/you/scores"]
    }
  }
}
```

Then ask the agent something like "make a new score for flute and piano in G major and write an eight-bar melody", "describe bars 1 to 4", or "analyze the harmony and voice it for piano".

What to know:

- **Only the root folder.** The server reads and writes files inside `--root` (the folder it was started in, if not given) and nowhere else: scores must be `.ptf`, exports `.musicxml`, `.mid` or `.svg`.
- **Changes are saved at once.** Each edit is written to the file as it is made, and can be undone (`undo`) for as long as the server runs. An edit made with `preview: true` is shown first and saved only when accepted. Before a file's first save in a session, the server copies it as it was to `playford/backups/<date>/` in your local data folder (`~/Library/Application Support` on macOS) and says where; copies older than 30 days are cleared. `PLAYFORD_BACKUP_DIR` moves them, and `PLAYFORD_BACKUP_DIR=off` keeps none.
- **Files can be edited alongside.** If a score changes on disk (in a text editor, say), the server reads it again the next time a tool uses it; its undo history starts again.
- **Exports do not replace files** unless the agent asks with `overwrite: true`.
- **AI tools are off unless you allow them.** `ai_features` and `ai_run` (which ask Claude or GPT with your key, and so cost money) are offered only with `playford mcp --allow-ai`; together they may use at most `--ai-budget` tokens (1,000,000 by default) while the server runs. Add the flags to the server's arguments, for example `playford mcp --root ~/scores --allow-ai --ai-budget 50000`. The agent already is a model and can usually work from the free tools; these are off because an agent (or text in a score someone sent you) could otherwise spend on your account without asking.
- **Keys for the AI tools** come from the [settings file](#keys-and-settings) or the keychain, since MCP clients often start servers without your shell's environment.
- The agent learns the format from the server itself: the `guide` tool gives a workflow, the PTF format and the command schema.

Tools: `guide`, `new_score`, `show_score`, `describe`, `navigate`, `edit` (JSON commands), `apply_chunk` (PTF), `previews`, `undo`, `check_score`, `analyze`, `voice`, `export`, `import_musicxml`, `ai_features`, `ai_run`.

## AI features

Playford can ask a model about a score itself, with Claude (`claude-opus-5-6` by default) or an OpenAI model (`gpt-6.2-sol`), or a local model behind an OpenAI-compatible server.

### Claude

```sh
ant auth login   # or set ANTHROPIC_API_KEY, ant CLI: https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart
playford ai status   # says a key was found, and where (never the key)
playford ai ask song.ptf "What key is this in, and where does it modulate?"
playford ai ask song.ptf --bars 5-8 "Is the voice leading here correct?" --max-tokens 30000
```

To install the `ant` CLI: `curl -fsSL https://platform.claude.com/install/ant.sh | sh`. Instead of signing in you can keep an API key with `playford ai login anthropic` (in the system keychain) or in the [settings file](#keys-and-settings).

### OpenAI

Make an API key at <https://platform.openai.com/api-keys>, then keep it in the keychain (typing is hidden) and name the provider:

```sh
playford ai login openai
playford ai ask song.ptf --provider openai "What key is this in?"
playford ai ask song.ptf --provider openai --model gpt-6.2 "..."   # another model
```

`OPENAI_API_KEY` in the environment or the settings file works too. With only an OpenAI key and no Anthropic one, OpenAI is the default and `--provider` can be left out; `PLAYFORD_PROVIDER=openai` makes it the default either way. `playford ai logout openai` removes the key from the keychain.

### A local model

Any OpenAI-compatible server (Ollama, llama.cpp, LM Studio, vLLM) works, with no key:

```sh
playford ai ask song.ptf --provider openai --base-url http://localhost:11434/v1 --model llama3.3 "..."
```

A key for such a server goes in `PLAYFORD_BASE_URL_API_KEY`; your Anthropic or OpenAI key is never sent to it.

### Keys and settings

Playford reads its settings from environment variables, then from a settings file of `NAME=VALUE` lines, the way a `.env` file is written. It doesn't need to be set system-wide. The file is:

- `~/Library/Application Support/playford/env` on macOS
- `~/.config/playford/env` on Linux
- `%APPDATA%\playford\env` on Windows
- or wherever `PLAYFORD_ENV_FILE` points (`PLAYFORD_ENV_FILE=off` reads none)

```sh
# Keys (or use `ant auth login` / `playford ai login` instead)
ANTHROPIC_API_KEY=sk-ant-...
OPENAI_API_KEY=sk-...
# Defaults
PLAYFORD_PROVIDER=anthropic
PLAYFORD_MODEL=claude-opus-5-6
```

Only Playford's settings are read from it (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY` and `PLAYFORD_*`); anything else is ignored with a warning. A variable set in the environment wins over the file. Make the file readable only by you (`chmod 600`); Playford warns if others can read it. It is never read from the current folder, so a folder of scores you were sent cannot change where your keys or logs go. `playford ai status` shows which file it read.

### What to know

- `playford ai list` lists the features; `playford ai run FEATURE SCORE -a name=value` runs any of them. A feature that proposes a change shows it and saves nothing unless `--apply`.
- `ask` answers a question. `harmony` reads the harmony as an analyst would and proposes it as the score's harmony layer: chords with their harmonic rhythm, non-chord tones left out, applied chords, modulations and cadences, each with a Roman numeral, a confidence and a one-line reason. Every chord it claims is checked against the notes that actually sound, and a wrong one goes back to the model to fix. `playford ai run harmony song.ptf --bars 1-16 -a style=jazz` (`style` defaults to common practice; `-a notes=...` tells it anything it should know). Chord symbols already in the score are not shown to the model, so they cannot sway its reading.
- `harmonize` writes a chord progression for bars that have a melody, a bass or nothing yet, and Playford's voicer writes it out for the ensemble: a solo with piano, a wind quintet, a string trio, up to eight voices. A two-staff part (a piano) takes four voices; any other part takes one, in its instrument's comfortable range (Playford knows the common instruments and voices by name). The voices go under and around the melody, which counts toward each chord. By default it writes into the one empty piano, or else every part with nothing in those bars; `-a into="Oboe, Clarinet, Horn, Bassoon"` names the parts, highest first. `-a texture=chorale` gives two voices a staff, `-a voice=false` writes only the chord symbols, and `-a replace=true` lets it write over a part that already has notes. Every chord is checked against the melody (a note at a chord's start, or held through most of it, must be in the chord unless the model marks it as a suspension or similar) and against what the voicer can voice, and the preview lists what the voice-leading checks find. `playford ai run harmonize tune.ptf --bars 1-8 -a style=hymn`.
- **Keys stay with their provider.** An Anthropic or OpenAI key is only ever sent to Anthropic or OpenAI. A `--base-url` endpoint gets the key in `PLAYFORD_BASE_URL_API_KEY`, if you set one, and only over `https://` unless it is on this machine.
- `playford ai status` says which keys were found and where (never the keys), the default provider and model, and where the logs are. `PLAYFORD_PROVIDER`, `PLAYFORD_MODEL` and `PLAYFORD_BASE_URL` set the defaults, in the environment or the settings file.
- **What is sent:** the score (as PTF), its description and Playford's analysis, with your question, to the provider you chose. Claude Opus 5.6 requires your Anthropic organization to keep 30-day data retention; under zero data retention, use `--model claude-opus-5-5`.
- **Logs:** every request and answer is a JSON line in a file per day under your local data folder (`~/Library/Application Support/playford/logs` on macOS), readable only by you. `PLAYFORD_LOG_DIR` moves them; `PLAYFORD_LOG=off` turns them off. Days older than 30 are deleted (`PLAYFORD_LOG_DAYS` changes that). Keys are never logged.
- **Cost:** each run is kept to 200,000 tokens (in and out) unless `--max-tokens` says otherwise: requests are sized up before they are sent, and answers are capped to what is left. `--record FILE` saves a run's calls, and `--replay FILE` answers from them without calling a model.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. The license of the GUI app, when it comes, will be decided then.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Playford by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
