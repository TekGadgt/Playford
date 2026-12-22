# Playford

An open-source desktop notation editor (scorewriter) in Rust, with AI analysis, AI generation and accessibility at its core.

Status: early development (milestone 1, the core). See [docs/DESIGN.md](docs/DESIGN.md) for the design and the decisions so far.

## Layout

| Crate | Purpose |
|---|---|
| `playford-core` | Data model, stable IDs, commands, validation, transactions, undo and previews |
| `playford-theory` | Music theory engine (M2) |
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
cargo run -p playford-cli -- export song.ptf                 # MusicXML 4.0, as song.musicxml (or -o FILE)
cargo run -p playford-cli -- shell song.ptf                  # interactive: undo, previews, save; `help` inside
```

Commands that change a score print what changed and save in place, or to `-o FILE`; `--dry-run` only prints, and `--json` prints the semantic diff as JSON.

`export` lets you open a score in another notation program (MuseScore, Dorico, Finale, Sibelius) to see it engraved. Pitches are written as the players read them, so transposing parts appear transposed. Accidentals and simple beaming by beat are worked out for the export.

## License

Not chosen yet.
