//! A display as SVG. Each glyph used is defined once from the font's outlines, so
//! the file needs no music font to show; text uses the viewer's serif font.

use std::collections::BTreeSet;
use std::fmt::Write;

use crate::display::{Anchor, Display, Owner, Shape};
use crate::font::{Cmd, Font};

/// How large to draw: pixels per staff space for the SVG's width and height.
pub const DEFAULT_SCALE: f32 = 8.0;

/// The display as an SVG document, `scale` pixels to the staff space. Each shape
/// carries the ID of what it draws in `data-id` (`e12`, `n13`, `sp4`, ...).
pub fn svg(display: &Display, font: &Font, scale: f32) -> String {
    let r = |v: f32| (v * 1000.0).round() / 1000.0;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         viewBox=\"0 0 {w} {h}\" width=\"{pw}\" height=\"{ph}\">",
        w = r(display.width),
        h = r(display.height),
        pw = r(display.width * scale),
        ph = r(display.height * scale),
    );
    if display.pages.is_empty() {
        out.push_str("<rect width=\"100%\" height=\"100%\" fill=\"white\"/>\n");
    } else {
        // Pages, white on grey.
        out.push_str("<rect width=\"100%\" height=\"100%\" fill=\"#d8d8d8\"/>\n");
        for p in &display.pages {
            let _ = writeln!(
                out,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"white\"/>",
                r(p.x0),
                r(p.y0),
                r(p.width()),
                r(p.height())
            );
        }
    }
    let used: BTreeSet<char> = display
        .items
        .iter()
        .filter_map(|i| match i.shape {
            Shape::Glyph { ch, .. } => Some(ch),
            _ => None,
        })
        .collect();
    out.push_str("<defs>\n");
    for ch in used {
        let Some(g) = font.glyph(ch) else {
            continue;
        };
        let _ = write!(out, "<path id=\"{}\" d=\"", g.name);
        for c in &g.outline {
            let _ = match *c {
                Cmd::Move(x, y) => write!(out, "M{} {}", r(x), r(y)),
                Cmd::Line(x, y) => write!(out, "L{} {}", r(x), r(y)),
                Cmd::Quad(a, b, x, y) => write!(out, "Q{} {} {} {}", r(a), r(b), r(x), r(y)),
                Cmd::Cubic(a, b, c, d, x, y) => write!(
                    out,
                    "C{} {} {} {} {} {}",
                    r(a),
                    r(b),
                    r(c),
                    r(d),
                    r(x),
                    r(y)
                ),
                Cmd::Close => write!(out, "Z"),
            };
        }
        out.push_str("\"/>\n");
    }
    out.push_str("</defs>\n<g fill=\"black\" stroke=\"none\">\n");
    for item in &display.items {
        let id = id_attr(item.owner);
        let _ = match &item.shape {
            Shape::Glyph { ch, x, y, scale } => {
                let name = font.glyph(*ch).map_or("", |g| g.name);
                if *scale == 1.0 {
                    writeln!(
                        out,
                        "<use{id} xlink:href=\"#{name}\" href=\"#{name}\" x=\"{}\" y=\"{}\"/>",
                        r(*x),
                        r(*y)
                    )
                } else {
                    writeln!(
                        out,
                        "<use{id} xlink:href=\"#{name}\" href=\"#{name}\" transform=\"translate({} {}) scale({})\"/>",
                        r(*x),
                        r(*y),
                        r(*scale)
                    )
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
                "<line{id} x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"black\" stroke-width=\"{}\"/>",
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
                "<polygon{id} points=\"{},{} {},{} {},{} {},{}\"/>",
                r(*x0),
                r(*y0),
                r(*x1),
                r(*y1),
                r(*x1),
                r(*y1 + thickness),
                r(*x0),
                r(*y0 + thickness)
            ),
            Shape::Curve {
                start,
                c1,
                c2,
                end,
                thickness,
            } => {
                // A crescent: out along the curve, back along one bowed less.
                let dir = if c1.1 < start.1 { 1.0 } else { -1.0 };
                let t = thickness * dir;
                writeln!(
                    out,
                    "<path{id} d=\"M{} {} C{} {} {} {} {} {} C{} {} {} {} {} {} Z\"/>",
                    r(start.0),
                    r(start.1),
                    r(c1.0),
                    r(c1.1),
                    r(c2.0),
                    r(c2.1),
                    r(end.0),
                    r(end.1),
                    r(c2.0),
                    r(c2.1 + t),
                    r(c1.0),
                    r(c1.1 + t),
                    r(start.0),
                    r(start.1)
                )
            }
            Shape::Text {
                text,
                x,
                y,
                size,
                anchor,
                italic,
            } => {
                let anchor = match anchor {
                    Anchor::Start => "start",
                    Anchor::Middle => "middle",
                    Anchor::End => "end",
                };
                let style = if *italic {
                    " font-style=\"italic\""
                } else {
                    ""
                };
                writeln!(
                    out,
                    "<text{id} x=\"{}\" y=\"{}\" font-family=\"serif\" font-size=\"{}\" text-anchor=\"{anchor}\"{style}>{}</text>",
                    r(*x),
                    r(*y),
                    r(*size),
                    escape(text)
                )
            }
        };
    }
    out.push_str("</g>\n</svg>\n");
    out
}

fn id_attr(owner: Owner) -> String {
    let id = match owner {
        Owner::Score => return String::new(),
        Owner::Part(p) => format!("p{}", p.0),
        Owner::Staff(s) => format!("st{}", s.0),
        Owner::Measure(m) => format!("m{}", m.0),
        Owner::Event(e) => format!("e{}", e.0),
        Owner::Note(_, n) => format!("n{}", n.0),
        Owner::Tie(_, n) => format!("tie-n{}", n.0),
        Owner::Beam(e) => format!("beam-e{}", e.0),
        Owner::Slur(s) => format!("sp{}", s.0),
        Owner::Tuplet(t) => format!("t{}", t.0),
        Owner::Annotation(a) => format!("a{}", a.0),
    };
    format!(" data-id=\"{id}\"")
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}
