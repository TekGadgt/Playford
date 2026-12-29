# playford

The command-line tool for [Playford](https://github.com/TekGadgt/playford), an open-source scorewriter built around accessibility and AI. Scores are plain text ([PTF](https://github.com/TekGadgt/playford/blob/main/crates/playford-cli/docs/PTF.md)). You can read them in words with a screen reader, analyze their harmony and voice-leading, voice chord symbols as notes, edit them with undo, and export them to MusicXML and MIDI. It also runs as an MCP server, so AI agents can work on scores through the same validated commands.

## Installing

```sh
cargo install --locked playford
```

This needs Rust 1.94.1 or later ([rustup.rs](https://rustup.rs)). The `playford` binary goes into `~/.cargo/bin`.

## First use

Save this as `prog.ptf`. It's a score with only chord symbols:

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
playford export prog.ptf -o prog.mid      # MIDI
playford export prog.ptf -o prog.pdf      # engraved, on the score's paper (Letter unless it says `paper a4`), to print
playford export prog.ptf -o prog.svg      # the same as a picture (--paper letter, a4 or strip overrides the score's)
playford export prog.ptf --part Flute -o flute.pdf  # one part, as its player reads it
playford shell prog.ptf                   # edit it interactively, with undo; type `help`
playford --help                           # every command
playford --version                        # the version, under Playford's logo in a terminal (PLAYFORD_NO_LOGO=1 leaves it out)
```

Commands that change a score also take `--dry-run` (show the change, save nothing) and `-o other.ptf` (save elsewhere). None of these call an AI model or cost anything. A PDF with text in a script the computer has no font for (Arabic, Devanagari, Chinese and so on) downloads the Noto font for it once from Playford's font mirror, says so, and keeps it; `PLAYFORD_FONT_DOWNLOADS=0` turns that off.

## More

- [Using the command-line tool](https://github.com/TekGadgt/playford#using-the-command-line-tool): every command
- [Using Playford from an AI agent (MCP)](https://github.com/TekGadgt/playford#using-playford-from-an-ai-agent-mcp): `playford mcp` with Claude Code, Codex, Cursor and others
- [AI features](https://github.com/TekGadgt/playford#ai-features): `playford ai`, with your own Claude or OpenAI key, or a local model
- [The PTF format](https://github.com/TekGadgt/playford/blob/main/crates/playford-cli/docs/PTF.md)

Playford is before 1.0 and still changing: commands and the PTF format may change between versions.

Licensed under MIT or Apache-2.0, at your option.
