# playford-render

Engraving for [Playford](https://github.com/TekGadgt/playford): a score laid out as SMuFL glyphs, lines, beams, curves and text, measured in staff spaces. Each item is tagged with the part of the score it draws (an event, a note, a slur, a bar), so a program can draw the display and also find what was clicked. It writes SVG too, the way `playford export --format svg` does.

```rust
use playford_render::{Font, Owner, layout, svg, DEFAULT_SCALE};

let doc = playford_io::ptf::load(
    "ptf 1
part fl \"Flute\" clefs treble
global 1: | time 4/4 key G major |
fl 1: | G4:8 A4:8 B4:4 D5:2 |
",
)
.unwrap();
let font = Font::bravura();
let display = layout(doc.score(), &font);

// ID to box, and box back to ID: each notehead is found again by its place.
let heads: Vec<_> = display.items.iter().filter(|i| matches!(i.owner, Owner::Note(..))).collect();
assert_eq!(heads.len(), 4);
for head in heads {
    let b = head.bounds;
    assert_eq!(display.hit((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0, 0.0), Some(head.owner));
}

let picture = svg(&display, &font, DEFAULT_SCALE);
assert!(picture.starts_with("<svg"));
```

The layout is still plain. The whole score is drawn as one continuous strip, with simple spacing in proportion to duration and straight beams. It will improve one feature at a time behind the same display list.

The crate reads no files. A font comes in as bytes (`Font::new`), or you use the bundled Bravura (`Font::bravura`, from the default `bravura` feature). Bravura is © Steinberg Media Technologies GmbH and licensed under the SIL Open Font License; see `assets/OFL.txt`.

The library API is unstable at 0.1: expect breaking changes between minor versions until 1.0.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option; the bundled font is under the OFL.
