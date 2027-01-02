//! The look of the window, from Playford's brand guide (`playford-brand/BRAND.md`
//! in the website's repository): ivory, ink, madder and brown in the light theme,
//! ink, ivory, light madder and ochre in the dark one, following the system's
//! unless View → Appearance says otherwise. The score is always black on white,
//! in both, with a border in the secondary colour; brand colours never go on it.

use eframe::egui::{self, Color32, CornerRadius, Shadow, Stroke, Theme, ThemePreference};

/// A theme's colours, as the brand guide gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// The window behind everything.
    pub bg: Color32,
    /// Text, and the logo's P and f.
    pub text: Color32,
    /// The logo's staff lines, links, buttons that are on, and focus.
    pub accent: Color32,
    /// Text on the accent.
    pub on_accent: Color32,
    /// Rules, captions and small details.
    pub secondary: Color32,
    /// Buttons and other controls, a step from the background.
    pub control: Color32,
    /// A control under the pointer.
    pub hovered: Color32,
    /// Where text is typed.
    pub field: Color32,
    /// Selected text, under the text colour.
    pub selection: Color32,
}

pub const IVORY: Color32 = Color32::from_rgb(0xF3, 0xEE, 0xE2);
pub const INK: Color32 = Color32::from_rgb(0x29, 0x23, 0x32);
pub const MADDER: Color32 = Color32::from_rgb(0xA1, 0x28, 0x20);
pub const LIGHT_MADDER: Color32 = Color32::from_rgb(0xF0, 0x91, 0x7F);
pub const BROWN: Color32 = Color32::from_rgb(0x7A, 0x5A, 0x3A);
pub const OCHRE: Color32 = Color32::from_rgb(0xCC, 0xA7, 0x78);

pub const LIGHT: Palette = Palette {
    bg: IVORY,
    text: INK,
    accent: MADDER,
    on_accent: IVORY,
    secondary: BROWN,
    control: Color32::from_rgb(0xE4, 0xDC, 0xCB),
    hovered: Color32::from_rgb(0xD8, 0xCE, 0xB9),
    field: Color32::from_rgb(0xFB, 0xF8, 0xF1),
    selection: Color32::from_rgb(0xEC, 0xC8, 0xC0),
};

pub const DARK: Palette = Palette {
    bg: INK,
    text: IVORY,
    accent: LIGHT_MADDER,
    on_accent: INK,
    secondary: OCHRE,
    control: Color32::from_rgb(0x3B, 0x34, 0x47),
    hovered: Color32::from_rgb(0x4A, 0x42, 0x58),
    field: Color32::from_rgb(0x1E, 0x19, 0x25),
    selection: Color32::from_rgb(0x6A, 0x3A, 0x42),
};

/// What is behind and on the score, the same in both themes.
pub mod score {
    use eframe::egui::Color32;

    pub const PAPER: Color32 = Color32::WHITE;
    pub const NOTES: Color32 = Color32::BLACK;
    /// The caret's band when the score has the keyboard, and its outline.
    pub const CARET: Color32 = Color32::from_rgb(0xC6, 0xD9, 0xF7);
    pub const CARET_EDGE: Color32 = Color32::from_rgb(0x1F, 0x5B, 0xD6);
    /// The caret's band when the keyboard is elsewhere, and its outline.
    pub const CARET_IDLE: Color32 = Color32::from_rgb(0xE2, 0xE2, 0xE2);
    pub const CARET_IDLE_EDGE: Color32 = Color32::from_rgb(0x76, 0x76, 0x76);
    /// The selection's band.
    pub const SELECTION: Color32 = Color32::from_rgb(0xDD, 0xE8, 0xFB);
    /// The inks of a change on offer: what it adds and what it changes. Green
    /// and purple stay apart for most colour blindness; each change is also
    /// underlined (dashed for a change) and said.
    pub const ADDED: Color32 = Color32::from_rgb(20, 100, 44);
    pub const CHANGED: Color32 = Color32::from_rgb(105, 55, 190);
    /// Where a change on offer takes events away.
    pub const REMOVED_BAND: Color32 = Color32::from_rgb(0xF6, 0xC9, 0xCB);
}

/// Light, dark, or as the system is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

    pub fn name(self) -> &'static str {
        match self {
            Appearance::System => "As the System Is",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }
}

/// The palette of the theme shown.
pub fn palette(ctx: &egui::Context) -> Palette {
    match ctx.theme() {
        Theme::Dark => DARK,
        Theme::Light => LIGHT,
    }
}

/// Gives egui both themes and which to show.
pub fn install(ctx: &egui::Context, appearance: Appearance) {
    ctx.set_visuals_of(Theme::Light, visuals(&LIGHT, false));
    ctx.set_visuals_of(Theme::Dark, visuals(&DARK, true));
    for theme in [Theme::Light, Theme::Dark] {
        ctx.style_mut_of(theme, text_sizes);
    }
    ctx.set_theme(match appearance {
        Appearance::System => ThemePreference::System,
        Appearance::Light => ThemePreference::Light,
        Appearance::Dark => ThemePreference::Dark,
    });
}

fn visuals(p: &Palette, dark: bool) -> egui::Visuals {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let radius = CornerRadius::same(4);
    let rule = Stroke::new(1.0, p.secondary);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.bg;
    w.noninteractive.weak_bg_fill = p.bg;
    w.noninteractive.bg_stroke = rule;
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.bg_fill = p.control;
    w.inactive.weak_bg_fill = p.control;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.bg_fill = p.hovered;
    w.hovered.weak_bg_fill = p.hovered;
    w.hovered.bg_stroke = Stroke::new(1.0, p.secondary);
    w.hovered.fg_stroke = Stroke::new(1.5, p.text);
    // A control with the keyboard (or pressed) is ringed in the accent.
    w.active.bg_fill = p.hovered;
    w.active.weak_bg_fill = p.hovered;
    w.active.bg_stroke = Stroke::new(2.0, p.accent);
    w.active.fg_stroke = Stroke::new(2.0, p.text);
    w.open.bg_fill = p.hovered;
    w.open.weak_bg_fill = p.hovered;
    w.open.bg_stroke = rule;
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    for s in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        s.corner_radius = radius;
    }
    v.override_text_color = None;
    v.weak_text_color = Some(p.secondary);
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.hyperlink_color = p.accent;
    v.faint_bg_color = p.control;
    v.extreme_bg_color = p.field;
    v.text_edit_bg_color = Some(p.field);
    // Madder is the brand's, not a warning's: errors are told in words.
    v.warn_fg_color = p.text;
    v.error_fg_color = p.text;
    v.window_fill = p.bg;
    v.panel_fill = p.bg;
    v.window_stroke = rule;
    v.window_corner_radius = CornerRadius::same(6);
    v.menu_corner_radius = radius;
    // No drop shadows: an edge in the secondary colour sets windows apart.
    v.window_shadow = Shadow::NONE;
    v.popup_shadow = Shadow::NONE;
    v.text_cursor.stroke = Stroke::new(2.0, p.accent);
    v
}

/// The brand's type, bundled (each under the SIL Open Font License; see
/// `licenses/`): Atkinson Hyperlegible, made for low-vision readers, for
/// everything; its mono for code and PTF; IM Fell English for headings of 32
/// pixels and up only.
const REGULAR: &[u8] = include_bytes!("../assets/fonts/AtkinsonHyperlegible-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../assets/fonts/AtkinsonHyperlegible-Bold.ttf");
const MONO: &[u8] = include_bytes!("../assets/fonts/AtkinsonHyperlegibleMono-Regular.ttf");
const FELL: &[u8] = include_bytes!("../assets/fonts/IMFeENrm28P.ttf");
/// The family for the score's text: the font the PDF sets it in (Liberation
/// Serif, bundled by `playford-render`), so it looks on screen as on paper.
pub fn score_text() -> egui::FontFamily {
    egui::FontFamily::Name("score".into())
}

/// The family for bold text.
pub fn bold() -> egui::FontFamily {
    egui::FontFamily::Name("bold".into())
}

/// The family for large headings (32 pixels and up).
pub fn heading() -> egui::FontFamily {
    egui::FontFamily::Name("heading".into())
}

/// The window's fonts: the brand's first, then egui's own for the symbols they
/// lack (⌘, ♯, arrows), then `text`, fonts found for text in other scripts.
pub fn fonts(text: &[playford_render::TextFont]) -> egui::FontDefinitions {
    use egui::{FontData, FontFamily};
    use std::sync::Arc;
    let mut defs = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("atkinson", REGULAR),
        ("atkinson-bold", BOLD),
        ("atkinson-mono", MONO),
        ("fell", FELL),
        ("serif", playford_render::SERIF_TTF),
    ] {
        defs.font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    let fallbacks = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mono_fallbacks = defs
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    let mut found = Vec::new();
    for (i, f) in text.iter().enumerate() {
        let name = format!("playford-text-{i}");
        let (data, index) = f.shared();
        defs.font_data
            .insert(name.clone(), Arc::new(FontData::from_blob(data, index)));
        found.push(name);
    }
    let family = |first: &str, rest: &[String]| {
        let mut v = vec![first.to_string()];
        v.extend(rest.iter().cloned());
        v.extend(found.iter().cloned());
        v
    };
    defs.families
        .insert(FontFamily::Proportional, family("atkinson", &fallbacks));
    defs.families.insert(
        FontFamily::Monospace,
        family("atkinson-mono", &mono_fallbacks),
    );
    defs.families
        .insert(bold(), family("atkinson-bold", &fallbacks));
    defs.families.insert(heading(), family("fell", &fallbacks));
    defs.families
        .insert(score_text(), family("serif", &fallbacks));
    defs
}

/// Text a little larger than egui's, as Atkinson Hyperlegible is meant to be
/// read, and a little more room around it.
pub fn text_sizes(style: &mut egui::Style) {
    use egui::{FontFamily, FontId, TextStyle};
    style.text_styles = [
        (
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(13.5, FontFamily::Monospace),
        ),
        (TextStyle::Heading, FontId::new(18.0, bold())),
    ]
    .into();
    // A little more room than egui's, to read and to aim at.
    style.spacing.item_spacing = egui::vec2(8.0, 5.0);
    style.spacing.button_padding = egui::vec2(6.0, 3.0);
    style.spacing.interact_size.y = 22.0;
    style.spacing.menu_margin = egui::Margin::same(8);
    // No fading at the edges of what scrolls: the brand has no gradients, and
    // the score's paper should end where it ends.
    style.spacing.scroll.fade.strength = 0.0;
}

/// The WCAG contrast ratio of two colours, from 1 to 21.
#[cfg(test)]
fn contrast(a: Color32, b: Color32) -> f32 {
    fn luminance(c: Color32) -> f32 {
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_score_s_text_is_set_as_the_pdf_sets_it() {
        let defs = fonts(&[]);
        assert_eq!(defs.families[&score_text()][0], "serif");
        // Liberation Serif's widths are Times's, which the layout measures with.
        let serif = playford_render::TextFont::serif();
        for (text, times) in [("W", 0.944), ("i", 0.278), ("m", 0.778), ("Flute", 2.056)] {
            let w = playford_render::set_text(text, std::slice::from_ref(&serif), false).width;
            assert!((w - times).abs() < 0.003, "{text}: {w}, Times {times}");
        }
    }

    /// Text needs 4.5:1 (WCAG AA), and the edges of controls and of marks such as
    /// the caret 3:1 against what they sit on.
    #[test]
    fn every_pairing_is_readable() {
        let text = 4.5;
        let edge = 3.0;
        for (name, p) in [("light", LIGHT), ("dark", DARK)] {
            for (what, fg, bg, need) in [
                ("text on the window", p.text, p.bg, text),
                ("text on a control", p.text, p.control, text),
                (
                    "text on a control under the pointer",
                    p.text,
                    p.hovered,
                    text,
                ),
                ("text in a field", p.text, p.field, text),
                ("selected text", p.text, p.selection, text),
                ("a caption", p.secondary, p.bg, text),
                ("a caption on a control", p.secondary, p.control, edge),
                ("a link", p.accent, p.bg, text),
                ("text on the accent", p.on_accent, p.accent, text),
                ("a focus ring on the window", p.accent, p.bg, edge),
                ("a focus ring on a control", p.accent, p.hovered, edge),
                ("a rule", p.secondary, p.bg, edge),
                ("the score's border", p.secondary, p.bg, edge),
            ] {
                let c = contrast(fg, bg);
                assert!(c >= need, "{name}: {what} is {c:.2}:1, under {need}:1");
            }
        }
        use score::*;
        for (what, fg, bg, need) in [
            ("ink on the caret", NOTES, CARET, 7.0),
            ("ink on the idle caret", NOTES, CARET_IDLE, 7.0),
            ("ink on the selection", NOTES, SELECTION, 7.0),
            ("ink on a removal", NOTES, REMOVED_BAND, 7.0),
            ("the caret's edge", CARET_EDGE, PAPER, edge),
            ("the idle caret's edge", CARET_IDLE_EDGE, PAPER, edge),
            ("the caret's edge on its band", CARET_EDGE, CARET, edge),
            ("added notes", ADDED, PAPER, text),
            ("changed notes", CHANGED, PAPER, text),
            ("added notes on the caret", ADDED, CARET, text),
            ("changed notes on the caret", CHANGED, CARET, text),
            ("added notes on the idle caret", ADDED, CARET_IDLE, text),
            ("changed notes on the idle caret", CHANGED, CARET_IDLE, text),
            ("added notes on the selection", ADDED, SELECTION, text),
            ("changed notes on the selection", CHANGED, SELECTION, text),
            ("added notes on a removal", ADDED, REMOVED_BAND, text),
            ("changed notes on a removal", CHANGED, REMOVED_BAND, text),
        ] {
            let c = contrast(fg, bg);
            assert!(c >= need, "{what} is {c:.2}:1, under {need}:1");
        }
        // The guide's own figures.
        assert!((contrast(INK, IVORY) - 13.1).abs() < 0.1);
        assert!((contrast(MADDER, IVORY) - 6.4).abs() < 0.1);
    }
}
