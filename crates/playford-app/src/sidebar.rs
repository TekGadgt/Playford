//! The sidebar (DESIGN §10, M4 phase G): the tools of note entry, for people who
//! work by mouse, beside the score, and the properties at the caret.
//!
//! Its tools are the entry keys' actions, from the key table, named and described
//! by the action list, a row for each of the shortcuts guide's groups, so the
//! sidebar, the menus, the guide and the keys cannot disagree. A tool is drawn as
//! its music: the note of its value, the accidental, the rest, the tuplet's number,
//! in the score's own font (Bravura), with its name and key when the pointer rests
//! on it. To a screen reader each has its name, key and what it does; the values
//! are radio buttons and the modes check boxes. Using a tool puts the keyboard back
//! in the score, and so does changing a property.

use std::collections::HashMap;

use eframe::egui::{self, Color32, Rect, Sense, Vec2, accesskit};
use playford_render::Font;
use playford_render::glyphs as g;
use playford_session::entry::{Entry, Key as E};

use crate::mesh::Tris;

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
    name: String,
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
        self.name = p.part.clone();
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

/// What the tools show: whether entry is on, its state, and the caret's voice;
/// whether the music is playing, and whether the caret's part is muted or soloed.
pub struct State<'a> {
    pub entry_on: bool,
    pub entry: &'a Entry,
    pub voice: u8,
    pub playing: bool,
    pub muted: bool,
    pub soloed: bool,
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
        Action::Mute => Kind::Mode(s.muted),
        Action::Solo => Kind::Mode(s.soloed),
        _ => Kind::Button,
    }
}

/// The sidebar's rows of tools: note entry itself, playback, then one row for
/// each of the shortcuts guide's groups of entry keys, in the key table's order.
pub fn rows() -> Vec<(String, Vec<Action>)> {
    let mut out: Vec<(String, Vec<Action>)> = vec![
        ("Note entry".into(), vec![Action::ToggleEntry]),
        (
            keys::group(Action::Play).into(),
            vec![
                Action::PlayFromStart,
                Action::Play,
                Action::Mute,
                Action::Solo,
            ],
        ),
    ];
    for b in keys::ENTRY_KEYS {
        if !matches!(b.action, Action::Entry(_)) {
            continue;
        }
        let group = keys::group(b.action);
        let name = keys::capital(group.strip_prefix("Note entry: ").unwrap_or(group));
        match out.iter_mut().find(|(h, _)| *h == name) {
            Some((_, tools)) if !tools.contains(&b.action) => tools.push(b.action),
            Some(_) => {}
            None => out.push((name, vec![b.action])),
        }
    }
    out
}

/// How a tool is drawn: glyphs of the music font, each placed in staff spaces and
/// the whole scaled by `size`, or a few words where music has no sign.
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Glyphs(Vec<(char, f32, f32)>, f32),
    Text(String),
    /// Two quarter notes with a tie: the font's own tie is too small at this size.
    Tied,
    /// A triangle, to play; a square, to stop; a bar and a triangle, to play
    /// from the start.
    Play,
    Stop,
    FromStart,
}

/// The tie icon's notes.
const TIED: [(char, f32, f32); 2] = [(g::MET_QUARTER, 0.0, -0.5), (g::MET_QUARTER, 2.2, -0.5)];

/// The icon for a tool.
pub fn icon(action: Action, s: &State) -> Icon {
    let one = |ch: char, size: f32| Icon::Glyphs(vec![(ch, 0.0, 0.0)], size);
    let key = match action {
        Action::Entry(key) => key,
        Action::Play if s.playing => return Icon::Stop,
        Action::Play => return Icon::Play,
        Action::PlayFromStart => return Icon::FromStart,
        Action::Mute => return Icon::Text("Mute".into()),
        Action::Solo => return Icon::Text("Solo".into()),
        _ => return Icon::Text("Note entry".into()),
    };
    match key {
        E::Value(v) => one(g::note(v), 1.0),
        E::Dot => one(g::DOT, 1.6),
        E::Letter(step) => Icon::Text(step.letter().to_string()),
        E::Rest => one(g::REST_QUARTER, 1.0),
        E::Sharp => one(g::SHARP, 1.0),
        E::Flat => one(g::FLAT, 1.0),
        E::Natural => one(g::NATURAL, 1.0),
        // An 8 with an arrow: an octave up or down.
        E::OctaveUp => Icon::Glyphs(vec![(g::TIME_8, 0.0, 0.0), (g::ARROW_UP, 1.9, 1.05)], 1.0),
        E::OctaveDown => Icon::Glyphs(vec![(g::TIME_8, 0.0, 0.0), (g::ARROW_DOWN, 1.9, 1.05)], 1.0),
        E::Tuplet(n) => one(
            char::from_u32(g::TUPLET_0 as u32 + u32::from(n)).unwrap_or(g::TUPLET_3),
            1.5,
        ),
        // Three noteheads stacked in thirds.
        E::Chord => Icon::Glyphs(
            vec![
                (g::NOTEHEAD_BLACK, 0.0, 0.0),
                (g::NOTEHEAD_BLACK, 0.0, -1.0),
                (g::NOTEHEAD_BLACK, 0.0, -2.0),
            ],
            1.0,
        ),
        E::Interval(n) => Icon::Text(format!("+{n}")),
        // Two quarter notes, the tie drawn under them as a curve.
        E::Tie => Icon::Tied,
        E::Insert => Icon::Text("Ins".into()),
        E::Voice => Icon::Text(format!("V{}", s.voice)),
        E::Back => one(g::ARROW_LEFT, 1.2),
        E::Skip => one(g::ARROW_RIGHT, 1.2),
    }
}

/// The glyphs' triangles, made once each.
pub struct Icons {
    font: Font,
    tris: HashMap<char, Tris>,
}

impl Icons {
    pub fn new(font: Font) -> Icons {
        Icons {
            font,
            tris: HashMap::new(),
        }
    }

    /// Paints glyphs centred in `rect`, as large as `size` allows and no larger
    /// than fits. Returns where the glyphs' origin went and a staff space in pixels.
    fn paint(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        parts: &[(char, f32, f32)],
        size: f32,
        ink: Color32,
    ) -> Option<(egui::Pos2, f32)> {
        let mut b: Option<playford_render::Rect> = None;
        for &(ch, dx, dy) in parts {
            let r = self.font.bounds(ch);
            let r = playford_render::Rect {
                x0: r.x0 + dx,
                y0: r.y0 + dy,
                x1: r.x1 + dx,
                y1: r.y1 + dy,
            };
            b = Some(b.map_or(r, |a| a.union(r)));
        }
        let b = b?;
        let room = rect.shrink(5.0);
        let px = (6.5 * size)
            .min(room.width() / b.width().max(0.01))
            .min(room.height() / b.height().max(0.01));
        let origin = rect.center() - Vec2::new((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0) * px;
        // Meshes are not smoothed, so a stem a fraction of a pixel wide would
        // vanish at this size: each glyph is laid down a few times, half a pixel
        // apart, so its thinnest strokes are still seen.
        const SPREAD: [(f32, f32); 5] =
            [(0.0, 0.0), (-0.5, 0.0), (0.5, 0.0), (0.0, -0.4), (0.0, 0.4)];
        let mut mesh = egui::Mesh::default();
        for &(ch, dx, dy) in parts {
            let font = &self.font;
            let t = self
                .tris
                .entry(ch)
                .or_insert_with(|| crate::mesh::glyph(font, ch));
            for (sx, sy) in SPREAD {
                let base = mesh.vertices.len() as u32;
                for v in &t.vertices {
                    let at = origin + Vec2::new(v[0] + dx, v[1] + dy) * px + Vec2::new(sx, sy);
                    mesh.colored_vertex(at, ink);
                }
                mesh.indices.extend(t.indices.iter().map(|i| i + base));
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        Some((origin, px))
    }
}

/// The properties at the caret and the tools, a row to each group, drawn; returns
/// what was used, if anything. `ids` gathers each control's widget ID, so the
/// window knows when the sidebar has the keyboard and where to put it.
pub fn ui(
    ui: &mut egui::Ui,
    s: &State,
    p: Option<&Props>,
    fields: &mut Fields,
    icons: &mut Icons,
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
            ui.add_space(4.0);
            for (i, (group, tools)) in rows().into_iter().enumerate() {
                // Each group under its name, a heading a screen reader can jump
                // to; note entry itself needs none.
                if i > 0 {
                    caption(ui, &group);
                }
                ui.spacing_mut().item_spacing = Vec2::splat(3.0);
                ui.horizontal_wrapped(|ui| {
                    for action in tools {
                        if tool(ui, action, s, icons, ids) {
                            used = Some(Used::Tool(action));
                        }
                    }
                });
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                ui.add_space(4.0);
            }
        });
    used
}

/// A group's name over its tools: small, in the secondary colour, and a heading
/// to a screen reader.
fn caption(ui: &mut egui::Ui, text: &str) {
    let c = ui.label(
        egui::RichText::new(text)
            .small()
            .color(crate::theme::palette(ui.ctx()).secondary),
    );
    ui.ctx().accesskit_node_builder(c.id, |n| {
        n.set_role(accesskit::Role::Heading);
        n.set_level(3);
        n.set_label(text);
    });
}

fn heading(ui: &mut egui::Ui, text: &str) {
    let h = ui.label(
        egui::RichText::new(text)
            .family(crate::theme::bold())
            .color(ui.visuals().strong_text_color()),
    );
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
    ui.label(format!("Bar {}", p.bar));
    let entered = |ui: &egui::Ui, r: &egui::Response| {
        r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
    };
    egui::Grid::new("properties")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            let label = ui.label("Part");
            let r = ui
                .add(egui::TextEdit::singleline(&mut f.name).desired_width(150.0))
                .labelled_by(label.id);
            ids.push(r.id);
            if entered(ui, &r) {
                let name = f.name.trim();
                if name != p.part && !name.is_empty() {
                    used = Some(Used::Change(Change::Name(name.to_string())));
                }
            }
            ui.end_row();

            let label = ui.label("Written");
            let r = egui::ComboBox::from_id_salt("transposition")
                .selected_text(keys::capital(&p.transposition.words()))
                .width(150.0)
                .show_ui(ui, |ui| {
                    for t in props::TRANSPOSITIONS.map(props::transposition) {
                        let words = keys::capital(&t.words());
                        if ui.selectable_label(t == p.transposition, words).clicked()
                            && t != p.transposition
                        {
                            used = Some(Used::Change(Change::Transposition(t)));
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            ids.push(r.id);
            ui.end_row();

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

            ui.label("Tempo");
            ui.horizontal(|ui| {
                let before = f.beat;
                let r = egui::ComboBox::from_id_salt("beat")
                    .selected_text(props::beat(props::BEATS[f.beat]).describe())
                    .show_ui(ui, |ui| {
                        for (i, b) in props::BEATS.iter().enumerate() {
                            ui.selectable_value(&mut f.beat, i, props::beat(*b).describe());
                        }
                    })
                    .response;
                // Two fields under one "Tempo": each says which half it is.
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_label("Tempo beat"));
                ids.push(r.id);
                ui.label("=");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut f.per_minute)
                        .hint_text("none")
                        .desired_width(56.0),
                );
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_label("Tempo, beats a minute"));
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

/// One tool: its icon on a button, its name and key on hover. Returns whether it
/// was used.
/// A tool's side, in pixels: nine in a row (the values and the dot) fit the
/// sidebar as it opens.
const TOOL: f32 = 36.0;

fn tool(
    ui: &mut egui::Ui,
    action: Action,
    s: &State,
    icons: &mut Icons,
    ids: &mut Vec<egui::Id>,
) -> bool {
    // Play stops while the music plays, and says so.
    let name = if action == Action::Play && s.playing {
        "Stop".to_string()
    } else {
        keys::name(action)
    };
    let key = keys::shortcut_for(action);
    let kind = kind(action, s);
    let on = matches!(kind, Kind::Choice(true) | Kind::Mode(true));
    let icon = icon(action, s);
    let font = egui::FontId::proportional(15.0);
    let size = match &icon {
        Icon::Glyphs(..) | Icon::Tied | Icon::Play | Icon::Stop | Icon::FromStart => {
            Vec2::splat(TOOL)
        }
        Icon::Text(t) if t.chars().count() == 1 => Vec2::splat(TOOL),
        Icon::Text(t) => {
            let w = ui.fonts_mut(|f| {
                f.layout_no_wrap(t.clone(), font.clone(), Color32::WHITE)
                    .size()
                    .x
            });
            Vec2::new((w + 14.0).max(TOOL), TOOL)
        }
    };
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let v = ui.style().interact_selectable(&r, on);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            v.corner_radius,
            if on {
                crate::theme::palette(ui.ctx()).accent
            } else {
                v.weak_bg_fill
            },
            v.bg_stroke,
            egui::StrokeKind::Inside,
        );
        if r.has_focus() {
            painter.rect_stroke(
                rect.expand(1.5),
                v.corner_radius,
                ui.visuals().widgets.active.bg_stroke,
                egui::StrokeKind::Outside,
            );
        }
        let ink = if on {
            crate::theme::palette(ui.ctx()).on_accent
        } else {
            v.text_color()
        };
        match &icon {
            Icon::Glyphs(parts, size) => {
                icons.paint(ui, rect, parts, *size, ink);
            }
            Icon::Tied => {
                let lifted = rect.translate(Vec2::new(0.0, -3.0));
                if let Some((o, px)) = icons.paint(ui, lifted, &TIED, 1.0, ink) {
                    // From under the first notehead to under the second.
                    let at = |x: f32, y: f32| o + Vec2::new(x, y) * px;
                    let curve = egui::epaint::CubicBezierShape::from_points_stroke(
                        [at(0.5, 0.6), at(1.1, 1.5), at(2.3, 1.5), at(2.9, 0.6)],
                        false,
                        Color32::TRANSPARENT,
                        egui::Stroke::new(1.6, ink),
                    );
                    painter.add(curve);
                }
            }
            Icon::Text(t) => {
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, t, font, ink);
            }
            Icon::Play | Icon::FromStart => {
                let mut c = rect.center();
                let h = TOOL * 0.2;
                if icon == Icon::FromStart {
                    c.x += 0.35 * h;
                    let bar = Rect::from_min_max(
                        c + Vec2::new(-1.45 * h, -h),
                        c + Vec2::new(-1.05 * h, h),
                    );
                    painter.rect_filled(bar, 0.0, ink);
                }
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        c + Vec2::new(-0.8 * h, -h),
                        c + Vec2::new(1.1 * h, 0.0),
                        c + Vec2::new(-0.8 * h, h),
                    ],
                    ink,
                    egui::Stroke::NONE,
                ));
            }
            Icon::Stop => {
                let r = Rect::from_center_size(rect.center(), Vec2::splat(TOOL * 0.34));
                painter.rect_filled(r, 1.5, ink);
            }
        }
    }
    let hover = match &key {
        Some(k) => format!("{name} ({k})"),
        None => name.clone(),
    };
    let r = r.on_hover_text(hover);
    ids.push(r.id);
    let what = keys::what(action);
    r.widget_info(|| egui::WidgetInfo::selected(accesskit::Role::Button, true, on, &name));
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_role(accesskit::Role::Button);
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
        let sections = rows();
        let tools: Vec<Action> = sections.iter().flat_map(|(_, t)| t.clone()).collect();
        let entry = keys::ENTRY_KEYS
            .iter()
            .filter(|b| matches!(b.action, Action::Entry(_)))
            .count();
        assert_eq!(
            tools.len(),
            entry + 5,
            "every entry key, entry itself, the two plays, mute and solo"
        );
        let headings: Vec<&str> = sections.iter().map(|(h, _)| h.as_str()).collect();
        assert_eq!(
            headings,
            [
                "Note entry",
                "Playback",
                "Values",
                "Writing notes",
                "Changing the last note",
                "Tuplets",
                "Chords",
                "More"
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
            playing: false,
            muted: true,
            soloed: false,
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
        assert_eq!(kind(Action::Mute, &s), Kind::Mode(true));
        assert_eq!(kind(Action::Solo, &s), Kind::Mode(false));
        assert_eq!(icon(Action::Play, &s), Icon::Play);
        let playing = State { playing: true, ..s };
        assert_eq!(icon(Action::Play, &playing), Icon::Stop);
    }

    #[test]
    fn every_tool_s_glyphs_are_in_the_font() {
        let font = Font::bravura();
        let entry = Entry::default();
        let s = State {
            entry_on: true,
            entry: &entry,
            voice: 2,
            playing: false,
            muted: false,
            soloed: false,
        };
        for (_, tools) in rows() {
            for a in tools {
                match icon(a, &s) {
                    Icon::Glyphs(parts, _) => {
                        for (ch, _, _) in parts {
                            assert!(font.glyph(ch).is_some(), "{a:?}: {ch:?}");
                        }
                    }
                    Icon::Text(t) => assert!(t.chars().count() <= 10, "{a:?}: {t}"),
                    Icon::Tied | Icon::Play | Icon::Stop | Icon::FromStart => {}
                }
            }
        }
        assert_eq!(icon(Action::Entry(E::Voice), &s), Icon::Text("V2".into()));
    }
}
