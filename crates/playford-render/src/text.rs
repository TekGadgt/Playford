//! Fonts for text the PDF writer's Times cannot show: anything outside Windows
//! Latin 1, such as Greek, Cyrillic, Chinese, Japanese or Korean.
//!
//! The PDF draws such characters from a font's outlines, as it draws music, so no
//! font is embedded; the words stay searchable and can be copied. Characters are
//! drawn one after another, without shaping, so scripts whose letters join or
//! reorder (Arabic, Hebrew, the Indic scripts) are not yet drawn as they are
//! written.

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
#[derive(Clone, Debug)]
pub(crate) struct TextGlyph {
    pub(crate) outline: Vec<Cmd>,
    pub(crate) advance: f32,
    /// x0, y0, x1, y1, in ems, y down.
    pub(crate) bounds: [f32; 4],
}

impl TextFont {
    /// The characters of `display`'s text that Times cannot show.
    pub fn needed(display: &Display) -> BTreeSet<char> {
        display
            .items
            .iter()
            .filter_map(|i| match &i.shape {
                Shape::Text { text, .. } => Some(text),
                _ => None,
            })
            .flat_map(|t| t.chars())
            .filter(|c| crate::pdf::win_ansi_byte(*c).is_none())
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

    fn face(&self) -> ttf_parser::Face<'_> {
        ttf_parser::Face::parse(&self.data, self.index).expect("checked when made")
    }

    /// Whether the font has `ch`.
    pub fn has(&self, ch: char) -> bool {
        covers(&self.face(), ch)
    }

    /// `ch` as the font draws it, if it has it.
    pub(crate) fn glyph(&self, ch: char) -> Option<TextGlyph> {
        let face = self.face();
        let id = face.glyph_index(ch).filter(|g| g.0 != 0)?;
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
        Some(TextGlyph {
            outline: b.cmds,
            advance,
            bounds,
        })
    }

    /// Fonts on this computer that between them have the characters of `display`'s
    /// text that Times cannot show; none when it has none, without looking. Faces
    /// that are regular, upright and serif come first, and each font taken has the
    /// most of what is still missing.
    #[cfg(feature = "system-fonts")]
    pub fn for_display(display: &Display) -> Vec<TextFont> {
        TextFont::for_chars(&TextFont::needed(display))
    }

    /// Fonts on this computer that between them have `chars`, as
    /// [`TextFont::for_display`] chooses them.
    #[cfg(feature = "system-fonts")]
    pub fn for_chars(chars: &BTreeSet<char>) -> Vec<TextFont> {
        let mut left = chars.clone();
        if left.is_empty() {
            return Vec::new();
        }
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut faces: Vec<&fontdb::FaceInfo> = db
            .faces()
            .filter(|f| f.style == fontdb::Style::Normal)
            .collect();
        let name = |f: &fontdb::FaceInfo| {
            f.families
                .first()
                .map(|(n, _)| n.clone())
                .unwrap_or_default()
        };
        faces.sort_by_key(|f| (f.weight.0.abs_diff(400), !serif(&name(f)), name(f)));
        let mut out = Vec::new();
        while !left.is_empty() {
            // A regular face of a font like Times wins whatever it has, so text
            // it can show matches the rest; then the face with the most.
            let mut best: Option<((bool, usize), fontdb::ID)> = None;
            for f in &faces {
                let n = db
                    .with_face_data(f.id, |data, index| {
                        let Ok(face) = ttf_parser::Face::parse(data, index) else {
                            return 0;
                        };
                        if !outlined(&face) {
                            return 0;
                        }
                        left.iter().filter(|c| covers(&face, **c)).count()
                    })
                    .unwrap_or(0);
                let rank = (f.weight.0.abs_diff(400) <= 50 && times(&name(f)), n);
                if n > 0 && best.is_none_or(|b| rank > b.0) {
                    best = Some((rank, f.id));
                }
            }
            let Some((_, id)) = best else { break };
            let Some(font) = db
                .with_face_data(id, |data, index| TextFont::new(data.to_vec(), index))
                .flatten()
            else {
                break;
            };
            left.retain(|c| !font.has(*c));
            out.push(font);
        }
        out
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

/// Whether a family is Times or made to match it.
#[cfg(feature = "system-fonts")]
fn times(family: &str) -> bool {
    let f = family.to_lowercase();
    [
        "times",
        "liberation serif",
        "tinos",
        "nimbus roman",
        "freeserif",
        "termes",
    ]
    .iter()
    .any(|w| f.contains(w))
}

/// Whether a family looks like a serif one, to sit beside Times.
#[cfg(feature = "system-fonts")]
fn serif(family: &str) -> bool {
    let f = family.to_lowercase();
    !f.contains("sans")
        && [
            "serif", "times", "mincho", "song", "ming", "myeongjo", "batang",
        ]
        .iter()
        .any(|w| f.contains(w))
}
