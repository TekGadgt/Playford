//! What every toolkit prototype draws and reads, so they are compared on the same work.
//!
//! - [`Scene`]: a plain layout of a score as Bravura glyph outlines and lines, in staff
//!   spaces (y down), with a box per event for the caret and hit-testing. This is a
//!   stand-in for `playford-render`, not a start on it.
//! - [`Reader`]: the caret, moved with `playford-core`'s navigation and described with
//!   its brief descriptions, as `playford shell` says them.

use std::collections::HashMap;

use playford_core::{
    BaseValue, Clef, DescribeOptions, Document, EventDescription, EventId, Move, Score,
    Verbosity, describe_event, navigate,
};

pub const FONT: &[u8] = include_bytes!("../../assets/Bravura.otf");

/// A path command, in staff spaces from the glyph's origin, y down.
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    fn union(self, o: Rect) -> Rect {
        Rect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }
    fn at(self, x: f32, y: f32) -> Rect {
        Rect {
            x0: self.x0 + x,
            y0: self.y0 + y,
            x1: self.x1 + x,
            y1: self.y1 + y,
        }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
}

/// Bravura's outlines for the glyphs the scene uses.
pub struct Glyphs {
    pub paths: HashMap<char, Vec<Cmd>>,
    pub bounds: HashMap<char, Rect>,
}

impl Glyphs {
    pub fn load() -> Glyphs {
        let face = ttf_parser::Face::parse(FONT, 0).expect("Bravura parses");
        // SMuFL: one em is four staff spaces.
        let unit = 4.0 / face.units_per_em() as f32;
        let mut paths = HashMap::new();
        let mut bounds = HashMap::new();
        for &ch in ALL_GLYPHS {
            let Some(g) = face.glyph_index(ch) else { continue };
            let mut b = Builder { unit, cmds: vec![] };
            if let Some(bb) = face.outline_glyph(g, &mut b) {
                bounds.insert(
                    ch,
                    Rect {
                        x0: bb.x_min as f32 * unit,
                        y0: -bb.y_max as f32 * unit,
                        x1: bb.x_max as f32 * unit,
                        y1: -bb.y_min as f32 * unit,
                    },
                );
                paths.insert(ch, b.cmds);
            }
        }
        Glyphs { paths, bounds }
    }
}

struct Builder {
    unit: f32,
    cmds: Vec<Cmd>,
}

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        let u = self.unit;
        self.cmds.push(Cmd::Move(x * u, -y * u));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let u = self.unit;
        self.cmds.push(Cmd::Line(x * u, -y * u));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let u = self.unit;
        self.cmds.push(Cmd::Quad(x1 * u, -y1 * u, x * u, -y * u));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let u = self.unit;
        self.cmds
            .push(Cmd::Cubic(x1 * u, -y1 * u, x2 * u, -y2 * u, x * u, -y * u));
    }
    fn close(&mut self) {
        self.cmds.push(Cmd::Close);
    }
}

// SMuFL code points.
const G_CLEF: char = '\u{E050}';
const F_CLEF: char = '\u{E062}';
const C_CLEF: char = '\u{E05C}';
const HEAD_BLACK: char = '\u{E0A4}';
const HEAD_HALF: char = '\u{E0A3}';
const HEAD_WHOLE: char = '\u{E0A2}';
const FLAG_8_UP: char = '\u{E240}';
const FLAG_8_DOWN: char = '\u{E241}';
const FLAG_16_UP: char = '\u{E242}';
const FLAG_16_DOWN: char = '\u{E243}';
const SHARP: char = '\u{E262}';
const FLAT: char = '\u{E260}';
const DOT: char = '\u{E1E7}';
const REST_WHOLE: char = '\u{E4E3}';
const REST_HALF: char = '\u{E4E4}';
const REST_QUARTER: char = '\u{E4E5}';
const REST_8: char = '\u{E4E6}';
const REST_16: char = '\u{E4E7}';
const TIME_0: char = '\u{E080}';

const ALL_GLYPHS: &[char] = &[
    G_CLEF, F_CLEF, C_CLEF, HEAD_BLACK, HEAD_HALF, HEAD_WHOLE, FLAG_8_UP, FLAG_8_DOWN,
    FLAG_16_UP, FLAG_16_DOWN, SHARP, FLAT, DOT, REST_WHOLE, REST_HALF, REST_QUARTER, REST_8,
    REST_16, '\u{E080}', '\u{E081}', '\u{E082}', '\u{E083}', '\u{E084}', '\u{E085}', '\u{E086}',
    '\u{E087}', '\u{E088}', '\u{E089}',
];

#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub ch: char,
    pub x: f32,
    pub y: f32,
}

/// A straight line with its thickness, in staff spaces.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub width: f32,
}

pub struct Scene {
    pub glyphs: Vec<Placed>,
    pub lines: Vec<Line>,
    pub boxes: HashMap<EventId, Rect>,
    pub width: f32,
    pub height: f32,
}

const STAFF_GAP: f32 = 11.0;
const TOP: f32 = 5.0;
const LEFT: f32 = 1.0;

fn clef_bottom_line(c: Clef) -> i32 {
    // Diatonic index (octave * 7 + step) of the bottom line's note.
    match c {
        Clef::Treble | Clef::Percussion => 4 * 7 + 2, // E4
        Clef::Treble8vb => 3 * 7 + 2,                 // E3
        Clef::Bass => 2 * 7 + 4,                      // G2
        Clef::Alto => 3 * 7 + 3,                      // F3
        Clef::Tenor => 3 * 7 + 1,                     // D3
    }
}

impl Scene {
    pub fn layout(score: &Score, glyphs: &Glyphs) -> Scene {
        let mut s = Scene {
            glyphs: vec![],
            lines: vec![],
            boxes: HashMap::new(),
            width: 0.0,
            height: 0.0,
        };
        let staves: Vec<_> = score.staves().map(|st| (st.id, st.clef)).collect();
        let top_of = |i: usize| TOP + i as f32 * STAFF_GAP;

        // Clefs and the opening time signature.
        let mut x = LEFT + 0.5;
        for (i, &(_, clef)) in staves.iter().enumerate() {
            let (ch, line) = match clef {
                Clef::Bass => (F_CLEF, 1.0),
                Clef::Alto => (C_CLEF, 2.0),
                Clef::Tenor => (C_CLEF, 1.0),
                _ => (G_CLEF, 3.0),
            };
            s.glyphs.push(Placed { ch, x, y: top_of(i) + line });
        }
        x += 3.5;
        let time = score.time_signature_at(0);
        for (i, _) in staves.iter().enumerate() {
            for (n, y) in [(time.numerator as u32, 1.0), (time.denominator as u32, 3.0)] {
                let digits: Vec<char> = n.to_string().chars().collect();
                for (k, d) in digits.iter().enumerate() {
                    let ch = char::from_u32(TIME_0 as u32 + d.to_digit(10).unwrap()).unwrap();
                    s.glyphs.push(Placed { ch, x: x + k as f32 * 1.8, y: top_of(i) + y });
                }
            }
        }
        x += 3.5;

        for mi in 0..score.measure_count() {
            let mid = score.measure_id_at(mi).unwrap();
            // Every onset in the bar across staves and voices, so they line up.
            let mut onsets: Vec<(f64, f64)> = vec![]; // (offset, shortest length there)
            let mut events = vec![]; // (staff index, voice, event id, offset)
            for (si, &(staff, _)) in staves.iter().enumerate() {
                let Some(sm) = score.staff_measure(staff, mid) else { continue };
                for (&v, list) in sm.voices.iter() {
                    let mut off = 0.0f64;
                    for &e in list.iter() {
                        let ev = score.event(e).unwrap();
                        let d = score.event_duration(ev);
                        let d = d.numer() as f64 / d.denom() as f64;
                        onsets.push((off, d));
                        events.push((si, v, e, off));
                        off += d;
                    }
                }
            }
            onsets.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            let mut columns: Vec<(f64, f32)> = vec![];
            let mut cx = x + 1.5;
            let len = score.measure_length(mi);
            let len = len.numer() as f64 / len.denom() as f64;
            let mut i = 0;
            while i < onsets.len() {
                let off = onsets[i].0;
                let mut short = f64::MAX;
                while i < onsets.len() && (onsets[i].0 - off).abs() < 1e-9 {
                    short = short.min(onsets[i].1);
                    i += 1;
                }
                columns.push((off, cx));
                let next = if i < onsets.len() { onsets[i].0 } else { len };
                let gap = (next - off).min(short).max(1.0 / 64.0);
                cx += 1.6 + 3.0 * ((gap / 0.25) as f32).powf(0.6);
            }
            let col_x = |off: f64| {
                columns
                    .iter()
                    .find(|c| (c.0 - off).abs() < 1e-9)
                    .map(|c| c.1)
                    .unwrap_or(x)
            };
            for &(si, v, e, off) in &events {
                let ev = score.event(e).unwrap();
                let staff = staves[si].0;
                let clef = score.clef_at(staff, mi, playford_core::Fraction::new(0, 1));
                let r = s.event(glyphs, ev, col_x(off), top_of(si), clef, v);
                s.boxes.insert(e, r);
            }
            x = cx + 0.5;
            for (si, _) in staves.iter().enumerate() {
                s.lines.push(Line { x0: x, y0: top_of(si), x1: x, y1: top_of(si) + 4.0, width: 0.16 });
            }
            x += 0.5;
        }
        for (si, _) in staves.iter().enumerate() {
            for l in 0..5 {
                let y = top_of(si) + l as f32;
                s.lines.push(Line { x0: LEFT, y0: y, x1: x - 0.5, y1: y, width: 0.13 });
            }
        }
        s.width = x + LEFT;
        s.height = top_of(staves.len().saturating_sub(1)) + 4.0 + TOP;
        s
    }

    fn put(&mut self, glyphs: &Glyphs, ch: char, x: f32, y: f32, r: &mut Option<Rect>) {
        self.glyphs.push(Placed { ch, x, y });
        if let Some(b) = glyphs.bounds.get(&ch) {
            let b = b.at(x, y);
            *r = Some(r.map_or(b, |r| r.union(b)));
        }
    }

    fn event(
        &mut self,
        glyphs: &Glyphs,
        ev: &playford_core::Event,
        x: f32,
        top: f32,
        clef: Clef,
        voice: u8,
    ) -> Rect {
        let mut r = None;
        let base = ev.value.base;
        if ev.is_rest() {
            let (ch, y) = match base {
                BaseValue::Whole | BaseValue::Breve => (REST_WHOLE, 1.0),
                BaseValue::Half => (REST_HALF, 2.0),
                BaseValue::Quarter => (REST_QUARTER, 2.0),
                BaseValue::Eighth => (REST_8, 2.0),
                _ => (REST_16, 2.0),
            };
            self.put(glyphs, ch, x, top + y, &mut r);
            return r.unwrap_or_default();
        }
        let bottom = clef_bottom_line(clef);
        // Staff position in spaces from the top line.
        let ys: Vec<(f32, i8)> = ev
            .notes()
            .map(|n| (top + 4.0 - (n.pitch.diatonic_index() - bottom) as f32 / 2.0, n.pitch.alter))
            .collect();
        let head = match base {
            BaseValue::Whole | BaseValue::Breve => HEAD_WHOLE,
            BaseValue::Half => HEAD_HALF,
            _ => HEAD_BLACK,
        };
        for &(y, alter) in &ys {
            self.put(glyphs, head, x, y, &mut r);
            if alter != 0 {
                let ch = if alter > 0 { SHARP } else { FLAT };
                self.put(glyphs, ch, x - 1.2, y, &mut r);
            }
            for _ in 0..ev.value.dots {
                let dy = if ((y - top) * 2.0).round() as i32 % 2 == 0 { -0.5 } else { 0.0 };
                self.put(glyphs, DOT, x + 1.6, y + dy, &mut r);
            }
            // Ledger lines.
            let mut l = top - 1.0;
            while l >= y - 0.01 {
                self.lines.push(Line { x0: x - 0.4, y0: l, x1: x + 1.58, y1: l, width: 0.16 });
                l -= 1.0;
            }
            let mut l = top + 5.0;
            while l <= y + 0.01 {
                self.lines.push(Line { x0: x - 0.4, y0: l, x1: x + 1.58, y1: l, width: 0.16 });
                l += 1.0;
            }
        }
        if !matches!(base, BaseValue::Whole | BaseValue::Breve) {
            let lo = ys.iter().map(|p| p.0).fold(f32::MIN, f32::max);
            let hi = ys.iter().map(|p| p.0).fold(f32::MAX, f32::min);
            let up = match voice {
                1 if ys.len() == 1 && lo == hi => lo > top + 2.0,
                1 => (lo + hi) / 2.0 > top + 2.0,
                _ => false,
            };
            let flag = match base {
                BaseValue::Eighth => Some(if up { FLAG_8_UP } else { FLAG_8_DOWN }),
                BaseValue::Sixteenth => Some(if up { FLAG_16_UP } else { FLAG_16_DOWN }),
                _ => None,
            };
            let (sx, y0, y1) = if up {
                (x + 1.12, lo - 0.17, hi - 3.5)
            } else {
                (x + 0.06, hi + 0.17, lo + 3.5)
            };
            self.lines.push(Line { x0: sx, y0, x1: sx, y1, width: 0.12 });
            let sb = Rect { x0: sx - 0.06, y0: y0.min(y1), x1: sx + 0.06, y1: y0.max(y1) };
            r = Some(r.map_or(sb, |r| r.union(sb)));
            if let Some(f) = flag {
                self.put(glyphs, f, sx - 0.06, y1, &mut r);
            }
        }
        r.unwrap_or_default()
    }

    /// The event drawn at a point, for clicks.
    pub fn hit(&self, x: f32, y: f32) -> Option<EventId> {
        self.boxes.iter().find(|(_, r)| r.contains(x, y)).map(|(e, _)| *e)
    }
}

/// A test score: `bars` bars of piano, a melody over moving chords, with
/// accidentals, dots, eighths, sixteenths, rests and ledger lines.
pub fn test_score_ptf(bars: usize) -> String {
    const RH: &[&str] = &[
        "E5:4 D5:8 C5:8 G4:2",
        "A4:8 B4:8 C5:8 D5:8 E5:4. F#5:8",
        "G5:2 r:4 <E5 G5>:4",
        "F5:16 E5:16 D5:16 C5:16 B4:4 <G4 B4 D5>:2",
        "C6:4 B5:4 A5:4 G5:4",
        "Bb4:4. A4:8 G4:4 r:4",
        "<C5 E5 A5>:2 A5:4 G#5:4",
        "A5:1",
    ];
    const LH: &[&str] = &[
        "C3:2 <E3 G3>:2",
        "F2:4 <A2 C3>:4 G2:4 <B2 D3>:4",
        "C3:1",
        "G2:2 <D3 F3>:2",
        "A2:2 E3:2",
        "<D3 F3>:2 C3:2",
        "A2:4 C3:4 E3:4 E2:4",
        "<A2 E3>:1",
    ];
    let mut t = String::from(
        "ptf 1\ntitle \"Spike\"\npart pno \"Piano\" clefs treble bass\n\n",
    );
    let mut b = 1;
    while b <= bars {
        let end = (b + 7).min(bars);
        let mut g = format!("global {b}-{end}: |");
        let mut rh = format!("pno.1 {b}-{end}: |");
        let mut lh = format!("pno.2 {b}-{end}: |");
        for k in b..=end {
            g += if k == 1 { " time 4/4 key C major |" } else { " |" };
            rh += &format!(" {} |", RH[(k - 1) % RH.len()]);
            lh += &format!(" {} |", LH[(k - 1) % LH.len()]);
        }
        t += &format!("{g}\n{rh}\n{lh}\n");
        b = end + 1;
    }
    t
}

pub fn load(ptf: &str) -> Document {
    playford_io::ptf::load(ptf).unwrap_or_else(|e| panic!("test score: {e:?}"))
}

/// The caret: an event, moved by the core's navigation and said briefly, relative to
/// the last thing said, as `playford shell` says it.
pub struct Reader {
    pub at: Option<EventId>,
    last: Option<EventDescription>,
}

impl Reader {
    pub fn new(score: &Score) -> Reader {
        let at = score.staves().next().and_then(|st| {
            let m = score.measure_id_at(0)?;
            score.voice(st.id, m, 1)?.front().copied()
        });
        Reader { at, last: None }
    }

    /// Moves and returns what to announce.
    pub fn go(&mut self, score: &Score, m: Move) -> String {
        let Some(at) = self.at else { return "the score is empty".into() };
        match navigate(score, at, m) {
            Some(to) => self.land(score, to),
            None => "nowhere to go".into(),
        }
    }

    /// Jumps to an event (a click) and returns what to announce.
    pub fn land(&mut self, score: &Score, to: EventId) -> String {
        self.at = Some(to);
        let d = describe_event(score, to, DescribeOptions::default()).expect("event exists");
        let text = d.text(Verbosity::Brief, self.last.as_ref());
        self.last = Some(d);
        text
    }

    /// Everything about the current event.
    pub fn full(&self, score: &Score) -> String {
        self.at
            .and_then(|e| describe_event(score, e, DescribeOptions::default()))
            .map(|d| d.text(Verbosity::Full, None))
            .unwrap_or_default()
    }
}

/// Triangles for every glyph and line, for toolkits that draw meshes (egui).
pub struct Mesh {
    pub vertices: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

pub fn tessellate(scene: &Scene, glyphs: &Glyphs) -> Mesh {
    // Each glyph shape is tessellated once and copied to every place it is drawn;
    // lines are two triangles each.
    let mut cache: HashMap<char, Mesh> = HashMap::new();
    let mut out = Mesh { vertices: vec![], indices: vec![] };
    for p in &scene.glyphs {
        let m = cache.entry(p.ch).or_insert_with(|| glyph_mesh(glyphs, p.ch));
        let base = out.vertices.len() as u32;
        out.vertices.extend(m.vertices.iter().map(|v| [v[0] + p.x, v[1] + p.y]));
        out.indices.extend(m.indices.iter().map(|i| i + base));
    }
    for l in &scene.lines {
        let (dx, dy) = (l.x1 - l.x0, l.y1 - l.y0);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (nx, ny) = (-dy / len * l.width / 2.0, dx / len * l.width / 2.0);
        let base = out.vertices.len() as u32;
        out.vertices.extend([
            [l.x0 + nx, l.y0 + ny],
            [l.x1 + nx, l.y1 + ny],
            [l.x1 - nx, l.y1 - ny],
            [l.x0 - nx, l.y0 - ny],
        ]);
        out.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    out
}

fn glyph_mesh(glyphs: &Glyphs, ch: char) -> Mesh {
    use lyon_tessellation::geom::point;
    use lyon_tessellation::path::Path;
    use lyon_tessellation::{BuffersBuilder, FillOptions, FillTessellator, FillVertex, VertexBuffers};
    let mut pb = Path::builder();
    let mut open = false;
    for c in glyphs.paths.get(&ch).into_iter().flatten() {
        match *c {
            Cmd::Move(x, y) => {
                if open {
                    pb.end(true);
                }
                pb.begin(point(x, y));
                open = true;
            }
            Cmd::Line(x, y) => {
                pb.line_to(point(x, y));
            }
            Cmd::Quad(a, b, x, y) => {
                pb.quadratic_bezier_to(point(a, b), point(x, y));
            }
            Cmd::Cubic(a, b, c2, d, x, y) => {
                pb.cubic_bezier_to(point(a, b), point(c2, d), point(x, y));
            }
            Cmd::Close => {
                pb.end(true);
                open = false;
            }
        }
    }
    if open {
        pb.end(true);
    }
    let path = pb.build();
    let mut buf: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
    FillTessellator::new()
        .tessellate_path(
            &path,
            &FillOptions::tolerance(0.01).with_fill_rule(lyon_tessellation::FillRule::NonZero),
            &mut BuffersBuilder::new(&mut buf, |v: FillVertex| v.position().to_array()),
        )
        .expect("tessellates");
    Mesh { vertices: buf.vertices, indices: buf.indices }
}

/// The scene as SVG, to check the layout by eye without any toolkit.
pub fn svg(scene: &Scene, glyphs: &Glyphs) -> String {
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" width=\"{}\" height=\"{}\">\n<rect width=\"100%\" height=\"100%\" fill=\"white\"/>\n",
        scene.width, scene.height, scene.width * 10.0, scene.height * 10.0
    );
    for p in &scene.glyphs {
        let Some(cmds) = glyphs.paths.get(&p.ch) else { continue };
        out += "<path d=\"";
        for c in cmds {
            out += &match *c {
                Cmd::Move(x, y) => format!("M{} {}", p.x + x, p.y + y),
                Cmd::Line(x, y) => format!("L{} {}", p.x + x, p.y + y),
                Cmd::Quad(a, b, x, y) => format!("Q{} {} {} {}", p.x + a, p.y + b, p.x + x, p.y + y),
                Cmd::Cubic(a, b, c, d, x, y) => format!(
                    "C{} {} {} {} {} {}",
                    p.x + a, p.y + b, p.x + c, p.y + d, p.x + x, p.y + y
                ),
                Cmd::Close => "Z".into(),
            };
        }
        out += "\"/>\n";
    }
    for l in &scene.lines {
        out += &format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"black\" stroke-width=\"{}\"/>\n",
            l.x0, l.y0, l.x1, l.y1, l.width
        );
    }
    out + "</svg>\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_out_and_walks() {
        let doc = load(&test_score_ptf(16));
        let g = Glyphs::load();
        let s = Scene::layout(doc.score(), &g);
        assert_eq!(s.boxes.len(), doc.score().event_count());
        let mut r = Reader::new(doc.score());
        let first = r.land(doc.score(), r.at.unwrap());
        assert!(first.contains("E 5"), "{first}");
        let next = r.go(doc.score(), Move::Next);
        assert!(next.starts_with("D 5"), "{next}");
        std::fs::write(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../target/scene.svg"),
            svg(&s, &g),
        )
        .unwrap();
    }
}
