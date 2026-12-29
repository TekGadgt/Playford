//! Fonts already on the computer.

use std::collections::BTreeSet;

use playford_render::TextFont;

/// Fonts on this computer that between them have as many of `chars` as they can.
/// A regular face of a font like Times is taken first, so text it can show matches
/// the rest; then, each time, the regular upright face with the most of what is
/// still missing, serif faces before others.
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
        // Not the system's own hidden fonts (their names start with a dot on
        // macOS), nor a last resort, which claims every character to draw a box
        // for it.
        .filter(|f| {
            !f.families.iter().any(|(n, _)| {
                n.starts_with('.') || n.to_lowercase().replace(' ', "").contains("lastresort")
            })
        })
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
                    left.iter()
                        .filter(|c| face.glyph_index(**c).is_some_and(|g| g.0 != 0))
                        .count()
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

/// Whether a face has outlines to draw (and not only pictures, as colour emoji
/// fonts do).
fn outlined(face: &ttf_parser::Face<'_>) -> bool {
    let t = face.tables();
    t.glyf.is_some() || t.cff.is_some() || t.cff2.is_some()
}

/// Whether a family is Times or made to match it.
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
fn serif(family: &str) -> bool {
    let f = family.to_lowercase();
    !f.contains("sans")
        && [
            "serif", "times", "mincho", "song", "ming", "myeongjo", "batang",
        ]
        .iter()
        .any(|w| f.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_are_told_apart_by_name() {
        assert!(times("Times New Roman") && times("Liberation Serif") && times("Tinos"));
        assert!(!times("Georgia"));
        assert!(serif("Noto Serif CJK JP") && serif("Hiragino Mincho ProN"));
        assert!(!serif("Microsoft Sans Serif") && !serif("Helvetica"));
        // Nothing to look for, nothing looked at.
        assert!(for_chars(&BTreeSet::new()).is_empty());
    }
}
