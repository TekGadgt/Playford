//! The plain layout (DESIGN §10, M4 phase C): the whole score as one continuous
//! strip, staves one under another, spaced in proportion to duration.
//!
//! It aims to be correct and readable rather than beautiful: beams are straight,
//! curves are simple, and nothing is moved out of another thing's way beyond seconds
//! in chords and stacked accidentals. Engraving improves later behind the same
//! [`Display`] (phase H).

use std::collections::HashMap;

use playford_core::notation::{self, Beam};
use playford_core::{
    BaseValue, Clef, EventId, EventKind, Fraction, KeySignature, MeasureKind, NoteId, PartId,
    Score, StaffId, Step, TimeSignature, Transposition,
};

use crate::display::{Anchor, Display, Item, Owner, Rect, Shape, curve_bounds};
use crate::font::{Defaults, Font};
use crate::glyphs as g;

/// Room above the top staff for tempo marks and chord symbols.
const TOP_MARGIN: f32 = 9.0;
/// From the bottom line of a staff to the top line of the next, within a part.
const GAP_IN_PART: f32 = 7.0;
/// The same, between parts.
const GAP_BETWEEN_PARTS: f32 = 9.0;
const BOTTOM_MARGIN: f32 = 5.0;
const TEXT_SIZE: f32 = 2.0;
const NAME_SIZE: f32 = 1.8;
/// A standard stem: three and a half spaces.
const STEM: f32 = 3.5;

/// Lays a score out for drawing.
pub fn layout(score: &Score, font: &Font) -> Display {
    Layout::new(score, font).run()
}

fn frac(f: Fraction) -> f32 {
    f.numer() as f32 / f.denom() as f32
}

/// The ideal room after a note lasting `d` whole notes, before the next.
fn spring(d: Fraction) -> f32 {
    1.4 + 1.8 * (frac(d).max(0.0) * 4.0).sqrt()
}

/// A rough width for text in the text font, for spacing and hit boxes.
fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.5
}

/// A bar's columns (offset, x) and its end (length, x).
type BarColumns = (Vec<(Fraction, f32)>, (Fraction, f32));

/// A beamed group: indexes of its events, and each one's beams.
type BeamGroup = (Vec<usize>, Vec<Vec<(u8, Beam)>>);

struct Row {
    staff: StaffId,
    part: PartId,
    top: f32,
    transposition: Transposition,
}

#[derive(Clone, Copy)]
struct Head {
    x0: f32,
    x1: f32,
    y: f32,
    stem_up: bool,
}

/// One note of an event, prepared for drawing.
struct NotePrep {
    id: NoteId,
    pos: i32,
    /// -1 to the left of the stem, 1 to the right, 0 in place.
    displaced: i8,
    accidental: Option<(i8, usize)>,
}

/// One event, prepared: what it draws and how much room it needs either side of
/// its column.
struct Prep {
    id: EventId,
    row: usize,
    voice: u8,
    offset: Fraction,
    several_voices: bool,
    whole_bar_rest: bool,
    base: BaseValue,
    dots: u8,
    notes: Vec<NotePrep>,
    stem_up: bool,
    /// The far end of the stem, when a beam sets it.
    beam_end: Option<f32>,
    left: f32,
    right: f32,
}

struct Layout<'a> {
    score: &'a Score,
    font: &'a Font,
    d: Defaults,
    items: Vec<Item>,
    rows: Vec<Row>,
    heads: HashMap<NoteId, Head>,
    event_heads: HashMap<EventId, Vec<(NoteId, Head)>>,
    /// Each bar's columns (offset, x) and its end (length, x), for placing things
    /// that are not on a column, such as chord symbols.
    bars: Vec<BarColumns>,
    /// The highest point drawn on the top staff in each bar.
    bar_tops: Vec<f32>,
    bar_starts: Vec<f32>,
    head_w: f32,
    acc_w: f32,
}

impl<'a> Layout<'a> {
    fn new(score: &'a Score, font: &'a Font) -> Layout<'a> {
        let mut rows = Vec::new();
        let mut top = TOP_MARGIN;
        for (pi, part) in score.parts().enumerate() {
            if pi > 0 {
                top += GAP_BETWEEN_PARTS - GAP_IN_PART;
            }
            for sid in part.staves.iter() {
                rows.push(Row {
                    staff: *sid,
                    part: part.id,
                    top,
                    transposition: part.transposition,
                });
                top += 4.0 + GAP_IN_PART;
            }
        }
        Layout {
            score,
            font,
            d: font.defaults,
            items: Vec::new(),
            rows,
            heads: HashMap::new(),
            event_heads: HashMap::new(),
            bars: Vec::new(),
            bar_tops: Vec::new(),
            bar_starts: Vec::new(),
            head_w: font.width(g::NOTEHEAD_BLACK).max(1.0),
            acc_w: font.width(g::SHARP).max(font.width(g::FLAT)).max(0.8),
        }
    }

    fn y(&self, row: usize, pos: i32) -> f32 {
        self.rows[row].top + 2.0 - pos as f32 / 2.0
    }

    fn glyph(&mut self, ch: char, x: f32, y: f32, scale: f32, owner: Owner) {
        let bounds = self.font.bounds(ch).place(x, y, scale);
        self.items.push(Item {
            shape: Shape::Glyph { ch, x, y, scale },
            owner,
            bounds,
        });
    }

    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, owner: Owner) {
        let h = thickness / 2.0;
        let bounds = if x0 == x1 {
            Rect::new(x0 - h, y0, x1 + h, y1)
        } else if y0 == y1 {
            Rect::new(x0, y0 - h, x1, y1 + h)
        } else {
            Rect::new(x0, y0, x1, y1).grow(h)
        };
        self.items.push(Item {
            shape: Shape::Line {
                x0,
                y0,
                x1,
                y1,
                thickness,
            },
            owner,
            bounds,
        });
    }

    fn text(&mut self, text: String, x: f32, y: f32, size: f32, anchor: Anchor, owner: Owner) {
        let w = text_width(&text, size);
        let x0 = match anchor {
            Anchor::Start => x,
            Anchor::Middle => x - w / 2.0,
            Anchor::End => x - w,
        };
        self.items.push(Item {
            shape: Shape::Text {
                text,
                x,
                y,
                size,
                anchor,
                italic: false,
            },
            owner,
            bounds: Rect::new(x0, y - size * 0.75, x0 + w, y + size * 0.25),
        });
    }

    fn curve(
        &mut self,
        start: (f32, f32),
        end: (f32, f32),
        bow: f32,
        thickness: f32,
        owner: Owner,
    ) {
        let len = end.0 - start.0;
        let c1 = (start.0 + len / 4.0, start.1 + bow);
        let c2 = (end.0 - len / 4.0, end.1 + bow);
        self.items.push(Item {
            shape: Shape::Curve {
                start,
                c1,
                c2,
                end,
                thickness,
            },
            owner,
            bounds: curve_bounds(start, c1, c2, end, thickness),
        });
    }

    fn run(mut self) -> Display {
        if self.rows.is_empty() || self.score.measure_count() == 0 {
            return Display {
                items: Vec::new(),
                width: 10.0,
                height: TOP_MARGIN + BOTTOM_MARGIN,
            };
        }
        let x_staff = self.opening_names_and_braces();
        let mut x = x_staff + 0.8;
        x = self.opening_clefs(x);
        let key = self.score.key_signature_at(0);
        x = self.key_signatures(x, None, key);
        let shapes = self.score.measure_shapes();
        let first_kind = self.measure_kind(0);
        if !matches!(first_kind, MeasureKind::Free { .. }) {
            let mid = self.score.measure_id_at(0).expect("bar 0");
            x = self.time_signatures(x, shapes[0].0, mid);
        }
        let last = shapes.len() - 1;
        for (m, &shape) in shapes.iter().enumerate() {
            let mid = self.score.measure_id_at(m).expect("index in range");
            let measure = self.score.measure(mid).expect("measure exists").clone();
            if m > 0 {
                if let Some(k) = measure.key {
                    let old = self.score.key_signature_at(m - 1);
                    if old != k {
                        x = self.key_signatures(x, Some(old), k);
                    }
                }
                let free = matches!(measure.kind, MeasureKind::Free { .. });
                if let (Some(t), false) = (measure.time, free) {
                    x = self.time_signatures(x, t, mid);
                }
            }
            self.bar_starts.push(x);
            let end = self.bar(m, x, shape);
            self.bar_line(end, mid, m == last);
            x = end + if m == last { 0.0 } else { 0.2 };
        }
        let end_x = x + if self.d.thick_barline > 0.0 { 1.0 } else { 0.0 };
        self.ties();
        self.slurs();
        self.chord_symbols();
        self.tempo_marks();
        // Staff lines, under everything else.
        let mut lines = Vec::new();
        for r in 0..self.rows.len() {
            for l in 0..5 {
                let y = self.rows[r].top + l as f32;
                let h = self.d.staff_line / 2.0;
                lines.push(Item {
                    shape: Shape::Line {
                        x0: x_staff,
                        y0: y,
                        x1: x,
                        y1: y,
                        thickness: self.d.staff_line,
                    },
                    owner: Owner::Score,
                    bounds: Rect::new(x_staff, y - h, x, y + h),
                });
            }
        }
        lines.append(&mut self.items);
        let bottom = self.rows.last().map_or(0.0, |r| r.top + 4.0);
        let lowest = lines.iter().map(|i| i.bounds.y1).fold(bottom, f32::max);
        Display {
            items: lines,
            width: end_x,
            height: lowest + BOTTOM_MARGIN,
        }
    }

    fn measure_kind(&self, m: usize) -> MeasureKind {
        self.score
            .measure_id_at(m)
            .and_then(|id| self.score.measure(id))
            .map_or(MeasureKind::Regular, |mm| mm.kind)
    }

    /// Part names, braces and the line joining the staves; returns where staves start.
    fn opening_names_and_braces(&mut self) -> f32 {
        let parts: Vec<(PartId, String, Vec<usize>)> = self
            .score
            .parts()
            .map(|p| {
                let rows = (0..self.rows.len())
                    .filter(|r| self.rows[*r].part == p.id)
                    .collect();
                (p.id, p.name.clone(), rows)
            })
            .collect();
        let names_w = parts
            .iter()
            .map(|(_, n, _)| text_width(n, NAME_SIZE))
            .fold(0.0, f32::max);
        let braces = parts.iter().any(|(_, _, rows)| rows.len() > 1);
        let x_staff =
            1.0 + if names_w > 0.0 { names_w + 1.0 } else { 0.0 } + if braces { 1.8 } else { 0.0 };
        for (id, name, rows) in &parts {
            let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else {
                continue;
            };
            let top = self.rows[first].top;
            let bottom = self.rows[last].top + 4.0;
            if !name.is_empty() {
                let x = x_staff - if rows.len() > 1 { 2.0 } else { 0.8 };
                let y = (top + bottom) / 2.0 + NAME_SIZE * 0.3;
                self.text(name.clone(), x, y, NAME_SIZE, Anchor::End, Owner::Part(*id));
            }
            if rows.len() > 1 {
                let b = self.font.bounds(g::BRACE);
                if b.height() > 0.0 {
                    let s = (bottom - top) / b.height();
                    let x = x_staff - 0.3 - b.x1 * s;
                    self.glyph(g::BRACE, x, top - b.y0 * s, s, Owner::Part(*id));
                }
            }
        }
        if self.rows.len() > 1 {
            let top = self.rows[0].top;
            let bottom = self.rows[self.rows.len() - 1].top + 4.0;
            self.line(
                x_staff,
                top,
                x_staff,
                bottom,
                self.d.thin_barline,
                Owner::Score,
            );
        }
        x_staff
    }

    fn opening_clefs(&mut self, x: f32) -> f32 {
        let mut w: f32 = 0.0;
        for r in 0..self.rows.len() {
            let staff = self.rows[r].staff;
            let clef = self.score.staff(staff).map_or(Clef::Treble, |s| s.clef);
            let (ch, pos) = g::clef(clef, false);
            let y = self.y(r, pos);
            self.glyph(ch, x, y, 1.0, Owner::Staff(staff));
            w = w.max(self.font.width(ch));
        }
        x + w + 1.0
    }

    /// Key signatures on every staff (with naturals cancelling `old`'s accidentals
    /// when they go); returns where the music goes on.
    fn key_signatures(&mut self, x: f32, old: Option<KeySignature>, key: KeySignature) -> f32 {
        let mut w: f32 = 0.0;
        let measure = self.bar_starts.len();
        for r in 0..self.rows.len() {
            let staff = self.rows[r].staff;
            let t = self.rows[r].transposition;
            let clef = self.score.clef_at(staff, measure, Fraction::ZERO);
            if clef == Clef::Percussion {
                continue;
            }
            let mut glyphs = Vec::new();
            if let Some(old) = old {
                let (o, n) = (t.written_key(old).fifths, t.written_key(key).fifths);
                let keep = if o.signum() == n.signum() { n.abs() } else { 0 };
                for (pos, _) in key_positions(o, clef).into_iter().skip(keep as usize) {
                    glyphs.push((g::NATURAL, pos));
                }
            }
            for (pos, alter) in key_positions(t.written_key(key).fifths, clef) {
                glyphs.push((g::accidental(alter), pos));
            }
            let mut cx = x;
            for (ch, pos) in glyphs {
                let y = self.y(r, pos);
                self.glyph(ch, cx, y, 1.0, Owner::Staff(staff));
                cx += self.font.width(ch) + 0.3;
            }
            w = w.max(cx - x);
        }
        if w > 0.0 { x + w + 0.8 } else { x }
    }

    fn time_signatures(
        &mut self,
        x: f32,
        time: TimeSignature,
        owner: playford_core::MeasureId,
    ) -> f32 {
        let digits = |n: u8| -> Vec<char> {
            n.to_string()
                .chars()
                .filter_map(|c| c.to_digit(10))
                .map(g::time_digit)
                .collect()
        };
        let (top, bottom) = (digits(time.numerator), digits(time.denominator));
        let width = |ds: &[char]| ds.iter().map(|c| self.font.width(*c)).sum::<f32>();
        let w = width(&top).max(width(&bottom));
        for r in 0..self.rows.len() {
            for (ds, y) in [(&top, 1.0), (&bottom, 3.0)] {
                let mut cx = x + (w - width(ds)) / 2.0;
                for &c in ds.iter() {
                    let yy = self.rows[r].top + y;
                    self.glyph(c, cx, yy, 1.0, Owner::Measure(owner));
                    cx += self.font.width(c);
                }
            }
        }
        x + w + 1.0
    }

    fn bar_line(&mut self, x: f32, mid: playford_core::MeasureId, last: bool) {
        let parts: Vec<PartId> = self.score.parts().map(|p| p.id).collect();
        for p in parts {
            let rows: Vec<usize> = (0..self.rows.len())
                .filter(|r| self.rows[*r].part == p)
                .collect();
            let (Some(&a), Some(&b)) = (rows.first(), rows.last()) else {
                continue;
            };
            let (top, bottom) = (self.rows[a].top, self.rows[b].top + 4.0);
            let owner = Owner::Measure(mid);
            self.line(x, top, x, bottom, self.d.thin_barline, owner);
            if last {
                let tx = x + self.d.barline_separation + self.d.thick_barline / 2.0;
                self.line(tx, top, tx, bottom, self.d.thick_barline, owner);
            }
        }
    }

    /// Prepares, spaces and draws one bar; returns where it ends.
    fn bar(&mut self, m: usize, x_start: f32, (time, len): (TimeSignature, Fraction)) -> f32 {
        let score = self.score;
        let mid = score.measure_id_at(m).expect("index in range");
        let kind = self.measure_kind(m);
        let first_item = self.items.len();
        let mut preps: Vec<Prep> = Vec::new();
        // Beam groups: (indexes into preps, the beams of each).
        let mut groups: Vec<BeamGroup> = Vec::new();
        let mut clef_changes: Vec<(usize, Fraction, Clef)> = Vec::new();
        for r in 0..self.rows.len() {
            let staff = self.rows[r].staff;
            let t = self.rows[r].transposition;
            let Some(sm) = score.staff_measure(staff, mid) else {
                continue;
            };
            for (o, c) in score.clef_changes(staff, mid) {
                clef_changes.push((r, o, c));
            }
            let accidentals = notation::accidentals(score, staff, m, t);
            let several = sm.voices.len() > 1;
            for (&voice, list) in sm.voices.iter() {
                let events: Vec<EventId> = list.iter().copied().collect();
                let beams = notation::beams(score, &events, time, kind);
                let mut offset = Fraction::ZERO;
                let mut run: Vec<usize> = Vec::new();
                let mut run_beams: Vec<Vec<(u8, Beam)>> = Vec::new();
                for (k, &e) in events.iter().enumerate() {
                    let ev = score.event(e).expect("event exists");
                    let clef = score.clef_at(staff, m, offset);
                    let notes: Vec<NotePrep> = ev
                        .notes()
                        .map(|n| NotePrep {
                            id: n.id,
                            pos: notation::staff_position(t.written(n.pitch), clef),
                            displaced: 0,
                            accidental: accidentals.get(&n.id).map(|a| (*a, 0)),
                        })
                        .collect();
                    let positions: Vec<i32> = notes.iter().map(|n| n.pos).collect();
                    let whole_bar_rest = ev.is_rest()
                        && events.len() == 1
                        && ev.tuplet.is_none()
                        && !matches!(kind, MeasureKind::Pickup { .. });
                    preps.push(Prep {
                        id: e,
                        row: r,
                        voice,
                        offset,
                        several_voices: several,
                        whole_bar_rest,
                        base: ev.value.base,
                        dots: ev.value.dots,
                        notes,
                        stem_up: notation::stem_up(&positions, voice, several),
                        beam_end: None,
                        left: 0.0,
                        right: 0.0,
                    });
                    let index = preps.len() - 1;
                    if !beams[k].is_empty() {
                        run.push(index);
                        run_beams.push(beams[k].clone());
                        let ends = beams[k].iter().any(|(l, b)| *l == 1 && *b == Beam::End);
                        if ends {
                            groups.push((std::mem::take(&mut run), std::mem::take(&mut run_beams)));
                        }
                    }
                    offset += score.event_duration(ev);
                }
            }
        }
        // A beamed group's stems all go one way, decided by all its notes.
        for (members, _) in &groups {
            let positions: Vec<i32> = members
                .iter()
                .flat_map(|&i| preps[i].notes.iter().map(|n| n.pos))
                .collect();
            let p = &preps[members[0]];
            let up = notation::stem_up(&positions, p.voice, p.several_voices);
            for &i in members {
                preps[i].stem_up = up;
            }
        }
        for p in preps.iter_mut() {
            self.prepare(p);
        }
        for (members, _) in &groups {
            // Beamed notes draw no flag, so they need no room for one.
            for &i in members {
                if preps[i].stem_up {
                    preps[i].right = preps[i].right.min(self.head_w + dots_room(preps[i].dots));
                }
            }
        }

        // Columns: every offset where something starts, on any staff.
        let mut offsets: Vec<Fraction> = preps.iter().map(|p| p.offset).collect();
        offsets.sort();
        offsets.dedup();
        let mut columns: Vec<(Fraction, f32)> = Vec::new();
        let mut x = x_start;
        let mut prev_right = 0.0;
        for (k, &o) in offsets.iter().enumerate() {
            let mut left = preps
                .iter()
                .filter(|p| p.offset == o && !p.whole_bar_rest)
                .map(|p| p.left)
                .fold(0.0, f32::max);
            let clef_w = clef_changes
                .iter()
                .filter(|(_, co, _)| *co == o)
                .map(|(_, _, c)| self.font.width(g::clef(*c, true).0) + 0.4)
                .fold(0.0, f32::max);
            left += clef_w;
            x = if k == 0 {
                x + 1.2 + left
            } else {
                let gap = o - offsets[k - 1];
                (x + spring(gap)).max(x + prev_right + 0.5 + left)
            };
            columns.push((o, x));
            prev_right = preps
                .iter()
                .filter(|p| p.offset == o && !p.whole_bar_rest)
                .map(|p| p.right)
                .fold(0.0, f32::max);
        }
        let end = match (offsets.last(), columns.last()) {
            (Some(&o), Some(&(_, cx))) => {
                let room = (cx + spring(len - o)).max(cx + prev_right + 1.0);
                if preps.iter().all(|p| p.whole_bar_rest) {
                    room.max(x_start + 8.0)
                } else {
                    room
                }
            }
            _ => x_start + 6.0,
        };
        let col_x = |o: Fraction| {
            columns
                .iter()
                .find(|(co, _)| *co == o)
                .map_or(x_start, |c| c.1)
        };

        // Beams first, so stems know where they end.
        let mut beam_items = Vec::new();
        for (members, beams) in &groups {
            self.beam_group(&mut preps, members, beams, &col_x, &mut beam_items);
        }
        for (r, o, c) in &clef_changes {
            let x = col_x(*o);
            let left = preps
                .iter()
                .filter(|p| p.offset == *o && !p.whole_bar_rest)
                .map(|p| p.left)
                .fold(0.0, f32::max);
            let (ch, pos) = g::clef(*c, true);
            let y = self.y(*r, pos);
            let staff = self.rows[*r].staff;
            self.glyph(
                ch,
                x - left - self.font.width(ch) - 0.4,
                y,
                1.0,
                Owner::Staff(staff),
            );
        }
        for p in &preps {
            let x = if p.whole_bar_rest {
                let w = self.font.width(g::REST_WHOLE);
                (x_start + end) / 2.0 - w / 2.0
            } else {
                col_x(p.offset)
            };
            self.draw(p, x);
        }
        self.items.extend(beam_items);
        self.tuplets(&preps, first_item);

        let top = self.rows[0].top;
        let bar_top = self.items[first_item..]
            .iter()
            .filter(|i| i.bounds.y1 < top + 6.0)
            .map(|i| i.bounds.y0)
            .fold(top, f32::min);
        self.bar_tops.push(bar_top);
        self.bars.push((columns, (len, end)));
        end
    }

    /// Works out an event's seconds, accidental columns and the room it needs.
    fn prepare(&self, p: &mut Prep) {
        let head = g::notehead(p.base);
        let head_w = self.font.width(head).max(self.head_w * 0.8);
        if p.notes.is_empty() {
            let ch = if p.whole_bar_rest {
                g::REST_WHOLE
            } else {
                g::rest(p.base)
            };
            p.left = 0.0;
            p.right = self.font.width(ch) + dots_room(p.dots);
            return;
        }
        // Seconds: the upper note of a second goes right of an up stem, the lower one
        // left of a down stem.
        let mut order: Vec<usize> = (0..p.notes.len()).collect();
        order.sort_by_key(|&i| p.notes[i].pos);
        let has_stem = !matches!(p.base, BaseValue::Whole | BaseValue::Breve);
        if p.stem_up || !has_stem {
            for k in 1..order.len() {
                let (a, b) = (order[k - 1], order[k]);
                if p.notes[b].pos == p.notes[a].pos + 1 && p.notes[a].displaced == 0 {
                    p.notes[b].displaced = 1;
                }
            }
        } else {
            for k in (0..order.len().saturating_sub(1)).rev() {
                let (a, b) = (order[k + 1], order[k]);
                if p.notes[b].pos == p.notes[a].pos - 1 && p.notes[a].displaced == 0 {
                    p.notes[b].displaced = -1;
                }
            }
        }
        // Accidentals, top down, each in the first column with nothing within a
        // sixth of it.
        let mut placed: Vec<(i32, usize)> = Vec::new();
        for &i in order.iter().rev() {
            if let Some((a, _)) = p.notes[i].accidental {
                let pos = p.notes[i].pos;
                let mut col = 0;
                while placed
                    .iter()
                    .any(|(pp, c)| *c == col && (pp - pos).abs() < 6)
                {
                    col += 1;
                }
                placed.push((pos, col));
                p.notes[i].accidental = Some((a, col));
            }
        }
        let cols = placed.iter().map(|(_, c)| c + 1).max().unwrap_or(0);
        let left_heads = if p.notes.iter().any(|n| n.displaced < 0) {
            head_w
        } else {
            0.0
        };
        p.left = left_heads
            + if cols > 0 {
                0.2 + cols as f32 * (self.acc_w + 0.15)
            } else {
                0.0
            };
        let right_heads = if p.notes.iter().any(|n| n.displaced > 0) {
            2.0 * head_w
        } else {
            head_w
        };
        let flag = if has_stem
            && p.stem_up
            && notation::flags(playford_core::NoteValue::new(p.base, 0)) > 0
        {
            0.9
        } else {
            0.0
        };
        p.right = (right_heads + dots_room(p.dots)).max(head_w + flag);
    }

    /// Stem ends for a beamed group, and its beams.
    fn beam_group(
        &self,
        preps: &mut [Prep],
        members: &[usize],
        beams: &[Vec<(u8, Beam)>],
        col_x: &dyn Fn(Fraction) -> f32,
        out: &mut Vec<Item>,
    ) {
        let up = preps[members[0]].stem_up;
        let row = preps[members[0]].row;
        let middle = self.rows[row].top + 2.0;
        let ys = |p: &Prep| -> Vec<f32> { p.notes.iter().map(|n| self.y(row, n.pos)).collect() };
        let levels = beams.iter().flatten().map(|(l, _)| *l).max().unwrap_or(1);
        let extra = (levels.saturating_sub(2)) as f32 * (self.d.beam + self.d.beam_spacing);
        let end = if up {
            members
                .iter()
                .map(|&i| ys(&preps[i]).into_iter().fold(f32::MAX, f32::min) - STEM - extra)
                .fold(middle, f32::min)
        } else {
            members
                .iter()
                .map(|&i| ys(&preps[i]).into_iter().fold(f32::MIN, f32::max) + STEM + extra)
                .fold(middle, f32::max)
        };
        let stem_x: Vec<f32> = members
            .iter()
            .map(|&i| {
                preps[i].beam_end = Some(end);
                self.stem_x(&preps[i], col_x(preps[i].offset))
            })
            .collect();
        let step = self.d.beam + self.d.beam_spacing;
        let owner = Owner::Event(preps[members[0]].id);
        let half = self.d.stem / 2.0;
        for level in 1..=levels {
            let y = if up {
                end + (level - 1) as f32 * step
            } else {
                end - self.d.beam - (level - 1) as f32 * step
            };
            let mut start: Option<f32> = None;
            for (k, b) in beams.iter().enumerate() {
                let Some((_, part)) = b.iter().find(|(l, _)| *l == level) else {
                    continue;
                };
                let x = stem_x[k];
                let seg = match part {
                    Beam::Begin => {
                        start = Some(x - half);
                        None
                    }
                    Beam::Continue => None,
                    Beam::End => start.take().map(|s| (s, x + half)),
                    Beam::ForwardHook => Some((x - half, x + 1.1)),
                    Beam::BackwardHook => Some((x - 1.1, x + half)),
                };
                if let Some((x0, x1)) = seg {
                    out.push(Item {
                        shape: Shape::Beam {
                            x0,
                            y0: y,
                            x1,
                            y1: y,
                            thickness: self.d.beam,
                        },
                        owner,
                        bounds: Rect::new(x0, y, x1, y + self.d.beam),
                    });
                }
            }
        }
    }

    /// Where an event's stem goes, from the notehead's anchors.
    fn stem_x(&self, p: &Prep, x: f32) -> f32 {
        let head = g::notehead(p.base);
        let half = self.d.stem / 2.0;
        if p.stem_up {
            let a = self
                .font
                .anchor(head, "stemUpSE")
                .map_or(self.font.width(head), |a| a.0);
            x + a - half
        } else {
            let a = self.font.anchor(head, "stemDownNW").map_or(0.0, |a| a.0);
            x + a + half
        }
    }

    fn draw(&mut self, p: &Prep, x: f32) {
        let r = p.row;
        let top = self.rows[r].top;
        if p.notes.is_empty() {
            let ch = if p.whole_bar_rest {
                g::REST_WHOLE
            } else {
                g::rest(p.base)
            };
            let mut y = top
                + if matches!(ch, g::REST_WHOLE) {
                    1.0
                } else {
                    2.0
                };
            if p.several_voices {
                y += if p.voice % 2 == 1 { -2.0 } else { 2.0 };
            }
            self.glyph(ch, x, y, 1.0, Owner::Event(p.id));
            let w = self.font.width(ch);
            // A whole-bar rest never shows dots, whatever its value underneath.
            let dots = if p.whole_bar_rest { 0 } else { p.dots };
            for k in 0..dots {
                let dy = top
                    + 1.5
                    + if p.several_voices && p.voice.is_multiple_of(2) {
                        2.0
                    } else {
                        0.0
                    };
                self.glyph(
                    g::DOT,
                    x + w + 0.3 + k as f32 * 0.5,
                    dy,
                    1.0,
                    Owner::Event(p.id),
                );
            }
            return;
        }
        let head = g::notehead(p.base);
        let head_w = self.font.width(head);
        let mut heads = Vec::new();
        let (mut hx0, mut hx1) = (f32::MAX, f32::MIN);
        let has_stem = !matches!(p.base, BaseValue::Whole | BaseValue::Breve);
        for n in &p.notes {
            let hx =
                x + f32::from(n.displaced) * (head_w - if has_stem { self.d.stem } else { 0.0 });
            let y = self.y(r, n.pos);
            self.glyph(head, hx, y, 1.0, Owner::Note(p.id, n.id));
            let h = Head {
                x0: hx,
                x1: hx + head_w,
                y,
                stem_up: p.stem_up,
            };
            self.heads.insert(n.id, h);
            heads.push((n.id, h));
            hx0 = hx0.min(hx);
            hx1 = hx1.max(hx + head_w);
        }
        self.event_heads.insert(p.id, heads);
        // Ledger lines.
        let ext = self.d.leger_extension;
        let (lo, hi) = (
            p.notes.iter().map(|n| n.pos).min().unwrap_or(0),
            p.notes.iter().map(|n| n.pos).max().unwrap_or(0),
        );
        let mut l = 6;
        while l <= hi {
            let y = self.y(r, l);
            self.line(
                hx0 - ext,
                y,
                hx1 + ext,
                y,
                self.d.leger_line,
                Owner::Event(p.id),
            );
            l += 2;
        }
        let mut l = -6;
        while l >= lo {
            let y = self.y(r, l);
            self.line(
                hx0 - ext,
                y,
                hx1 + ext,
                y,
                self.d.leger_line,
                Owner::Event(p.id),
            );
            l -= 2;
        }
        // Accidentals.
        for n in &p.notes {
            if let Some((alter, col)) = n.accidental {
                let ch = g::accidental(alter);
                let ax = hx0 - 0.2 - (col + 1) as f32 * (self.acc_w + 0.15)
                    + (self.acc_w - self.font.width(ch));
                let y = self.y(r, n.pos);
                self.glyph(ch, ax, y, 1.0, Owner::Note(p.id, n.id));
            }
        }
        // Dots, in the space above a note on a line.
        let mut dot_pos: Vec<i32> = p
            .notes
            .iter()
            .map(|n| if n.pos % 2 == 0 { n.pos + 1 } else { n.pos })
            .collect();
        dot_pos.sort();
        dot_pos.dedup();
        for pos in dot_pos {
            for k in 0..p.dots {
                let y = self.y(r, pos);
                self.glyph(
                    g::DOT,
                    hx1 + 0.35 + k as f32 * 0.5,
                    y,
                    1.0,
                    Owner::Event(p.id),
                );
            }
        }
        // Stem and flag.
        if has_stem {
            let ys: Vec<f32> = p.notes.iter().map(|n| self.y(r, n.pos)).collect();
            let (high, low) = (
                ys.iter().copied().fold(f32::MAX, f32::min),
                ys.iter().copied().fold(f32::MIN, f32::max),
            );
            let middle = top + 2.0;
            let sx = self.stem_x(p, x);
            let (from, to) = if p.stem_up {
                let a = self.font.anchor(head, "stemUpSE").map_or(0.0, |a| a.1);
                (low + a, p.beam_end.unwrap_or((high - STEM).min(middle)))
            } else {
                let a = self.font.anchor(head, "stemDownNW").map_or(0.0, |a| a.1);
                (high + a, p.beam_end.unwrap_or((low + STEM).max(middle)))
            };
            self.line(sx, from, sx, to, self.d.stem, Owner::Event(p.id));
            if p.beam_end.is_none() {
                let flags = notation::flags(playford_core::NoteValue::new(p.base, 0));
                if let Some(f) = g::flag(flags, p.stem_up) {
                    self.glyph(f, sx - self.d.stem / 2.0, to, 1.0, Owner::Event(p.id));
                }
            }
        }
    }

    /// Brackets and numbers over tuplets, on the side away from the noteheads.
    fn tuplets(&mut self, preps: &[Prep], first_item: usize) {
        let mut seen = Vec::new();
        for p in preps {
            let Some(tid) = self.score.event(p.id).and_then(|e| e.tuplet) else {
                continue;
            };
            if seen.contains(&tid) {
                continue;
            }
            seen.push(tid);
            let Some(t) = self.score.tuplet(tid) else {
                continue;
            };
            let members: Vec<EventId> = t.events.iter().copied().collect();
            let boxes: Vec<Rect> = members
                .iter()
                .filter_map(|e| {
                    self.items[first_item..]
                        .iter()
                        .filter(|i| i.owner.event() == Some(*e))
                        .map(|i| i.bounds)
                        .reduce(Rect::union)
                })
                .collect();
            let Some(all) = boxes.iter().copied().reduce(Rect::union) else {
                continue;
            };
            let above = preps
                .iter()
                .find(|q| q.id == members[0])
                .is_none_or(|q| q.notes.is_empty() || q.stem_up);
            let y = if above { all.y0 - 1.0 } else { all.y1 + 1.0 };
            let hook = if above { 0.6 } else { -0.6 };
            let owner = Owner::Tuplet(tid);
            let digits: Vec<char> = t
                .actual
                .to_string()
                .chars()
                .filter_map(|c| c.to_digit(10))
                .map(g::tuplet_digit)
                .collect();
            let dw: f32 = digits.iter().map(|c| self.font.width(*c)).sum();
            let (x0, x1) = (all.x0 - 0.2, all.x1 + 0.2);
            let mid = (x0 + x1) / 2.0;
            let th = self.d.tuplet_bracket;
            self.line(x0, y, x0, y + hook, th, owner);
            self.line(x1, y, x1, y + hook, th, owner);
            self.line(x0, y, mid - dw / 2.0 - 0.3, y, th, owner);
            self.line(mid + dw / 2.0 + 0.3, y, x1, y, th, owner);
            let mut cx = mid - dw / 2.0;
            for c in digits {
                self.glyph(c, cx, y + 0.5, 1.0, owner);
                cx += self.font.width(c);
            }
        }
    }

    fn ties(&mut self) {
        let mut ties = Vec::new();
        for (&e, heads) in &self.event_heads {
            let Some(ev) = self.score.event(e) else {
                continue;
            };
            let EventKind::Pitched { notes } = &ev.kind else {
                continue;
            };
            for n in notes.iter() {
                if let (Some(to), Some(h)) = (n.tie_to, heads.iter().find(|(id, _)| *id == n.id))
                    && let Some(t) = self.heads.get(&to)
                {
                    ties.push((e, n.id, h.1, *t));
                }
            }
        }
        ties.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        for (e, n, from, to) in ties {
            let dir = if from.stem_up { 1.0 } else { -1.0 };
            let start = (from.x1 + 0.1, from.y + 0.5 * dir);
            let end = (to.x0 - 0.1, to.y + 0.5 * dir);
            let bow = dir * (0.5 + ((end.0 - start.0) * 0.04).min(0.5));
            self.curve(start, end, bow, self.d.tie_midpoint, Owner::Note(e, n));
        }
    }

    fn slurs(&mut self) {
        let mut slurs: Vec<_> = self.score.slurs().copied().collect();
        slurs.sort_by_key(|s| s.id);
        for s in slurs {
            let (Some(a), Some(b)) = (
                self.event_heads.get(&s.start.event),
                self.event_heads.get(&s.end.event),
            ) else {
                continue;
            };
            let below = a.first().is_some_and(|(_, h)| h.stem_up);
            let pick = |heads: &[(NoteId, Head)], note: Option<NoteId>| -> Option<Head> {
                if let Some(n) = note {
                    return heads.iter().find(|(id, _)| *id == n).map(|(_, h)| *h);
                }
                heads
                    .iter()
                    .map(|(_, h)| *h)
                    .reduce(|x, y| if (y.y > x.y) == below { y } else { x })
            };
            let (Some(h0), Some(h1)) = (pick(a, s.start.note), pick(b, s.end.note)) else {
                continue;
            };
            let dir = if below { 1.0 } else { -1.0 };
            let start = ((h0.x0 + h0.x1) / 2.0, h0.y + 1.0 * dir);
            let end = ((h1.x0 + h1.x1) / 2.0, h1.y + 1.0 * dir);
            let bow = dir * ((end.0 - start.0).abs() * 0.1).clamp(0.8, 2.5);
            self.curve(start, end, bow, self.d.slur_midpoint, Owner::Slur(s.id));
        }
    }

    /// The x of a point in a bar, between its columns.
    fn x_at(&self, m: usize, offset: Fraction) -> Option<f32> {
        let (cols, (len, end)) = self.bars.get(m)?;
        let mut prev = (
            Fraction::ZERO,
            self.bar_starts.get(m).copied().unwrap_or(0.0) + 1.2,
        );
        for &(o, x) in cols.iter().chain(std::iter::once(&(*len, *end))) {
            if o == offset {
                return Some(x);
            }
            if o > offset {
                let span = frac(o - prev.0);
                let t = if span > 0.0 {
                    frac(offset - prev.0) / span
                } else {
                    0.0
                };
                return Some(prev.1 + (x - prev.1) * t);
            }
            prev = (o, x);
        }
        Some(*end)
    }

    fn chord_symbols(&mut self) {
        let spans: Vec<_> = self
            .score
            .harmony_spans()
            .into_iter()
            .map(|(id, h)| (id, h.start, h.harmony.symbol.clone()))
            .collect();
        let top = self.rows[0].top;
        for (id, start, symbol) in spans {
            let Some(m) = self.score.measure_index(start.measure) else {
                continue;
            };
            let Some(x) = self.x_at(m, start.offset) else {
                continue;
            };
            let y = (top - 2.0).min(self.bar_tops[m] - 0.8);
            self.text(
                symbol,
                x,
                y,
                TEXT_SIZE,
                Anchor::Start,
                Owner::Annotation(id),
            );
        }
    }

    fn tempo_marks(&mut self) {
        let top = self.rows[0].top;
        for m in 0..self.score.measure_count() {
            let Some(mid) = self.score.measure_id_at(m) else {
                continue;
            };
            let Some(t) = self.score.measure(mid).and_then(|mm| mm.tempo.clone()) else {
                continue;
            };
            let y = (top - 2.0).min(self.bar_tops[m] - 0.8) - 3.0;
            let mut x = self.bar_starts[m] + 0.5;
            let owner = Owner::Measure(mid);
            if let Some(text) = &t.text {
                self.text(text.clone(), x, y, TEXT_SIZE, Anchor::Start, owner);
                x += text_width(text, TEXT_SIZE) + 1.0;
            }
            let scale = 0.7;
            let note = g::metronome(t.beat.base);
            self.glyph(note, x, y, scale, owner);
            x += self.font.width(note) * scale + 0.2;
            for _ in 0..t.beat.dots {
                self.glyph(g::DOT, x, y, scale, owner);
                x += 0.5;
            }
            self.text(
                format!("= {}", t.per_minute),
                x + 0.2,
                y,
                TEXT_SIZE,
                Anchor::Start,
                owner,
            );
        }
    }
}

fn dots_room(dots: u8) -> f32 {
    if dots == 0 {
        0.0
    } else {
        0.35 + f32::from(dots) * 0.5
    }
}

/// The staff positions of a key signature's sharps or flats in a clef, in order,
/// with the alteration each shows.
fn key_positions(fifths: i8, clef: Clef) -> Vec<(i32, i8)> {
    const SHARPS: [Step; 7] = [
        Step::F,
        Step::C,
        Step::G,
        Step::D,
        Step::A,
        Step::E,
        Step::B,
    ];
    let count = fifths.unsigned_abs().min(14) as usize;
    let sharp = fifths > 0;
    // The window each accidental is placed in, in positions above the middle line,
    // so the signature keeps its usual zigzag shape in every clef.
    let (lo, hi) = match (clef, sharp) {
        (Clef::Treble | Clef::Treble8vb | Clef::Percussion, true) => (-1, 5),
        (Clef::Treble | Clef::Treble8vb | Clef::Percussion, false) => (-3, 3),
        (Clef::Bass, true) => (-3, 3),
        (Clef::Bass, false) => (-5, 1),
        (Clef::Alto, true) => (-2, 4),
        (Clef::Alto, false) => (-4, 2),
        (Clef::Tenor, _) => (-2, 4),
    };
    (0..count)
        .map(|i| {
            let step = if sharp {
                SHARPS[i % 7]
            } else {
                SHARPS[6 - i % 7]
            };
            let alter: i8 = if sharp {
                1 + (i / 7) as i8
            } else {
                -1 - (i / 7) as i8
            };
            let p = playford_core::SpelledPitch::new(step, 0, 4);
            let mut pos = notation::staff_position(p, clef);
            while pos > hi {
                pos -= 7;
            }
            while pos < lo {
                pos += 7;
            }
            (pos, alter)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_signatures_keep_their_shape() {
        let pos = |f, c| {
            key_positions(f, c)
                .into_iter()
                .map(|p| p.0)
                .collect::<Vec<_>>()
        };
        // Treble: F5 C5 G5 D5 A4 E5 B4.
        assert_eq!(pos(7, Clef::Treble), [4, 1, 5, 2, -1, 3, 0]);
        // Treble flats: B4 E5 A4 D5 G4 C5 F4.
        assert_eq!(pos(-7, Clef::Treble), [0, 3, -1, 2, -2, 1, -3]);
        // Bass sharps: F3 C3 G3 D3 A2 E3 B2.
        assert_eq!(pos(7, Clef::Bass), [2, -1, 3, 0, -3, 1, -2]);
        // Bass flats: B2 E3 A2 D3 G2 C3 F2.
        assert_eq!(pos(-7, Clef::Bass), [-2, 1, -3, 0, -4, -1, -5]);
        // Alto sharps: F4 C4 G4 D4 A3 E4 B3.
        assert_eq!(pos(7, Clef::Alto), [3, 0, 4, 1, -2, 2, -1]);
    }

    #[test]
    fn longer_notes_get_more_room() {
        let q = spring(Fraction::new(1, 4));
        assert!(spring(Fraction::new(1, 8)) < q);
        assert!(spring(Fraction::new(1, 2)) > q);
    }
}
