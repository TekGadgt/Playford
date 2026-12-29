//! The display list as triangles, ready to paint. Each glyph shape is tessellated
//! once and copied to every place it is drawn; the score is cut into strips, so a
//! frame only copies the strips on screen.

use std::collections::HashMap;

use lyon_tessellation::geom::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};
use playford_render::{Anchor, Cmd, Display, Font, Owner, Piece, Rect, Shape, TextFont, set_text};

/// How wide a strip is, in staff spaces.
const STRIP: f32 = 48.0;

/// Triangles in staff spaces.
#[derive(Clone, Debug, Default)]
pub struct Tris {
    pub vertices: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl Tris {
    fn add(&mut self, other: &Tris, dx: f32, dy: f32, scale: f32) {
        let base = self.vertices.len() as u32;
        self.vertices.extend(
            other
                .vertices
                .iter()
                .map(|v| [v[0] * scale + dx, v[1] * scale + dy]),
        );
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }

    fn quad(&mut self, p: [[f32; 2]; 4]) {
        let base = self.vertices.len() as u32;
        self.vertices.extend(p);
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// Text to draw with the toolkit's own fonts: text in Windows Latin 1. Anything
/// else is shaped and drawn from the outlines of the text fonts, as glyphs are.
#[derive(Clone, Debug)]
pub struct Text {
    pub text: String,
    pub x: f32,
    /// The baseline.
    pub y: f32,
    pub size: f32,
    pub anchor: Anchor,
    pub italic: bool,
    pub mark: Mark,
}

/// How a shape is inked: plainly, or marked as part of a previewed change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Ink,
    Added,
    Changed,
}

/// A tile of the score: a stretch of a line, or of a page.
#[derive(Clone, Debug, Default)]
pub struct Strip {
    /// The edges of everything in it.
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
    pub tris: Tris,
    /// Each vertex's mark.
    pub marks: Vec<Mark>,
    pub texts: Vec<Text>,
}

/// The whole score, in strips.
#[derive(Clone, Debug, Default)]
pub struct ScoreMesh {
    pub strips: Vec<Strip>,
}

impl ScoreMesh {
    pub fn build(display: &Display, font: &Font, text: &[TextFont]) -> ScoreMesh {
        ScoreMesh::marked(display, font, text, &|_| Mark::Ink)
    }

    /// Built with each shape marked by `mark`, from what it draws, and text the
    /// toolkit's fonts are not trusted with drawn from `text`.
    pub fn marked(
        display: &Display,
        font: &Font,
        text_fonts: &[TextFont],
        mark: &dyn Fn(Owner) -> Mark,
    ) -> ScoreMesh {
        let mut glyphs: HashMap<char, Tris> = HashMap::new();
        let mut letters: HashMap<(usize, u16), Tris> = HashMap::new();
        // Tiles a strip wide and a strip high, so a tall page of systems is cut
        // across as well as along.
        let across = (display.width / STRIP).ceil().max(1.0) as usize;
        let down = (display.height / STRIP).ceil().max(1.0) as usize;
        let mut strips: Vec<Strip> = (0..across * down)
            .map(|_| Strip {
                x0: f32::MAX,
                x1: f32::MIN,
                y0: f32::MAX,
                y1: f32::MIN,
                ..Strip::default()
            })
            .collect();
        for item in &display.items {
            let i = ((item.bounds.x0.max(0.0) / STRIP) as usize).min(across - 1);
            let j = ((item.bounds.y0.max(0.0) / STRIP) as usize).min(down - 1);
            let s = &mut strips[j * across + i];
            s.x0 = s.x0.min(item.bounds.x0);
            s.x1 = s.x1.max(item.bounds.x1);
            s.y0 = s.y0.min(item.bounds.y0);
            s.y1 = s.y1.max(item.bounds.y1);
            let m = mark(item.owner);
            match &item.shape {
                Shape::Glyph { ch, x, y, scale } => {
                    let g = glyphs.entry(*ch).or_insert_with(|| glyph(font, *ch));
                    s.tris.add(g, *x, *y, *scale);
                }
                Shape::Line {
                    x0,
                    y0,
                    x1,
                    y1,
                    thickness,
                } => {
                    let (dx, dy) = (x1 - x0, y1 - y0);
                    let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                    let (nx, ny) = (-dy / len * thickness / 2.0, dx / len * thickness / 2.0);
                    s.tris.quad([
                        [x0 + nx, y0 + ny],
                        [x1 + nx, y1 + ny],
                        [x1 - nx, y1 - ny],
                        [x0 - nx, y0 - ny],
                    ]);
                }
                Shape::Beam {
                    x0,
                    y0,
                    x1,
                    y1,
                    thickness,
                } => s.tris.quad([
                    [*x0, *y0],
                    [*x1, *y1],
                    [*x1, y1 + thickness],
                    [*x0, y0 + thickness],
                ]),
                Shape::Curve {
                    start,
                    c1,
                    c2,
                    end,
                    thickness,
                } => {
                    // A crescent, as the SVG draws it: out along the curve and back
                    // along one bowed less.
                    let t = if c1.1 < start.1 { 1.0 } else { -1.0 } * thickness;
                    let p = |(x, y): (f32, f32)| point(x, y);
                    let mut b = Path::builder();
                    b.begin(p(*start));
                    b.cubic_bezier_to(p(*c1), p(*c2), p(*end));
                    b.cubic_bezier_to(p((c2.0, c2.1 + t)), p((c1.0, c1.1 + t)), p(*start));
                    b.end(true);
                    s.tris.add(&fill(&b.build()), 0.0, 0.0, 1.0);
                }
                Shape::Text {
                    text,
                    x,
                    y,
                    size,
                    anchor,
                    ..
                } if !text_fonts.is_empty() && !latin1(text) => {
                    let set = set_text(text, text_fonts, false);
                    let width = set.width * size;
                    let x0 = match anchor {
                        Anchor::Start => *x,
                        Anchor::Middle => x - width / 2.0,
                        Anchor::End => x - width,
                    };
                    for piece in &set.pieces {
                        if let Piece::Glyph {
                            font: k,
                            id,
                            x: px,
                            y: py,
                            ..
                        } = piece
                        {
                            let g = letters
                                .entry((*k, *id))
                                .or_insert_with(|| tris(&text_fonts[*k].glyph(*id).outline));
                            s.tris.add(g, x0 + px * size, y + py * size, *size);
                        }
                    }
                }
                Shape::Text {
                    text,
                    x,
                    y,
                    size,
                    anchor,
                    italic,
                } => s.texts.push(Text {
                    text: text.clone(),
                    x: *x,
                    y: *y,
                    size: *size,
                    anchor: *anchor,
                    italic: *italic,
                    mark: m,
                }),
            }
            let n = s.tris.vertices.len();
            s.marks.resize(n, m);
        }
        strips.retain(|s| s.x0 <= s.x1);
        ScoreMesh { strips }
    }

    /// The tiles that overlap `seen`.
    pub fn visible(&self, seen: Rect) -> impl Iterator<Item = &Strip> {
        self.strips.iter().filter(move |s| {
            s.x1 >= seen.x0 && s.x0 <= seen.x1 && s.y1 >= seen.y0 && s.y0 <= seen.y1
        })
    }
}

/// Whether text is all in Windows Latin 1, which the toolkit's fonts draw.
pub fn latin1(text: &str) -> bool {
    text.chars()
        .all(|c| matches!(c as u32, 0x20..=0x7E | 0xA0..=0xFF) || "€‚„…‘’“”•–—™".contains(c))
}

/// One glyph as triangles, in staff spaces from its origin.
pub fn glyph(font: &Font, ch: char) -> Tris {
    tris(font.glyph(ch).map(|g| g.outline.as_slice()).unwrap_or(&[]))
}

/// An outline as triangles.
fn tris(outline: &[Cmd]) -> Tris {
    let mut b = Path::builder();
    let mut open = false;
    for c in outline {
        match *c {
            Cmd::Move(x, y) => {
                if open {
                    b.end(true);
                }
                b.begin(point(x, y));
                open = true;
            }
            Cmd::Line(x, y) => {
                b.line_to(point(x, y));
            }
            Cmd::Quad(a, c, x, y) => {
                b.quadratic_bezier_to(point(a, c), point(x, y));
            }
            Cmd::Cubic(a, c, d, e, x, y) => {
                b.cubic_bezier_to(point(a, c), point(d, e), point(x, y));
            }
            Cmd::Close => {
                b.end(true);
                open = false;
            }
        }
    }
    if open {
        b.end(true);
    }
    fill(&b.build())
}

fn fill(path: &Path) -> Tris {
    let mut buf: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
    // A failed tessellation draws nothing rather than stopping the app.
    let _ = FillTessellator::new().tessellate_path(
        path,
        &FillOptions::tolerance(0.01).with_fill_rule(FillRule::NonZero),
        &mut BuffersBuilder::new(&mut buf, |v: FillVertex| v.position().to_array()),
    );
    Tris {
        vertices: buf.vertices,
        indices: buf.indices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_outside_latin_1_is_drawn_from_the_text_fonts() {
        let doc = playford_io::ptf::load(
            "ptf 1\ntitle \"Clef \u{E050}\"\npart fl \"Flute\" clefs treble\nglobal 1: | time 4/4 |\nfl 1: | C5:1 |\n",
        )
        .unwrap();
        let font = Font::bravura();
        let display =
            playford_render::layout_pages(doc.score(), &font, &playford_render::PageSize::letter());
        let texts = |m: &ScoreMesh| -> Vec<String> {
            m.strips
                .iter()
                .flat_map(|s| &s.texts)
                .map(|t| t.text.clone())
                .collect()
        };
        let tris = |m: &ScoreMesh| {
            m.strips
                .iter()
                .map(|s| s.tris.vertices.len())
                .sum::<usize>()
        };
        // With no text fonts, the toolkit draws it all, as best it can.
        let plain = ScoreMesh::build(&display, &font, &[]);
        assert!(texts(&plain).contains(&"Clef \u{E050}".to_string()));
        // With one, the title is triangles; Latin 1 text stays the toolkit's.
        let bravura = TextFont::new(
            include_bytes!("../../playford-render/assets/Bravura.otf").to_vec(),
            0,
        )
        .unwrap();
        let drawn = ScoreMesh::build(&display, &font, &[bravura]);
        assert!(!texts(&drawn).iter().any(|t| t.starts_with("Clef")));
        assert!(texts(&drawn).contains(&"Flute".to_string()));
        assert!(tris(&drawn) > tris(&plain));
        assert!(latin1("Études — “Op. 1”") && !latin1("Ω"));
    }

    #[test]
    fn every_drawn_thing_lands_in_a_strip() {
        let doc = playford_io::ptf::load(
            "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1-3: | time 4/4 tempo 4=60 | | |\nfl 1-3: | C5:4 D5:4( E5:4 F5:4) | G5:1~ | G5:2 r:2 |\n",
        )
        .unwrap();
        let font = Font::bravura();
        let display = playford_render::layout(doc.score(), &font);
        let mesh = ScoreMesh::build(&display, &font, &[]);
        assert!(!mesh.strips.is_empty());
        let tris: usize = mesh.strips.iter().map(|s| s.tris.indices.len()).sum();
        assert!(tris > 100, "{tris}");
        assert!(mesh.strips.iter().any(|s| !s.texts.is_empty()), "the tempo");
        for s in &mesh.strips {
            assert!(
                s.tris
                    .indices
                    .iter()
                    .all(|&i| (i as usize) < s.tris.vertices.len())
            );
        }
        assert_eq!(
            mesh.visible(Rect::new(
                -10.0,
                -10.0,
                display.width + 10.0,
                display.height + 10.0
            ))
            .count(),
            mesh.strips.len()
        );
        assert_eq!(
            mesh.visible(Rect::new(
                display.width + 10.0,
                0.0,
                display.width + 20.0,
                10.0
            ))
            .count(),
            0
        );
    }
}

/// How long a large score takes to lay out and tessellate, which happens after
/// every edit: `cargo test --release -p playford-app -- --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn timing_a_thousand_bars() {
    let bar = "| C5:8 D5:8 E5:8 F5:8 <G4 B4 D5>:4 A5:4 |";
    let low = "| C3:4 G3:4 E3:4 G3:4 |";
    let n = 1000;
    let text = format!(
        "ptf 1\npart pno \"Piano\" clefs treble bass\nglobal 1-{n}: | time 4/4 key D major |{}\npno.1 1-{n}: {}\npno.2 1-{n}: {}\n",
        " |".repeat(n - 1),
        bar.repeat(n).replace("||", "|"),
        low.repeat(n).replace("||", "|"),
    );
    let doc = playford_io::ptf::load(&text).unwrap();
    let font = Font::bravura();
    let t = std::time::Instant::now();
    let display = playford_render::layout(doc.score(), &font);
    let laid = t.elapsed();
    let mesh = ScoreMesh::build(&display, &font, &[]);
    let tris: usize = mesh.strips.iter().map(|s| s.tris.indices.len() / 3).sum();
    println!(
        "{n} bars: layout {laid:?}, tessellation {:?}, {} items, {tris} triangles in {} strips",
        t.elapsed() - laid,
        display.items.len(),
        mesh.strips.len()
    );
}
