//! The key map, as data: which key does what, so it can be listed and, later,
//! changed. Moves are the shell's own commands (`playford shell`'s `next`, `up`, ...),
//! so a key does exactly what typing its command does.

use eframe::egui::{Key, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A shell moving command: verb and argument.
    Move(&'static str, &'static str),
    /// The same move, keeping the other end of the selection where it is.
    Extend(&'static str, &'static str),
    ClearSelection,
    Where,
    ReadScreen,
    SayAll,
    Undo,
    Redo,
    CommandLine,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    New,
    Open,
    Save,
    SaveAs,
    Export,
    Close,
    Keys,
}

/// Which modifiers a binding needs. `command` is ⌘ on macOS and Ctrl elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mods {
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
}

const fn m(command: bool, shift: bool, alt: bool) -> Mods {
    Mods {
        command,
        shift,
        alt,
    }
}

const NONE: Mods = m(false, false, false);
const CMD: Mods = m(true, false, false);
const SHIFT: Mods = m(false, true, false);
const CMD_SHIFT: Mods = m(true, true, false);
const ALT: Mods = m(false, false, true);

pub struct Binding {
    pub key: Key,
    pub mods: Mods,
    pub action: Action,
    pub what: &'static str,
}

const fn b(key: Key, mods: Mods, action: Action, what: &'static str) -> Binding {
    Binding {
        key,
        mods,
        action,
        what,
    }
}

use Action::*;

/// Every key, in the order the key list shows them.
pub const KEYS: &[Binding] = &[
    b(
        Key::ArrowRight,
        NONE,
        Move("next", ""),
        "next event in this voice",
    ),
    b(
        Key::ArrowLeft,
        NONE,
        Move("prev", ""),
        "previous event in this voice",
    ),
    b(Key::ArrowRight, CMD, Move("next", "bar"), "next bar"),
    b(Key::ArrowLeft, CMD, Move("prev", "bar"), "previous bar"),
    b(Key::Home, NONE, Move("start", ""), "start of the bar"),
    b(Key::End, NONE, Move("end", ""), "end of the bar"),
    b(Key::Home, CMD, Move("first", ""), "start of the score"),
    b(Key::End, CMD, Move("last", ""), "end of the score"),
    b(Key::ArrowUp, NONE, Move("up", ""), "staff above"),
    b(Key::ArrowDown, NONE, Move("down", ""), "staff below"),
    b(Key::ArrowUp, CMD, Move("prev", "part"), "part above"),
    b(Key::ArrowDown, CMD, Move("next", "part"), "part below"),
    b(Key::ArrowUp, ALT, Move("prev", "voice"), "previous voice"),
    b(Key::ArrowDown, ALT, Move("next", "voice"), "next voice"),
    b(
        Key::ArrowRight,
        SHIFT,
        Extend("next", ""),
        "select to the next event",
    ),
    b(
        Key::ArrowLeft,
        SHIFT,
        Extend("prev", ""),
        "select to the previous event",
    ),
    b(
        Key::ArrowRight,
        CMD_SHIFT,
        Extend("next", "bar"),
        "select to the next bar",
    ),
    b(
        Key::ArrowLeft,
        CMD_SHIFT,
        Extend("prev", "bar"),
        "select to the previous bar",
    ),
    b(
        Key::Home,
        SHIFT,
        Extend("start", ""),
        "select to the start of the bar",
    ),
    b(
        Key::End,
        SHIFT,
        Extend("end", ""),
        "select to the end of the bar",
    ),
    b(
        Key::ArrowUp,
        SHIFT,
        Extend("up", ""),
        "select to the staff above",
    ),
    b(
        Key::ArrowDown,
        SHIFT,
        Extend("down", ""),
        "select to the staff below",
    ),
    b(Key::Escape, NONE, ClearSelection, "clear the selection"),
    b(
        Key::W,
        NONE,
        Where,
        "say everything about where the caret is",
    ),
    b(Key::R, CMD, ReadScreen, "read the bars on screen"),
    b(Key::R, CMD_SHIFT, SayAll, "read from the caret to the end"),
    b(Key::Z, CMD, Undo, "undo"),
    b(Key::Z, CMD_SHIFT, Redo, "redo"),
    b(Key::Y, CMD, Redo, "redo"),
    b(
        Key::L,
        CMD,
        CommandLine,
        "go to the command line (Escape comes back)",
    ),
    b(Key::Equals, CMD, ZoomIn, "zoom in"),
    b(Key::Plus, CMD, ZoomIn, "zoom in"),
    b(Key::Minus, CMD, ZoomOut, "zoom out"),
    b(Key::Num0, CMD, ZoomReset, "actual size"),
    b(Key::N, CMD, New, "new score, in a new window"),
    b(Key::O, CMD, Open, "open a score"),
    b(Key::S, CMD, Save, "save"),
    b(Key::S, CMD_SHIFT, SaveAs, "save as"),
    b(Key::E, CMD, Export, "export as MusicXML, MIDI or SVG"),
    b(Key::W, CMD, Close, "close the window"),
    b(Key::K, CMD, Keys, "list the keys"),
];

/// Whether a binding works while another control (the command line, a menu) has
/// the keyboard: the ones that are not about moving in the score, nor undo and redo,
/// which the command line keeps for its own text.
pub fn global(action: Action) -> bool {
    !matches!(
        action,
        Move(..) | Extend(..) | ClearSelection | Where | Undo | Redo
    )
}

/// The binding for a key pressed with these modifiers.
pub fn find(key: Key, mods: Modifiers) -> Option<Action> {
    let pressed = m(mods.command, mods.shift, mods.alt);
    KEYS.iter()
        .find(|b| b.key == key && b.mods == pressed)
        .map(|b| b.action)
}

/// The key list, a binding to a line.
pub fn list() -> String {
    let cmd = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    KEYS.iter()
        .map(|b| {
            let mut name = String::new();
            if b.mods.command {
                name += cmd;
                name += "+";
            }
            if b.mods.alt {
                name += if cfg!(target_os = "macos") {
                    "Option+"
                } else {
                    "Alt+"
                };
            }
            if b.mods.shift {
                name += "Shift+";
            }
            name += b.key.name();
            format!("{name}: {}", b.what)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_is_bound_twice() {
        for (i, a) in KEYS.iter().enumerate() {
            for b in &KEYS[i + 1..] {
                assert!(
                    !(a.key == b.key && a.mods == b.mods),
                    "{:?} {:?} is bound twice",
                    a.key,
                    a.mods
                );
            }
        }
    }

    #[test]
    fn keys_are_found_with_their_modifiers() {
        assert_eq!(
            find(Key::ArrowRight, Modifiers::NONE),
            Some(Move("next", ""))
        );
        assert_eq!(
            find(Key::ArrowRight, Modifiers::COMMAND),
            Some(Move("next", "bar"))
        );
        assert_eq!(find(Key::Q, Modifiers::NONE), None);
        assert!(list().lines().count() == KEYS.len());
    }

    #[test]
    fn every_move_is_a_shell_command() {
        let doc = playford_io::ptf::load(
            "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1: | time 2/4 |\nfl 1: | C5:4 D5:4 |\n",
        )
        .unwrap();
        let mut work = playford_session::Session::new(doc);
        for b in KEYS {
            if let Move(v, a) | Extend(v, a) = b.action {
                assert!(work.step(v, a).is_some(), "{v} {a}");
            }
        }
    }
}
