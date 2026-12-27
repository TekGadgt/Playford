# playford-session

A score being worked on in [Playford](https://github.com/TekGadgt/playford), and what Playford says about it: errors with their place, changes a line each, descriptions in words for screen readers, moving through a score, voicing and undo. The `playford` command-line tool and the browser demo on [playford.app](https://playford.app) share it, so they say the same things word for word. It reads and writes no files.

```rust
use playford_io::ptf;
use playford_session::Session;

let doc = ptf::load(
    "ptf 1
part pno \"Piano\" clefs treble bass
global 1-2: | time 4/4 key C major | |
harmony 1-2: | C:2 Am:2 | Dm7:2 G7:2 |
",
)
.unwrap();
let mut work = Session::new(doc);

let (changes, _notes) = work.voice(&["Piano".to_string()], false, None).unwrap();
assert!(changes.starts_with("Piano staff 1, bar 1, beat 1: added chord C4 E4 G4 half"));

let said = work.step("next", "").unwrap().unwrap();
assert!(said.starts_with("chord C 4, E 4, A 4, half"));

assert!(work.undo().unwrap().starts_with("undo: Voice the harmony"));
```

The library API is unstable at 0.1: expect breaking changes between minor versions until 1.0.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT or Apache-2.0, at your option.
