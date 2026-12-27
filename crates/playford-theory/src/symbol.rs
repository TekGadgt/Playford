//! Reading chord symbols: "F#m7/A" is F sharp minor seventh over A.
//!
//! A symbol is a root (a letter and up to two sharps or flats), a quality suffix, and
//! optionally `/` and a bass note. The suffixes are those [`Quality::suffix`] writes,
//! plus common spellings of them ("M7", "Δ7", "-7", "°", "ø7", "+", "sus").

use std::fmt;

use playford_core::Step;

use crate::chord::Quality;
use crate::name::PitchName;

/// A chord symbol, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChordSymbol {
    pub root: PitchName,
    pub quality: Quality,
    /// The bass note, when it is not the root.
    pub bass: Option<PitchName>,
}

/// Other spellings of the suffixes, and what they mean.
const ALIASES: &[(&str, Quality)] = &[
    ("M", Quality::Major),
    ("maj", Quality::Major),
    ("min", Quality::Minor),
    ("-", Quality::Minor),
    ("°", Quality::Diminished),
    ("o", Quality::Diminished),
    ("+", Quality::Augmented),
    ("sus", Quality::Sus4),
    ("M6", Quality::Major6),
    ("-6", Quality::Minor6),
    ("min6", Quality::Minor6),
    ("M7", Quality::Major7),
    ("ma7", Quality::Major7),
    ("Δ", Quality::Major7),
    ("Δ7", Quality::Major7),
    ("-7", Quality::Minor7),
    ("min7", Quality::Minor7),
    ("ø", Quality::HalfDiminished7),
    ("ø7", Quality::HalfDiminished7),
    ("m7(b5)", Quality::HalfDiminished7),
    ("-7b5", Quality::HalfDiminished7),
    ("°7", Quality::Diminished7),
    ("o7", Quality::Diminished7),
    ("mM7", Quality::MinorMajor7),
    ("mmaj7", Quality::MinorMajor7),
    ("-Δ7", Quality::MinorMajor7),
    ("7sus", Quality::Dominant7Sus4),
    ("(add9)", Quality::Add9),
    ("add2", Quality::Add9),
    ("M9", Quality::Major9),
    ("Δ9", Quality::Major9),
    ("-9", Quality::Minor9),
    ("min9", Quality::Minor9),
];

/// A note name at the start of `s`: a letter and up to two sharps or flats. Returns
/// the name and the rest of `s`.
fn note_name(s: &str) -> Option<(PitchName, &str)> {
    let mut chars = s.char_indices();
    let (_, letter) = chars.next()?;
    let step = Step::ALL.into_iter().find(|st| st.letter() == letter)?;
    let mut alter: i8 = 0;
    let mut rest = &s[letter.len_utf8()..];
    for (i, c) in chars {
        let a = match c {
            '#' | '♯' => 1,
            'b' | '♭' => -1,
            _ => break,
        };
        if alter.signum() == -a || alter.abs() == 2 {
            break;
        }
        alter += a;
        rest = &s[i + c.len_utf8()..];
    }
    Some((PitchName { step, alter }, rest))
}

impl ChordSymbol {
    /// Reads a symbol, or `None` if it is not one this module knows.
    pub fn parse(s: &str) -> Option<ChordSymbol> {
        let (root, rest) = note_name(s)?;
        // A bass after the last slash, if what follows it is a note name and nothing else.
        let (suffix, bass) = match rest.rfind('/') {
            Some(i) => match note_name(&rest[i + 1..]) {
                Some((b, "")) => (&rest[..i], Some(b)),
                _ => (rest, None),
            },
            None => (rest, None),
        };
        let quality = Quality::ALL
            .into_iter()
            .find(|q| q.suffix() == suffix)
            .or_else(|| ALIASES.iter().find(|(a, _)| *a == suffix).map(|(_, q)| *q))?;
        Some(ChordSymbol {
            root,
            quality,
            bass: bass.filter(|b| *b != root),
        })
    }

    /// The chord's tones, root first in stacking order, each with whether it is
    /// essential. A bass that is not a chord tone is not included.
    pub fn tones(&self) -> Vec<(PitchName, bool)> {
        self.quality
            .intervals()
            .into_iter()
            .map(|(i, required)| (self.root.up(i), required))
            .collect()
    }
}

impl fmt::Display for ChordSymbol {
    /// The symbol as Playford writes it: "F#m7/A".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.root, self.quality.suffix())?;
        if let Some(b) = self.bass {
            write!(f, "/{b}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> String {
        ChordSymbol::parse(s).map_or("-".into(), |c| c.to_string())
    }

    #[test]
    fn symbols_are_read() {
        assert_eq!(read("C"), "C");
        assert_eq!(read("F#m7/A"), "F#m7/A");
        assert_eq!(read("Bbmaj7"), "Bbmaj7");
        assert_eq!(read("BbΔ7"), "Bbmaj7");
        assert_eq!(read("Ebb"), "Ebb");
        assert_eq!(read("Cm(maj7)"), "Cm(maj7)");
        assert_eq!(read("Bø7"), "Bm7b5");
        assert_eq!(read("G7/B"), "G7/B");
        assert_eq!(read("C/C"), "C");
        assert_eq!(read("Csus"), "Csus4");
        assert_eq!(read("C7#9"), "-");
        assert_eq!(read("H7"), "-");
        assert_eq!(read("C/H"), "-");
    }

    #[test]
    fn tones_follow_the_quality() {
        let names: Vec<String> = ChordSymbol::parse("D7/F#")
            .unwrap()
            .tones()
            .iter()
            .map(|(n, _)| n.to_string())
            .collect();
        assert_eq!(names, ["D", "F#", "A", "C"]);
    }
}
