# playford-fonts

Fonts for [Playford](https://github.com/TekGadgt/playford)'s text in any script. `playford-render` sets text its bundled serif (Liberation Serif) cannot show (Arabic, Hebrew, Devanagari, Chinese and so on) from fonts passed in as bytes; this crate finds them. It looks on the computer first, then among fonts it has downloaded, and for a script neither has a font for it downloads the Noto serif font for that script, once, from Playford's font mirror at `https://fonts.playford.app/`. Each font is checked against its size and SHA-256 before it is kept, in the app's data folder (`playford/fonts`), with its license beside it.

```rust,no_run
use std::collections::BTreeSet;

let chars: BTreeSet<char> = "春の海 مرحبا".chars().collect();
let found = playford_fonts::get(&chars, &playford_fonts::Options::default(), |s| eprintln!("{s}"));
assert!(found.missing.is_empty() || !found.fonts.is_empty());
// found.fonts go to playford_render::pdf, or to playford_render::set_text.
```

`find` looks without downloading and says which fonts it would fetch; `fetch` fetches them (on a thread of your own, say); `get` does both.

The mirror has 25 fonts: Latin, Greek and Cyrillic, Arabic, Hebrew, Armenian, Georgian, Ethiopic, Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam, Sinhala, Thai, Lao, Khmer, Myanmar, Tibetan, and Chinese (Simplified and Traditional), Japanese and Korean. Chinese characters fetch the Japanese font beside kana, the Korean one beside Hangul, the Traditional Chinese one beside Bopomofo, and the Simplified one otherwise. They come from the [Noto project](https://github.com/notofonts) and are under the SIL Open Font License; each is kept on the mirror beside its license as `<file>.license.txt`.

`PLAYFORD_FONT_DOWNLOADS=0` turns downloads off, and `PLAYFORD_FONT_MIRROR` names another mirror (a URL ending in `/`) with the same files.

The library API is unstable before 1.0: expect breaking changes between minor versions.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option; the fonts it downloads are under the OFL.
