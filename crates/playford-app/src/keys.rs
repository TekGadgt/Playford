//! The key map, as data: which key does what, so it can be listed and, later,
//! changed. Moves are the shell's own commands (`playford shell`'s `next`, `up`, ...),
//! so a key does exactly what typing its command does.

use eframe::egui::{Key, Modifiers};
use playford_core::{BaseValue, Step};
use playford_session::entry::Key as E;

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
    /// Play from the caret or the selection, or stop.
    Play,
    /// Mute or unmute the caret's part.
    Mute,
    /// Solo the caret's part, or end its solo.
    Solo,
    /// Note entry on or off.
    ToggleEntry,
    /// A key of note entry (only while entry is on).
    Entry(E),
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
    b(Key::Slash, CMD, Keys, "keyboard shortcuts (this list)"),
    b(Key::N, NONE, ToggleEntry, "note entry on or off"),
    b(
        Key::Space,
        NONE,
        Play,
        "play from the caret or the selection, or stop",
    ),
    b(Key::P, NONE, Play, "play or stop (also in note entry)"),
    b(Key::M, NONE, Mute, "mute or unmute the caret's part"),
    b(Key::S, NONE, Solo, "solo the caret's part, or end its solo"),
];

/// Keys that work only while note entry is on, ahead of the others: letters write
/// notes rather than doing anything else.
pub const ENTRY_KEYS: &[Binding] = &[
    b(Key::Escape, NONE, ToggleEntry, "leave note entry"),
    b(Key::A, NONE, Entry(E::Letter(Step::A)), "write A"),
    b(Key::B, NONE, Entry(E::Letter(Step::B)), "write B"),
    b(Key::C, NONE, Entry(E::Letter(Step::C)), "write C"),
    b(Key::D, NONE, Entry(E::Letter(Step::D)), "write D"),
    b(Key::E, NONE, Entry(E::Letter(Step::E)), "write E"),
    b(Key::F, NONE, Entry(E::Letter(Step::F)), "write F"),
    b(Key::G, NONE, Entry(E::Letter(Step::G)), "write G"),
    b(Key::R, NONE, Entry(E::Rest), "write a rest"),
    b(
        Key::Num1,
        NONE,
        Entry(E::Value(BaseValue::SixtyFourth)),
        "64th",
    ),
    b(
        Key::Num2,
        NONE,
        Entry(E::Value(BaseValue::ThirtySecond)),
        "32nd",
    ),
    b(
        Key::Num3,
        NONE,
        Entry(E::Value(BaseValue::Sixteenth)),
        "16th",
    ),
    b(
        Key::Num4,
        NONE,
        Entry(E::Value(BaseValue::Eighth)),
        "eighth",
    ),
    b(
        Key::Num5,
        NONE,
        Entry(E::Value(BaseValue::Quarter)),
        "quarter",
    ),
    b(Key::Num6, NONE, Entry(E::Value(BaseValue::Half)), "half"),
    b(Key::Num7, NONE, Entry(E::Value(BaseValue::Whole)), "whole"),
    b(Key::Num8, NONE, Entry(E::Value(BaseValue::Breve)), "breve"),
    b(Key::Period, NONE, Entry(E::Dot), "dot on or off"),
    b(
        Key::Equals,
        NONE,
        Entry(E::Sharp),
        "make the last note sharp",
    ),
    b(Key::Minus, NONE, Entry(E::Flat), "make the last note flat"),
    b(
        Key::Num0,
        NONE,
        Entry(E::Natural),
        "make the last note natural",
    ),
    b(
        Key::Quote,
        NONE,
        Entry(E::OctaveUp),
        "the last note an octave up",
    ),
    b(
        Key::Comma,
        NONE,
        Entry(E::OctaveDown),
        "the last note an octave down",
    ),
    b(
        Key::T,
        NONE,
        Entry(E::Tie),
        "tie: the last notes again, tied",
    ),
    b(Key::Num2, SHIFT, Entry(E::Tuplet(2)), "duplet"),
    b(Key::Num3, SHIFT, Entry(E::Tuplet(3)), "triplet"),
    b(Key::Num4, SHIFT, Entry(E::Tuplet(4)), "quadruplet"),
    b(Key::Num5, SHIFT, Entry(E::Tuplet(5)), "quintuplet"),
    b(Key::Num6, SHIFT, Entry(E::Tuplet(6)), "sextuplet"),
    b(Key::Num7, SHIFT, Entry(E::Tuplet(7)), "septuplet"),
    b(Key::Num9, SHIFT, Entry(E::Tuplet(9)), "nonuplet"),
    b(Key::Num2, ALT, Entry(E::Interval(2)), "add a second above"),
    b(Key::Num3, ALT, Entry(E::Interval(3)), "add a third above"),
    b(Key::Num4, ALT, Entry(E::Interval(4)), "add a fourth above"),
    b(Key::Num5, ALT, Entry(E::Interval(5)), "add a fifth above"),
    b(Key::Num6, ALT, Entry(E::Interval(6)), "add a sixth above"),
    b(Key::Num7, ALT, Entry(E::Interval(7)), "add a seventh above"),
    b(Key::Num8, ALT, Entry(E::Interval(8)), "add an octave above"),
    b(Key::Q, NONE, Entry(E::Chord), "chord mode on or off"),
    b(Key::I, NONE, Entry(E::Insert), "insert or overwrite"),
    b(Key::V, NONE, Entry(E::Voice), "the next voice"),
    b(
        Key::Backspace,
        NONE,
        Entry(E::Back),
        "remove what is before the caret",
    ),
    b(
        Key::Space,
        NONE,
        Entry(E::Skip),
        "move on by the current value",
    ),
];

/// Whether a binding works while another control (the command line, a menu) has
/// the keyboard: the ones that are not about moving in the score, nor undo and redo,
/// which the command line keeps for its own text.
pub fn global(action: Action) -> bool {
    !matches!(
        action,
        Move(..)
            | Extend(..)
            | ClearSelection
            | Where
            | Undo
            | Redo
            | ToggleEntry
            | Entry(_)
            | Play
            | Mute
            | Solo
    )
}

/// The binding for a key pressed with these modifiers.
///
/// With entry on, entry keys come first. A key is matched as the layout names it,
/// then by where it is on the keyboard, so Shift+3 is still 3 where the layout
/// calls it #, and Option+3 is still 3 on a Mac.
pub fn find(key: Key, physical: Option<Key>, mods: Modifiers, entry: bool) -> Option<Action> {
    let pressed = m(mods.command, mods.shift, mods.alt);
    let tables: &[&[Binding]] = if entry { &[ENTRY_KEYS, KEYS] } else { &[KEYS] };
    for k in std::iter::once(key).chain(physical.filter(|p| *p != key)) {
        for table in tables {
            if let Some(b) = table.iter().find(|b| b.key == k && b.mods == pressed) {
                return Some(b.action);
            }
        }
    }
    None
}

/// The group a binding is listed under in the shortcuts guide, by what it does.
/// A new action must be given one here (the match has no catch-all), so the guide
/// grows with the key table.
pub fn group(action: Action) -> &'static str {
    match action {
        Move(..) => "Moving",
        Extend(..) | ClearSelection => "Selecting",
        Where | ReadScreen | SayAll => "Reading",
        Undo | Redo | CommandLine => "Editing",
        ZoomIn | ZoomOut | ZoomReset => "View",
        New | Open | Save | SaveAs | Export | Close => "Files",
        Keys => "Help",
        Play | Mute | Solo => "Playback",
        ToggleEntry => "Note entry",
        Entry(key) => match key {
            E::Letter(_) | E::Rest => "Note entry: writing notes",
            E::Value(_) | E::Dot => "Note entry: values",
            E::Sharp | E::Flat | E::Natural | E::OctaveUp | E::OctaveDown => {
                "Note entry: changing the last note"
            }
            E::Tuplet(_) => "Note entry: tuplets",
            E::Chord | E::Interval(_) => "Note entry: chords",
            E::Tie | E::Insert | E::Voice | E::Back | E::Skip => "Note entry: more",
        },
    }
}

/// A group of the shortcuts guide: its name and its rows, a shortcut and what it does.
pub struct Group {
    pub name: &'static str,
    pub rows: Vec<(String, &'static str)>,
}

/// Every binding, grouped, the groups in the order they first appear in the tables.
pub fn groups() -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for b in KEYS.iter().chain(ENTRY_KEYS) {
        let name = group(b.action);
        let row = (shortcut(b), b.what);
        match groups.iter_mut().find(|g| g.name == name) {
            Some(g) => g.rows.push(row),
            None => groups.push(Group {
                name,
                rows: vec![row],
            }),
        }
    }
    groups
}

/// The first key for an action, as menus show it.
pub fn shortcut_for(action: Action) -> Option<String> {
    KEYS.iter().find(|b| b.action == action).map(shortcut)
}

/// A binding's keys as words, e.g. `Cmd+Shift+S` (`Ctrl` off macOS).
pub fn shortcut(b: &Binding) -> String {
    let mac = cfg!(target_os = "macos");
    let mut name = String::new();
    if b.mods.command {
        name += if mac { "Cmd+" } else { "Ctrl+" };
    }
    if b.mods.alt {
        name += if mac { "Option+" } else { "Alt+" };
    }
    if b.mods.shift {
        name += "Shift+";
    }
    name += match b.key {
        // Punctuation as it is printed on the key.
        Key::Equals => "=",
        Key::Minus => "-",
        Key::Slash => "/",
        Key::Period => ".",
        Key::Comma => ",",
        Key::Quote => "'",
        k => k.name(),
    };
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_is_bound_twice_in_a_table() {
        for table in [KEYS, ENTRY_KEYS] {
            for (i, a) in table.iter().enumerate() {
                for b in &table[i + 1..] {
                    assert!(
                        !(a.key == b.key && a.mods == b.mods),
                        "{:?} {:?} is bound twice",
                        a.key,
                        a.mods
                    );
                }
            }
        }
    }

    #[test]
    fn keys_are_found_with_their_modifiers() {
        let find = |k, m, e| find(k, None, m, e);
        assert_eq!(
            find(Key::ArrowRight, Modifiers::NONE, false),
            Some(Move("next", ""))
        );
        assert_eq!(
            find(Key::ArrowRight, Modifiers::COMMAND, true),
            Some(Move("next", "bar")),
            "moving works during entry too"
        );
        assert_eq!(find(Key::Q, Modifiers::NONE, false), None);
        assert_eq!(find(Key::Q, Modifiers::NONE, true), Some(Entry(E::Chord)));
        assert_eq!(find(Key::Escape, Modifiers::NONE, true), Some(ToggleEntry));
        assert_eq!(
            find(Key::Escape, Modifiers::NONE, false),
            Some(ClearSelection)
        );
        assert_eq!(find(Key::E, Modifiers::COMMAND, true), Some(Export));
        let rows: usize = groups().iter().map(|g| g.rows.len()).sum();
        assert_eq!(
            rows,
            KEYS.len() + ENTRY_KEYS.len(),
            "every key is in the guide"
        );
        assert_eq!(
            shortcut_for(Save).as_deref(),
            Some(if cfg!(target_os = "macos") {
                "Cmd+S"
            } else {
                "Ctrl+S"
            })
        );
    }

    #[test]
    fn a_key_the_layout_renames_is_found_where_it_sits() {
        // Option+3 on a Mac types £, which egui has no key for.
        assert_eq!(
            find(Key::Num3, Some(Key::Num3), Modifiers::ALT, true),
            Some(Entry(E::Interval(3)))
        );
        assert_eq!(
            find(Key::Quote, Some(Key::Num3), Modifiers::SHIFT, true),
            Some(Entry(E::Tuplet(3)))
        );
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
