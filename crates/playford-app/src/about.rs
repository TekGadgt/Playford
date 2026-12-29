//! Help → About Playford: the full logo, the name, the version, and whose work is
//! inside.

use eframe::egui::{self, RichText};

use crate::logo::Logo;
use crate::theme;

/// Draws the window if `open`; it closes with its button (Escape is the app's).
/// Returns whether it was closed this frame.
pub fn ui(ctx: &egui::Context, open: &mut bool, logo: &Logo) -> bool {
    if !*open {
        return false;
    }
    let mut still = true;
    egui::Window::new("About Playford")
        .open(&mut still)
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                // The logo beside the name is decorative: the name says it.
                logo.show(ui, 96.0);
                ui.label(
                    RichText::new("Playford")
                        .font(egui::FontId::new(40.0, theme::heading()))
                        .color(ui.visuals().text_color()),
                );
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.add_space(8.0);
                ui.label(
                    "A scorewriter: write music from the keyboard, hear it, \
                     and read it with a screen reader. AI help is optional and \
                     uses your own key.",
                );
                ui.add_space(8.0);
                let accent = theme::palette(ctx).accent;
                ui.hyperlink_to(
                    RichText::new("playford.app").underline().color(accent),
                    "https://playford.app/",
                );
                ui.add_space(12.0);
                ui.label(
                    RichText::new(
                        "Playford is free software under the MIT or Apache 2.0 \
                         license. Its music font is Bravura, © Steinberg Media \
                         Technologies; its type is Atkinson Hyperlegible, © the \
                         Braille Institute of America, IM Fell English, © Igino \
                         Marini, and, in the score, Liberation Serif, © Google and \
                         Red Hat; text in other scripts may use Noto fonts. All \
                         are under the SIL Open Font License.",
                    )
                    .small()
                    .color(ui.visuals().weak_text_color()),
                );
            });
        });
    if !still {
        *open = false;
        return true;
    }
    false
}
