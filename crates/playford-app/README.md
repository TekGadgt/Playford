# playford-app

The desktop app for [Playford](https://github.com/TekGadgt/playford). It is early: it opens, draws, reads aloud and saves scores, and runs the shell's commands, but you can't type notes into it yet (that comes in M4 phase E).

```sh
cargo run --release -p playford-app -- song.ptf    # or a .musicxml file, or nothing for a new score
```

Each score has its own window. Arrow keys move through the score the way `playford shell`'s `next`, `prev`, `up` and `down` do. ⌘L (Ctrl+L elsewhere) goes to the command line, which takes every shell command and `help`; Escape comes back. ⌘K lists the keys. Every move and answer is said through the screen reader without moving focus. ⌘R reads the bars on screen, and ⌘⇧R reads from the caret to the end.

Not published to crates.io; it will ship as an app. Licensed under MIT or Apache-2.0, at your option; the Bravura font it draws with is under the SIL Open Font License.
