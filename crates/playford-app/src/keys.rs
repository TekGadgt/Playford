//! The actions, and the key map, as data: what each action is called and what it
//! does ([`name`], [`what`]), and which key does it, so the menus, the sidebar, the
//! shortcuts guide and the keys cannot disagree. Moves are the shell's own commands
//! (`playford shell`'s `next`, `up`, ...), so a key does exactly what typing its
//! command does.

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
    FitPage,
    FitSpread,
    New,
    Open,
    Save,
    SaveAs,
    Export,
    Close,
    Keys,
    /// Play from the caret or the selection, or stop.
    Play,
    /// Play the whole score from its start.
    PlayFromStart,
    /// Mute or unmute the caret's part.
    Mute,
    /// Solo the caret's part, or end its solo.
    Solo,
    /// Note entry on or off.
    ToggleEntry,
    /// A key of note entry (only while entry is on).
    Entry(E),
    /// Give the keyboard to the next pane (the score, the sidebar, the command
    /// line), or the one before.
    NextPane,
    PrevPane,
    /// Show or hide the AI panel, and go to it.
    Ai,
    /// Stop the AI run under way.
    StopAi,
    /// Make the AI change on show the score's, as one undo step.
    Accept,
    /// Set the AI changes on offer aside.
    Reject,
    /// Show the next of several AI changes on offer, or the one before.
    NextChoice,
    PrevChoice,
    /// Play from a bar before the AI change on show to its end.
    PlayChoice,
    /// Show or hide the tools, the AI panel, or the command line and its output.
    ToggleTools,
    ToggleAiPanel,
    ToggleBottom,
    /// Lay the score out on pages, or as one long line.
    PageView,
    /// Show the next part on its own (after the last, the full score again).
    NextPartView,
    /// Show the part before on its own.
    PrevPartView,
    /// Hide every panel, or bring back the ones hidden that way.
    ScoreOnly,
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
const CMD_ALT: Mods = m(true, false, true);

pub struct Binding {
    pub key: Key,
    pub mods: Mods,
    pub action: Action,
}

const fn b(key: Key, mods: Mods, action: Action) -> Binding {
    Binding { key, mods, action }
}

use Action::*;

/// Every key, in the order the key list shows them.
pub const KEYS: &[Binding] = &[
    b(Key::ArrowRight, NONE, Move("next", "")),
    b(Key::ArrowLeft, NONE, Move("prev", "")),
    b(Key::ArrowRight, CMD, Move("next", "bar")),
    b(Key::ArrowLeft, CMD, Move("prev", "bar")),
    b(Key::Home, NONE, Move("start", "")),
    b(Key::End, NONE, Move("end", "")),
    b(Key::Home, CMD, Move("first", "")),
    b(Key::End, CMD, Move("last", "")),
    b(Key::ArrowUp, NONE, Move("up", "")),
    b(Key::ArrowDown, NONE, Move("down", "")),
    b(Key::ArrowUp, CMD, Move("prev", "part")),
    b(Key::ArrowDown, CMD, Move("next", "part")),
    b(Key::ArrowUp, ALT, Move("prev", "voice")),
    b(Key::ArrowDown, ALT, Move("next", "voice")),
    b(Key::ArrowRight, SHIFT, Extend("next", "")),
    b(Key::ArrowLeft, SHIFT, Extend("prev", "")),
    b(Key::ArrowRight, CMD_SHIFT, Extend("next", "bar")),
    b(Key::ArrowLeft, CMD_SHIFT, Extend("prev", "bar")),
    b(Key::Home, SHIFT, Extend("start", "")),
    b(Key::End, SHIFT, Extend("end", "")),
    b(Key::ArrowUp, SHIFT, Extend("up", "")),
    b(Key::ArrowDown, SHIFT, Extend("down", "")),
    b(Key::Escape, NONE, ClearSelection),
    b(Key::W, NONE, Where),
    b(Key::R, CMD, ReadScreen),
    b(Key::R, CMD_SHIFT, SayAll),
    b(Key::Z, CMD, Undo),
    b(Key::Z, CMD_SHIFT, Redo),
    b(Key::Y, CMD, Redo),
    b(Key::L, CMD, CommandLine),
    b(Key::Equals, CMD, ZoomIn),
    b(Key::Plus, CMD, ZoomIn),
    b(Key::Minus, CMD, ZoomOut),
    b(Key::Num0, CMD, ZoomReset),
    b(Key::Num9, CMD, FitPage),
    b(Key::Num8, CMD, FitSpread),
    b(Key::N, CMD, New),
    b(Key::O, CMD, Open),
    b(Key::S, CMD, Save),
    b(Key::S, CMD_SHIFT, SaveAs),
    b(Key::E, CMD, Export),
    b(Key::W, CMD, Close),
    b(Key::Slash, CMD, Keys),
    b(Key::F6, NONE, NextPane),
    b(Key::F6, SHIFT, PrevPane),
    b(Key::A, CMD_SHIFT, Ai),
    b(Key::Period, CMD, StopAi),
    b(Key::Enter, CMD, Accept),
    b(Key::Backspace, CMD, Reject),
    b(Key::CloseBracket, CMD, NextChoice),
    b(Key::OpenBracket, CMD, PrevChoice),
    b(Key::P, SHIFT, PlayChoice),
    b(Key::Num1, CMD_ALT, ToggleTools),
    b(Key::Num2, CMD_ALT, ToggleAiPanel),
    b(Key::Num3, CMD_ALT, ToggleBottom),
    b(Key::Num0, CMD_ALT, ScoreOnly),
    b(Key::P, CMD_ALT, PageView),
    b(Key::CloseBracket, CMD_ALT, NextPartView),
    b(Key::OpenBracket, CMD_ALT, PrevPartView),
    b(Key::N, NONE, ToggleEntry),
    b(Key::Space, NONE, Play),
    b(Key::Space, SHIFT, PlayFromStart),
    b(Key::P, NONE, Play),
    b(Key::M, NONE, Mute),
    b(Key::S, NONE, Solo),
];

/// Keys that work only while note entry is on, ahead of the others: letters write
/// notes rather than doing anything else. In the order the sidebar and the guide
/// show them: values first, as a note's value is chosen before its pitch.
pub const ENTRY_KEYS: &[Binding] = &[
    b(Key::Escape, NONE, ToggleEntry),
    b(Key::Num1, NONE, Entry(E::Value(BaseValue::SixtyFourth))),
    b(Key::Num2, NONE, Entry(E::Value(BaseValue::ThirtySecond))),
    b(Key::Num3, NONE, Entry(E::Value(BaseValue::Sixteenth))),
    b(Key::Num4, NONE, Entry(E::Value(BaseValue::Eighth))),
    b(Key::Num5, NONE, Entry(E::Value(BaseValue::Quarter))),
    b(Key::Num6, NONE, Entry(E::Value(BaseValue::Half))),
    b(Key::Num7, NONE, Entry(E::Value(BaseValue::Whole))),
    b(Key::Num8, NONE, Entry(E::Value(BaseValue::Breve))),
    b(Key::Period, NONE, Entry(E::Dot)),
    b(Key::A, NONE, Entry(E::Letter(Step::A))),
    b(Key::B, NONE, Entry(E::Letter(Step::B))),
    b(Key::C, NONE, Entry(E::Letter(Step::C))),
    b(Key::D, NONE, Entry(E::Letter(Step::D))),
    b(Key::E, NONE, Entry(E::Letter(Step::E))),
    b(Key::F, NONE, Entry(E::Letter(Step::F))),
    b(Key::G, NONE, Entry(E::Letter(Step::G))),
    b(Key::R, NONE, Entry(E::Rest)),
    b(Key::Equals, NONE, Entry(E::Sharp)),
    b(Key::Minus, NONE, Entry(E::Flat)),
    b(Key::Num0, NONE, Entry(E::Natural)),
    b(Key::Quote, NONE, Entry(E::OctaveUp)),
    b(Key::Comma, NONE, Entry(E::OctaveDown)),
    b(Key::Num2, SHIFT, Entry(E::Tuplet(2))),
    b(Key::Num3, SHIFT, Entry(E::Tuplet(3))),
    b(Key::Num4, SHIFT, Entry(E::Tuplet(4))),
    b(Key::Num5, SHIFT, Entry(E::Tuplet(5))),
    b(Key::Num6, SHIFT, Entry(E::Tuplet(6))),
    b(Key::Num7, SHIFT, Entry(E::Tuplet(7))),
    b(Key::Num9, SHIFT, Entry(E::Tuplet(9))),
    b(Key::Num2, ALT, Entry(E::Interval(2))),
    b(Key::Num3, ALT, Entry(E::Interval(3))),
    b(Key::Num4, ALT, Entry(E::Interval(4))),
    b(Key::Num5, ALT, Entry(E::Interval(5))),
    b(Key::Num6, ALT, Entry(E::Interval(6))),
    b(Key::Num7, ALT, Entry(E::Interval(7))),
    b(Key::Num8, ALT, Entry(E::Interval(8))),
    b(Key::Q, NONE, Entry(E::Chord)),
    b(Key::T, NONE, Entry(E::Tie)),
    b(Key::I, NONE, Entry(E::Insert)),
    b(Key::V, NONE, Entry(E::Voice)),
    b(Key::Backspace, NONE, Entry(E::Back)),
    b(Key::Space, NONE, Entry(E::Skip)),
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
            | PlayFromStart
            | Mute
            | Solo
            | Accept
            | Reject
            | PlayChoice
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
        ZoomIn | ZoomOut | ZoomReset | FitPage | FitSpread | NextPane | PrevPane | ToggleTools
        | ToggleAiPanel | ToggleBottom | ScoreOnly | PageView | NextPartView | PrevPartView => {
            "View"
        }
        New | Open | Save | SaveAs | Export | Close => "Files",
        Keys => "Help",
        Play | PlayFromStart | Mute | Solo => "Playback",
        Ai | StopAi | Accept | Reject | NextChoice | PrevChoice | PlayChoice => "AI",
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

/// Where a move goes, in words: "next bar", "staff above".
fn target(verb: &str, arg: &str) -> &'static str {
    match (verb, arg) {
        ("next", "") => "next event",
        ("prev", "") => "previous event",
        ("next", "bar") => "next bar",
        ("prev", "bar") => "previous bar",
        ("start", _) => "start of the bar",
        ("end", _) => "end of the bar",
        ("first", _) => "start of the score",
        ("last", _) => "end of the score",
        ("up", _) => "staff above",
        ("down", _) => "staff below",
        ("prev", "part") => "part above",
        ("next", "part") => "part below",
        ("prev", "voice") => "previous voice",
        ("next", "voice") => "next voice",
        _ => "somewhere else",
    }
}

/// A number's tuplet name: 3 is a triplet.
fn tuplet(n: u8) -> &'static str {
    match n {
        2 => "duplet",
        3 => "triplet",
        4 => "quadruplet",
        5 => "quintuplet",
        6 => "sextuplet",
        7 => "septuplet",
        8 => "octuplet",
        9 => "nonuplet",
        _ => "tuplet",
    }
}

/// A diatonic interval's name: 3 is a third.
fn interval(n: u8) -> &'static str {
    match n {
        2 => "second",
        3 => "third",
        4 => "fourth",
        5 => "fifth",
        6 => "sixth",
        7 => "seventh",
        8 => "octave",
        _ => "interval",
    }
}

pub fn capital(words: &str) -> String {
    let mut c = words.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// What an action is called on a menu or a button: "Save As…", "Triplet".
pub fn name(action: Action) -> String {
    match action {
        Move(v, a) => capital(target(v, a)),
        Extend(v, a) => format!("Select to the {}", target(v, a)),
        ClearSelection => "Clear Selection".into(),
        Where => "Where Am I".into(),
        ReadScreen => "Read the Screen".into(),
        SayAll => "Read to the End".into(),
        Undo => "Undo".into(),
        Redo => "Redo".into(),
        CommandLine => "Command Line".into(),
        ZoomIn => "Zoom In".into(),
        ZoomOut => "Zoom Out".into(),
        ZoomReset => "Actual Size".into(),
        FitPage => "Fit Page".into(),
        FitSpread => "Fit Two Pages".into(),
        New => "New".into(),
        Open => "Open…".into(),
        Save => "Save".into(),
        SaveAs => "Save As…".into(),
        Export => "Export…".into(),
        Close => "Close".into(),
        Keys => "Keyboard Shortcuts".into(),
        Play => "Play".into(),
        PlayFromStart => "Play from the Start".into(),
        Mute => "Mute Part".into(),
        Solo => "Solo Part".into(),
        ToggleEntry => "Note Entry".into(),
        NextPane => "Next Pane".into(),
        PrevPane => "Previous Pane".into(),
        Ai => "Go to the AI Panel".into(),
        StopAi => "Stop the AI".into(),
        Accept => "Accept".into(),
        Reject => "Reject".into(),
        NextChoice => "Next Choice".into(),
        PrevChoice => "Previous Choice".into(),
        PlayChoice => "Play the Change".into(),
        ToggleTools => "Tools".into(),
        ToggleAiPanel => "AI Panel".into(),
        ToggleBottom => "Command Line and Output".into(),
        ScoreOnly => "Score Only".into(),
        PageView => "Page View".into(),
        NextPartView => "Next Part".into(),
        PrevPartView => "Previous Part".into(),
        Entry(key) => match key {
            E::Letter(s) => s.letter().to_string(),
            E::Rest => "Rest".into(),
            E::Value(v) => capital(v.name()),
            E::Dot => "Dot".into(),
            E::Sharp => "Sharp".into(),
            E::Flat => "Flat".into(),
            E::Natural => "Natural".into(),
            E::OctaveUp => "Octave Up".into(),
            E::OctaveDown => "Octave Down".into(),
            E::Tie => "Tie".into(),
            E::Tuplet(n) => capital(tuplet(n)),
            E::Interval(n) => capital(interval(n)),
            E::Chord => "Chord".into(),
            E::Insert => "Insert".into(),
            E::Voice => "Next Voice".into(),
            E::Back => "Remove Previous".into(),
            E::Skip => "Move On".into(),
        },
    }
}

/// What an action does, in words: the shortcuts guide's rows and the sidebar's
/// spoken descriptions.
pub fn what(action: Action) -> String {
    match action {
        Move(v, a) => target(v, a).into(),
        Extend(v, a) => format!("select to the {}", target(v, a)),
        ClearSelection => "clear the selection".into(),
        Where => "say everything about where the caret is".into(),
        ReadScreen => "read the bars on screen".into(),
        SayAll => "read from the caret to the end".into(),
        Undo => "undo".into(),
        Redo => "redo".into(),
        CommandLine => "go to the command line (Escape comes back)".into(),
        ZoomIn => "zoom in".into(),
        ZoomOut => "zoom out".into(),
        ZoomReset => "actual size".into(),
        FitPage => "zoom so the page with the caret fits the window, in page view".into(),
        FitSpread => {
            "zoom so two pages side by side, as the score opens, fit the window, in page view"
                .into()
        }
        New => "new score, in a new window".into(),
        Open => "open a score".into(),
        Save => "save".into(),
        SaveAs => "save as".into(),
        Export => "export as MusicXML, MIDI or SVG".into(),
        Close => "close the window".into(),
        Keys => "keyboard shortcuts (this list)".into(),
        Play => "play from the caret or the selection, or stop".into(),
        PlayFromStart => "play the whole score from its start".into(),
        Mute => "mute or unmute the caret's part".into(),
        Solo => "solo the caret's part, or end its solo".into(),
        ToggleEntry => "note entry on or off".into(),
        NextPane => "the next pane: score, tools, AI, command line".into(),
        PrevPane => "the pane before".into(),
        Ai => "show or hide the AI panel, and go to it".into(),
        StopAi => "stop the AI run under way".into(),
        Accept => "make the AI's change on show part of the score (one undo step)".into(),
        Reject => "set the AI's changes on offer aside".into(),
        NextChoice => "show the next of the AI's changes on offer".into(),
        PrevChoice => "show the one before".into(),
        PlayChoice => "play the AI's change on show, from a bar before it".into(),
        ToggleTools => "show or hide the tools".into(),
        ToggleAiPanel => "show or hide the AI panel".into(),
        ToggleBottom => "show or hide the command line and its output".into(),
        ScoreOnly => "hide every panel, or bring them back".into(),
        PageView => "lay the score out on pages, or as one long line".into(),
        NextPartView => "show the next part on its own, or the full score after the last".into(),
        PrevPartView => "show the part before on its own, or the full score".into(),
        Entry(key) => match key {
            E::Letter(s) => format!("write {}", s.letter()),
            E::Rest => "write a rest".into(),
            E::Value(v) => v.name().into(),
            E::Dot => "dot on or off".into(),
            E::Sharp => "make the last note sharp".into(),
            E::Flat => "make the last note flat".into(),
            E::Natural => "make the last note natural".into(),
            E::OctaveUp => "the last note an octave up".into(),
            E::OctaveDown => "the last note an octave down".into(),
            E::Tie => "tie: the last notes again, tied".into(),
            E::Tuplet(n) => tuplet(n).into(),
            E::Interval(n) => format!(
                "add {} {} above",
                if n == 8 { "an" } else { "a" },
                interval(n)
            ),
            E::Chord => "chord mode on or off".into(),
            E::Insert => "insert or overwrite".into(),
            E::Voice => "the next voice".into(),
            E::Back => "remove what is before the caret".into(),
            E::Skip => "move on by the current value".into(),
        },
    }
}

/// A group of the shortcuts guide: its name and its rows, a shortcut and what it does.
pub struct Group {
    pub name: &'static str,
    pub rows: Vec<(String, String)>,
}

/// Every binding, grouped, the groups in the order they first appear in the tables.
pub fn groups() -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for b in KEYS.iter().chain(ENTRY_KEYS) {
        let name = group(b.action);
        let row = (shortcut(b), what(b.action));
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

/// The first key for an action, as menus and the sidebar show it.
pub fn shortcut_for(action: Action) -> Option<String> {
    KEYS.iter()
        .chain(ENTRY_KEYS)
        .find(|b| b.action == action)
        .map(shortcut)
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
    fn every_action_has_a_name_and_words() {
        for b in KEYS.iter().chain(ENTRY_KEYS) {
            assert!(!name(b.action).is_empty());
            assert!(!what(b.action).is_empty());
            if let Move(v, a) | Extend(v, a) = b.action {
                assert_ne!(target(v, a), "somewhere else", "{v} {a}");
            }
        }
        assert_eq!(name(Entry(E::Tuplet(3))), "Triplet");
        assert_eq!(what(Entry(E::Interval(8))), "add an octave above");
        assert_eq!(name(Entry(E::Value(BaseValue::Sixteenth))), "16th");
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
