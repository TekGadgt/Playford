//! The sidebar (DESIGN §10, M4 phase G): the tools of note entry, for people who
//! work by mouse, beside the score.
//!
//! Its tools are the entry keys' actions, from the key table, named and described
//! by the action list, in the shortcuts guide's groups, so the sidebar, the menus,
//! the guide and the keys cannot disagree. Each tool shows its key, and the ones
//! that are on or off show which: to a screen reader the values are radio buttons
//! and the modes check boxes, each with its key and what it does. Using a tool puts
//! the keyboard back in the score.

use eframe::egui::{self, accesskit};
use playford_session::entry::{Entry, Key as E};

use crate::keys::{self, Action};

/// What the tools show: whether entry is on, its state, and the caret's voice.
pub struct State<'a> {
    pub entry_on: bool,
    pub entry: &'a Entry,
    pub voice: u8,
}

/// How a tool reads to a screen reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It does something each time.
    Button,
    /// One of a set, one of which is chosen (the values).
    Choice(bool),
    /// On or off (entry, the dot, chord mode, insert).
    Mode(bool),
}

/// How a tool reads, from the state.
pub fn kind(action: Action, s: &State) -> Kind {
    match action {
        Action::ToggleEntry => Kind::Mode(s.entry_on),
        Action::Entry(E::Value(v)) => Kind::Choice(s.entry.value == v),
        Action::Entry(E::Dot) => Kind::Mode(s.entry.dots > 0),
        Action::Entry(E::Chord) => Kind::Mode(s.entry.chord),
        Action::Entry(E::Insert) => Kind::Mode(s.entry.insert),
        _ => Kind::Button,
    }
}

/// The sidebar's sections: a heading and its tools, in the key table's order.
pub fn sections() -> Vec<(String, Vec<Action>)> {
    let mut out: Vec<(String, Vec<Action>)> =
        vec![("Note entry".into(), vec![Action::ToggleEntry])];
    for b in keys::ENTRY_KEYS {
        if !matches!(b.action, Action::Entry(_)) {
            continue;
        }
        let group = keys::group(b.action);
        let heading = keys::capital(group.strip_prefix("Note entry: ").unwrap_or(group));
        match out.iter_mut().find(|(h, _)| *h == heading) {
            Some((_, tools)) if !tools.contains(&b.action) => tools.push(b.action),
            Some(_) => {}
            None => out.push((heading, vec![b.action])),
        }
    }
    out
}

/// The tools in their sections, drawn; returns the tool used, if any. `ids`
/// gathers each tool's widget ID, so the window knows when the sidebar has the
/// keyboard and where to put it.
pub fn ui(ui: &mut egui::Ui, s: &State, ids: &mut Vec<egui::Id>) -> Option<Action> {
    let mut used = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if s.entry_on {
                let value = playford_core::NoteValue::new(s.entry.value, s.entry.dots);
                let dots = if value.dots > 0 { "dotted " } else { "" };
                ui.weak(format!("{dots}{}, voice {}", value.base.name(), s.voice));
            } else {
                ui.weak("Note entry is off: a tool turns it on.");
            }
            for (heading, tools) in sections() {
                ui.add_space(6.0);
                let h = ui.label(egui::RichText::new(&heading).strong());
                ui.ctx().accesskit_node_builder(h.id, |n| {
                    n.set_role(accesskit::Role::Heading);
                    n.set_level(2);
                    n.set_label(heading);
                });
                ui.horizontal_wrapped(|ui| {
                    for action in tools {
                        if tool(ui, action, kind(action, s), ids) {
                            used = Some(action);
                        }
                    }
                });
            }
        });
    used
}

/// One tool: a button with its name and key. Returns whether it was used.
fn tool(ui: &mut egui::Ui, action: Action, kind: Kind, ids: &mut Vec<egui::Id>) -> bool {
    let name = keys::name(action);
    let key = keys::shortcut_for(action);
    let on = matches!(kind, Kind::Choice(true) | Kind::Mode(true));
    let mut button = egui::Button::new(&name).selected(on);
    // A letter's key is its name: shown once.
    if let Some(k) = key.as_ref().filter(|k| **k != name) {
        button = button.shortcut_text(egui::RichText::new(k).weak());
    }
    let r = ui.add(button).on_hover_text(keys::what(action));
    ids.push(r.id);
    let what = keys::what(action);
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_label(name);
        n.set_description(what);
        if let Some(k) = key {
            n.set_keyboard_shortcut(k);
        }
        let toggled = |on: bool| {
            if on {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            }
        };
        match kind {
            Kind::Button => {}
            Kind::Choice(on) => {
                n.set_role(accesskit::Role::RadioButton);
                n.set_toggled(toggled(on));
            }
            Kind::Mode(on) => {
                n.set_role(accesskit::Role::CheckBox);
                n.set_toggled(toggled(on));
            }
        }
    });
    r.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_has_every_entry_tool_once_in_the_guide_s_groups() {
        let sections = sections();
        let tools: Vec<Action> = sections.iter().flat_map(|(_, t)| t.clone()).collect();
        let entry = keys::ENTRY_KEYS
            .iter()
            .filter(|b| matches!(b.action, Action::Entry(_)))
            .count();
        assert_eq!(tools.len(), entry + 1, "every entry key, and entry itself");
        let headings: Vec<&str> = sections.iter().map(|(h, _)| h.as_str()).collect();
        assert_eq!(
            headings,
            [
                "Note entry",
                "Writing notes",
                "Values",
                "Changing the last note",
                "More",
                "Tuplets",
                "Chords"
            ]
        );
    }

    #[test]
    fn tools_that_are_on_or_off_say_which() {
        let entry = Entry::default();
        let s = State {
            entry_on: false,
            entry: &entry,
            voice: 1,
        };
        assert_eq!(kind(Action::ToggleEntry, &s), Kind::Mode(false));
        assert_eq!(
            kind(
                Action::Entry(E::Value(playford_core::BaseValue::Quarter)),
                &s
            ),
            Kind::Choice(true)
        );
        assert_eq!(kind(Action::Entry(E::Dot), &s), Kind::Mode(false));
        assert_eq!(kind(Action::Entry(E::Tie), &s), Kind::Button);
    }
}
