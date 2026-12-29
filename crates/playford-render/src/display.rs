//! What the layout produces: shapes in staff spaces (y down), each with the part of
//! the score it draws, so a click can be turned into an ID and an ID into a place.

use std::fmt::Write;

use playford_core::{
    AnnotationId, EventId, Fraction, MeasureId, NoteId, PartId, SlurId, StaffId, TupletId,
};

use crate::font::Font;

/// A box in staff spaces, y down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect {
            x0: x0.min(x1),
            y0: y0.min(y1),
            x1: x0.max(x1),
            y1: y0.max(y1),
        }
    }

    pub fn union(self, o: Rect) -> Rect {
        Rect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    /// This box moved by `(x, y)` and scaled by `s` about the origin first.
    pub fn place(self, x: f32, y: f32, s: f32) -> Rect {
        Rect {
            x0: self.x0 * s + x,
            y0: self.y0 * s + y,
            x1: self.x1 * s + x,
            y1: self.y1 * s + y,
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn grow(self, by: f32) -> Rect {
        Rect {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }
}

/// The part of the score a shape draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// Staff lines, the system's opening line and anything else that belongs to no
    /// one thing.
    Score,
    Part(PartId),
    /// A staff's clefs and key signatures.
    Staff(StaffId),
    /// A bar line, time signature or tempo mark.
    Measure(MeasureId),
    /// A rest, or a note's or chord's stem, flag, dots, ledger lines and accidentals.
    Event(EventId),
    /// One notehead and its accidental, with the event it is in.
    Note(EventId, NoteId),
    /// A tie from a note, with the event it is in. Not part of the note's box, since
    /// it reaches over to the next note.
    Tie(EventId, NoteId),
    /// A beam (or a hook) over a group, named by the group's first event. Shared by
    /// the group, so not part of any one event's box.
    Beam(EventId),
    Slur(SlurId),
    Tuplet(TupletId),
    Annotation(AnnotationId),
}

impl Owner {
    /// The event this shape is drawn for alone, if any: not a tie or beam, which
    /// reach to other events.
    pub fn event(self) -> Option<EventId> {
        match self {
            Owner::Event(e) | Owner::Note(e, _) => Some(e),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A font glyph with its origin at `(x, y)`, drawn `scale` times its normal size.
    Glyph {
        ch: char,
        x: f32,
        y: f32,
        scale: f32,
    },
    /// A straight line of the given thickness, with square ends.
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
    },
    /// A beam: the band between `(x0, y0)`-`(x1, y1)` and the same line moved down
    /// by `thickness`.
    Beam {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
    },
    /// A tie or slur: a curve from `start` to `end` bowed through the two control
    /// points, thickest (`thickness`) in the middle and thin at the ends.
    Curve {
        start: (f32, f32),
        c1: (f32, f32),
        c2: (f32, f32),
        end: (f32, f32),
        thickness: f32,
    },
    /// Text in the text font, `size` staff spaces high, with its baseline at `y`.
    Text {
        text: String,
        x: f32,
        y: f32,
        size: f32,
        anchor: Anchor,
        italic: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub shape: Shape,
    pub owner: Owner,
    pub bounds: Rect,
}

/// A laid-out score: everything to draw, in staff spaces, and its size.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Display {
    pub items: Vec<Item>,
    pub width: f32,
    pub height: f32,
    /// Each system, one line of music across the page: a strip has one.
    pub systems: Vec<System>,
    /// Each bar, by index: its system, where its music starts, its columns
    /// (offset in whole notes, x) and its end (length, x).
    pub bars: Vec<Bar>,
    /// Each page, when the score is laid out on pages: they lie one under
    /// another, with a gap between.
    pub pages: Vec<Rect>,
}

/// One system: each staff and the y of its top line (a staff is 4 staff spaces
/// high), and where its staves start and end across the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct System {
    pub staves: Vec<(StaffId, f32)>,
    pub x0: f32,
    pub x1: f32,
}

/// Where a bar's music lies across the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    /// The system it is in, by index.
    pub system: usize,
    pub start: f32,
    pub columns: Vec<(Fraction, f32)>,
    pub end: (Fraction, f32),
}

impl Bar {
    /// The x of a point in the bar: on a column, or between the two around it.
    pub fn x_at(&self, offset: Fraction) -> f32 {
        let mut prev = (Fraction::ZERO, self.start + 1.2);
        for &(o, x) in self.columns.iter().chain(std::iter::once(&self.end)) {
            if o == offset {
                return x;
            }
            if o > offset {
                let f = |f: Fraction| f.numer() as f32 / f.denom() as f32;
                let span = f(o - prev.0);
                let t = if span > 0.0 {
                    f(offset - prev.0) / span
                } else {
                    0.0
                };
                return prev.1 + (x - prev.1) * t;
            }
            prev = (o, x);
        }
        self.end.1
    }
}

impl Display {
    /// What is drawn at a point: the smallest shape there, allowing `slack` staff
    /// spaces around thin shapes.
    pub fn hit(&self, x: f32, y: f32, slack: f32) -> Option<Owner> {
        self.items
            .iter()
            .filter(|i| i.owner != Owner::Score && i.bounds.grow(slack).contains(x, y))
            .min_by(|a, b| {
                let area = |r: &Rect| r.width().max(0.1) * r.height().max(0.1);
                area(&a.bounds).total_cmp(&area(&b.bounds))
            })
            .map(|i| i.owner)
    }

    /// The box around everything a thing draws.
    pub fn bounds_of(&self, owner: Owner) -> Option<Rect> {
        self.union(|o| o == owner)
    }

    /// The x of a point in a bar (by index), if the bar exists.
    pub fn x_at(&self, bar: usize, offset: Fraction) -> Option<f32> {
        Some(self.bars.get(bar)?.x_at(offset))
    }

    /// The y of a staff's top line in a bar (by index).
    pub fn staff_top(&self, bar: usize, staff: StaffId) -> Option<f32> {
        self.systems
            .get(self.bars.get(bar)?.system)?
            .staves
            .iter()
            .find(|(s, _)| *s == staff)
            .map(|(_, y)| *y)
    }

    /// The page a point is on, by index, when there are pages.
    pub fn page_at(&self, y: f32) -> Option<usize> {
        self.pages.iter().position(|p| y >= p.y0 && y <= p.y1)
    }

    /// The box around an event: its notes, stem, rest, accidentals and the rest.
    pub fn event_bounds(&self, event: EventId) -> Option<Rect> {
        self.union(|o| o.event() == Some(event))
    }

    fn union(&self, pick: impl Fn(Owner) -> bool) -> Option<Rect> {
        self.items
            .iter()
            .filter(|i| pick(i.owner))
            .map(|i| i.bounds)
            .reduce(Rect::union)
    }

    /// The display as text, a line per shape, rounded to hundredths: for tests and
    /// for reading what the layout did.
    pub fn text(&self, font: &Font) -> String {
        let r = |v: f32| (v * 100.0).round() / 100.0;
        let mut out = format!("size {} x {}\n", r(self.width), r(self.height));
        for i in &self.items {
            let owner = match i.owner {
                Owner::Score => "score".to_string(),
                Owner::Part(p) => format!("part p{}", p.0),
                Owner::Staff(s) => format!("staff st{}", s.0),
                Owner::Measure(m) => format!("bar m{}", m.0),
                Owner::Event(e) => format!("e{}", e.0),
                Owner::Note(e, n) => format!("e{} n{}", e.0, n.0),
                Owner::Tie(e, n) => format!("tie e{} n{}", e.0, n.0),
                Owner::Beam(e) => format!("beam e{}", e.0),
                Owner::Slur(s) => format!("slur sp{}", s.0),
                Owner::Tuplet(t) => format!("tuplet t{}", t.0),
                Owner::Annotation(a) => format!("annotation a{}", a.0),
            };
            let _ = match &i.shape {
                Shape::Glyph { ch, x, y, scale } => {
                    let name = font.name(*ch).unwrap_or("?");
                    if *scale == 1.0 {
                        writeln!(out, "{name} {} {} [{owner}]", r(*x), r(*y))
                    } else {
                        writeln!(out, "{name} {} {} x{} [{owner}]", r(*x), r(*y), r(*scale))
                    }
                }
                Shape::Line {
                    x0,
                    y0,
                    x1,
                    y1,
                    thickness,
                } => writeln!(
                    out,
                    "line {} {} {} {} w{} [{owner}]",
                    r(*x0),
                    r(*y0),
                    r(*x1),
                    r(*y1),
                    r(*thickness)
                ),
                Shape::Beam {
                    x0,
                    y0,
                    x1,
                    y1,
                    thickness,
                } => writeln!(
                    out,
                    "beam {} {} {} {} w{} [{owner}]",
                    r(*x0),
                    r(*y0),
                    r(*x1),
                    r(*y1),
                    r(*thickness)
                ),
                Shape::Curve { start, end, c1, .. } => writeln!(
                    out,
                    "curve {} {} to {} {} bow {} [{owner}]",
                    r(start.0),
                    r(start.1),
                    r(end.0),
                    r(end.1),
                    r(c1.1 - start.1),
                ),
                Shape::Text { text, x, y, .. } => {
                    writeln!(out, "text {text:?} {} {} [{owner}]", r(*x), r(*y))
                }
            };
        }
        out
    }
}

/// The box of a cubic Bézier's control polygon, which contains the curve.
pub(crate) fn curve_bounds(
    start: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
    end: (f32, f32),
    thickness: f32,
) -> Rect {
    let xs = [start.0, c1.0, c2.0, end.0];
    let ys = [start.1, c1.1, c2.1, end.1];
    let min = |v: &[f32]| v.iter().copied().fold(f32::MAX, f32::min);
    let max = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max);
    Rect::new(min(&xs), min(&ys), max(&xs), max(&ys)).grow(thickness / 2.0)
}
