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

## License

Not chosen yet.
