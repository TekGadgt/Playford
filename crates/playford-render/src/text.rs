//! Fonts for the PDF's text: the bundled Liberation Serif, and others for what it
//! cannot show, such as Arabic, Chinese, Japanese or Korean (or, without the
//! `serif` feature, for what Times cannot: anything outside Windows Latin 1).
//!
//! The PDF draws such characters from a font's outlines, as it draws music, so no
//! font is embedded; the words stay searchable and can be copied. [`set_text`]
//! puts text in the order it is read on the page (right to left where it runs that
//! way) and shapes it, so letters that join or change with their neighbours
//! (Arabic, the Indic scripts) take the forms they should.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::display::{Display, Shape};
use crate::font::{Builder, Cmd};

/// A font to draw text from: a TrueType or OpenType font, or one face of a
/// collection.
#[derive(Clone)]
pub struct TextFont {
    data: Arc<Vec<u8>>,
    index: u32,
}

impl std::fmt::Debug for TextFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextFont")
            .field("bytes", &self.data.len())
            .field("index", &self.index)
            .finish()
    }
}

/// A glyph drawn from a text font: its outline in ems, y down, and how far it
/// moves the pen.
#[derive(Clone, Debug, Default)]
pub struct TextGlyph {
    pub outline: Vec<Cmd>,
    pub advance: f32,
    /// x0, y0, x1, y1, in ems, y down.
    pub bounds: [f32; 4],
}

/// Text set for drawing: what goes where along the baseline, in ems from where it
/// starts, and how wide it all is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetText {
    pub pieces: Vec<Piece>,
    pub width: f32,
}

/// A piece of set text.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// Characters in Times, as Windows Latin 1 bytes, starting at `x`.
    Times { bytes: Vec<u8>, x: f32 },
    /// A glyph of text font `font`, by its ID, at `x` along the baseline and `y`
    /// below it, standing for `text` (the characters it was shaped from; empty for
    /// the rest of the glyphs of a cluster).
    Glyph {
        font: usize,
        id: u16,
        x: f32,
        y: f32,
        text: String,
    },
}

/// Which font a character is set in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Times,
    Font(usize),
    /// None has it.
    Missing,
}

/// Sets `text` in the order it is read on the page, each character in the first
/// of `fonts` that has it, shaped. With `times`, characters Times can show (Windows
/// Latin 1) are set in it where the text runs left to right, and a character
/// nothing has is a `?` in Times; without it, such a character is left out, with
/// room for it.
pub fn set_text(text: &str, fonts: &[TextFont], times: bool) -> SetText {
    let faces: Vec<Option<rustybuzz::Face<'_>>> = fonts
        .iter()
        .map(|f| rustybuzz::Face::from_slice(&f.data, f.index))
        .collect();
    let has = |k: usize, c: char| faces[k].as_ref().is_some_and(|f| covers(f, c));
    let mut out = SetText::default();
    let mut x = 0.0f32;
    let info = unicode_bidi::BidiInfo::new(text, None);
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            // The run in pieces of one font, in reading order.
            let mut pieces: Vec<(Pick, std::ops::Range<usize>)> = Vec::new();
            let mut last: Option<usize> = None;
            for (i, c) in text[run.clone()].char_indices() {
                let i = i + run.start;
                let latin = times && crate::pdf::win_ansi_byte(c).is_some();
                let font = || {
                    // A character any font has (a space, a mark) stays in the font
                    // before it, so shaping sees it with its neighbours.
                    last.filter(|k| has(*k, c))
                        .or_else(|| (0..fonts.len()).find(|k| has(*k, c)))
                };
                let pick = if latin && !rtl {
                    Pick::Times
                } else if let Some(k) = font() {
                    Pick::Font(k)
                } else if times {
                    // In Times, as a `?` if it is not Latin 1.
                    Pick::Times
                } else {
                    Pick::Missing
                };
                if let Pick::Font(k) = pick {
                    last = Some(k);
                }
                match pieces.last_mut() {
                    Some((p, r)) if *p == pick => r.end = i + c.len_utf8(),
                    _ => pieces.push((pick, i..i + c.len_utf8())),
                }
            }
            // Right to left, the pieces go down the page from the right.
            if rtl {
                pieces.reverse();
            }
            for (pick, range) in pieces {
                let part = &text[range.clone()];
                match pick {
                    Pick::Times | Pick::Missing if !times => {
                        x += 0.5 * part.chars().count() as f32;
                    }
                    Pick::Times | Pick::Missing => {
                        let mut bytes: Vec<u8> = part
                            .chars()
                            .map(|c| crate::pdf::win_ansi_byte(c).unwrap_or(b'?'))
                            .collect();
                        if rtl {
                            bytes.reverse();
                        }
                        let w = crate::pdf::times_width(&bytes);
                        out.pieces.push(Piece::Times { bytes, x });
                        x += w;
                    }
                    Pick::Font(k) => {
                        let face = faces[k].as_ref().expect("a face it has");
                        x = shape(face, k, part, rtl, x, &mut out.pieces);
                    }
                }
            }
        }
    }
    out.width = x;
    out
}

/// Shapes `part` in `face`, font `k`, from `x`; returns where it ends.
fn shape(
    face: &rustybuzz::Face<'_>,
    k: usize,
    part: &str,
    rtl: bool,
    mut x: f32,
    out: &mut Vec<Piece>,
) -> f32 {
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(part);
    buffer.guess_segment_properties();
    buffer.set_direction(if rtl {
        rustybuzz::Direction::RightToLeft
    } else {
        rustybuzz::Direction::LeftToRight
    });
    let glyphs = rustybuzz::shape(face, &[], buffer);
    let unit = 1.0 / face.units_per_em() as f32;
    // Each cluster's text, by where it starts.
    let mut starts: Vec<usize> = glyphs
        .glyph_infos()
        .iter()
        .map(|g| g.cluster as usize)
        .collect();
    starts.sort_unstable();
    starts.dedup();
    let text_of = |start: usize| {
        let end = starts
            .iter()
            .find(|s| **s > start)
            .copied()
            .unwrap_or(part.len());
        part[start..end].to_string()
    };
    let infos = glyphs.glyph_infos();
    // Each glyph's text: a cluster's glyphs in reading order (right to left, they
    // come out the other way round) take one character each when there are as
    // many as its characters, else the first takes them all.
    let mut texts = vec![String::new(); infos.len()];
    let mut i = 0;
    while i < infos.len() {
        let cluster = infos[i].cluster;
        let mut j = i;
        while j < infos.len() && infos[j].cluster == cluster {
            j += 1;
        }
        let mut order: Vec<usize> = (i..j).collect();
        if rtl {
            order.reverse();
        }
        let text = text_of(cluster as usize);
        let chars: Vec<char> = text.chars().collect();
        if chars.len() == order.len() {
            for (g, c) in order.iter().zip(chars) {
                texts[*g] = c.to_string();
            }
        } else {
            texts[order[0]] = text;
        }
        i = j;
    }
    for ((g, p), text) in infos.iter().zip(glyphs.glyph_positions()).zip(texts) {
        out.push(Piece::Glyph {
            font: k,
            id: g.glyph_id as u16,
            x: x + p.x_offset as f32 * unit,
            y: -(p.y_offset as f32) * unit,
            text,
        });
        x += p.x_advance as f32 * unit;
    }
    x
}

/// Liberation Serif (SIL Open Font License 1.1, see
/// `assets/LiberationSerif-OFL.txt`): Times's widths, in a font that may be
/// bundled. The PDF sets its text in it, and the app shows the score's text in
/// it, so the two look the same.
#[cfg(feature = "serif")]
pub const SERIF_TTF: &[u8] = include_bytes!("../assets/LiberationSerif-Regular.ttf");

impl TextFont {
    /// The bundled Liberation Serif, the PDF's text font.
    #[cfg(feature = "serif")]
    pub fn serif() -> TextFont {
        static SERIF: std::sync::OnceLock<TextFont> = std::sync::OnceLock::new();
        SERIF
            .get_or_init(|| TextFont::new(SERIF_TTF.to_vec(), 0).expect("the bundled serif loads"))
            .clone()
    }

    /// Whether the PDF's own text font can show `ch`: Liberation Serif when it is
    /// bundled, else Times, in Windows Latin 1.
    pub fn base_has(ch: char) -> bool {
        #[cfg(feature = "serif")]
        {
            TextFont::serif().has(ch)
        }
        #[cfg(not(feature = "serif"))]
        {
            crate::pdf::win_ansi_byte(ch).is_some()
        }
    }

    /// The characters of `display`'s text that the PDF's own text font cannot
    /// show (see [`TextFont::base_has`]).
    pub fn needed(display: &Display) -> BTreeSet<char> {
        display
            .items
            .iter()
            .filter_map(|i| match &i.shape {
                Shape::Text { text, .. } => Some(text),
                _ => None,
            })
            .flat_map(|t| t.chars())
            .filter(|c| !c.is_whitespace() && !TextFont::base_has(*c))
            .collect()
    }

    /// The font in `data` (face `index` of a collection, 0 otherwise), or none if
    /// it is not a font with outlines.
    pub fn new(data: Vec<u8>, index: u32) -> Option<TextFont> {
        let face = ttf_parser::Face::parse(&data, index).ok()?;
        if !outlined(&face) {
            return None;
        }
        Some(TextFont {
            data: Arc::new(data),
            index,
        })
    }

    /// The font file's bytes, shared, and which face of it this is, for handing
    /// the font to something else that draws text.
    pub fn shared(&self) -> (Arc<Vec<u8>>, u32) {
        (self.data.clone(), self.index)
    }

    fn face(&self) -> ttf_parser::Face<'_> {
        ttf_parser::Face::parse(&self.data, self.index).expect("checked when made")
    }

    /// Whether the font has `ch`.
    pub fn has(&self, ch: char) -> bool {
        covers(&self.face(), ch)
    }

    /// Glyph `id` as the font draws it.
    pub fn glyph(&self, id: u16) -> TextGlyph {
        let face = self.face();
        let id = ttf_parser::GlyphId(id);
        let unit = 1.0 / face.units_per_em() as f32;
        let mut b = Builder { unit, cmds: vec![] };
        let bounds = face
            .outline_glyph(id, &mut b)
            .map(|r| {
                [
                    r.x_min as f32 * unit,
                    -(r.y_max as f32) * unit,
                    r.x_max as f32 * unit,
                    -(r.y_min as f32) * unit,
                ]
            })
            .unwrap_or_default();
        let advance = face.glyph_hor_advance(id).unwrap_or(0) as f32 * unit;
        TextGlyph {
            outline: b.cmds,
            advance,
            bounds,
        }
    }
}

/// Whether a face has outlines to draw (and not only pictures, as colour emoji
/// fonts do).
fn outlined(face: &ttf_parser::Face<'_>) -> bool {
    let t = face.tables();
    t.glyf.is_some() || t.cff.is_some() || t.cff2.is_some()
}

fn covers(face: &ttf_parser::Face<'_>, ch: char) -> bool {
    face.glyph_index(ch).is_some_and(|g| g.0 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(set: &SetText) -> String {
        let mut pieces: Vec<(f32, String)> = set
            .pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Times { bytes, x } => Some((*x, String::from_utf8_lossy(bytes).into())),
                _ => None,
            })
            .collect();
        pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
        pieces.into_iter().map(|p| p.1).collect()
    }

    #[test]
    fn text_is_set_in_the_order_it_is_read_on_the_page() {
        // Latin is all Times, left to right.
        let set = set_text("Op. 5", &[], true);
        assert_eq!(times(&set), "Op. 5");
        assert!((set.width - crate::pdf::times_width(b"Op. 5")).abs() < 1e-6);
        // A line that starts in Hebrew runs right to left: its Latin comes first
        // on the page, then the space, then the Hebrew from its last letter (each a
        // `?` here, with no font that has it).
        let set = set_text("\u{05D0}\u{05D1} xy", &[], true);
        assert_eq!(times(&set), "xy ??");
        // Without Times, what no font has is left out, with room for it.
        let set = set_text("\u{05D0}", &[], false);
        assert!(set.pieces.is_empty());
        assert!(set.width > 0.0);
    }

    #[test]
    fn each_character_comes_from_the_first_font_that_has_it() {
        let bravura = TextFont::new(include_bytes!("../assets/Bravura.otf").to_vec(), 0).unwrap();
        let set = set_text("a\u{E050}b", std::slice::from_ref(&bravura), true);
        let glyphs: Vec<(u16, &str)> = set
            .pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Glyph { id, text, font, .. } => {
                    assert_eq!(*font, 0);
                    Some((*id, text.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(glyphs.len(), 1);
        assert_ne!(glyphs[0].0, 0);
        assert_eq!(glyphs[0].1, "\u{E050}");
        assert_eq!(times(&set), "ab");
        // Without Times, Latin comes from the fonts too, if they have it (Bravura
        // has no letters, so they are left out).
        let set = set_text("a\u{E050}", &[bravura], false);
        assert_eq!(set.pieces.len(), 1);
    }
}
