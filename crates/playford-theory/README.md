# playford-theory

The music theory engine of [Playford](https://github.com/TekGadgt/playford): the notes sounding at each moment, chord identification with symbols and Roman numerals, key estimation, voice-leading and range checks, and a deterministic voicer that turns chord symbols into notes. There's no AI here: it works out the facts, so that people and models can do the interpreting.

```rust
use playford_theory::{ChordSymbol, identify};

let g7 = ChordSymbol::parse("G7").unwrap();
let tones: Vec<_> = g7.tones().into_iter().map(|(name, _)| name).collect();
let readings = identify(&tones, tones[0], 3);
assert_eq!(readings[0].symbol, "G7");
```

To analyze a whole score, use `playford_theory::analyze` on a `playford_core::Score`.

The library API is unstable at 0.1: expect breaking changes between minor versions until 1.0.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option.
