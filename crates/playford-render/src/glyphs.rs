//! The SMuFL glyphs Playford draws, in the score and on the app's tool buttons:
//! their names (which key the font's metadata) and code points.

use playford_core::{BaseValue, Clef};

macro_rules! glyphs {
    ($($konst:ident = $name:literal, $cp:literal;)*) => {
        $(#[allow(dead_code)] pub const $konst: char = $cp;)*
        /// Every glyph used, by SMuFL name.
        pub const ALL: &[(&str, char)] = &[$(($name, $cp)),*];
    };
}

glyphs! {
    BRACE = "brace", '\u{E000}';
    G_CLEF = "gClef", '\u{E050}';
    G_CLEF_8VB = "gClef8vb", '\u{E052}';
    C_CLEF = "cClef", '\u{E05C}';
    F_CLEF = "fClef", '\u{E062}';
    PERCUSSION_CLEF = "unpitchedPercussionClef1", '\u{E069}';
    G_CLEF_CHANGE = "gClefChange", '\u{E07A}';
    C_CLEF_CHANGE = "cClefChange", '\u{E07B}';
    F_CLEF_CHANGE = "fClefChange", '\u{E07C}';
    TIME_0 = "timeSig0", '\u{E080}';
    TIME_1 = "timeSig1", '\u{E081}';
    TIME_2 = "timeSig2", '\u{E082}';
    TIME_3 = "timeSig3", '\u{E083}';
    TIME_4 = "timeSig4", '\u{E084}';
    TIME_5 = "timeSig5", '\u{E085}';
    TIME_6 = "timeSig6", '\u{E086}';
    TIME_7 = "timeSig7", '\u{E087}';
    TIME_8 = "timeSig8", '\u{E088}';
    TIME_9 = "timeSig9", '\u{E089}';
    NOTEHEAD_DOUBLE_WHOLE = "noteheadDoubleWhole", '\u{E0A0}';
    NOTEHEAD_WHOLE = "noteheadWhole", '\u{E0A2}';
    NOTEHEAD_HALF = "noteheadHalf", '\u{E0A3}';
    NOTEHEAD_BLACK = "noteheadBlack", '\u{E0A4}';
    NOTE_DOUBLE_WHOLE = "noteDoubleWhole", '\u{E1D0}';
    MET_WHOLE = "noteWhole", '\u{E1D2}';
    MET_HALF = "noteHalfUp", '\u{E1D3}';
    MET_QUARTER = "noteQuarterUp", '\u{E1D5}';
    MET_8TH = "note8thUp", '\u{E1D7}';
    MET_16TH = "note16thUp", '\u{E1D9}';
    NOTE_32ND = "note32ndUp", '\u{E1DB}';
    NOTE_64TH = "note64thUp", '\u{E1DD}';
    DOT = "augmentationDot", '\u{E1E7}';
    TEXT_TIE = "textTie", '\u{E1FD}';
    FLAG_8_UP = "flag8thUp", '\u{E240}';
    FLAG_8_DOWN = "flag8thDown", '\u{E241}';
    FLAG_16_UP = "flag16thUp", '\u{E242}';
    FLAG_16_DOWN = "flag16thDown", '\u{E243}';
    FLAG_32_UP = "flag32ndUp", '\u{E244}';
    FLAG_32_DOWN = "flag32ndDown", '\u{E245}';
    FLAG_64_UP = "flag64thUp", '\u{E246}';
    FLAG_64_DOWN = "flag64thDown", '\u{E247}';
    FLAG_128_UP = "flag128thUp", '\u{E248}';
    FLAG_128_DOWN = "flag128thDown", '\u{E249}';
    FLAT = "accidentalFlat", '\u{E260}';
    NATURAL = "accidentalNatural", '\u{E261}';
    SHARP = "accidentalSharp", '\u{E262}';
    DOUBLE_SHARP = "accidentalDoubleSharp", '\u{E263}';
    DOUBLE_FLAT = "accidentalDoubleFlat", '\u{E264}';
    REST_DOUBLE_WHOLE = "restDoubleWhole", '\u{E4E2}';
    REST_WHOLE = "restWhole", '\u{E4E3}';
    REST_HALF = "restHalf", '\u{E4E4}';
    REST_QUARTER = "restQuarter", '\u{E4E5}';
    REST_8 = "rest8th", '\u{E4E6}';
    REST_16 = "rest16th", '\u{E4E7}';
    REST_32 = "rest32nd", '\u{E4E8}';
    REST_64 = "rest64th", '\u{E4E9}';
    REST_128 = "rest128th", '\u{E4EA}';
    TUPLET_0 = "tuplet0", '\u{E880}';
    TUPLET_1 = "tuplet1", '\u{E881}';
    TUPLET_2 = "tuplet2", '\u{E882}';
    TUPLET_3 = "tuplet3", '\u{E883}';
    TUPLET_4 = "tuplet4", '\u{E884}';
    TUPLET_5 = "tuplet5", '\u{E885}';
    TUPLET_6 = "tuplet6", '\u{E886}';
    TUPLET_7 = "tuplet7", '\u{E887}';
    TUPLET_8 = "tuplet8", '\u{E888}';
    TUPLET_9 = "tuplet9", '\u{E889}';
    CSYM_FLAT = "csymAccidentalFlat", '\u{ED60}';
    CSYM_NATURAL = "csymAccidentalNatural", '\u{ED61}';
    CSYM_SHARP = "csymAccidentalSharp", '\u{ED62}';
    CSYM_DOUBLE_SHARP = "csymAccidentalDoubleSharp", '\u{ED63}';
    CSYM_DOUBLE_FLAT = "csymAccidentalDoubleFlat", '\u{ED64}';
    ARROW_UP = "arrowBlackUp", '\u{EB60}';
    ARROW_RIGHT = "arrowBlackRight", '\u{EB62}';
    ARROW_DOWN = "arrowBlackDown", '\u{EB64}';
    ARROW_LEFT = "arrowBlackLeft", '\u{EB66}';
}

/// A note value as a single note with its stem and flags, for a tool button.
pub fn note(base: BaseValue) -> char {
    match base {
        BaseValue::Breve => NOTE_DOUBLE_WHOLE,
        BaseValue::Whole => MET_WHOLE,
        BaseValue::Half => MET_HALF,
        BaseValue::Quarter => MET_QUARTER,
        BaseValue::Eighth => MET_8TH,
        BaseValue::Sixteenth => MET_16TH,
        BaseValue::ThirtySecond => NOTE_32ND,
        _ => NOTE_64TH,
    }
}

pub fn notehead(base: BaseValue) -> char {
    match base {
        BaseValue::Breve => NOTEHEAD_DOUBLE_WHOLE,
        BaseValue::Whole => NOTEHEAD_WHOLE,
        BaseValue::Half => NOTEHEAD_HALF,
        _ => NOTEHEAD_BLACK,
    }
}

pub fn rest(base: BaseValue) -> char {
    match base {
        BaseValue::Breve => REST_DOUBLE_WHOLE,
        BaseValue::Whole => REST_WHOLE,
        BaseValue::Half => REST_HALF,
        BaseValue::Quarter => REST_QUARTER,
        BaseValue::Eighth => REST_8,
        BaseValue::Sixteenth => REST_16,
        BaseValue::ThirtySecond => REST_32,
        BaseValue::SixtyFourth => REST_64,
        BaseValue::OneHundredTwentyEighth => REST_128,
    }
}

/// The flag for a note with this many flags, if it has any.
pub fn flag(flags: u8, up: bool) -> Option<char> {
    let (u, d) = match flags {
        0 => return None,
        1 => (FLAG_8_UP, FLAG_8_DOWN),
        2 => (FLAG_16_UP, FLAG_16_DOWN),
        3 => (FLAG_32_UP, FLAG_32_DOWN),
        4 => (FLAG_64_UP, FLAG_64_DOWN),
        _ => (FLAG_128_UP, FLAG_128_DOWN),
    };
    Some(if up { u } else { d })
}

pub fn accidental(alter: i8) -> char {
    match alter {
        i8::MIN..=-2 => DOUBLE_FLAT,
        -1 => FLAT,
        0 => NATURAL,
        1 => SHARP,
        _ => DOUBLE_SHARP,
    }
}

/// A clef's glyph, and the staff position (steps above the middle line) of the line
/// it sits on. `change` gives the smaller glyph used for a clef change.
pub fn clef(c: Clef, change: bool) -> (char, i32) {
    match (c, change) {
        (Clef::Treble, false) => (G_CLEF, -2),
        (Clef::Treble8vb, false) => (G_CLEF_8VB, -2),
        (Clef::Treble | Clef::Treble8vb, true) => (G_CLEF_CHANGE, -2),
        (Clef::Bass, false) => (F_CLEF, 2),
        (Clef::Bass, true) => (F_CLEF_CHANGE, 2),
        (Clef::Alto, false) => (C_CLEF, 0),
        (Clef::Alto, true) => (C_CLEF_CHANGE, 0),
        (Clef::Tenor, false) => (C_CLEF, 2),
        (Clef::Tenor, true) => (C_CLEF_CHANGE, 2),
        (Clef::Percussion, _) => (PERCUSSION_CLEF, 0),
    }
}

pub fn time_digit(d: u32) -> char {
    char::from_u32(TIME_0 as u32 + d.min(9)).unwrap_or(TIME_0)
}

pub fn tuplet_digit(d: u32) -> char {
    char::from_u32(TUPLET_0 as u32 + d.min(9)).unwrap_or(TUPLET_0)
}

/// The metronome-mark note for a beat value.
pub fn metronome(base: BaseValue) -> char {
    match base {
        BaseValue::Breve | BaseValue::Whole => MET_WHOLE,
        BaseValue::Half => MET_HALF,
        BaseValue::Quarter => MET_QUARTER,
        BaseValue::Eighth => MET_8TH,
        _ => MET_16TH,
    }
}

#[cfg(all(test, feature = "bravura"))]
mod tests {
    /// Each code point is the glyph its name says: its box in the font is the box
    /// the font's metadata gives that name.
    #[test]
    fn every_glyph_is_the_one_its_name_says() {
        let font = crate::Font::bravura();
        let meta: serde_json::Value =
            serde_json::from_str(include_str!("../assets/Bravura.json")).unwrap();
        for &(name, ch) in super::ALL {
            let b = font.bounds(ch);
            let m = &meta["glyphBBoxes"][name];
            let ne = (
                m["bBoxNE"][0].as_f64().unwrap(),
                m["bBoxNE"][1].as_f64().unwrap(),
            );
            let sw = (
                m["bBoxSW"][0].as_f64().unwrap(),
                m["bBoxSW"][1].as_f64().unwrap(),
            );
            let near = |a: f32, b: f64| (f64::from(a) - b).abs() < 0.02;
            assert!(
                near(b.x0, sw.0) && near(b.x1, ne.0) && near(-b.y1, sw.1) && near(-b.y0, ne.1),
                "{name} {ch:?}: {b:?} against {ne:?} {sw:?}"
            );
        }
    }
}
