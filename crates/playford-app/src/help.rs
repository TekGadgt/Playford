//! The help window: the keyboard shortcuts, from the key table so they are always
//! the keys that work, and the command line's commands.
//!
//! It is a window inside the score's window, not a window of its own, because only
//! the main window is accessible (see `app.rs`). Each shortcut is one row, read as
//! "Cmd+S: save"; each group's name is a heading, so a screen reader can jump from
//! group to group.

use eframe::egui::{self, FontId, TextFormat, accesskit, text::LayoutJob};

use crate::editor::HelpPage;
use crate::keys;

pub struct Help {
    pub open: bool,
    pub page: HelpPage,
    filter: String,
    /// Put the keyboard in the filter box next frame.
    focus_filter: bool,
}

/// What the window did this frame, for the app to act on.
pub enum Done {
    Nothing,
    /// Closed: give the keyboard back to the score.
    Closed,
    /// Something worth saying, such as how many shortcuts the filter leaves.
    Say(String),
}

impl Help {
    pub fn new() -> Help {
        Help {
            open: false,
            page: HelpPage::Keys,
            filter: String::new(),
            focus_filter: false,
        }
    }

    /// Opens the window at `page`, the keyboard in its filter box. Returns what to
    /// say on opening.
    pub fn show_page(&mut self, page: HelpPage) -> String {
        self.open = true;
        self.page = page;
        self.focus_filter = true;
        match page {
            HelpPage::Keys => format!(
                "Keyboard shortcuts, {} of them. Type to filter; Escape closes.",
                self.count()
            ),
            HelpPage::Commands => format!(
                "Commands of the command line. Escape closes; {} goes to the command line.",
                command_line_key()
            ),
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.filter.clear();
    }

    /// The shortcuts the filter leaves.
    fn count(&self) -> usize {
        shown(&self.filter).iter().map(|g| g.rows.len()).sum()
    }

    /// Draws the window if it is open. `commands` is the command list.
    pub fn ui(&mut self, ctx: &egui::Context, commands: &str) -> Done {
        if !self.open {
            return Done::Nothing;
        }
        let mut open = true;
        let mut done = Done::Nothing;
        egui::Window::new("Help")
            .open(&mut open)
            .collapsible(false)
            .default_size([560.0, 460.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.page, HelpPage::Keys, "Keyboard Shortcuts");
                    ui.selectable_value(&mut self.page, HelpPage::Commands, "Commands");
                });
                ui.separator();
                match self.page {
                    HelpPage::Keys => done = self.keys_page(ui),
                    HelpPage::Commands => commands_page(ui, commands),
                }
            });
        if !open {
            self.close();
            done = Done::Closed;
        }
        done
    }

    fn keys_page(&mut self, ui: &mut egui::Ui) -> Done {
        let mut done = Done::Nothing;
        ui.horizontal(|ui| {
            let label = ui.label("Filter:");
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("a key or a word, e.g. tuplet or Shift")
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
            if self.focus_filter {
                r.request_focus();
                self.focus_filter = false;
            }
            if r.changed() {
                done = Done::Say(match self.count() {
                    0 => "no shortcuts match".into(),
                    1 => "1 shortcut".into(),
                    n => format!("{n} shortcuts"),
                });
            }
        });
        ui.add_space(4.0);
        let groups = shown(&self.filter);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                if groups.is_empty() {
                    ui.label("No shortcut matches.");
                }
                let mono = FontId::monospace(13.0);
                // The widest of all keys, so the column stays put as the filter
                // changes.
                let width = keys::groups()
                    .iter()
                    .flat_map(|g| &g.rows)
                    .map(|(k, _)| k.chars().count())
                    .max()
                    .unwrap_or(0)
                    + 2;
                let colour = ui.visuals().text_color();
                for g in &groups {
                    ui.add_space(6.0);
                    let h = ui.label(egui::RichText::new(g.name).strong().size(15.0));
                    ui.ctx().accesskit_node_builder(h.id, |n| {
                        n.set_role(accesskit::Role::Heading);
                        n.set_level(2);
                        n.set_label(g.name);
                    });
                    for (key, what) in &g.rows {
                        let mut job = LayoutJob::default();
                        let text = |font: FontId| TextFormat {
                            font_id: font,
                            color: colour,
                            ..Default::default()
                        };
                        job.append(&format!("{key:width$}"), 0.0, text(mono.clone()));
                        job.append(what, 0.0, text(FontId::proportional(14.0)));
                        let r = ui.label(job);
                        // Read as one row, without the padding. egui puts a label's text
                        // in the node's value; the label is set too, for readers that
                        // look there.
                        let said = format!("{key}: {what}");
                        ui.ctx().accesskit_node_builder(r.id, |n| {
                            n.set_label(said.clone());
                            n.set_value(said);
                        });
                    }
                }
            });
        done
    }
}

fn commands_page(ui: &mut egui::Ui, commands: &str) {
    ui.label(format!(
        "Type these on the command line ({}; Escape comes back to the score).",
        command_line_key()
    ));
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let r = ui.add(
                egui::TextEdit::multiline(&mut { commands })
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            );
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_label("Commands"));
        });
}

/// The key that goes to the command line, as this platform writes it.
fn command_line_key() -> String {
    keys::shortcut_for(keys::Action::CommandLine).unwrap_or_else(|| "the command line key".into())
}

/// The groups and rows a filter leaves: a row stays if every word of the filter is
/// in its keys, its words or its group's name, ignoring case.
pub fn shown(filter: &str) -> Vec<keys::Group> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    keys::groups()
        .into_iter()
        .filter_map(|mut g| {
            let group = g.name.to_lowercase();
            g.rows.retain(|(k, w)| {
                let row = format!("{} {} {group}", k.to_lowercase(), w.to_lowercase());
                words.iter().all(|word| row.contains(word.as_str()))
            });
            (!g.rows.is_empty()).then_some(g)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_keeps_rows_with_every_word() {
        let all: usize = shown("").iter().map(|g| g.rows.len()).sum();
        assert_eq!(all, keys::KEYS.len() + keys::ENTRY_KEYS.len());
        let tuplets = shown("tuplet");
        assert_eq!(tuplets.len(), 1, "one group");
        assert_eq!(tuplets[0].rows.len(), 7);
        let triplet = shown("SHIFT 3");
        assert!(
            triplet
                .iter()
                .flat_map(|g| &g.rows)
                .any(|(_, w)| *w == "triplet")
        );
        assert!(shown("no such thing").is_empty());
    }
}
