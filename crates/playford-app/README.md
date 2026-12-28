# playford-app

The desktop app for [Playford](https://github.com/TekGadgt/playford). It is early: it opens, draws, reads aloud and saves scores, runs the shell's commands, and has keyboard note entry.

```sh
cargo run --release -p playford-app -- song.ptf    # or a .musicxml file, or nothing for a new score
```

Each score has its own window. Arrow keys move through the score the way `playford shell`'s `next`, `prev`, `up` and `down` do. ⌘L (Ctrl+L elsewhere) goes to the command line, which takes every shell command and `help`; Escape comes back. Space (or P, which also works in note entry) plays from the caret, or the selection, and stops; the caret follows the music without speaking over it, and Escape stops too. M mutes the caret's part and S solos it (both again to undo; the Play menu has the same for every part); a change is heard from the next play. Play → Output sends playback to a MIDI device or another program's MIDI input instead of the built-in synth. Playback needs a SoundFont (`.sf2`): put one in the app's data folder (`~/Library/Application Support/playford` on macOS) or set `PLAYFORD_SOUNDFONT`; none is bundled yet. Help → Keyboard Shortcuts (⌘/, Ctrl+/ elsewhere) lists every key by group, with a filter box; Help → Commands lists the command line's commands. N turns note entry on: 1–8 choose the value (5 is a quarter), A–G write notes at the nearest octave, R a rest, `=` `-` `0` sharp, flat, natural, `'` and `,` an octave up or down, T a tie, Q chord mode, Shift+3 a triplet, V the next voice, I insert mode, Backspace removes, Escape leaves entry. Every move and answer is said through the screen reader without moving focus. ⌘R reads the bars on screen, and ⌘⇧R reads from the caret to the end.

Not published to crates.io; it will ship as an app. Licensed under MIT or Apache-2.0, at your option; the Bravura font it draws with is under the SIL Open Font License.
