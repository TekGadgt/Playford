//! A display as PDF: a page per page of the layout, or one page holding a strip.
//!
//! Written by hand, with no dependencies: each music glyph used is drawn once from
//! the font's outlines as a form and placed wherever it appears, so the file needs
//! no music font. Text is set in small Type 3 fonts made from the outlines of the
//! glyphs it uses, with a map back to Unicode, so it is text that can be found
//! and copied, and no font file is embedded: from the bundled Liberation Serif
//! (Times's widths), so it looks as it does in the app and in every reader, and
//! what that cannot show from the [`TextFont`]s given. A character none of them
//! has is left out, with room for it.
//!
//! Without the `serif` feature, text is set in Times, one of the fonts every PDF
//! reader has, and only what Times cannot show (outside Windows Latin 1) comes
//! from the text fonts; a character none has is then written as `?`.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::display::{Anchor, Display, Rect, Shape};
use crate::font::{Cmd, Font};
use crate::layout::SPACE_MM;
use crate::text::{Piece, SetText, TextFont, set_text};

/// Points (1/72 inch) to the staff space.
const PT: f32 = SPACE_MM / 25.4 * 72.0;

/// The display as a PDF file, titled `title`, with text the PDF's own text font
/// cannot show drawn from the first of `text_fonts` that has it (the
/// `playford-fonts` crate finds some).
pub fn pdf(display: &Display, font: &Font, title: &str, text_fonts: &[TextFont]) -> Vec<u8> {
    #[cfg(feature = "serif")]
    let text_fonts: &[TextFont] = &std::iter::once(TextFont::serif())
        .chain(text_fonts.iter().cloned())
        .collect::<Vec<_>>();
    let times = !cfg!(feature = "serif");
    let pages: Vec<Rect> = if display.pages.is_empty() {
        vec![Rect::new(0.0, 0.0, display.width, display.height)]
    } else {
        display.pages.clone()
    };
    // Each glyph used, numbered for its form.
    let mut glyphs: BTreeMap<char, usize> = BTreeMap::new();
    for i in &display.items {
        if let Shape::Glyph { ch, .. } = i.shape {
            let n = glyphs.len();
            glyphs.entry(ch).or_insert(n);
        }
    }
    // Each text set, in the serif (or Times) where it can be.
    let sets: Vec<Option<SetText>> = display
        .items
        .iter()
        .map(|i| match &i.shape {
            Shape::Text { text, .. } => Some(set_text(text, text_fonts, times)),
            _ => None,
        })
        .collect();
    // Each glyph of the text fonts used, by font and ID, with the text it stands
    // for, numbered: number n is code n % 256 in Type 3 font n / 256.
    let mut letters: BTreeMap<(usize, u16), (usize, String)> = BTreeMap::new();
    for piece in sets.iter().flatten().flat_map(|s| &s.pieces) {
        if let Piece::Glyph { font, id, text, .. } = piece {
            let n = letters.len();
            let e = letters.entry((*font, *id)).or_insert((n, String::new()));
            if e.1.is_empty() {
                e.1.clone_from(text);
            }
        }
    }
    // Numbered in the order first met, so the Type 3 fonts fill in that order.
    let mut by_number: Vec<((usize, u16), &str)> =
        letters.iter().map(|(k, (_, t))| (*k, t.as_str())).collect();
    by_number.sort_by_key(|(k, _)| letters[k].0);

    let mut w = Writer::default();
    // Objects: 1 catalog, 2 page tree, 3 info, Times if it is used, then a form
    // per glyph, then a page and its contents for each page.
    let catalog = w.reserve();
    let tree = w.reserve();
    let info = w.reserve();
    let times = times.then(|| w.reserve());
    let forms: Vec<usize> = glyphs.iter().map(|_| w.reserve()).collect();
    // Per Type 3 font: the font, its map to Unicode, and a procedure per glyph.
    let type3: Vec<(usize, usize, Vec<usize>)> = letters
        .values()
        .collect::<Vec<_>>()
        .chunks(256)
        .map(|chunk| {
            let font = w.reserve();
            let map = w.reserve();
            (font, map, chunk.iter().map(|_| w.reserve()).collect())
        })
        .collect();
    let page_ids: Vec<(usize, usize)> = pages.iter().map(|_| (w.reserve(), w.reserve())).collect();

    w.object(catalog, &format!("<< /Type /Catalog /Pages {tree} 0 R >>"));
    let kids: Vec<String> = page_ids.iter().map(|(p, _)| format!("{p} 0 R")).collect();
    w.object(
        tree,
        &format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        ),
    );
    if let Some(times) = times {
        w.object(
            times,
            "<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>",
        );
    }
    w.object(
        info,
        &format!("<< /Title {} /Producer (Playford) >>", text_string(title)),
    );
    for (ch, n) in &glyphs {
        let b = font.bounds(*ch);
        let path = font
            .glyph(*ch)
            .map_or(String::from("f\n"), |g| outline(&g.outline));
        form(&mut w, forms[*n], [b.x0, b.y0, b.x1, b.y1], 1.0, &path);
    }
    for (k, (font_id, map_id, procs)) in type3.iter().enumerate() {
        let chunk = &by_number[k * 256..(k * 256 + 256).min(by_number.len())];
        type3_font(&mut w, (*font_id, *map_id, procs), chunk, text_fonts);
    }
    let resources = {
        let xs: Vec<String> = glyphs
            .values()
            .map(|n| format!("/G{n} {} 0 R", forms[*n]))
            .collect();
        let fonts: String = type3
            .iter()
            .enumerate()
            .map(|(k, (f, _, _))| format!(" /L{k} {f} 0 R"))
            .collect();
        let times = times.map_or(String::new(), |t| format!(" /F1 {t} 0 R"));
        format!(
            "<< /Font <<{times}{fonts} >> /XObject << {} >> >>",
            xs.join(" ")
        )
    };

    for (k, page) in pages.iter().enumerate() {
        let (pid, cid) = page_ids[k];
        let (wpt, hpt) = (page.width() * PT, page.height() * PT);
        let mut c = String::new();
        // Staff spaces, y down, from the page's corner.
        let _ = writeln!(
            c,
            "{} 0 0 {} {} {} cm",
            num(PT),
            num(-PT),
            num(-page.x0 * PT),
            num(hpt + page.y0 * PT)
        );
        c.push_str("0 g 0 G 0 J\n");
        let last = k + 1 == pages.len();
        for (n, item) in display.items.iter().enumerate() {
            let (cx, cy) = (
                (item.bounds.x0 + item.bounds.x1) / 2.0,
                (item.bounds.y0 + item.bounds.y1) / 2.0,
            );
            // Each item goes on the page its middle is on (anything off every page,
            // on the last).
            let here = page.contains(cx, cy);
            if !here && !(last && !pages.iter().any(|p| p.contains(cx, cy))) {
                continue;
            }
            draw(&mut c, &item.shape, &glyphs, sets[n].as_ref(), &letters);
        }
        w.stream(cid, "", c.as_bytes());
        w.object(
            pid,
            &format!(
                "<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {} {}] /Resources {resources} /Contents {cid} 0 R >>",
                num(wpt),
                num(hpt)
            ),
        );
    }
    w.finish(catalog, info)
}

/// A glyph's outline as a filled PDF path.
fn outline(cmds: &[Cmd]) -> String {
    let mut path = String::new();
    for c in cmds {
        let _ = match *c {
            Cmd::Move(x, y) => writeln!(path, "{} {} m", num(x), num(y)),
            Cmd::Line(x, y) => writeln!(path, "{} {} l", num(x), num(y)),
            Cmd::Quad(a, b, x, y) => {
                // A quadratic as a cubic, from the point before it.
                let (px, py) = last_point(&path);
                let c1 = (px + 2.0 / 3.0 * (a - px), py + 2.0 / 3.0 * (b - py));
                let c2 = (x + 2.0 / 3.0 * (a - x), y + 2.0 / 3.0 * (b - y));
                writeln!(
                    path,
                    "{} {} {} {} {} {} c",
                    num(c1.0),
                    num(c1.1),
                    num(c2.0),
                    num(c2.1),
                    num(x),
                    num(y)
                )
            }
            Cmd::Cubic(a, b, c, d, x, y) => writeln!(
                path,
                "{} {} {} {} {} {} c",
                num(a),
                num(b),
                num(c),
                num(d),
                num(x),
                num(y)
            ),
            Cmd::Close => writeln!(path, "h"),
        };
    }
    path.push_str("f\n");
    path
}

/// A Type 3 font of up to 256 text glyphs, code by code, each drawn by its own
/// procedure, with a map from codes to Unicode for search and copying. Glyph space
/// is thousandths of an em, y up.
fn type3_font(
    w: &mut Writer,
    (font, map, procs): (usize, usize, &[usize]),
    chunk: &[((usize, u16), &str)],
    fonts: &[TextFont],
) {
    let mut bbox = [0.0f32; 4];
    let mut names = String::new();
    let mut widths = String::new();
    let mut cmap = String::new();
    for (code, (((font, id), text), proc_id)) in chunk.iter().zip(procs).enumerate() {
        let g = fonts[*font].glyph(*id);
        let up: Vec<Cmd> = g
            .outline
            .iter()
            .map(|c| scale(*c, 1000.0, -1000.0))
            .collect();
        let [x0, y0, x1, y1] = g.bounds;
        let (llx, lly, urx, ury) = (x0 * 1000.0, -y1 * 1000.0, x1 * 1000.0, -y0 * 1000.0);
        bbox = [
            bbox[0].min(llx),
            bbox[1].min(lly),
            bbox[2].max(urx),
            bbox[3].max(ury),
        ];
        let wx = g.advance * 1000.0;
        let body = format!(
            "{} 0 {} {} {} {} d1\n{}",
            num(wx),
            num(llx),
            num(lly),
            num(urx),
            num(ury),
            outline(&up)
        );
        w.stream(*proc_id, "", body.as_bytes());
        let _ = write!(names, " /g{code} {proc_id} 0 R");
        let _ = write!(widths, " {}", num(wx));
        // A glyph that is the rest of a cluster (its text went with the first) maps
        // to a zero-width space, so it is copied as nothing.
        let text = if text.is_empty() { "\u{200B}" } else { text };
        let utf16: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
        let _ = writeln!(cmap, "<{code:02X}> <{utf16}>");
    }
    let differences: String = (0..chunk.len()).map(|c| format!(" /g{c}")).collect();
    w.object(
        font,
        &format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [{} {} {} {}] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs <<{names} >> /Encoding << /Type /Encoding /Differences [0{differences}] >> /FirstChar 0 /LastChar {} /Widths [{widths} ] /ToUnicode {map} 0 R /Resources << >> >>",
            num(bbox[0]),
            num(bbox[1]),
            num(bbox[2]),
            num(bbox[3]),
            chunk.len() - 1
        ),
    );
    let body = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n{} beginbfchar\n{cmap}endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n",
        chunk.len()
    );
    w.stream(map, "", body.as_bytes());
}

/// A path command with its x scaled by `sx` and its y by `sy`.
fn scale(c: Cmd, sx: f32, sy: f32) -> Cmd {
    match c {
        Cmd::Move(x, y) => Cmd::Move(x * sx, y * sy),
        Cmd::Line(x, y) => Cmd::Line(x * sx, y * sy),
        Cmd::Quad(a, b, x, y) => Cmd::Quad(a * sx, b * sy, x * sx, y * sy),
        Cmd::Cubic(a, b, c, d, x, y) => Cmd::Cubic(a * sx, b * sy, c * sx, d * sy, x * sx, y * sy),
        Cmd::Close => Cmd::Close,
    }
}

/// A form drawing `path`, within `bounds` (x0, y0, x1, y1) and `pad` around them.
fn form(w: &mut Writer, id: usize, [x0, y0, x1, y1]: [f32; 4], pad: f32, path: &str) {
    let bbox = format!(
        "[{} {} {} {}]",
        num(x0 - pad),
        num(y0 - pad),
        num(x1 + pad),
        num(y1 + pad)
    );
    w.stream(
        id,
        &format!("/Type /XObject /Subtype /Form /BBox {bbox}"),
        path.as_bytes(),
    );
}

fn draw(
    c: &mut String,
    shape: &Shape,
    glyphs: &BTreeMap<char, usize>,
    set: Option<&SetText>,
    letters: &BTreeMap<(usize, u16), (usize, String)>,
) {
    let _ = match shape {
        Shape::Glyph { ch, x, y, scale } => writeln!(
            c,
            "q {} 0 0 {} {} {} cm /G{} Do Q",
            num(*scale),
            num(*scale),
            num(*x),
            num(*y),
            glyphs[ch]
        ),
        Shape::Line {
            x0,
            y0,
            x1,
            y1,
            thickness,
        } => writeln!(
            c,
            "{} w {} {} m {} {} l S",
            num(*thickness),
            num(*x0),
            num(*y0),
            num(*x1),
            num(*y1)
        ),
        Shape::Beam {
            x0,
            y0,
            x1,
            y1,
            thickness,
        } => writeln!(
            c,
            "{} {} m {} {} l {} {} l {} {} l h f",
            num(*x0),
            num(*y0),
            num(*x1),
            num(*y1),
            num(*x1),
            num(y1 + thickness),
            num(*x0),
            num(y0 + thickness)
        ),
        Shape::Curve {
            start,
            c1,
            c2,
            end,
            thickness,
        } => {
            // A crescent, as the SVG draws it.
            let t = thickness * if c1.1 < start.1 { 1.0 } else { -1.0 };
            writeln!(
                c,
                "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c h f",
                num(start.0),
                num(start.1),
                num(c1.0),
                num(c1.1),
                num(c2.0),
                num(c2.1),
                num(end.0),
                num(end.1),
                num(c2.0),
                num(c2.1 + t),
                num(c1.0),
                num(c1.1 + t),
                num(start.0),
                num(start.1)
            )
        }
        Shape::Text {
            x, y, size, anchor, ..
        } => {
            let Some(set) = set else { return };
            let width = set.width * size;
            let x0 = match anchor {
                Anchor::Start => *x,
                Anchor::Middle => x - width / 2.0,
                Anchor::End => x - width,
            };
            for piece in &set.pieces {
                let (font, string, px, py) = match piece {
                    Piece::Times { bytes, x } => ("F1".to_string(), byte_string(bytes), *x, 0.0),
                    Piece::Glyph { font, id, x, y, .. } => {
                        let n = letters[&(*font, *id)].0;
                        (
                            format!("L{}", n / 256),
                            format!("<{:02X}>", n % 256),
                            *x,
                            *y,
                        )
                    }
                };
                // Text is set upright again in the page's flipped space.
                let _ = writeln!(
                    c,
                    "BT /{font} {} Tf 1 0 0 -1 {} {} Tm {string} Tj ET",
                    num(*size),
                    num(x0 + px * size),
                    num(y + py * size),
                );
            }
            Ok(())
        }
    };
}

/// The current point of a path being written: the last two numbers before its
/// final operator.
fn last_point(path: &str) -> (f32, f32) {
    let line = path.lines().last().unwrap_or("");
    let nums: Vec<f32> = line
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    match nums.len() {
        n if n >= 2 => (nums[n - 2], nums[n - 1]),
        _ => (0.0, 0.0),
    }
}

fn num(v: f32) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// Text in Windows Latin 1, as the font's encoding has it; anything else is `?`.
#[cfg(test)]
fn win_ansi(text: &str) -> Vec<u8> {
    text.chars()
        .map(|ch| win_ansi_byte(ch).unwrap_or(b'?'))
        .collect()
}

/// A character in Windows Latin 1, if it is there.
pub(crate) fn win_ansi_byte(ch: char) -> Option<u8> {
    Some(match ch as u32 {
        0x20..=0x7E | 0xA0..=0xFF => ch as u8,
        _ => match ch {
            '€' => 0x80,
            '‚' => 0x82,
            '„' => 0x84,
            '…' => 0x85,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            '™' => 0x99,
            _ => return None,
        },
    })
}

/// How wide text is in Times-Roman, in ems: the font's own widths for ASCII,
/// and an average for the rest.
pub(crate) fn times_width(bytes: &[u8]) -> f32 {
    // Times-Roman's advance widths, in thousandths of an em, for 32 to 126.
    const ASCII: [u16; 95] = [
        250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500,
        500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667,
        722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722,
        722, 944, 722, 722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500,
        500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500,
        444, 480, 200, 480, 541,
    ];
    bytes
        .iter()
        .map(|&b| match b {
            32..=126 => ASCII[(b - 32) as usize] as f32,
            _ => 500.0,
        })
        .sum::<f32>()
        / 1000.0
}

/// Bytes as a PDF literal string.
fn byte_string(bytes: &[u8]) -> String {
    let mut s = String::from("(");
    for &b in bytes {
        match b {
            b'(' | b')' | b'\\' => {
                s.push('\\');
                s.push(b as char);
            }
            0x20..=0x7E => s.push(b as char),
            _ => {
                let _ = write!(s, "\\{b:03o}");
            }
        }
    }
    s.push(')');
    s
}

/// Text for the document's information, in UTF-16 so any title is kept.
fn text_string(text: &str) -> String {
    let mut s = String::from("<FEFF");
    for u in text.encode_utf16() {
        let _ = write!(s, "{u:04X}");
    }
    s.push('>');
    s
}

/// Numbered objects, written in order with their offsets kept for the
/// cross-reference table.
#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    count: usize,
    offsets: BTreeMap<usize, usize>,
}

impl Writer {
    fn reserve(&mut self) -> usize {
        if self.out.is_empty() {
            // The header, with bytes over 127 so it is taken as binary.
            self.out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
        }
        self.count += 1;
        self.count
    }

    fn object(&mut self, id: usize, body: &str) {
        self.offsets.insert(id, self.out.len());
        self.out
            .extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    }

    fn stream(&mut self, id: usize, dict: &str, data: &[u8]) {
        self.offsets.insert(id, self.out.len());
        self.out.extend_from_slice(
            format!("{id} 0 obj\n<< {dict} /Length {} >>\nstream\n", data.len()).as_bytes(),
        );
        self.out.extend_from_slice(data);
        self.out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    fn finish(mut self, root: usize, info: usize) -> Vec<u8> {
        let xref = self.out.len();
        let mut t = format!("xref\n0 {}\n0000000000 65535 f \n", self.count + 1);
        for id in 1..=self.count {
            let off = self.offsets.get(&id).copied().unwrap_or(0);
            let _ = writeln!(t, "{off:010} 00000 n ");
        }
        let _ = write!(
            t,
            "trailer\n<< /Size {} /Root {root} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            self.count + 1
        );
        self.out.extend_from_slice(t.as_bytes());
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PageSize, layout_pages};

    #[test]
    fn a_pdf_has_a_page_per_page_and_finds_its_objects() {
        let n = 80;
        let text = format!(
            "ptf 1\ntitle \"Études (No. 1)\"\npart p \"Piano\" clefs treble bass\nglobal 1-{n}: | time 4/4 |{}\np.1 1-{n}: | {} |\np.2 1-{n}: | {} |\n",
            " |".repeat(n - 1),
            vec!["C5:8 D5:8 E5:8 F5:8 G5:4 A5:4"; n].join(" | "),
            vec!["C3:1"; n].join(" | "),
        );
        let doc = playford_io::ptf::load(&text).unwrap();
        let font = Font::bravura();
        let d = layout_pages(doc.score(), &font, &PageSize::a4());
        let bytes = pdf(&d, &font, "Études (No. 1)", &[]);
        let s = well_formed(&bytes);
        assert_eq!(s.matches("/Type /Page ").count(), d.pages.len());
        assert!(d.pages.len() >= 2);
        // A4, in points.
        assert!(
            s.contains("/MediaBox [0 0 595.276 841.89]"),
            "{}",
            &s[..400]
        );
        #[cfg(not(feature = "serif"))]
        {
            // With no text fonts, no Type 3 font.
            assert!(!s.contains("/Type3"));
            // The title is set in Times, with its é as Latin 1 and its brackets
            // escaped.
            assert!(s.contains("(\\311tudes \\(No. 1\\)) Tj"), "the title");
        }
        #[cfg(feature = "serif")]
        {
            // The text is the serif's, drawn: no font is named or embedded, and
            // the É maps back to itself.
            assert!(!s.contains("/BaseFont") && !s.contains("/FontFile"));
            assert_eq!(s.matches("/Subtype /Type3").count(), 1);
            assert!(s.contains("> <00C9>\n"), "the É");
            assert!(s.contains("> <0028>\n"), "the bracket");
        }
    }

    /// The file as text, a byte to a character so offsets agree, once it is checked
    /// to begin and end as a PDF, with every object where the cross-reference
    /// table says and every stream as long as it says.
    fn well_formed(bytes: &[u8]) -> String {
        // As text, a byte to a character, so offsets agree.
        let s: String = bytes
            .iter()
            .map(|&b| if b.is_ascii() { b as char } else { '?' })
            .collect();
        assert!(s.starts_with("%PDF-1.4"));
        assert!(s.ends_with("%%EOF\n"));
        // Every object the cross-reference table names starts where it says.
        let start: usize = s
            .rsplit("startxref\n")
            .next()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(bytes[start..].starts_with(b"xref"));
        let table = &s[start..];
        for (k, line) in table.lines().skip(3).enumerate() {
            if line.starts_with("trailer") {
                break;
            }
            let off: usize = line[..10].parse().unwrap();
            let want = format!("{} 0 obj", k + 1);
            assert!(
                bytes[off..].starts_with(want.as_bytes()),
                "object {}",
                k + 1
            );
        }
        // Each stream's length is its data's.
        for (at, _) in s.match_indices("/Length ") {
            let len: usize = s[at + 8..]
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let data = s[at..].find("stream\n").unwrap() + at + 7;
            assert!(s[data + len..].starts_with("\nendstream"));
        }
        s
    }

    #[test]
    #[cfg(feature = "serif")]
    fn text_is_the_serif_s_and_what_it_cannot_show_the_text_fonts() {
        let font = Font::bravura();
        // Bravura stands in for a text font: it has the clefs, and nothing has ☃.
        let text = TextFont::new(include_bytes!("../assets/Bravura.otf").to_vec(), 0).unwrap();
        let doc = playford_io::ptf::load(
            "ptf 1\ntitle \"Clefs \u{E050}\u{E062} Ωμέγα \u{2603}\"\npart p \"P\" clefs treble\nglobal 1: | time 4/4 |\np 1: | C5:1 |\n",
        )
        .unwrap();
        let d = layout_pages(doc.score(), &font, &PageSize::letter());
        // The serif has Greek; only the clefs and the snowman are wanted.
        assert_eq!(
            TextFont::needed(&d).into_iter().collect::<String>(),
            "\u{2603}\u{E050}\u{E062}"
        );
        let s = well_formed(&pdf(&d, &font, "t", &[text]));
        assert!(!s.contains("Times"));
        // The clefs come from the text font, mapped back to their characters, as
        // does the Greek from the serif; the snowman is left out.
        assert!(s.contains("> <E050>\n") && s.contains("> <E062>\n"));
        assert!(s.contains("> <03A9>\n"), "Ω");
        assert!(!s.contains("<2603>"));
    }

    #[test]
    #[cfg(not(feature = "serif"))]
    fn text_times_cannot_show_is_set_from_the_text_fonts_as_text() {
        let font = Font::bravura();
        // Bravura stands in for a text font: it has the clefs, and nothing has ☃.
        let text = TextFont::new(include_bytes!("../assets/Bravura.otf").to_vec(), 0).unwrap();
        let doc = playford_io::ptf::load(
            "ptf 1\ntitle \"Clefs \u{E050}\u{E062} \u{2603}\"\npart p \"P\" clefs treble\nglobal 1: | time 4/4 |\np 1: | C5:1 |\n",
        )
        .unwrap();
        let d = layout_pages(doc.score(), &font, &PageSize::letter());
        assert_eq!(
            TextFont::needed(&d).into_iter().collect::<String>(),
            "\u{2603}\u{E050}\u{E062}"
        );
        let s = well_formed(&pdf(&d, &font, "t", &[text]));
        // One Type 3 font, its two glyphs mapped back to their characters.
        assert_eq!(s.matches("/Subtype /Type3").count(), 1);
        assert!(s.contains("/Differences [0 /g0 /g1]"));
        assert!(s.contains("2 beginbfchar\n<00> <E050>\n<01> <E062>\nendbfchar"));
        // The title: Times, the two clefs in the Type 3 font, then Times again with
        // a ? for the snowman.
        assert!(s.contains("(Clefs ) Tj"));
        assert!(s.contains("/L0 4 Tf"), "{s}");
        assert!(s.contains("<00> Tj") && s.contains("<01> Tj"));
        assert!(s.contains("( ?) Tj"));
    }

    #[test]
    fn times_widths_are_the_font_s() {
        assert_eq!(times_width(b"W"), 0.944);
        assert_eq!(times_width(b"il"), 0.556);
        assert_eq!(win_ansi("é—x☃"), vec![0xE9, 0x97, b'x', b'?']);
    }
}
