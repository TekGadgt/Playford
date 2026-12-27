# playford-core

The core of [Playford](https://github.com/TekGadgt/playford), an open-source scorewriter in Rust: the score model, stable IDs, commands, validation, transactions, undo and previews. It has no UI and depends on no other Playford crate.

Every change to a score is a `Command` run through a `Document`. Commands are plain JSON, the same JSON AI models write, and a transaction of commands succeeds or fails as a whole.

```rust
use playford_core::{Command, Document, Transaction};
use serde_json::json;

let mut doc = Document::new();
let commands: Vec<Command> = serde_json::from_value(json!([
    {"command": "add_part", "name": "Flute"},
    {"command": "insert_measures", "count": 2},
]))
.unwrap();
doc.apply(&Transaction { label: "Start a flute part".into(), commands })
    .unwrap();
assert_eq!(doc.score().measure_count(), 2);

doc.undo().unwrap();
assert_eq!(doc.score().measure_count(), 0);
```

The library API is unstable at 0.1: expect breaking changes between minor versions until 1.0.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option.
