# playford-io

File formats for [Playford](https://github.com/TekGadgt/playford): PTF, Playford's plain-text score format, plus MusicXML 4.0 import and export and MIDI export. [The PTF reference](https://github.com/TekGadgt/playford/blob/main/crates/playford-cli/docs/PTF.md) describes the format.

```rust
use playford_io::ptf;

let doc = ptf::load(
    "ptf 1
part fl \"Flute\" clefs treble
global 1-2: | time 3/4 key G major | |
fl 1-2: | G5:4 A5:8 B5:8 C6:4 | D6:2. |
",
)
.unwrap();

let text = ptf::write(doc.score(), &ptf::WriteOptions::default());
assert!(text.contains("G5:4 A5:8 B5:8 C6:4"));

let musicxml = playford_io::musicxml::export(doc.score()).unwrap();
let midi: Vec<u8> = playford_io::midi::export(doc.score());
assert!(musicxml.contains("<score-partwise"));
assert!(midi.starts_with(b"MThd"));
```

Errors in PTF text come back as a list, each with its line, column, bar and a hint.

The library API is unstable at 0.1: expect breaking changes between minor versions until 1.0.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option.
