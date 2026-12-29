//! The plain layout (DESIGN §10, M4 phase C): the whole score as one continuous
//! strip, staves one under another, spaced in proportion to duration.
//!
//! It aims to be correct and readable rather than beautiful: beams are straight,
//! curves are simple, and nothing is moved out of another thing's way beyond seconds
//! in chords and stacked accidentals. Engraving improves later behind the same
//! [`Display`] (phase I).

use std::collections::HashMap;

use playford_core::notation::{self, Beam};
use playford_core::{
    BaseValue, Clef, EventId, EventKind, Fraction, KeySignature, MeasureKind, NoteId, PartId,
    Score, StaffId, Step, TimeSignature, Transposition,
};

use std::ops::Range;

use crate::display::{Anchor, Bar, Display, Item, Owner, Rect, Shape, System, curve_bounds};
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

/// Lays a score out for drawing as one continuous strip, its bars one after
/// another without a break.
pub fn layout(score: &Score, font: &Font) -> Display {
    layout_view(score, font, &View::default())
}

/// Lays a score out on pages: its bars broken into systems as wide as the page
/// allows, each system but a short last one stretched to fill the width, and the
/// systems stacked down pages, which lie side by side.
pub fn layout_pages(score: &Score, font: &Font, page: &PageSize) -> Display {
    layout_view(
        score,
        font,
        &View {
            page: Some(*page),
            part: None,
        },
    )
}

/// What to lay out, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    /// The paper, or none for one long strip.
    pub page: Option<PageSize>,
    /// One part on its own, as a player reads it, or none for the full score.
    /// On pages a part's bars of rest in a row are joined into one bar, with
    /// their count over it.
    pub part: Option<PartId>,
}

/// Lays out the full score, or one part, as a strip or on pages.
pub fn layout_view(score: &Score, font: &Font, view: &View) -> Display {
    match view.page {
        Some(page) => paged(score, font, &page, view.part),
        None => Layout::new(score, font, view.part).galley(),
    }
}

/// A page's size and margins, in staff spaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
    pub margin: f32,
}

/// How big a staff space is drawn on paper: a 7 mm staff, the size most parts
/// and many scores use.
pub const SPACE_MM: f32 = 1.75;

impl PageSize {
    /// A page from its size in millimetres, with 15 mm margins.
    pub fn mm(width: f32, height: f32) -> PageSize {
        PageSize {
            width: width / SPACE_MM,
            height: height / SPACE_MM,
            margin: 15.0 / SPACE_MM,
        }
    }

    /// US Letter, 8.5 by 11 inches.
    pub fn letter() -> PageSize {
        PageSize::mm(215.9, 279.4)
    }

    /// ISO A4.
    pub fn a4() -> PageSize {
        PageSize::mm(210.0, 297.0)
    }

    /// The page for a score's paper.
    pub fn of(paper: playford_core::Paper) -> PageSize {
        match paper {
            playford_core::Paper::Letter => PageSize::letter(),
            playford_core::Paper::A4 => PageSize::a4(),
        }
    }
}

/// Between one system's lowest ink and the next one's highest.
const SYSTEM_GAP: f32 = 4.0;
/// Between pages as they lie side by side.
pub const PAGE_GAP: f32 = 6.0;
/// The title's size, and the composer's.
const TITLE_SIZE: f32 = 4.0;
const COMPOSER_SIZE: f32 = 2.0;

fn paged(score: &Score, font: &Font, page: &PageSize, part: Option<PartId>) -> Display {
    let n = score.measure_count();
    // A part joins its bars of rest; its systems carry no names, since its name
    // heads the first page.
    let make = || {
        let mut l = Layout::new(score, font, part);
        if part.is_some() {
            l.runs = l.rest_runs();
        }
        l
    };
    let names = part.is_none();
    let mut probe = make();
    if probe.rows.is_empty() || n == 0 {
        return probe.galley();
    }
    probe.x_origin = page.margin;
    probe.system(0..n, TOP_MARGIN, names);
    let springs = std::mem::take(&mut probe.springs);
    let width = page.width - 2.0 * page.margin;

    // Break into systems: as many bars as fit at their ideal spacing, then the
    // stretch that fills the width.
    let bar_w = |m: usize, first: bool, stretch: f32| {
        let s = &springs[m];
        if s.joined {
            return 0.0;
        }
        s.width(stretch) + s.time + if first { 0.0 } else { s.key } + 0.2
    };
    // Each system: its bars, stretch, whether it fills the width, and the room
    // its courtesy signatures take.
    let mut plans: Vec<(Range<usize>, f32, bool, f32)> = Vec::new();
    let mut a = 0;
    while a < n {
        let open = probe.opening_width(a, names);
        let mut w = open;
        let mut b = a;
        while b < n {
            // A joined rest goes whole onto one system.
            let unit = probe.run_from(b).map_or(b + 1, |r| r.end);
            let add: f32 = (b..unit).map(|m| bar_w(m, m == a, 1.0)).sum();
            let next = probe.run_from(b).map_or(b + 1, |r| r.end);
            let courtesy = match springs.get(next) {
                Some(s) if next < n => (s.key + s.time - 0.3).max(0.0),
                _ => 0.0,
            };
            if b > a && w + add + courtesy > width {
                break;
            }
            w += add;
            b = unit;
        }
        // Room for the next system's key and time, shown again before the break.
        let courtesy = match springs.get(b) {
            Some(s) if b < n && s.key + s.time > 0.0 => s.key + s.time - 0.3,
            _ => 0.0,
        };
        let total = |st: f32| open + courtesy + (a..b).map(|m| bar_w(m, m == a, st)).sum::<f32>();
        // A short last system keeps its ideal spacing.
        let fill = b < n || total(1.0) >= 0.75 * width;
        let mut stretch = 1.0;
        if fill && total(1.0) < width {
            let (mut lo, mut hi) = (1.0_f32, 2.0_f32);
            while total(hi) < width && hi < 64.0 {
                hi *= 2.0;
            }
            for _ in 0..30 {
                let mid = (lo + hi) / 2.0;
                if total(mid) < width {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            stretch = lo;
        }
        plans.push((a..b, stretch, fill, courtesy));
        a = b;
    }

    // Draws each system with its page's left edge at `at[k].0` and its top line
    // at `at[k].1`.
    let draw = |at: &[(f32, f32)]| {
        let mut l = make();
        for (k, (bars, stretch, fill, courtesy)) in plans.iter().enumerate() {
            let (x, y) = at[k];
            l.x_origin = x + page.margin;
            l.stretch = *stretch;
            l.force_end = fill.then_some(x + page.margin + width - courtesy);
            l.system(bars.clone(), y, k == 0 && names);
        }
        l.after_bars();
        l
    };

    // How far each system reaches above its top line and below its bottom one,
    // laid out far apart to measure.
    const APART: f32 = 1000.0;
    let probe: Vec<(f32, f32)> = (0..plans.len()).map(|k| (0.0, k as f32 * APART)).collect();
    let measured = draw(&probe);
    let rows_h = measured.row_offsets.last().copied().unwrap_or(0.0) + 4.0;
    let mut reach = vec![(0.0_f32, rows_h); plans.len()];
    for i in measured.items.iter().chain(&measured.under) {
        let k = ((i.bounds.y0 + i.bounds.y1) / 2.0 / APART).round();
        let Some(r) = reach.get_mut(k.max(0.0) as usize) else {
            continue;
        };
        let base = k * APART;
        r.0 = r.0.max(base - i.bounds.y0);
        r.1 = r.1.max(i.bounds.y1 - base);
    }

    // Stack the systems down pages.
    let meta = score.metadata();
    let title = meta.title.clone().filter(|t| !t.is_empty());
    let composer = meta.composer.clone().filter(|t| !t.is_empty());
    let part_name = part
        .and_then(|p| score.part(p))
        .map(|p| p.name.clone())
        .filter(|n| !n.is_empty());
    let heading = if title.is_some() || composer.is_some() || part_name.is_some() {
        TITLE_SIZE * 1.5
            + if composer.is_some() || part_name.is_some() {
                COMPOSER_SIZE * 1.5
            } else {
                0.0
            }
            + 2.0
    } else {
        0.0
    };
    let bottom = page.height - page.margin;
    let mut pages: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
    let mut cursor = page.margin + heading;
    for (k, &(up, down)) in reach.iter().enumerate() {
        let h = up + down;
        if cursor + h > bottom && !pages.last().is_some_and(|p| p.is_empty()) {
            pages.push(Vec::new());
            cursor = page.margin;
        }
        pages.last_mut().expect("a page").push((k, cursor + up));
        cursor += h + SYSTEM_GAP;
    }
    // A full page spreads its systems down to the bottom margin.
    let last_page = pages.len() - 1;
    for (p, systems) in pages.iter_mut().enumerate() {
        let Some(&(k, top)) = systems.last() else {
            continue;
        };
        let spare = bottom - (top + reach[k].1 - reach[k].0);
        if p < last_page && systems.len() > 1 && spare > 0.0 && spare < 0.35 * page.height {
            let each = spare / (systems.len() - 1) as f32;
            for (i, s) in systems.iter_mut().enumerate() {
                s.1 += each * i as f32;
            }
        }
    }
    // Pages lie side by side, as a printed score opens.
    let stride = page.width + PAGE_GAP;
    let mut at = vec![(0.0, 0.0); plans.len()];
    for (p, systems) in pages.iter().enumerate() {
        for &(k, y) in systems {
            at[k] = (p as f32 * stride, y);
        }
    }

    let mut l = draw(&at);
    if let Some(t) = title {
        let y = page.margin + TITLE_SIZE;
        l.text(
            t,
            page.width / 2.0,
            y,
            TITLE_SIZE,
            Anchor::Middle,
            Owner::Score,
        );
    }
    if let Some(c) = composer {
        let y = page.margin + TITLE_SIZE * 1.5 + COMPOSER_SIZE;
        let x = page.width - page.margin;
        l.text(c, x, y, COMPOSER_SIZE, Anchor::End, Owner::Score);
    }
    if let (Some(name), Some(p)) = (part_name, part) {
        // A part's name heads its first page, on the left.
        let y = page.margin + TITLE_SIZE * 1.5 + COMPOSER_SIZE;
        l.text(
            name,
            page.margin,
            y,
            COMPOSER_SIZE,
            Anchor::Start,
            Owner::Part(p),
        );
    }
    let rects = (0..pages.len())
        .map(|p| {
            let x = p as f32 * stride;
            Rect::new(x, 0.0, x + page.width, page.height)
        })
        .collect();
    let mut d = l.finish(Some(rects));
    d.width = pages.len() as f32 * stride - PAGE_GAP;
    d.height = page.height;
    d
}

fn frac(f: Fraction) -> f32 {
    f.numer() as f32 / f.denom() as f32
}

/// The ideal room after a note lasting `d` whole notes, before the next.
fn spring(d: Fraction) -> f32 {
    1.4 + 1.8 * (frac(d).max(0.0) * 4.0).sqrt()
}

/// A width for text in the text font (a serif, as Times), for spacing and hit
/// boxes: each character's width in ems, by its kind, a little generous so text
/// set in a wider font still fits.
fn text_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.3,
            'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '/' | ' ' | '-' => 0.36,
            'm' | 'w' => 0.8,
            'M' | 'W' => 0.95,
            c if c.is_ascii_uppercase() => 0.7,
            c if wide(c) => 1.0,
            _ => 0.52,
        })
        .sum::<f32>()
        * size
}

/// Whether a character is set a full em wide, as the Chinese, Japanese and
/// Korean scripts are (Unicode's East Asian wide and fullwidth ranges, roughly).
fn wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFD)
}

/// How big a chord symbol's accidentals are drawn: about the height of its
/// capitals.
const CSYM_SCALE: f32 = 0.5;

/// A piece of a chord symbol: text, or an accidental drawn from the music font.
#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Text(String),
    Glyph(char),
}

/// A chord symbol as it is drawn: "Bb7b9/Ab" is B, a flat, "7", a flat, "9/A" and
/// a flat. A `b` is a flat after a note letter (the root, or the bass after `/`)
/// or before a number (an altered degree); `#` is always a sharp.
fn symbol_pieces(symbol: &str) -> Vec<Piece> {
    let chars: Vec<char> = symbol.chars().collect();
    let mut out = Vec::new();
    let mut text = String::new();
    let mut k = 0;
    while k < chars.len() {
        let c = chars[k];
        let after_letter =
            k > 0 && ('A'..='G').contains(&chars[k - 1]) && (k == 1 || chars[k - 2] == '/');
        let before_number = chars.get(k + 1).is_some_and(|n| n.is_ascii_digit());
        let double = chars.get(k + 1) == Some(&c);
        let glyph = match c {
            '#' if double => Some(g::CSYM_DOUBLE_SHARP),
            '#' => Some(g::CSYM_SHARP),
            'b' if (after_letter || before_number) && double && after_letter => {
                Some(g::CSYM_DOUBLE_FLAT)
            }
            'b' if after_letter || before_number => Some(g::CSYM_FLAT),
            _ => None,
        };
        match glyph {
            Some(ch) => {
                if !text.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut text)));
                }
                out.push(Piece::Glyph(ch));
                k += if matches!(ch, g::CSYM_DOUBLE_SHARP | g::CSYM_DOUBLE_FLAT) {
                    2
                } else {
                    1
                };
            }
            None => {
                text.push(c);
                k += 1;
            }
        }
    }
    if !text.is_empty() {
        out.push(Piece::Text(text));
    }
    out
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
    system: usize,
}

/// What ties and slurs need to know of an event once it is drawn.
#[derive(Clone, Copy)]
struct Drawn {
    system: usize,
    row: usize,
    voice: u8,
    several_voices: bool,
    stem_up: bool,
    /// The stem's x and the y of its far end, when it has one.
    stem: Option<(f32, f32)>,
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
    /// Where it ends in the bar.
    end: Fraction,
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
    /// How far right of its column it is drawn, to keep clear of another voice.
    shift: f32,
    /// Where a rest is drawn, when another voice moves it.
    rest_y: Option<f32>,
}

struct Layout<'a> {
    score: &'a Score,
    font: &'a Font,
    d: Defaults,
    items: Vec<Item>,
    rows: Vec<Row>,
    heads: HashMap<NoteId, Head>,
    event_heads: HashMap<EventId, Vec<(NoteId, Head)>>,
    drawn: HashMap<EventId, Drawn>,
    /// Each bar's columns (offset, x) and its end (length, x), for placing things
    /// that are not on a column, such as chord symbols.
    bars: Vec<BarColumns>,
    /// The highest point drawn on the top staff in each bar.
    bar_tops: Vec<f32>,
    bar_starts: Vec<f32>,
    head_w: f32,
    /// Each bar's chord symbols: where each starts and how wide it is drawn.
    symbols: Vec<Vec<(Fraction, f32)>>,
    /// Where the last chord symbol placed ends, with room after it: the next may
    /// not start before.
    symbol_end: f32,
    /// Each row's top below the first row's.
    row_offsets: Vec<f32>,
    /// Where systems start across the page.
    x_origin: f32,
    /// How much more room than its ideal the music gets, to fill a system.
    stretch: f32,
    /// Where the bar being laid out must end, when it ends a filled system.
    force_end: Option<f32>,
    /// What each bar needs at stretch 1 and how it grows.
    springs: Vec<BarSprings>,
    /// The systems drawn so far.
    systems: Vec<SystemInfo>,
    /// The system each bar is in.
    bar_system: Vec<usize>,
    /// Staff lines, drawn under everything else.
    under: Vec<Item>,
    /// Bars of rest in a row, each run drawn as one bar.
    runs: Vec<Range<usize>>,
}

/// How a bar's width grows with the stretch: it is `fixed` plus, for each gap,
/// the larger of its spring times the stretch and the least room it needs.
#[derive(Clone, Debug, Default)]
struct BarSprings {
    /// Key and time signature changes before it.
    key: f32,
    time: f32,
    fixed: f32,
    gaps: Vec<(f32, f32)>,
    /// The least a bar can be, as for a bar's rest.
    least: f32,
    /// Joined into the bar of rest before it, so taking no room of its own.
    joined: bool,
}

impl BarSprings {
    fn width(&self, stretch: f32) -> f32 {
        let w = self.fixed
            + self
                .gaps
                .iter()
                .map(|(spring, min)| (spring * stretch).max(*min))
                .sum::<f32>();
        w.max(self.least)
    }
}

/// A system as drawn.
#[derive(Clone, Debug)]
struct SystemInfo {
    /// Each row's top line.
    tops: Vec<f32>,
    /// Where its staves start and end.
    x0: f32,
    x1: f32,
    /// Where its staff lines end: past a final bar line's thick line, or a
    /// courtesy key or time signature.
    lines_end: f32,
    /// Where its first bar's music starts.
    music: f32,
    /// Its items, not counting ties, slurs and what is drawn after the bars.
    items: Range<usize>,
}

impl<'a> Layout<'a> {
    fn new(score: &'a Score, font: &'a Font, only: Option<PartId>) -> Layout<'a> {
        let mut rows = Vec::new();
        let mut top = TOP_MARGIN;
        let parts = score.parts().filter(|p| only.is_none_or(|o| o == p.id));
        for (pi, part) in parts.enumerate() {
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
        let row_offsets = rows.iter().map(|r| r.top - TOP_MARGIN).collect();
        let mut symbols = vec![Vec::new(); score.measure_count()];
        for (_, h) in score.harmony_spans() {
            if let Some(m) = score.measure_index(h.start.measure) {
                let pieces = symbol_pieces(&h.harmony.symbol);
                symbols[m].push((h.start.offset, pieces_width(font, &pieces)));
            }
        }
        Layout {
            symbols,
            symbol_end: f32::MIN,
            row_offsets,
            x_origin: 0.0,
            stretch: 1.0,
            force_end: None,
            springs: Vec::new(),
            systems: Vec::new(),
            bar_system: Vec::new(),
            under: Vec::new(),
            runs: Vec::new(),
            score,
            font,
            d: font.defaults,
            items: Vec::new(),
            rows,
            heads: HashMap::new(),
            event_heads: HashMap::new(),
            drawn: HashMap::new(),
            bars: Vec::new(),
            bar_tops: Vec::new(),
            bar_starts: Vec::new(),
            head_w: font.width(g::NOTEHEAD_BLACK).max(1.0),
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

    /// The whole score as one strip.
    fn galley(mut self) -> Display {
        if self.rows.is_empty() || self.score.measure_count() == 0 {
            return Display {
                items: Vec::new(),
                width: 10.0,
                height: TOP_MARGIN + BOTTOM_MARGIN,
                ..Display::default()
            };
        }
        let n = self.score.measure_count();
        let end = self.system(0..n, TOP_MARGIN, true);
        self.after_bars();
        let end_x = end + if self.d.thick_barline > 0.0 { 1.0 } else { 0.0 };
        let mut d = self.finish(None);
        d.width = end_x;
        let bottom = self.rows.last().map_or(0.0, |r| r.top + 4.0);
        d.height = d.items.iter().map(|i| i.bounds.y1).fold(bottom, f32::max) + BOTTOM_MARGIN;
        d
    }

    /// Ties, slurs, chord symbols and tempo marks, which are placed once every
    /// bar is.
    fn after_bars(&mut self) {
        self.ties();
        self.slurs();
        self.chord_symbols();
        self.tempo_marks();
    }

    fn finish(&mut self, pages: Option<Vec<Rect>>) -> Display {
        let mut items = std::mem::take(&mut self.under);
        items.append(&mut self.items);
        let systems = self
            .systems
            .iter()
            .map(|s| System {
                staves: self
                    .rows
                    .iter()
                    .zip(&s.tops)
                    .map(|(r, t)| (r.staff, *t))
                    .collect(),
                x0: s.x0,
                x1: s.lines_end,
            })
            .collect();
        Display {
            items,
            width: 0.0,
            height: 0.0,
            systems,
            bars: (0..self.bars.len())
                .filter_map(|m| self.bar_timeline(m))
                .collect(),
            pages: pages.unwrap_or_default(),
        }
    }

    /// The width of a system's opening (names, braces, clefs, key, and the time
    /// signature on the first), drawing nothing.
    fn opening_width(&mut self, first: usize, names: bool) -> f32 {
        let keep = self.items.len();
        let x_staff = self.opening_names_and_braces(first == 0 && names);
        let mut x = self.opening_clefs(x_staff + 0.8, first);
        x = self.key_signatures(x, first, None, self.score.key_signature_at(first));
        if first == 0 && !matches!(self.measure_kind(0), MeasureKind::Free { .. }) {
            let shapes = self.score.measure_shapes();
            let mid = self.score.measure_id_at(0).expect("bar 0");
            x = self.time_signatures(x, shapes[0].0, mid);
        }
        self.items.truncate(keep);
        x - self.x_origin
    }

    /// Draws a system of `bars` with its first staff's top line at `y`; returns
    /// where it ends.
    fn system(&mut self, bars: Range<usize>, y: f32, names: bool) -> f32 {
        for (r, off) in self.row_offsets.iter().enumerate() {
            self.rows[r].top = y + off;
        }
        self.symbol_end = f32::MIN;
        let first_item = self.items.len();
        let first = bars.start;
        let x_staff = self.opening_names_and_braces(names);
        let mut x = x_staff + 0.8;
        x = self.opening_clefs(x, first);
        let key = self.score.key_signature_at(first);
        x = self.key_signatures(x, first, None, key);
        let shapes = self.score.measure_shapes();
        if first == 0 && !matches!(self.measure_kind(0), MeasureKind::Free { .. }) {
            let mid = self.score.measure_id_at(0).expect("bar 0");
            x = self.time_signatures(x, shapes[0].0, mid);
        }
        let music = x;
        let last = shapes.len() - 1;
        let force = self.force_end.take();
        let mut end = x;
        let mut m = bars.start;
        while m < bars.end {
            let shape = shapes[m];
            let mid = self.score.measure_id_at(m).expect("index in range");
            let measure = self.score.measure(mid).expect("measure exists").clone();
            let mut springs = BarSprings::default();
            if m > 0 {
                let before = x;
                if let Some(k) = measure.key {
                    let old = self.score.key_signature_at(m - 1);
                    if old != k && m != first {
                        x = self.key_signatures(x, m, Some(old), k);
                    }
                }
                springs.key = x - before;
                let free = matches!(measure.kind, MeasureKind::Free { .. });
                if let (Some(t), false) = (measure.time, free) {
                    let before = x;
                    x = self.time_signatures(x, t, mid);
                    springs.time = x - before;
                }
            }
            self.springs.push(springs);
            self.bar_starts.push(x);
            self.bar_system.push(self.systems.len());
            let run = self.run_from(m).filter(|r| r.end <= bars.end);
            let unit_end = run.as_ref().map_or(m + 1, |r| r.end);
            if unit_end == bars.end {
                self.force_end = force;
            }
            end = match run {
                Some(r) => self.multirest(r, x),
                None => self.bar(m, x, shape, m == first),
            };
            self.force_end = None;
            for _ in m + 1..unit_end {
                self.springs.push(BarSprings {
                    joined: true,
                    ..BarSprings::default()
                });
                self.bar_starts.push(x);
                self.bar_system.push(self.systems.len());
            }
            let end_bar = unit_end - 1;
            let end_id = self.score.measure_id_at(end_bar).expect("index in range");
            let double = end_bar < last && self.key_changes(end_bar + 1);
            self.bar_line(end, end_id, end_bar == last, double);
            x = end + if end_bar == last { 0.0 } else { 0.2 };
            m = unit_end;
        }
        // Staff lines, out to the far edge of a final bar line's thick line.
        // Before a break, the next system's new key and time, after the bar line.
        let mut courtesy = end;
        if bars.end < shapes.len() {
            let next = bars.end;
            let mid = self.score.measure_id_at(next).expect("index in range");
            let measure = self.score.measure(mid).expect("measure exists").clone();
            let mut cx = end + 0.2;
            if self.key_changes(next)
                && let Some(k) = measure.key
            {
                let old = self.score.key_signature_at(next - 1);
                cx = self.key_signatures(cx, next, Some(old), k);
            }
            let free = matches!(measure.kind, MeasureKind::Free { .. });
            if let (Some(t), false) = (measure.time, free) {
                cx = self.time_signatures(cx, t, mid);
            }
            if cx > end + 0.2 {
                courtesy = cx - 0.5;
            }
        }
        let lines_end = if bars.end == shapes.len() {
            end + self.d.barline_separation + self.d.thick_barline
        } else {
            courtesy
        };
        for r in 0..self.rows.len() {
            for l in 0..5 {
                let y = self.rows[r].top + l as f32;
                let h = self.d.staff_line / 2.0;
                self.under.push(Item {
                    shape: Shape::Line {
                        x0: x_staff,
                        y0: y,
                        x1: lines_end,
                        y1: y,
                        thickness: self.d.staff_line,
                    },
                    owner: Owner::Score,
                    bounds: Rect::new(x_staff, y - h, lines_end, y + h),
                });
            }
        }
        self.systems.push(SystemInfo {
            tops: self.rows.iter().map(|r| r.top).collect(),
            x0: x_staff,
            x1: end,
            lines_end,
            music,
            items: first_item..self.items.len(),
        });
        end
    }

    /// The run of joined rests starting at bar `m`, if one does.
    fn run_from(&self, m: usize) -> Option<Range<usize>> {
        self.runs.iter().find(|r| r.start == m).cloned()
    }

    /// Runs of two or more bars in which every staff shown only rests the whole
    /// bar, nothing else happens (a clef or chord symbol, or a key, time or tempo
    /// change after the run's first bar), and so they can be drawn as one.
    fn rest_runs(&self) -> Vec<Range<usize>> {
        let n = self.score.measure_count();
        let mut out = Vec::new();
        let mut m = 0;
        while m < n {
            if !self.resting(m) {
                m += 1;
                continue;
            }
            let mut e = m + 1;
            while e < n && self.resting(e) && !self.changes(e) {
                e += 1;
            }
            if e - m >= 2 {
                out.push(m..e);
            }
            m = e;
        }
        out
    }

    /// Whether bar `m` changes the key.
    fn key_changes(&self, m: usize) -> bool {
        m > 0
            && self
                .score
                .measure_id_at(m)
                .and_then(|id| self.score.measure(id))
                .and_then(|mm| mm.key)
                .is_some_and(|k| k != self.score.key_signature_at(m - 1))
    }

    /// Whether bar `m` starts a new key, time or tempo.
    fn changes(&self, m: usize) -> bool {
        self.score
            .measure_id_at(m)
            .and_then(|id| self.score.measure(id))
            .is_some_and(|mm| mm.key.is_some() || mm.time.is_some() || mm.tempo.is_some())
    }

    /// Whether every staff shown rests for the whole of bar `m`, with nothing
    /// else in it.
    fn resting(&self, m: usize) -> bool {
        if !matches!(self.measure_kind(m), MeasureKind::Regular) {
            return false;
        }
        if self.symbols.get(m).is_some_and(|s| !s.is_empty()) {
            return false;
        }
        let Some(mid) = self.score.measure_id_at(m) else {
            return false;
        };
        self.rows.iter().all(|row| {
            if self.score.clef_changes(row.staff, mid).next().is_some() {
                return false;
            }
            let Some(sm) = self.score.staff_measure(row.staff, mid) else {
                return true;
            };
            sm.voices.values().all(|list| {
                list.len() <= 1
                    && list.iter().all(|e| {
                        self.score
                            .event(*e)
                            .is_some_and(|ev| ev.is_rest() && ev.tuplet.is_none())
                    })
            })
        })
    }

    /// Bars of rest in a row, drawn as one bar: a thick bar across each staff's
    /// middle line, closed at each end, and how many bars over the top staff.
    /// Returns where it ends.
    fn multirest(&mut self, run: Range<usize>, x_start: f32) -> f32 {
        let first_item = self.items.len();
        let (spring, least) = (8.0, 10.0);
        let mut end = x_start + 1.0 + (spring * self.stretch).max(least);
        if let Some(f) = self.force_end {
            end = end.max(f);
        }
        if let Some(s) = self.springs.last_mut() {
            s.fixed = 1.0;
            s.gaps = vec![(spring, least)];
            s.least = 0.0;
        }
        let first = self.score.measure_id_at(run.start).expect("index in range");
        let (a, b) = (x_start + 1.5, end - 1.5);
        for r in 0..self.rows.len() {
            let top = self.rows[r].top;
            // The bar belongs to the first bar's rest on this staff.
            let owner = self
                .score
                .staff_measure(self.rows[r].staff, first)
                .and_then(|sm| {
                    sm.voices
                        .values()
                        .next()
                        .and_then(|l| l.iter().next().copied())
                })
                .map_or(Owner::Measure(first), Owner::Event);
            self.line(a, top + 2.0, b, top + 2.0, 0.6, owner);
            let th = self.d.thin_barline * 1.5;
            self.line(a, top + 1.0, a, top + 3.0, th, owner);
            self.line(b, top + 1.0, b, top + 3.0, th, owner);
        }
        let digits: Vec<char> = run
            .len()
            .to_string()
            .chars()
            .filter_map(|c| c.to_digit(10))
            .map(g::time_digit)
            .collect();
        let w: f32 = digits.iter().map(|c| self.font.width(*c)).sum();
        let mut cx = (a + b) / 2.0 - w / 2.0;
        let y = self.rows[0].top - 1.5;
        for c in digits {
            self.glyph(c, cx, y, 1.0, Owner::Measure(first));
            cx += self.font.width(c);
        }
        let top = self.rows[0].top;
        let bar_top = self.items[first_item..]
            .iter()
            .filter(|i| i.bounds.y1 < top + 6.0)
            .map(|i| i.bounds.y0)
            .fold(top, f32::min);
        let shapes = self.score.measure_shapes();
        for m in run {
            let len = shapes[m].1;
            self.bar_tops.push(bar_top);
            self.bars.push((Vec::new(), (len, end)));
        }
        end
    }

    fn measure_kind(&self, m: usize) -> MeasureKind {
        self.score
            .measure_id_at(m)
            .and_then(|id| self.score.measure(id))
            .map_or(MeasureKind::Regular, |mm| mm.kind)
    }

    /// Part names, braces and the line joining the staves; returns where staves start.
    fn opening_names_and_braces(&mut self, names: bool) -> f32 {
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
        let names_w = if names {
            parts
                .iter()
                .map(|(_, n, _)| text_width(n, NAME_SIZE))
                .fold(0.0, f32::max)
        } else {
            0.0
        };
        let braces = parts.iter().any(|(_, _, rows)| rows.len() > 1);
        let x_staff = self.x_origin
            + 1.0
            + if names_w > 0.0 { names_w + 1.0 } else { 0.0 }
            + if braces { 1.8 } else { 0.0 };
        for (id, name, rows) in &parts {
            let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else {
                continue;
            };
            let top = self.rows[first].top;
            let bottom = self.rows[last].top + 4.0;
            if names && !name.is_empty() {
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

    fn opening_clefs(&mut self, x: f32, measure: usize) -> f32 {
        let mut w: f32 = 0.0;
        for r in 0..self.rows.len() {
            let staff = self.rows[r].staff;
            let clef = self.score.clef_at(staff, measure, Fraction::ZERO);
            let (ch, pos) = g::clef(clef, false);
            let y = self.y(r, pos);
            self.glyph(ch, x, y, 1.0, Owner::Staff(staff));
            w = w.max(self.font.width(ch));
        }
        x + w + 1.0
    }

    /// Key signatures on every staff (with naturals cancelling `old`'s accidentals
    /// when they go); returns where the music goes on.
    fn key_signatures(
        &mut self,
        x: f32,
        measure: usize,
        old: Option<KeySignature>,
        key: KeySignature,
    ) -> f32 {
        let mut w: f32 = 0.0;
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

    /// A bar line at `x`: a final one at the end, and a double one before a key
    /// change.
    fn bar_line(&mut self, x: f32, mid: playford_core::MeasureId, last: bool, double: bool) {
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
            if double && !last {
                let dx = x - self.d.barline_separation - self.d.thin_barline;
                self.line(dx, top, dx, bottom, self.d.thin_barline, owner);
            }
            if last {
                let tx = x + self.d.barline_separation + self.d.thick_barline / 2.0;
                self.line(tx, top, tx, bottom, self.d.thick_barline, owner);
            }
        }
    }

    /// Prepares, spaces and draws one bar; returns where it ends.
    fn bar(
        &mut self,
        m: usize,
        x_start: f32,
        (time, len): (TimeSignature, Fraction),
        opens_system: bool,
    ) -> f32 {
        let score = self.score;
        let mid = score.measure_id_at(m).expect("index in range");
        let kind = self.measure_kind(m);
        let first_item = self.items.len();
        let mut preps: Vec<Prep> = Vec::new();
        // Beam groups: (indexes into preps, the beams of each).
        let mut groups: Vec<BeamGroup> = Vec::new();
        let mut clef_changes: Vec<(usize, Fraction, Clef)> = Vec::new();
        let mut springs = BarSprings::default();
        let rows: Vec<_> = self
            .rows
            .iter()
            .map(|row| (row.staff, row.transposition))
            .collect();
        for (r, (staff, t)) in rows.into_iter().enumerate() {
            let Some(sm) = score.staff_measure(staff, mid) else {
                continue;
            };
            for (o, c) in score.clef_changes(staff, mid) {
                // A system's opening clef already shows a change on its first beat.
                if !(opens_system && o == Fraction::ZERO) {
                    clef_changes.push((r, o, c));
                }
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
                        end: if whole_bar_rest {
                            len
                        } else {
                            offset + score.event_duration(ev)
                        },
                        several_voices: several,
                        whole_bar_rest,
                        base: ev.value.base,
                        dots: ev.value.dots,
                        notes,
                        stem_up: notation::stem_up(&positions, voice, several),
                        beam_end: None,
                        left: 0.0,
                        right: 0.0,
                        shift: 0.0,
                        rest_y: None,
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
        self.voices_apart(&mut preps);
        for (members, _) in &groups {
            // Beamed notes draw no flag, so they need no room for one.
            for &i in members {
                if preps[i].stem_up {
                    preps[i].right = preps[i].right.min(self.head_w + dots_room(preps[i].dots));
                }
            }
        }

        // Columns: every offset where something starts, on any staff, or a chord
        // symbol does.
        let symbols = self.symbols.get(m).cloned().unwrap_or_default();
        let mut offsets: Vec<Fraction> = preps
            .iter()
            .map(|p| p.offset)
            .chain(symbols.iter().map(|s| s.0))
            .filter(|o| *o < len)
            .collect();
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
                let min = prev_right + 0.5 + left;
                springs.gaps.push((spring(gap), min));
                (x + spring(gap) * self.stretch).max(x + min)
            };
            // A chord symbol starts after the one before it ends.
            if let Some(&(_, w)) = symbols.iter().find(|s| s.0 == o) {
                x = x.max(self.symbol_end);
                self.symbol_end = x + w + 0.8;
            }
            columns.push((o, x));
            prev_right = preps
                .iter()
                .filter(|p| p.offset == o && !p.whole_bar_rest)
                .map(|p| p.shift + p.right)
                .fold(0.0, f32::max);
        }
        let first_left = columns.first().map_or(0.0, |c| c.1 - x_start);
        springs.fixed = first_left;
        let end = match (offsets.last(), columns.last()) {
            (Some(&o), Some(&(_, cx))) => {
                let min = prev_right + 1.0;
                springs.gaps.push((spring(len - o), min));
                let room = (cx + spring(len - o) * self.stretch).max(cx + min);
                if preps.iter().all(|p| p.whole_bar_rest) {
                    springs.least = 8.0;
                    room.max(x_start + 8.0)
                } else {
                    room
                }
            }
            _ => {
                springs.least = 6.0;
                x_start + 6.0
            }
        };
        let end = self.force_end.map_or(end, |f| end.max(f));
        let keep = self.springs.last_mut().expect("pushed for this bar");
        keep.fixed = springs.fixed;
        keep.gaps = springs.gaps;
        keep.least = springs.least;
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
                col_x(p.offset) + p.shift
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

    /// Where a rest sits on its own: a whole rest hangs from the fourth line, the
    /// others centre on the middle one.
    fn rest_home(&self, row: usize, ch: char) -> f32 {
        self.rows[row].top + if ch == g::REST_WHOLE { 1.0 } else { 2.0 }
    }

    /// Keeps voices that share a staff apart. Where an up-stem voice's notes come
    /// within a second of a down-stem voice's at the same moment, or cross them,
    /// the up-stem voice moves right by a notehead, unless the two meet on one
    /// note with the same head, which they share. A rest moves away from the
    /// middle of the staff, above for the upper voices and below for the lower
    /// ones, by whole spaces, at least one and as many as it takes to clear the
    /// other voices' notes while it lasts.
    fn voices_apart(&self, preps: &mut [Prep]) {
        for i in 0..preps.len() {
            let p = &preps[i];
            if !p.several_voices || !p.stem_up || p.notes.is_empty() {
                continue;
            }
            let lo = p.notes.iter().map(|n| n.pos).min().unwrap_or(0);
            let mut shift: f32 = 0.0;
            for q in preps.iter() {
                if q.row != p.row
                    || q.offset != p.offset
                    || q.voice == p.voice
                    || q.stem_up
                    || q.notes.is_empty()
                {
                    continue;
                }
                let hi = q.notes.iter().map(|n| n.pos).max().unwrap_or(0);
                if lo > hi + 1 {
                    continue;
                }
                let shared = lo == hi
                    && p.notes.iter().filter(|n| n.pos <= hi).count() == 1
                    && q.notes.iter().filter(|n| n.pos >= lo).count() == 1
                    && g::notehead(p.base) == g::notehead(q.base)
                    && p.dots == q.dots;
                if !shared {
                    let w = self.font.width(g::notehead(q.base));
                    let w = if q.notes.iter().any(|n| n.displaced > 0) {
                        2.0 * w
                    } else {
                        w
                    };
                    shift = shift.max(w);
                }
            }
            preps[i].shift = shift;
        }
        for i in 0..preps.len() {
            let p = &preps[i];
            if !p.several_voices || !p.notes.is_empty() {
                continue;
            }
            let ch = if p.whole_bar_rest {
                g::REST_WHOLE
            } else {
                g::rest(p.base)
            };
            let up = p.voice % 2 == 1;
            // The nearest edge of the other voices' heads while the rest lasts.
            let heads = preps
                .iter()
                .filter(|q| {
                    q.row == p.row && q.voice != p.voice && q.offset < p.end && p.offset < q.end
                })
                .flat_map(|q| q.notes.iter().map(|n| self.y(p.row, n.pos)));
            let edge = if up {
                heads.map(|y| y - 0.5).fold(f32::MAX, f32::min)
            } else {
                heads.map(|y| y + 0.5).fold(f32::MIN, f32::max)
            };
            let b = self
                .font
                .bounds(ch)
                .place(0.0, self.rest_home(p.row, ch), 1.0);
            let mut moved = 1.0;
            while moved < 12.0 {
                let clear = if up {
                    b.y1 - moved <= edge - 0.25
                } else {
                    b.y0 + moved >= edge + 0.25
                };
                if clear {
                    break;
                }
                moved += 1.0;
            }
            let home = self.rest_home(p.row, ch);
            preps[i].rest_y = Some(if up { home - moved } else { home + moved });
        }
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
        let left_heads = if p.notes.iter().any(|n| n.displaced < 0) {
            head_w
        } else {
            0.0
        };
        let widths = self.accidental_columns(&p.notes);
        p.left = left_heads
            + if widths.is_empty() {
                0.0
            } else {
                0.2 + widths.iter().map(|w| w + 0.15).sum::<f32>()
            };
        // Ledger lines reach past the heads, and must not meet a neighbour's.
        let ledgers = p.notes.iter().any(|n| n.pos >= 6 || n.pos <= -6);
        if ledgers {
            let ext = self.d.leger_extension + 0.1;
            p.left = p.left.max(left_heads + ext);
        }
        let right_heads = if p.notes.iter().any(|n| n.displaced > 0) {
            2.0 * head_w
        } else {
            head_w
        };
        let flag: f32 = if has_stem
            && p.stem_up
            && notation::flags(playford_core::NoteValue::new(p.base, 0)) > 0
        {
            0.9
        } else {
            0.0
        };
        let ledger = if ledgers {
            self.d.leger_extension + 0.1
        } else {
            0.0
        };
        p.right = (right_heads + dots_room(p.dots)).max(head_w + flag.max(ledger));
    }

    /// The width of each column of an event's accidentals, nearest the heads
    /// first: as wide as the widest accidental in it.
    fn accidental_columns(&self, notes: &[NotePrep]) -> Vec<f32> {
        let mut widths: Vec<f32> = Vec::new();
        for n in notes {
            if let Some((alter, col)) = n.accidental {
                if widths.len() <= col {
                    widths.resize(col + 1, 0.0);
                }
                widths[col] = widths[col].max(self.font.width(g::accidental(alter)));
            }
        }
        widths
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
        let levels = beams.iter().flatten().map(|(l, _)| *l).max().unwrap_or(1);
        let extra = (levels.saturating_sub(2)) as f32 * (self.d.beam + self.d.beam_spacing);
        let stem_x: Vec<f32> = members
            .iter()
            .map(|&i| self.stem_x(&preps[i], col_x(preps[i].offset) + preps[i].shift))
            .collect();
        // At each stem, the note nearest the beam: the highest under a beam above.
        let near: Vec<f32> = members
            .iter()
            .map(|&i| {
                let ys = preps[i].notes.iter().map(|n| self.y(row, n.pos));
                if up {
                    ys.fold(f32::MAX, f32::min)
                } else {
                    ys.fold(f32::MIN, f32::max)
                }
            })
            .collect();
        let last = members.len() - 1;
        let slope = beam_slope(&near, &stem_x, up);
        // The beam as high (or low) as it needs to be for the shortest stem to be
        // a full one, and for every stem to reach the middle line.
        let at = |k: usize| stem_x[k] - stem_x[0];
        let limit = |k: usize| {
            if up {
                (near[k] - STEM - extra).min(middle)
            } else {
                (near[k] + STEM + extra).max(middle)
            }
        };
        let c = (0..=last).map(|k| limit(k) - slope * at(k)).fold(
            if up { f32::MAX } else { f32::MIN },
            |a, b| {
                if up { a.min(b) } else { a.max(b) }
            },
        );
        let line = |x: f32| c + slope * (x - stem_x[0]);
        for (k, &i) in members.iter().enumerate() {
            preps[i].beam_end = Some(line(stem_x[k]));
        }
        let step = self.d.beam + self.d.beam_spacing;
        let owner = Owner::Beam(preps[members[0]].id);
        let half = self.d.stem / 2.0;
        for level in 1..=levels {
            let off = if up {
                (level - 1) as f32 * step
            } else {
                -self.d.beam - (level - 1) as f32 * step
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
                    let (y0, y1) = (line(x0) + off, line(x1) + off);
                    out.push(Item {
                        shape: Shape::Beam {
                            x0,
                            y0,
                            x1,
                            y1,
                            thickness: self.d.beam,
                        },
                        owner,
                        bounds: Rect::new(x0, y0.min(y1), x1, y0.max(y1) + self.d.beam),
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
            let y = p.rest_y.unwrap_or_else(|| self.rest_home(r, ch));
            self.glyph(ch, x, y, 1.0, Owner::Event(p.id));
            let w = self.font.width(ch);
            // A whole-bar rest never shows dots, whatever its value underneath.
            let dots = if p.whole_bar_rest { 0 } else { p.dots };
            for k in 0..dots {
                let dy = if matches!(ch, g::REST_WHOLE) {
                    y + 0.5
                } else {
                    y - 0.5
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
                system: self.systems.len(),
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
        // Accidentals, each column right-aligned to the one nearer the heads.
        let widths = self.accidental_columns(&p.notes);
        for n in &p.notes {
            if let Some((alter, col)) = n.accidental {
                let ch = g::accidental(alter);
                let right = hx0 - 0.2 - widths[..col].iter().map(|w| w + 0.15).sum::<f32>();
                let ax = right - self.font.width(ch);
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
        let mut stem = None;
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
            stem = Some((sx, to));
            if p.beam_end.is_none() {
                let flags = notation::flags(playford_core::NoteValue::new(p.base, 0));
                if let Some(f) = g::flag(flags, p.stem_up) {
                    self.glyph(f, sx - self.d.stem / 2.0, to, 1.0, Owner::Event(p.id));
                }
            }
        }
        self.drawn.insert(
            p.id,
            Drawn {
                system: self.systems.len(),
                row: r,
                voice: p.voice,
                several_voices: p.several_voices,
                stem_up: p.stem_up,
                stem,
            },
        );
    }

    /// Brackets and numbers over tuplets, on the side away from the noteheads,
    /// beyond the beams and outside the staff. A tuplet one beam covers exactly
    /// has its number alone: the beam already shows which notes it holds.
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
            let Some(mut all) = boxes.iter().copied().reduce(Rect::union) else {
                continue;
            };
            let first = preps.iter().find(|q| q.id == members[0]);
            let above = first.is_none_or(|q| q.notes.is_empty() || q.stem_up);
            // The beams starting on its notes, which lie beyond the stems.
            let beams: Vec<(EventId, Rect)> = self.items[first_item..]
                .iter()
                .filter_map(|i| match i.owner {
                    Owner::Beam(e) if members.contains(&e) => Some((e, i.bounds)),
                    _ => None,
                })
                .collect();
            for (_, b) in &beams {
                all = all.union(*b);
            }
            // One beam from its first note to its last, and no further.
            let last = boxes.last().copied().unwrap_or(all);
            let beamed = members.len() > 1
                && beams.iter().all(|(e, _)| *e == members[0])
                && beams
                    .iter()
                    .map(|(_, b)| *b)
                    .reduce(Rect::union)
                    .is_some_and(|b| b.x1 <= last.x1 + 0.05 && b.x1 >= last.x0);
            let top = first.and_then(|q| self.rows.get(q.row)).map(|r| r.top);
            let mut y = if above { all.y0 - 1.0 } else { all.y1 + 1.0 };
            // Outside the staff, clear of its lines: a number alone a little
            // further, as its middle is where a bracket's line would be.
            if let Some(top) = top {
                let clear = if beamed { 1.3 } else { 1.0 };
                y = if above {
                    y.min(top - clear)
                } else {
                    y.max(top + 4.0 + clear)
                };
            }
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
            if !beamed {
                self.line(x0, y, x0, y + hook, th, owner);
                self.line(x1, y, x1, y + hook, th, owner);
                self.line(x0, y, mid - dw / 2.0 - 0.3, y, th, owner);
                self.line(mid + dw / 2.0 + 0.3, y, x1, y, th, owner);
            }
            let mut cx = mid - dw / 2.0;
            for c in digits {
                self.glyph(c, cx, y + 0.5, 1.0, owner);
                cx += self.font.width(c);
            }
        }
    }

    /// Ties curve away from the stem, or for several voices away from the other
    /// voices; in a chord the upper notes' ties curve up and the lower ones' down,
    /// a middle note's away from the stem, each starting close to its head.
    fn ties(&mut self) {
        let mut ties = Vec::new();
        for (&e, heads) in &self.event_heads {
            let Some(ev) = self.score.event(e) else {
                continue;
            };
            let EventKind::Pitched { notes } = &ev.kind else {
                continue;
            };
            let info = self.drawn.get(&e).copied();
            // The event's heads from the top down.
            let mut ys: Vec<f32> = heads.iter().map(|(_, h)| h.y).collect();
            ys.sort_by(f32::total_cmp);
            ys.dedup();
            for n in notes.iter() {
                if let (Some(to), Some(h)) = (n.tie_to, heads.iter().find(|(id, _)| *id == n.id))
                    && let Some(t) = self.heads.get(&to)
                {
                    let away = match info {
                        Some(d) if d.several_voices => d.voice % 2 == 1,
                        _ => !h.1.stem_up,
                    };
                    let up = if ys.len() < 2 {
                        away
                    } else {
                        let k = ys.iter().position(|y| *y == h.1.y).unwrap_or(0);
                        let mid = ys.len() - 1;
                        if 2 * k < mid {
                            true
                        } else if 2 * k > mid {
                            false
                        } else {
                            away
                        }
                    };
                    ties.push((e, n.id, h.1, *t, up, ys.len() > 1));
                }
            }
        }
        ties.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        for (e, n, from, to, up, chord) in ties {
            let dir = if up { -1.0 } else { 1.0 };
            let (start, end) = if chord {
                // Between the heads, beside them.
                (
                    (from.x1 + 0.15, from.y + 0.25 * dir),
                    (to.x0 - 0.15, to.y + 0.25 * dir),
                )
            } else {
                let inset = (from.x1 - from.x0) * 0.25;
                (
                    (from.x1 - inset, from.y + 0.6 * dir),
                    (to.x0 + inset, to.y + 0.6 * dir),
                )
            };
            let bow = |a: (f32, f32), b: (f32, f32)| dir * (0.5 + ((b.0 - a.0) * 0.04).min(0.5));
            let pieces = if from.system == to.system {
                vec![(start, end)]
            } else {
                // Broken across systems: to the end of the one, and from the start
                // of the other's music.
                let a = &self.systems[from.system];
                let b = &self.systems[to.system];
                vec![
                    (start, (a.x1 - 0.2, start.1)),
                    ((b.music - 1.0, end.1), end),
                ]
            };
            for (a, b) in pieces {
                self.curve(a, b, bow(a, b), self.d.tie_midpoint, Owner::Tie(e, n));
            }
        }
    }

    /// Slurs go on the side of the heads when every stem under them points the
    /// same way and above when they do not, or for several voices away from the
    /// other voices. An end at a stem on the slur's side meets the stem's tip;
    /// otherwise the head. A slur arches over what lies between its ends, and
    /// when arching would make it too tall, its ends move out instead, the one
    /// nearer what is in the way the more.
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
            let (Some(da), Some(db)) = (
                self.drawn.get(&s.start.event).copied(),
                self.drawn.get(&s.end.event).copied(),
            ) else {
                continue;
            };
            let centre = |heads: &[(NoteId, Head)]| {
                heads
                    .iter()
                    .map(|(_, h)| (h.x0 + h.x1) / 2.0)
                    .fold(0.0, f32::max)
            };
            let (xa, xb) = (centre(a), centre(b));
            // The events of the same staff and voice under the slur.
            let under: Vec<Drawn> = self
                .event_heads
                .iter()
                .filter_map(|(e, hs)| {
                    let d = self.drawn.get(e)?;
                    let x = centre(hs);
                    let after =
                        |s: usize, sx: f32, t: usize, tx: f32| s > t || (s == t && sx >= tx);
                    (d.row == da.row
                        && d.voice == da.voice
                        && after(d.system, x, da.system, xa)
                        && after(db.system, xb, d.system, x))
                    .then_some(*d)
                })
                .collect();
            let above = if da.several_voices {
                da.voice % 2 == 1
            } else {
                let stems: Vec<bool> = under
                    .iter()
                    .chain([&da, &db])
                    .filter(|d| d.stem.is_some())
                    .map(|d| d.stem_up)
                    .collect();
                match stems.first() {
                    Some(&first) if stems.iter().all(|&u| u == first) => !first,
                    Some(_) => true,
                    None => true,
                }
            };
            let dir = if above { -1.0 } else { 1.0 };
            let pick = |heads: &[(NoteId, Head)], note: Option<NoteId>| -> Option<Head> {
                if let Some(n) = note {
                    return heads.iter().find(|(id, _)| *id == n).map(|(_, h)| *h);
                }
                heads
                    .iter()
                    .map(|(_, h)| *h)
                    .reduce(|x, y| if (y.y > x.y) != above { y } else { x })
            };
            let (Some(h0), Some(h1)) = (pick(a, s.start.note), pick(b, s.end.note)) else {
                continue;
            };
            let end_at = |h: Head, d: Drawn| match d.stem {
                Some((sx, tip)) if d.stem_up == above => (sx, tip + 0.5 * dir),
                _ => ((h.x0 + h.x1) / 2.0, h.y + 0.9 * dir),
            };
            let start = end_at(h0, da);
            let end = end_at(h1, db);
            let owner = Owner::Slur(s.id);
            if da.system == db.system {
                self.arch(start, end, dir, da.system, da.row, owner);
                continue;
            }
            // Broken across systems: to the end of the first, over any between,
            // and from the start of the last one's music.
            let a = self.systems[da.system].x1 - 0.2;
            self.arch(start, (a, start.1), dir, da.system, da.row, owner);
            for sys in da.system + 1..db.system {
                let info = &self.systems[sys];
                let y = info.tops[da.row] + if above { -1.5 } else { 5.5 };
                let (x0, x1) = (info.music - 1.0, info.x1 - 0.2);
                self.arch((x0, y), (x1, y), dir, sys, da.row, owner);
            }
            let b = self.systems[db.system].music - 1.0;
            self.arch((b, end.1), end, dir, db.system, da.row, owner);
        }
    }

    /// A slur, or a piece of one, from `start` to `end` on one system, bowed in
    /// `dir` (-1 up) over whatever of that staff lies between.
    fn arch(
        &mut self,
        mut start: (f32, f32),
        mut end: (f32, f32),
        dir: f32,
        system: usize,
        row: usize,
        owner: Owner,
    ) {
        let above = dir < 0.0;
        let len = end.0 - start.0;
        let mut bow = dir * (len.abs() * 0.08).clamp(0.6, 2.0);
        if len > 1.0 {
            let info = &self.systems[system];
            let middles: Vec<f32> = info.tops.iter().map(|t| t + 2.0).collect();
            let row_of = |y: f32| {
                (0..middles.len())
                    .min_by(|&i, &j| (middles[i] - y).abs().total_cmp(&(middles[j] - y).abs()))
                    .unwrap_or(0)
            };
            let (lo, hi) = (start.0 + 0.4, end.0 - 0.4);
            const MOST: f32 = 3.0;
            let mut need_bow: f32 = bow.abs();
            let (mut lift_a, mut lift_b): (f32, f32) = (0.0, 0.0);
            let obstacles: Vec<(f32, f32)> = self.items[info.items.clone()]
                .iter()
                .filter(|i| {
                    matches!(i.owner, Owner::Event(_) | Owner::Note(..) | Owner::Beam(_))
                        && i.bounds.x1 > lo
                        && i.bounds.x0 < hi
                        && row_of((i.bounds.y0 + i.bounds.y1) / 2.0) == row
                })
                .flat_map(|i| {
                    let edge = if above { i.bounds.y0 } else { i.bounds.y1 };
                    [(i.bounds.x0.max(lo), edge), (i.bounds.x1.min(hi), edge)]
                })
                .collect();
            let reach = |x: f32, edge: f32| {
                let t = ((x - start.0) / len).clamp(0.05, 0.95);
                let base = start.1 + (end.1 - start.1) * t;
                // How far past the straight line the slur must reach here.
                (t, (edge + 0.5 * dir - base) * dir)
            };
            for &(x, edge) in &obstacles {
                let (t, r) = reach(x, edge);
                if r > 0.0 {
                    need_bow = need_bow.max((r / (3.0 * t * (1.0 - t))).min(MOST));
                }
            }
            for &(x, edge) in &obstacles {
                let (t, r) = reach(x, edge);
                let short = r - need_bow * 3.0 * t * (1.0 - t);
                if short > 0.0 {
                    // The end nearer the obstacle moves more.
                    let w = (1.0 - t) * (1.0 - t) + t * t;
                    lift_a = lift_a.max(short * (1.0 - t) / w);
                    lift_b = lift_b.max(short * t / w);
                }
            }
            bow = dir * need_bow;
            start.1 += lift_a * dir;
            end.1 += lift_b * dir;
        }
        self.curve(start, end, bow, self.d.slur_midpoint, owner);
    }

    /// The x of a point in a bar, between its columns.
    /// The top line of the first staff in a bar's system.
    fn bar_top_line(&self, m: usize) -> f32 {
        self.bar_system
            .get(m)
            .and_then(|s| self.systems.get(*s))
            .map_or(TOP_MARGIN, |s| s.tops[0])
    }

    fn x_at(&self, m: usize, offset: Fraction) -> Option<f32> {
        Some(self.bar_timeline(m)?.x_at(offset))
    }

    fn bar_timeline(&self, m: usize) -> Option<Bar> {
        let (cols, end) = self.bars.get(m)?;
        Some(Bar {
            start: self.bar_starts.get(m).copied().unwrap_or(0.0),
            columns: cols.clone(),
            end: *end,
            system: self.bar_system.get(m).copied().unwrap_or(0),
        })
    }

    fn chord_symbols(&mut self) {
        let spans: Vec<_> = self
            .score
            .harmony_spans()
            .into_iter()
            .map(|(id, h)| (id, h.start, h.harmony.symbol.clone()))
            .collect();
        for (id, start, symbol) in spans {
            let Some(m) = self.score.measure_index(start.measure) else {
                continue;
            };
            let top = self.bar_top_line(m);
            let Some(x) = self.x_at(m, start.offset) else {
                continue;
            };
            let y = (top - 2.0).min(self.bar_tops[m] - 0.8);
            let owner = Owner::Annotation(id);
            let mut x = x;
            for piece in symbol_pieces(&symbol) {
                match piece {
                    Piece::Text(t) => {
                        let w = text_width(&t, TEXT_SIZE);
                        self.text(t, x, y, TEXT_SIZE, Anchor::Start, owner);
                        x += w;
                    }
                    Piece::Glyph(ch) => {
                        self.glyph(ch, x + 0.05, y, CSYM_SCALE, owner);
                        x += self.font.width(ch) * CSYM_SCALE + 0.1;
                    }
                }
            }
        }
    }

    fn tempo_marks(&mut self) {
        for m in 0..self.score.measure_count() {
            let Some(mid) = self.score.measure_id_at(m) else {
                continue;
            };
            let top = self.bar_top_line(m);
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

/// A beam's slope, in staff spaces down per space across: following the first
/// and last notes, half their distance and at most a space, and flat when they
/// are level or a note between them comes nearer the beam than both.
fn beam_slope(near: &[f32], stem_x: &[f32], up: bool) -> f32 {
    let last = near.len().saturating_sub(1);
    let span = stem_x.get(last).copied().unwrap_or(0.0) - stem_x.first().copied().unwrap_or(0.0);
    if last == 0 || span <= 0.0 {
        return 0.0;
    }
    let (first, end) = (near[0], near[last]);
    let concave = near[1..last].iter().any(|&y| {
        if up {
            y < first.min(end) - 0.01
        } else {
            y > first.max(end) + 0.01
        }
    });
    if concave {
        return 0.0;
    }
    let dy = end - first;
    let rise = (dy.abs() * 0.5).min(1.0).min(span * 0.25);
    dy.signum() * rise / span
}

/// How wide a chord symbol's pieces are drawn.
fn pieces_width(font: &Font, pieces: &[Piece]) -> f32 {
    pieces
        .iter()
        .map(|p| match p {
            Piece::Text(t) => text_width(t, TEXT_SIZE),
            Piece::Glyph(ch) => font.width(*ch) * CSYM_SCALE + 0.1,
        })
        .sum()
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
    fn chord_symbols_draw_their_accidentals_from_the_music_font() {
        use Piece::{Glyph, Text};
        let t = |s: &str| Text(s.into());
        assert_eq!(symbol_pieces("Dm7"), vec![t("Dm7")]);
        assert_eq!(
            symbol_pieces("Bb7b9/Ab"),
            vec![
                t("B"),
                Glyph(g::CSYM_FLAT),
                t("7"),
                Glyph(g::CSYM_FLAT),
                t("9/A"),
                Glyph(g::CSYM_FLAT)
            ]
        );
        assert_eq!(
            symbol_pieces("F#m7b5"),
            vec![
                t("F"),
                Glyph(g::CSYM_SHARP),
                t("m7"),
                Glyph(g::CSYM_FLAT),
                t("5")
            ]
        );
        // A b that is a letter stays one: "sus", "dim", "add" have none, but "b"
        // after a quality is text unless a number follows.
        assert_eq!(
            symbol_pieces("Cmaj7#11"),
            vec![t("Cmaj7"), Glyph(g::CSYM_SHARP), t("11")]
        );
        assert_eq!(
            symbol_pieces("Ebb"),
            vec![t("E"), Glyph(g::CSYM_DOUBLE_FLAT)]
        );
    }

    #[test]
    fn staff_lines_reach_the_final_bar_line_s_thick_line() {
        let font = Font::bravura();
        let doc = playford_io::ptf::load(
            "ptf 1\npart p \"P\" clefs treble\nglobal 1: | time 4/4 |\np 1: | C5:1 |\n",
        )
        .unwrap();
        for d in [
            layout(doc.score(), &font),
            layout_pages(doc.score(), &font, &PageSize::letter()),
        ] {
            let thick = d
                .items
                .iter()
                .filter(|i| matches!(i.owner, Owner::Measure(_)))
                .filter_map(|i| match i.shape {
                    Shape::Line { thickness, .. } if thickness > 0.3 => Some(i.bounds),
                    _ => None,
                })
                .next()
                .expect("a final bar line");
            for i in d.items.iter().filter(|i| i.owner == Owner::Score) {
                if let Shape::Line { y0, y1, x1, .. } = i.shape
                    && y0 == y1
                {
                    assert!((x1 - thick.x1).abs() < 0.01, "{x1} against {}", thick.x1);
                }
            }
        }
    }

    #[test]
    fn a_system_before_a_change_ends_with_the_new_key_and_time() {
        let font = Font::bravura();
        // Every bar changes the key and the time, so every break comes before both.
        let n = 24;
        let global: Vec<String> = (0..n)
            .map(|b| {
                let (key, time) = if b % 2 == 0 {
                    ("G", "2/4")
                } else {
                    ("D", "3/4")
                };
                format!("key {key} major time {time}")
            })
            .collect();
        let notes: Vec<&str> = (0..n)
            .map(|b| if b % 2 == 0 { "C5:2" } else { "C5:2." })
            .collect();
        let text = format!(
            "ptf 1\npart p \"P\" clefs treble\nglobal 1-{n}: | {} |\np 1-{n}: | {} |\n",
            global.join(" | "),
            notes.join(" | "),
        );
        let doc = playford_io::ptf::load(&text).unwrap();
        let score = doc.score();
        let page = PageSize::letter();
        let d = layout_pages(score, &font, &page);
        assert!(d.systems.len() >= 2, "{} systems", d.systems.len());
        let thin = |i: &Item| matches!(i.shape, Shape::Line { thickness, x0, x1, .. } if x0 == x1 && thickness < 0.3);
        for (s, sys) in d.systems.iter().enumerate().take(d.systems.len() - 1) {
            let last = d.bars.iter().rposition(|b| b.system == s).unwrap();
            let end = d.bars[last].end.1;
            let (top, bottom) = (sys.staves[0].1, sys.staves[0].1 + 4.0);
            let here = |i: &&Item| i.bounds.y0 >= top - 3.0 && i.bounds.y1 <= bottom + 3.0;
            // A double bar line ends the system: the next bar changes the key.
            let lines = d
                .items
                .iter()
                .filter(here)
                .filter(|i| thin(i) && (i.bounds.x1 - end).abs() < 1.0)
                .count();
            assert_eq!(lines, 2, "system {s} ends with a double bar line");
            // After it, the next bar's key (owned by the staff) and time, then the
            // staff lines stop.
            let glyphs: Vec<char> = d
                .items
                .iter()
                .filter(here)
                .filter(|i| i.bounds.x0 > end && i.bounds.x1 <= sys.x1 + 0.5)
                .filter_map(|i| match i.shape {
                    Shape::Glyph { ch, .. } => Some(ch),
                    _ => None,
                })
                .collect();
            let time = if (last + 1) % 2 == 0 { 2 } else { 3 };
            assert!(
                glyphs.contains(&g::time_digit(time)),
                "system {s}: {glyphs:?}"
            );
            assert!(glyphs.contains(&g::time_digit(4)), "system {s}: {glyphs:?}");
            assert!(
                glyphs.iter().any(|c| *c == g::SHARP || *c == g::NATURAL),
                "system {s}: {glyphs:?}"
            );
            assert!(sys.x1 > end + 2.0, "system {s}: lines end at {}", sys.x1);
            let p = d
                .pages
                .iter()
                .find(|p| sys.x0 > p.x0 && sys.x0 < p.x1)
                .unwrap();
            assert!(
                (sys.x1 - (p.x1 - page.margin)).abs() < 0.01,
                "system {s} fills the width"
            );
        }
        // The last system ends on a final bar line, with nothing after it.
        let sys = d.systems.last().unwrap();
        let end = d.bars.last().unwrap().end.1;
        assert!(sys.x1 - end < 1.0);
    }

    #[test]
    fn a_part_shows_its_own_staves_and_joins_its_rests_on_pages() {
        let font = Font::bravura();
        // The flute rests in bars 3-8 (a time change at bar 6 splits that run) and
        // bars 10-11; the piano plays throughout.
        let n = 12;
        let fl: Vec<&str> = (1..=n)
            .map(|b| match b {
                3..=5 => "r:1",
                6..=8 => "r:2.",
                10..=11 => "r:2.",
                1..=2 => "C5:1",
                _ => "C5:2.",
            })
            .collect();
        let pn: Vec<&str> = (1..=n)
            .map(|b| if b < 6 { "C4:1" } else { "C4:2." })
            .collect();
        let text = format!(
            "ptf 1\npart fl \"Flute\" clefs treble\npart p \"Piano\" clefs treble\nglobal 1-{n}: | time 4/4 | | | | | time 3/4 |{}\nfl 1-{n}: | {} |\np 1-{n}: | {} |\n",
            " |".repeat(n - 6),
            fl.join(" | "),
            pn.join(" | "),
        );
        let doc = playford_io::ptf::load(&text).unwrap();
        let score = doc.score();
        let flute = score.parts().next().unwrap();
        let view = View {
            page: Some(PageSize::letter()),
            part: Some(flute.id),
        };
        let d = layout_view(score, &font, &view);
        // Only the flute's staff.
        assert!(d.systems.iter().all(|s| s.staves.len() == 1));
        assert_eq!(d.systems[0].staves[0].0, flute.staves[0]);
        assert_eq!(d.bars.len(), n);
        // Bars 3-5, 6-8 and 10-11 are each one bar: their bars end together.
        let end = |m: usize| d.bars[m].end.1;
        assert_eq!(end(2), end(4));
        assert_eq!(end(5), end(7));
        assert_eq!(end(9), end(10));
        assert!(end(4) < end(5), "the time change starts a new run");
        // Each joined bar shows its count: 3, 3 and 2.
        let digits: Vec<char> = d
            .items
            .iter()
            .filter_map(|i| match i.shape {
                Shape::Glyph { ch, .. } if matches!(i.owner, Owner::Measure(_)) => Some(ch),
                _ => None,
            })
            .filter(|ch| (g::time_digit(0)..=g::time_digit(9)).contains(ch))
            .collect();
        let three = g::time_digit(3);
        let two = g::time_digit(2);
        // Time signatures draw digits too: 4/4 and 3/4 once each on this staff.
        assert_eq!(digits.iter().filter(|c| **c == three).count(), 2 + 1);
        assert_eq!(digits.iter().filter(|c| **c == two).count(), 1);
        // The part's name heads the page.
        assert!(d.items.iter().any(
            |i| matches!(&i.shape, Shape::Text { text, .. } if text == "Flute")
                && i.owner == Owner::Part(flute.id)
        ));
        // As one long line, a part keeps every bar.
        let strip = layout_view(score, &font, &View { page: None, ..view });
        assert!(strip.bars.windows(2).all(|w| w[0].end.1 < w[1].end.1));
        // The full score joins nothing: the piano plays.
        let full = layout_pages(score, &font, &PageSize::letter());
        assert!(full.bars.windows(2).all(|w| w[0].end.1 != w[1].end.1));
    }

    #[test]
    fn pages_hold_systems_that_fill_the_width() {
        let font = Font::bravura();
        let n = 30;
        // A tie across every bar line, so some cross a system break, and a slur
        // over the whole bass.
        let mut bars = vec!["A5:8 D5:8 E5:8 F5:8 G5:4 A5:4~"; n];
        bars[n - 1] = "A5:8 D5:8 E5:8 F5:8 G5:4 A5:4";
        let mut bass = vec!["C3:1"; n];
        bass[0] = "C3:1(";
        bass[n - 1] = "C3:1)";
        let text = format!(
            "ptf 1\ntitle \"T\"\npart p \"P\" clefs treble bass\nglobal 1-{n}: | time 4/4 |{}\np.1 1-{n}: | {} |\np.2 1-{n}: | {} |\n",
            " |".repeat(n - 1),
            bars.join(" | "),
            bass.join(" | "),
        );
        let doc = playford_io::ptf::load(&text).unwrap();
        let page = PageSize::letter();
        let d = layout_pages(doc.score(), &font, &page);
        assert!(d.pages.len() >= 2, "{} pages", d.pages.len());
        assert!(d.systems.len() > d.pages.len());
        assert_eq!(d.bars.len(), n);
        // Bars go in order, system by system.
        for w in d.bars.windows(2) {
            assert!(w[1].system == w[0].system || w[1].system == w[0].system + 1);
            if w[1].system == w[0].system {
                assert!(w[1].start > w[0].start);
            }
        }
        // Every system but a short last one reaches the right margin.
        for s in &d.systems[..d.systems.len() - 1] {
            let p = d.pages.iter().find(|p| s.x0 > p.x0 && s.x0 < p.x1).unwrap();
            let right = p.x1 - page.margin;
            assert!((s.x1 - right).abs() < 0.01, "{} against {right}", s.x1);
        }
        // Pages lie side by side.
        assert!(
            d.pages
                .windows(2)
                .all(|w| w[1].x0 > w[0].x1 && w[1].y0 == w[0].y0)
        );
        // Everything drawn lies on a page, inside its edges.
        for i in &d.items {
            let b = i.bounds;
            assert!(
                d.pages
                    .iter()
                    .any(|p| b.x0 >= p.x0 && b.x1 <= p.x1 && b.y0 >= p.y0 && b.y1 <= p.y1),
                "{:?} at {b:?} is off the pages",
                i.owner
            );
        }
        // Each tie that crosses a system break is drawn in two pieces, one each side.
        let mut ties: HashMap<Owner, usize> = HashMap::new();
        for i in &d.items {
            if let Owner::Tie(..) = i.owner {
                *ties.entry(i.owner).or_default() += 1;
            }
        }
        let broken = d.systems.len() - 1;
        assert_eq!(ties.values().filter(|c| **c == 2).count(), broken);
        // The slur over the whole bass is drawn once on each system.
        let slur = d
            .items
            .iter()
            .filter(|i| matches!(i.owner, Owner::Slur(_)))
            .count();
        assert_eq!(slur, d.systems.len());
        // A staff's top line is found by bar, in that bar's system.
        let staff = doc.score().parts().next().unwrap().staves[0];
        for (m, bar) in d.bars.iter().enumerate() {
            let want = d.systems[bar.system].staves[0].1;
            assert_eq!(d.staff_top(m, staff), Some(want));
        }
        let second = d.bars.iter().position(|b| b.system == 1).unwrap();
        assert!(d.staff_top(second, staff) > d.staff_top(0, staff));
    }

    #[test]
    fn slurs_and_ties_go_round_the_notes() {
        let font = Font::bravura();
        let doc = playford_io::ptf::load(
            "ptf 1\npart p \"P\" clefs treble\nglobal 1-2: | time 4/4 | |\np 1-2: | E4:4( C6:4 G5:4 D5:4) | <C5 E5 G5>:2~ <C5 E5 G5>:2 |\n",
        )
        .unwrap();
        let d = layout(doc.score(), &font);
        let heads: Vec<Rect> = d
            .items
            .iter()
            .filter(|i| {
                matches!(i.owner, Owner::Note(..)) && matches!(i.shape, Shape::Glyph { .. })
            })
            .map(|i| i.bounds)
            .collect();
        let mut curves = 0;
        let mut tie_sides = Vec::new();
        for i in &d.items {
            let Shape::Curve {
                start, c1, c2, end, ..
            } = i.shape
            else {
                continue;
            };
            curves += 1;
            if let Owner::Tie(..) = i.owner {
                tie_sides.push(c1.1 < start.1);
            }
            for k in 0..=40 {
                let t = k as f32 / 40.0;
                let u = 1.0 - t;
                let x = u * u * u * start.0
                    + 3.0 * u * u * t * c1.0
                    + 3.0 * u * t * t * c2.0
                    + t * t * t * end.0;
                let y = u * u * u * start.1
                    + 3.0 * u * u * t * c1.1
                    + 3.0 * u * t * t * c2.1
                    + t * t * t * end.1;
                for h in &heads {
                    assert!(
                        !(x > h.x0 && x < h.x1 && y > h.y0 && y < h.y1),
                        "{:?} crosses a notehead {h:?} at ({x}, {y})",
                        i.owner
                    );
                }
            }
        }
        assert_eq!(curves, 4);
        // The top and middle notes' ties curve up, the bottom one's down.
        tie_sides.sort();
        assert_eq!(tie_sides, [false, true, true]);
    }

    #[test]
    fn voices_on_one_staff_keep_clear_of_each_other() {
        let font = Font::bravura();
        let doc = playford_io::ptf::load(
            "ptf 1\npart p \"P\" clefs treble\nglobal 1-2: | time 4/4 | |\np/v1 1-2: | G4:4 r:4 B4:2 | C5:1 |\np/v2 1-2: | A4:4 E4:4 r:4 B4:4 | R |\n",
        )
        .unwrap();
        let d = layout(doc.score(), &font);
        let meet = |a: &Rect, b: &Rect| {
            a.x0 < b.x1 - 0.05 && b.x0 < a.x1 - 0.05 && a.y0 < b.y1 - 0.05 && b.y0 < a.y1 - 0.05
        };
        let heads: Vec<Rect> = d
            .items
            .iter()
            .filter(|i| {
                matches!(i.owner, Owner::Note(..)) && matches!(i.shape, Shape::Glyph { .. })
            })
            .map(|i| i.bounds)
            .collect();
        let rests: Vec<Rect> = d
            .items
            .iter()
            .filter(|i| {
                matches!(i.owner, Owner::Event(_))
                    && matches!(i.shape, Shape::Glyph { ch, .. } if ch != g::DOT)
            })
            .map(|i| i.bounds)
            .collect();
        assert_eq!(heads.len(), 6, "{heads:?}");
        assert_eq!(rests.len(), 3, "{rests:?}");
        for (k, a) in heads.iter().enumerate() {
            for b in &heads[k + 1..] {
                assert!(!meet(a, b), "noteheads meet: {a:?} {b:?}");
            }
        }
        for r in &rests {
            for h in &heads {
                assert!(!meet(r, h), "a rest meets a note: {r:?} {h:?}");
            }
        }
    }

    #[test]
    fn chord_symbols_have_room_and_ledger_lines_do_not_meet() {
        let font = Font::bravura();
        let doc = playford_io::ptf::load(
            "ptf 1\npart p \"P\" clefs treble\nglobal 1: | time 4/4 |\nharmony 1: | Ab7sus4:8 Dbmaj7#11:8 G:4 C:2 |\np 1: | A5:16 B5:16 C6:16 D6:16 E6:4 r:2 |\n",
        )
        .unwrap();
        let d = layout(doc.score(), &font);
        let mut symbols: Vec<Rect> = Vec::new();
        for i in &d.items {
            if let Owner::Annotation(_) = i.owner {
                match symbols.last_mut() {
                    Some(b) if (i.bounds.x0 - b.x1) < 0.3 && i.bounds.y1 > b.y0 => {
                        *b = b.union(i.bounds)
                    }
                    _ => symbols.push(i.bounds),
                }
            }
        }
        assert_eq!(symbols.len(), 4, "{symbols:?}");
        for w in symbols.windows(2) {
            assert!(w[1].x0 >= w[0].x1 + 0.5, "chord symbols meet: {w:?}");
        }
        let mut ledgers: Vec<Rect> = d
            .items
            .iter()
            .filter(|i| {
                matches!(i.owner, Owner::Event(_))
                    && matches!(i.shape, Shape::Line { y0, y1, .. } if y0 == y1)
            })
            .map(|i| i.bounds)
            .collect();
        ledgers.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        assert!(ledgers.len() >= 4);
        for (k, a) in ledgers.iter().enumerate() {
            for b in &ledgers[k + 1..] {
                if (a.y0 - b.y0).abs() < 0.01 && b.x0 > a.x0 + 0.5 {
                    assert!(b.x0 > a.x1 + 0.1, "ledger lines meet: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn beams_follow_the_first_and_last_notes_within_limits() {
        let xs = [0.0, 2.0, 4.0, 6.0];
        // Rising (y falls): the beam rises, half the distance, at most a space.
        let rising = beam_slope(&[11.0, 10.5, 10.0, 9.5], &xs, true);
        assert!((rising * 6.0 + 0.75).abs() < 1e-4, "{rising}");
        let leap = beam_slope(&[12.0, 9.0, 8.0, 6.0], &xs, true);
        assert!((leap * 6.0 + 1.0).abs() < 1e-4, "{leap}");
        // Level ends, or a middle note nearer the beam than both: flat.
        assert_eq!(beam_slope(&[10.0, 11.0, 10.0], &xs[..3], true), 0.0);
        assert_eq!(beam_slope(&[11.0, 9.0, 10.5], &xs[..3], true), 0.0);
        // Below the notes, a middle note lower than both ends flattens it.
        assert_eq!(beam_slope(&[10.0, 12.0, 10.5], &xs[..3], false), 0.0);
        assert!(beam_slope(&[10.0, 10.5, 11.0], &xs[..3], false) > 0.0);
        // Two notes close together slant less than a space.
        let close = beam_slope(&[12.0, 8.0], &[0.0, 2.0], true);
        assert!((close * 2.0 + 0.5).abs() < 1e-4, "{close}");
    }

    #[test]
    fn every_stem_of_a_beamed_group_meets_its_beam() {
        let font = Font::bravura();
        let doc = playford_io::ptf::load(
            "ptf 1\npart p \"P\" clefs treble\nglobal 1: | time 4/4 |\np 1: | C4:16 E4:16 G4:16 C5:16 B5:8 G5:8 E5:8 D5:8 C5:4 |\n",
        )
        .unwrap();
        let d = layout(doc.score(), &font);
        let beams: Vec<(f32, f32, f32, f32)> = d
            .items
            .iter()
            .filter_map(|i| match i.shape {
                Shape::Beam { x0, y0, x1, y1, .. } => Some((x0, y0, x1, y1)),
                _ => None,
            })
            .collect();
        assert!(
            beams.iter().any(|b| b.1 != b.3),
            "some beam slopes: {beams:?}"
        );
        for i in &d.items {
            let (Owner::Event(_), Shape::Line { x0, y0, x1, y1, .. }) = (i.owner, &i.shape) else {
                continue;
            };
            if x0 != x1 {
                continue;
            }
            // A stem under or over a beam ends on one of its lines.
            if let Some(b) = beams
                .iter()
                .find(|b| *x0 >= b.0 - 0.01 && *x0 <= b.2 + 0.01)
            {
                let on = b.1 + (b.3 - b.1) * (x0 - b.0) / (b.2 - b.0);
                let end = if (y0 - on).abs() < (y1 - on).abs() {
                    *y0
                } else {
                    *y1
                };
                let thick = font.defaults.beam;
                assert!(
                    (end - on).abs() < 0.02 || (end - (on + thick)).abs() < 0.02,
                    "stem at {x0} ends at {end}, beam there at {on}"
                );
            }
        }
    }

    #[test]
    fn longer_notes_get_more_room() {
        let q = spring(Fraction::new(1, 4));
        assert!(spring(Fraction::new(1, 8)) < q);
        assert!(spring(Fraction::new(1, 2)) > q);
    }
}
