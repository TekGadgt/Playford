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
cargo run -p playford-cli -- instruments                     # ranges and transpositions
cargo run -p playford-cli -- shell song.ptf                  # interactive: undo, previews, save; `help` inside
```

Commands that change a score print what changed and save in place, or to `-o FILE`; `--dry-run` only prints, `--json` prints the semantic diff as JSON, and `--words` says it in sentences.

`analyze` names the key and key regions, the chord at each change (with alternatives and Roman numerals), and checks the part-writing against common-practice rules and each instrument's range. `--rules` lists the checks, `--off RULE` turns one off, `--slices` lists every change in what sounds, and `--json` gives everything with the IDs of the notes involved.

`export` lets you open a score in another notation program (MuseScore, Dorico, Finale, Sibelius) to see it engraved. Pitches are written as the players read them, so transposing parts appear transposed. Accidentals and simple beaming by beat are worked out for the export.

## License

Not chosen yet.
