//! Pitch names without an octave (F♯, B♭) and spelled intervals between them.
//!
//! Chords and keys are named from the score's own spelling: a chord of C, E and G♯ is
//! C augmented, while C, E and A♭ is A♭ augmented over C. Pitch classes alone cannot
//! tell those apart.

use std::fmt;

use playford_core::{SpelledPitch, Step};
use serde::{Serialize, Serializer};

/// A step and an alteration: a pitch with no octave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PitchName {
    pub step: Step,
    /// Semitones: -1 flat, 1 sharp and so on.
    pub alter: i8,
}

/// Positions on the line of fifths of the natural steps, C to B.
const FIFTHS: [i32; 7] = [0, 2, 4, -1, 1, 3, 5];
/// Steps in line-of-fifths order, F to B.
const BY_FIFTHS: [Step; 7] = [
    Step::F,
    Step::C,
    Step::G,
    Step::D,
    Step::A,
    Step::E,
    Step::B,
];

impl PitchName {
    pub const fn new(step: Step, alter: i8) -> Self {
        PitchName { step, alter }
    }

    pub fn of(p: SpelledPitch) -> Self {
        PitchName::new(p.step, p.alter)
    }

    /// 0 (C) to 11 (B).
    pub fn pitch_class(self) -> u8 {
        (self.step.semitones() + self.alter as i32).rem_euclid(12) as u8
    }

    /// Position on the line of fifths: C is 0, G 1, F -1, F♯ 6, B♭ -2.
    pub fn fifths(self) -> i32 {
        FIFTHS[self.step.index() as usize] + 7 * self.alter as i32
    }

    /// The name at a position on the line of fifths.
    pub fn from_fifths(fifths: i32) -> Self {
        let i = fifths + 1;
        PitchName::new(
            BY_FIFTHS[i.rem_euclid(7) as usize],
            i.div_euclid(7).clamp(-9, 9) as i8,
        )
    }

    /// The name an interval above this one.
    pub fn up(self, interval: Interval) -> Self {
        let step = Step::ALL[((self.step.index() + interval.steps as i32) % 7) as usize];
        let target = self.pitch_class() as i32 + interval.semitones as i32;
        let alter = (target - step.semitones() + 6).rem_euclid(12) - 6;
        PitchName::new(step, alter as i8)
    }

    /// Text with ♯ and ♭ signs.
    pub fn to_unicode(self) -> String {
        let mut s = self.step.letter().to_string();
        let sign = if self.alter < 0 { "♭" } else { "♯" };
        for _ in 0..self.alter.unsigned_abs() {
            s.push_str(sign);
        }
        s
    }
}

/// ASCII: "F#", "Bb", "Ebb", "F##".
impl fmt::Display for PitchName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.alter < 0 { 'b' } else { '#' };
        write!(f, "{}", self.step.letter())?;
        for _ in 0..self.alter.unsigned_abs() {
            write!(f, "{sign}")?;
        }
        Ok(())
    }
}

impl Serialize for PitchName {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// A simple interval as letter steps and semitones: a major third is 2 steps and 4
/// semitones, a diminished fourth 3 steps and 4 semitones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Interval {
    /// 0 (unison) to 6 (seventh).
    pub steps: u8,
    /// 0 to 11.
    pub semitones: u8,
}

/// Semitones of the major or perfect interval of each number, unison to seventh.
const NATURAL: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];

impl Interval {
    pub const fn new(steps: u8, semitones: u8) -> Self {
        Interval { steps, semitones }
    }

    /// The interval up from one name to another, within an octave.
    pub fn between(from: PitchName, to: PitchName) -> Self {
        Interval {
            steps: (to.step.index() - from.step.index()).rem_euclid(7) as u8,
            semitones: (to.pitch_class() as i32 - from.pitch_class() as i32).rem_euclid(12) as u8,
        }
    }
}

/// A melodic or harmonic interval between two pitches, with its octaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Distance {
    /// Letter steps up (negative going down).
    pub steps: i32,
    /// Semitones up (negative going down).
    pub semitones: i32,
}

impl Distance {
    pub fn between(from: SpelledPitch, to: SpelledPitch) -> Self {
        Distance {
            steps: to.diatonic_index() - from.diatonic_index(),
            semitones: to.midi() - from.midi(),
        }
    }

    /// How far the interval is from major or perfect: 0 for major or perfect, -1 for
    /// minor (or diminished, for unisons, fourths, fifths and octaves), 1 for augmented.
    fn deviation(self) -> (i32, bool) {
        let (steps, semis) = if self.steps < 0 || (self.steps == 0 && self.semitones < 0) {
            (-self.steps, -self.semitones)
        } else {
            (self.steps, self.semitones)
        };
        let simple = (steps % 7) as usize;
        let natural = NATURAL[simple] + 12 * (steps / 7);
        (semis - natural, matches!(simple, 0 | 3 | 4))
    }

    pub fn is_augmented(self) -> bool {
        self.deviation().0 >= 1
    }

    /// "augmented second", "minor third", "perfect fifth", "major tenth".
    pub fn name(self) -> String {
        let (dev, perfect) = self.deviation();
        let quality = match (perfect, dev) {
            (_, 1) => "augmented",
            (_, d) if d >= 2 => "doubly augmented",
            (true, 0) => "perfect",
            (true, -1) | (false, -2) => "diminished",
            (false, 0) => "major",
            (false, -1) => "minor",
            _ => "doubly diminished",
        };
        let number = self.steps.unsigned_abs() as usize;
        const NAMES: [&str; 15] = [
            "unison",
            "second",
            "third",
            "fourth",
            "fifth",
            "sixth",
            "seventh",
            "octave",
            "ninth",
            "tenth",
            "eleventh",
            "twelfth",
            "thirteenth",
            "fourteenth",
            "double octave",
        ];
        let size = NAMES
            .get(number)
            .map_or_else(|| format!("{}th", number + 1), |s| s.to_string());
        format!("{quality} {size}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> PitchName {
        PitchName::of(format!("{s}4").parse().unwrap())
    }

    #[test]
    fn names_round_trip_through_the_line_of_fifths() {
        for f in -15..=15 {
            assert_eq!(PitchName::from_fifths(f).fifths(), f, "{f}");
        }
        assert_eq!(n("F#").fifths(), 6);
        assert_eq!(n("Bb").fifths(), -2);
        assert_eq!(n("Bb").to_string(), "Bb");
        assert_eq!(n("F##").to_unicode(), "F♯♯");
    }

    #[test]
    fn intervals_keep_their_spelling() {
        assert_eq!(n("C").up(Interval::new(2, 4)), n("E"));
        assert_eq!(n("Db").up(Interval::new(4, 7)), n("Ab"));
        assert_eq!(n("B").up(Interval::new(2, 4)), n("D#"));
        assert_eq!(n("G#").up(Interval::new(6, 9)), n("F"));
        assert_eq!(Interval::between(n("E"), n("C")), Interval::new(5, 8));
    }

    #[test]
    fn distances_are_named() {
        let d = |a: &str, b: &str| Distance::between(a.parse().unwrap(), b.parse().unwrap());
        assert_eq!(d("F4", "G#4").name(), "augmented second");
        assert!(d("F4", "G#4").is_augmented());
        assert_eq!(d("G#4", "F4").name(), "augmented second");
        assert_eq!(d("C4", "E5").name(), "major tenth");
        assert_eq!(d("B3", "F4").name(), "diminished fifth");
        assert!(!d("B3", "F4").is_augmented());
        assert_eq!(d("F4", "B4").name(), "augmented fourth");
        assert_eq!(d("E4", "E4").name(), "perfect unison");
        assert_eq!(d("C4", "C5").name(), "perfect octave");
    }
}
