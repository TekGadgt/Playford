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

`layout` draws the whole score as one continuous strip. `layout_pages` lays it out on pages (`PageSize::letter()`, `PageSize::a4()`, or any size): the bars are broken into systems as wide as the page allows, each system but a short last one is stretched to fill the width, and the systems are stacked down pages that lie side by side, as a printed score opens. Ties and slurs that cross a system break are drawn in pieces. `layout_view` lays out the full score or one part on its own; on pages a part's bars of rest in a row are joined into one, with the count above. `svg` draws a display as SVG, and `pdf` as a PDF with a page per page, needing no fonts on the reader's side but the Times every PDF reader has: text Times cannot show (outside Windows Latin 1) is set from the `TextFont`s you pass, in reading order and shaped (`set_text`), as small fonts made of their outlines, so Arabic joins and Devanagari reorders as it should and the text can still be found and copied. Spacing follows duration; beams slope with the music; voices sharing a staff keep apart; slurs arch over the notes between their ends.

The crate reads no files. A font comes in as bytes (`Font::new`, `TextFont::new`), or you use the bundled Bravura (`Font::bravura`, from the default `bravura` feature). The PDF's text is set in the bundled Liberation Serif (the default `serif` feature), which has Times's widths, drawn from its outlines so no font file is embedded; without the feature, the PDF names Times. Fonts for text it cannot show come in as bytes too (`TextFont::new`); the `playford-fonts` crate finds them on the computer or downloads them. Bravura is © Steinberg Media Technologies GmbH and licensed under the SIL Open Font License; see `assets/OFL.txt`. Liberation Serif is © Google and Red Hat, under the same license; see `assets/LiberationSerif-OFL.txt`.

The library API is unstable at 0.1: expect breaking changes between minor versions until 1.0.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option; the bundled font is under the OFL.
