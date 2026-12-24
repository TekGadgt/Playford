# Playford

An open-source desktop notation editor (scorewriter) in Rust, with AI analysis, AI generation and accessibility at its core.

Status: early development. Milestone 1 (the core) is complete; milestone 2 (theory and AI) is under way. See [docs/DESIGN.md](docs/DESIGN.md) for the design and the decisions so far.

## Layout

| Crate | Purpose |
|---|---|
| `playford-core` | Data model, stable IDs, commands, validation, transactions, undo and previews |
| `playford-theory` | Music theory engine: slices, chords, keys, voice-leading and range checks |
| `playford-io` | Text format, MusicXML, MIDI, native file format |
| `playford-ai` | AI provider adapters and feature pipelines (M2) |
| `playford-cli` | Command-line tool and MCP server |

Each crate may depend only on crates above it in this table.

## Building

```sh
cargo test --workspace
```

## Using the command-line tool

Scores are PTF files ([docs/PTF.md](docs/PTF.md)); commands are JSON, the same commands AI models use (`playford schema` prints them).

```sh
cargo run -p playford-cli -- new song.ptf --part Flute --part "Piano:treble,bass" --bars 8 --time 3/4 --key "G major"
cargo run -p playford-cli -- show song.ptf --bars 1-4 --part Flute
cargo run -p playford-cli -- run song.ptf commands.json      # a transaction, a command, or a list
cargo run -p playford-cli -- apply song.ptf chunk.ptf --dry-run
cargo run -p playford-cli -- check song.ptf
cargo run -p playford-cli -- describe song.ptf --bars 1-4    # in words, for screen readers
cargo run -p playford-cli -- analyze song.ptf                # key, chords, voice-leading and range checks
cargo run -p playford-cli -- export song.ptf                 # MusicXML 4.0, as song.musicxml (or -o FILE)
cargo run -p playford-cli -- export song.ptf -o song.mid     # MIDI
cargo run -p playford-cli -- import score.musicxml           # MusicXML to PTF, listing anything lost
cargo run -p playford-cli -- analyze song.ptf --write        # save the chords as harmony spans
cargo run -p playford-cli -- voice song.ptf --part Piano     # voice the harmony as piano chords (or --style chorale)
cargo run -p playford-cli -- instruments                     # ranges and transpositions
cargo run -p playford-cli -- shell song.ptf                  # interactive: undo, previews, save; `help` inside
```

Commands that change a score print what changed and save in place, or to `-o FILE`; `--dry-run` only prints, `--json` prints the semantic diff as JSON, and `--words` says it in sentences.

`analyze` names the key and key regions, the chord at each change (with alternatives and Roman numerals), and checks the part-writing against common-practice rules and each instrument's range. `--rules` lists the checks, `--off RULE` turns one off, `--slices` lists every change in what sounds, and `--json` gives everything with the IDs of the notes involved.

`export` lets you open a score in another notation program (MuseScore, Dorico, Finale, Sibelius) to see it engraved. Pitches are written as the players read them, so transposing parts appear transposed. Accidentals and simple beaming by beat are worked out for the export.

## Using Playford from an AI agent (MCP)

`playford mcp` is a Model Context Protocol server over standard input and output, so any MCP client (Claude Code, Claude Desktop, Codex, Cursor and others) can read, edit, analyze and voice scores through the same validated commands.

Install the `playford` binary (it goes into `~/.cargo/bin`):

```sh
cargo install --path crates/playford-cli
```

Then register it with your client, pointing `--root` at the folder that holds your scores. For Claude Code:

```sh
claude mcp add playford -- playford mcp --root ~/scores
```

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

- **Only the root folder.** The server reads and writes files inside `--root` (the folder it was started in, if not given) and nowhere else: scores must be `.ptf`, exports `.musicxml` or `.mid`.
- **Changes are saved at once.** Each edit is written to the file as it is made, and can be undone (`undo`) for as long as the server runs. An edit made with `preview: true` is shown first and saved only when accepted.
- **Files can be edited alongside.** If a score changes on disk (in a text editor, say), the server reads it again the next time a tool uses it; its undo history starts again.
- **Exports do not replace files** unless the agent asks with `overwrite: true`.
- **AI tools are off unless you allow them.** `ai_features` and `ai_run` (which ask Claude or GPT with your key, and so cost money) are offered only with `playford mcp --allow-ai`; together they may use at most `--ai-budget` tokens (1,000,000 by default) while the server runs.
- The agent learns the format from the server itself: the `guide` tool gives a workflow, the PTF format and the command schema.

Tools: `guide`, `new_score`, `show_score`, `describe`, `navigate`, `edit` (JSON commands), `apply_chunk` (PTF), `previews`, `undo`, `check_score`, `analyze`, `voice`, `export`, `import_musicxml`, `ai_features`, `ai_run`.

## AI features

Playford can ask a model about a score itself, with Claude (`claude-opus-5-6` by default) or an OpenAI model (`gpt-6.2-sol`), or a local model behind an OpenAI-compatible server.

```sh
ant auth login   # or set ANTHROPIC_API_KEY, ant CLI: https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart
playford ai ask song.ptf "What key is this in, and where does it modulate?"
playford ai ask song.ptf --bars 5-8 "Is the voice leading here correct?"

# OpenAI: set OPENAI_API_KEY, or keep it in the system keychain
playford ai login openai
playford ai ask song.ptf --provider openai "..."

# A local model (Ollama, llama.cpp, LM Studio, vLLM)
playford ai ask song.ptf --provider openai --base-url http://localhost:11434/v1 --model llama3.3 "..."
```

- `playford ai list` lists the features (only `ask` so far); `playford ai run FEATURE SCORE -a name=value` runs any of them. A feature that proposes a change shows it and saves nothing unless `--apply`.
- **Keys stay with their provider.** An Anthropic or OpenAI key is only ever sent to Anthropic or OpenAI. A `--base-url` endpoint gets the key in `PLAYFORD_BASE_URL_API_KEY`, if you set one, and only over `https://` unless it is on this machine.
- `playford ai status` says which keys were found and where (never the keys), the default provider and model, and where the logs are. `PLAYFORD_PROVIDER`, `PLAYFORD_MODEL` and `PLAYFORD_BASE_URL` set the defaults; for the MCP server, set them in its environment.
- **What is sent:** the score (as PTF), its description and Playford's analysis, with your question, to the provider you chose. Claude Opus 5.6 requires your Anthropic organization to keep 30-day data retention; under zero data retention, use `--model claude-opus-5-5`.
- **Logs:** every request and answer is a JSON line in a file per day under your local data folder (`~/Library/Application Support/playford/logs` on macOS), readable only by you. `PLAYFORD_LOG_DIR` moves them; `PLAYFORD_LOG=off` turns them off. Keys are never logged.
- **Cost:** each run is kept to 200,000 tokens (in and out) unless `--max-tokens` says otherwise: requests are sized up before they are sent, and answers are capped to what is left. `--record FILE` saves a run's calls, and `--replay FILE` answers from them without calling a model.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. The license of the GUI app, when it comes, will be decided then.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Playford by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
