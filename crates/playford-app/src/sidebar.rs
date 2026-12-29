//! The sidebar (DESIGN §10, M4 phase G): the tools of note entry, for people who
//! work by mouse, beside the score, and the properties at the caret.
//!
//! Its tools are the entry keys' actions, from the key table, named and described
//! by the action list, in the shortcuts guide's groups, so the sidebar, the menus,
//! the guide and the keys cannot disagree. Each tool shows its key, and the ones
//! that are on or off show which: to a screen reader the values are radio buttons
//! and the modes check boxes, each with its key and what it does. Using a tool puts
//! the keyboard back in the score, and so does changing a property.

use eframe::egui::{self, accesskit};
use playford_session::entry::{Entry, Key as E};

use crate::keys::{self, Action};
use crate::props::{self, Change, Props};

/// What was used in the sidebar this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Used {
    Tool(Action),
    Change(Change),
    /// Something to say instead, such as how to write a time signature.
    Say(String),
}

/// The text being typed into the properties, kept between frames, and the
/// properties it was filled from: when the caret moves, it is filled again.
#[derive(Default)]
pub struct Fields {
    seen: Option<Props>,
    time: String,
    per_minute: String,
    beat: usize,
}

impl Fields {
    fn fill(&mut self, p: Option<&Props>) {
        if self.seen.as_ref() == p {
            return;
        }
        self.seen = p.cloned();
        let Some(p) = p else { return };
        self.time = format!("{}/{}", p.time.numerator, p.time.denominator);
        self.per_minute = p
            .tempo
            .as_ref()
            .map_or_else(String::new, |(t, _)| t.per_minute.to_string());
        self.beat = p
            .tempo
            .as_ref()
            .and_then(|(t, _)| props::BEATS.iter().position(|b| props::beat(*b) == t.beat))
            .unwrap_or(0);
    }
}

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

/// The tools in their sections and the properties at the caret, drawn; returns
/// what was used, if anything. `ids` gathers each control's widget ID, so the
/// window knows when the sidebar has the keyboard and where to put it.
pub fn ui(
    ui: &mut egui::Ui,
    s: &State,
    p: Option<&Props>,
    fields: &mut Fields,
    ids: &mut Vec<egui::Id>,
) -> Option<Used> {
    let mut used = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            heading(ui, "At the caret");
            fields.fill(p);
            match p {
                None => {
                    ui.weak("Nothing at the caret.");
                }
                Some(p) => {
                    if let Some(u) = properties(ui, p, fields, ids) {
                        used = Some(u);
                    }
                }
            }
            ui.add_space(6.0);
            ui.separator();
            if s.entry_on {
                let value = playford_core::NoteValue::new(s.entry.value, s.entry.dots);
                let dots = if value.dots > 0 { "dotted " } else { "" };
                ui.weak(format!("{dots}{}, voice {}", value.base.name(), s.voice));
            } else {
                ui.weak("Note entry is off: a tool turns it on.");
            }
            for (heading, tools) in sections() {
                ui.add_space(6.0);
                self::heading(ui, &heading);
                ui.horizontal_wrapped(|ui| {
                    for action in tools {
                        if tool(ui, action, kind(action, s), ids) {
                            used = Some(Used::Tool(action));
                        }
                    }
                });
            }
        });
    used
}

fn heading(ui: &mut egui::Ui, text: &str) {
    let h = ui.label(egui::RichText::new(text).strong());
    ui.ctx().accesskit_node_builder(h.id, |n| {
        n.set_role(accesskit::Role::Heading);
        n.set_level(2);
        n.set_label(text);
    });
}

/// The part, and the clef, key, time and tempo at the caret, the last four to
/// change. A choice changes at once; typed text changes on Enter.
fn properties(
    ui: &mut egui::Ui,
    p: &Props,
    f: &mut Fields,
    ids: &mut Vec<egui::Id>,
) -> Option<Used> {
    let mut used = None;
    ui.label(format!("Bar {}, {}", p.bar, p.part));
    ui.weak(keys::capital(&p.transposition));
    let entered = |ui: &egui::Ui, r: &egui::Response| {
        r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
    };
    egui::Grid::new("properties")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            let label = ui.label("Clef");
            let r = egui::ComboBox::from_id_salt("clef")
                .selected_text(keys::capital(playford_core::clef_words(p.clef)))
                .show_ui(ui, |ui| {
                    for c in props::CLEFS {
                        let words = keys::capital(playford_core::clef_words(c));
                        if ui.selectable_label(c == p.clef, words).clicked() && c != p.clef {
                            used = Some(Used::Change(Change::Clef(c)));
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            ids.push(r.id);
            ui.end_row();

            let label = ui.label("Key");
            let r = egui::ComboBox::from_id_salt("key")
                .selected_text(playford_core::key_words(p.key))
                .height(320.0)
                .show_ui(ui, |ui| {
                    for k in props::keys() {
                        if ui
                            .selectable_label(k == p.key, playford_core::key_words(k))
                            .clicked()
                            && k != p.key
                        {
                            used = Some(Used::Change(Change::Key(k)));
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            ids.push(r.id);
            ui.end_row();

            let label = ui.label("Time");
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut f.time)
                        .hint_text("3/4")
                        .desired_width(60.0),
                )
                .labelled_by(label.id);
            ids.push(r.id);
            if entered(ui, &r) {
                used = Some(match props::parse_time(&f.time) {
                    Some(t) if t == p.time => {
                        Used::Say(format!("already {}", playford_core::time_words(t)))
                    }
                    Some(t) => Used::Change(Change::Time(t)),
                    None => Used::Say("a time signature is written like 3/4".into()),
                });
            }
            ui.end_row();

            let label = ui.label("Tempo");
            ui.horizontal(|ui| {
                let before = f.beat;
                let r = egui::ComboBox::from_id_salt("beat")
                    .selected_text(props::beat(props::BEATS[f.beat]).describe())
                    .show_ui(ui, |ui| {
                        for (i, b) in props::BEATS.iter().enumerate() {
                            ui.selectable_value(&mut f.beat, i, props::beat(*b).describe());
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ids.push(r.id);
                ui.label("=");
                let r = ui
                    .add(
                        egui::TextEdit::singleline(&mut f.per_minute)
                            .hint_text("none")
                            .desired_width(44.0),
                    )
                    .labelled_by(label.id);
                ids.push(r.id);
                // A new beat with a number already there changes at once.
                let beat_changed = f.beat != before && !f.per_minute.trim().is_empty();
                if entered(ui, &r) || beat_changed {
                    used = Some(tempo(p, f));
                }
            });
            ui.end_row();
        });
    if let Some((t, own)) = &p.tempo
        && !own
    {
        ui.weak(format!(
            "{}, from an earlier bar",
            playford_core::tempo_words(t)
        ));
    }
    used
}

/// The tempo the fields say, for this bar: none when the number is left empty.
fn tempo(p: &Props, f: &Fields) -> Used {
    let text = f.per_minute.trim();
    if text.is_empty() {
        return match &p.tempo {
            Some((_, true)) => Used::Change(Change::Tempo(None)),
            _ => Used::Say("no tempo mark in this bar to remove".into()),
        };
    }
    match text.parse::<u16>() {
        Ok(n) if (1..=playford_core::MAX_PER_MINUTE).contains(&n) => {
            Used::Change(Change::Tempo(Some(playford_core::Tempo {
                beat: props::beat(props::BEATS[f.beat]),
                per_minute: n,
                // A mark's words stay with it.
                text: p
                    .tempo
                    .as_ref()
                    .and_then(|(t, own)| own.then(|| t.text.clone()).flatten()),
            })))
        }
        _ => Used::Say(format!(
            "a tempo is beats per minute, 1 to {}",
            playford_core::MAX_PER_MINUTE
        )),
    }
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
