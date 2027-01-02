//! Small musical value types: note values, meters, keys, clefs, transpositions.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::fraction::Fraction;
use crate::pitch::{SpelledPitch, Step};

/// The undotted written value of a note or rest.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BaseValue {
    Breve,
    Whole,
    Half,
    Quarter,
    Eighth,
    #[serde(rename = "16th")]
    Sixteenth,
    #[serde(rename = "32nd")]
    ThirtySecond,
    #[serde(rename = "64th")]
    SixtyFourth,
    #[serde(rename = "128th")]
    OneHundredTwentyEighth,
}

impl BaseValue {
    /// From longest to shortest.
    pub const ALL: [BaseValue; 9] = [
        BaseValue::Breve,
        BaseValue::Whole,
        BaseValue::Half,
        BaseValue::Quarter,
        BaseValue::Eighth,
        BaseValue::Sixteenth,
        BaseValue::ThirtySecond,
        BaseValue::SixtyFourth,
        BaseValue::OneHundredTwentyEighth,
    ];

    /// Length in whole notes.
    pub fn length(self) -> Fraction {
        match self {
            BaseValue::Breve => Fraction::from_int(2),
            BaseValue::Whole => Fraction::ONE,
            BaseValue::Half => Fraction::new(1, 2),
            BaseValue::Quarter => Fraction::new(1, 4),
            BaseValue::Eighth => Fraction::new(1, 8),
            BaseValue::Sixteenth => Fraction::new(1, 16),
            BaseValue::ThirtySecond => Fraction::new(1, 32),
            BaseValue::SixtyFourth => Fraction::new(1, 64),
            BaseValue::OneHundredTwentyEighth => Fraction::new(1, 128),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BaseValue::Breve => "breve",
            BaseValue::Whole => "whole",
            BaseValue::Half => "half",
            BaseValue::Quarter => "quarter",
            BaseValue::Eighth => "eighth",
            BaseValue::Sixteenth => "16th",
            BaseValue::ThirtySecond => "32nd",
            BaseValue::SixtyFourth => "64th",
            BaseValue::OneHundredTwentyEighth => "128th",
        }
    }
}

pub const MAX_DOTS: u8 = 3;

/// A written note value: base value plus dots. Tuplets scale this (see the model).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct NoteValue {
    pub base: BaseValue,
    /// Number of augmentation dots, 0 to 3.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dots: u8,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

impl NoteValue {
    pub const fn new(base: BaseValue, dots: u8) -> Self {
        NoteValue { base, dots }
    }

    pub const fn plain(base: BaseValue) -> Self {
        NoteValue { base, dots: 0 }
    }

    /// Written length in whole notes, before any tuplet scaling.
    pub fn length(self) -> Fraction {
        // base * (2 - 1/2^dots)
        let b = self.base.length();
        let tail = Fraction::new(1, 1 << self.dots.min(MAX_DOTS));
        b * (Fraction::from_int(2) - tail)
    }

    pub fn check(self) -> Result<(), String> {
        if self.dots > MAX_DOTS {
            return Err(format!(
                "{} dots is too many; at most {MAX_DOTS}",
                self.dots
            ));
        }
        Ok(())
    }

    /// The single note value (with up to [`MAX_DOTS`] dots) whose length is exactly
    /// `len`, if there is one.
    pub fn from_length(len: Fraction) -> Option<NoteValue> {
        for base in BaseValue::ALL {
            for dots in 0..=MAX_DOTS {
                let v = NoteValue { base, dots };
                if v.length() == len {
                    return Some(v);
                }
            }
        }
        None
    }

    pub fn describe(self) -> String {
        let dots = match self.dots {
            0 => "",
            1 => "dotted ",
            2 => "double-dotted ",
            _ => "triple-dotted ",
        };
        format!("{dots}{}", self.base.name())
    }

    /// The value in words, for more than one: "halves", "dotted quarters".
    pub fn describe_plural(self) -> String {
        plural(&self.describe())
    }
}

/// A note value's name for more than one: "half" becomes "halves", "quarter"
/// "quarters".
pub fn plural(name: &str) -> String {
    match name.strip_suffix("half") {
        Some(rest) => format!("{rest}halves"),
        None => format!("{name}s"),
    }
}

/// A time signature. Only simple numerator/denominator meters for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct TimeSignature {
    pub numerator: u8,
    /// A power of two: 1, 2, 4, 8, 16, 32 or 64.
    pub denominator: u8,
}

impl TimeSignature {
    pub const fn new(numerator: u8, denominator: u8) -> Self {
        TimeSignature {
            numerator,
            denominator,
        }
    }

    /// Length of a full bar in whole notes.
    pub fn bar_length(self) -> Fraction {
        Fraction::new(self.numerator as i64, self.denominator as i64)
    }

    /// Compound meters (6/8, 9/8, 12/16, …) count dotted beats.
    pub fn is_compound(self) -> bool {
        self.numerator > 3 && self.numerator.is_multiple_of(3)
    }

    /// Length of one counted beat.
    pub fn beat_length(self) -> Fraction {
        let unit = Fraction::new(1, self.denominator as i64);
        if self.is_compound() {
            unit * Fraction::from_int(3)
        } else {
            unit
        }
    }

    pub fn check(self) -> Result<(), String> {
        if self.numerator == 0 {
            return Err("time signature numerator must be at least 1".into());
        }
        if !matches!(self.denominator, 1 | 2 | 4 | 8 | 16 | 32 | 64) {
            return Err(format!(
                "time signature denominator {} is not a power of two from 1 to 64",
                self.denominator
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Major,
    Minor,
}

/// Highest metronome mark, in beats per minute.
pub const MAX_PER_MINUTE: u16 = 1000;

/// A tempo mark: a metronome mark (`beat` = `per_minute`) with optional text such as
/// "Allegro".
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Tempo {
    /// The beat the metronome mark counts, such as a quarter or a dotted quarter.
    pub beat: NoteValue,
    /// Beats per minute, 1 to 1000.
    pub per_minute: u16,
    /// Text shown with the mark, such as "Allegro" or "Slowly".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Tempo {
    /// The tempo of a score with no tempo mark: quarter = 120.
    pub const DEFAULT: Tempo = Tempo {
        beat: NoteValue::plain(BaseValue::Quarter),
        per_minute: 120,
        text: None,
    };

    pub fn new(beat: NoteValue, per_minute: u16) -> Self {
        Tempo {
            beat,
            per_minute,
            text: None,
        }
    }

    pub fn check(&self) -> Result<(), String> {
        if !(1..=MAX_PER_MINUTE).contains(&self.per_minute) {
            return Err(format!(
                "a tempo of {} a minute is out of range 1 to {MAX_PER_MINUTE}",
                self.per_minute
            ));
        }
        self.beat.check()?;
        if let Some(t) = &self.text {
            if t.trim().is_empty() {
                return Err("a tempo's text cannot be empty".into());
            }
            if let Some(problem) = crate::model::text_problem("tempo text", t) {
                return Err(problem);
            }
        }
        Ok(())
    }

    /// Whole notes per minute.
    pub fn whole_notes_per_minute(&self) -> crate::Fraction {
        self.beat.length() * crate::Fraction::from_int(i64::from(self.per_minute))
    }
}

/// A key signature as a count of sharps (positive) or flats (negative).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct KeySignature {
    /// -7 (seven flats) to 7 (seven sharps).
    pub fifths: i8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
}

impl KeySignature {
    pub const fn new(fifths: i8, mode: Option<Mode>) -> Self {
        KeySignature { fifths, mode }
    }

    pub fn check(self) -> Result<(), String> {
        if !(-7..=7).contains(&self.fifths) {
            return Err(format!(
                "key signature with {} fifths is out of range -7 to 7",
                self.fifths
            ));
        }
        Ok(())
    }
}

/// The paper a score is laid out on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    /// US Letter, 8.5 by 11 inches: the default.
    #[default]
    Letter,
    /// ISO A4, 210 by 297 mm.
    A4,
}

impl Paper {
    pub const ALL: [Paper; 2] = [Paper::Letter, Paper::A4];

    /// As PTF and the JSON commands write it: `letter` or `a4`.
    pub fn as_str(self) -> &'static str {
        match self {
            Paper::Letter => "letter",
            Paper::A4 => "a4",
        }
    }

    /// As it is said and shown: `Letter` or `A4`.
    pub fn name(self) -> &'static str {
        match self {
            Paper::Letter => "Letter",
            Paper::A4 => "A4",
        }
    }

    /// The paper written `s` (`letter` or `a4`, any case).
    pub fn parse(s: &str) -> Option<Paper> {
        Paper::ALL
            .into_iter()
            .find(|p| p.as_str().eq_ignore_ascii_case(s))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Clef {
    Treble,
    Bass,
    Alto,
    Tenor,
    /// Treble clef sounding an octave lower (tenor voice, guitar).
    Treble8vb,
    Percussion,
}

/// How a part's written pitch relates to concert pitch:
/// written = concert + this interval.
/// A B♭ clarinet is `{ diatonic: 1, chromatic: 2 }` (written a major second higher).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Transposition {
    /// Change in staff steps.
    pub diatonic: i8,
    /// Change in semitones.
    pub chromatic: i8,
}

impl Transposition {
    /// The written pitch of a concert pitch in a part with this transposition.
    pub fn written(self, p: SpelledPitch) -> SpelledPitch {
        if self == Transposition::default() {
            return p;
        }
        let diatonic = p.diatonic_index() + self.diatonic as i32;
        let step = Step::ALL[diatonic.rem_euclid(7) as usize];
        let octave = diatonic.div_euclid(7);
        let natural = (octave + 1) * 12 + step.semitones();
        let alter = p.midi() + self.chromatic as i32 - natural;
        SpelledPitch {
            step,
            alter: alter.clamp(i8::MIN as i32, i8::MAX as i32) as i8,
            octave: octave.clamp(i8::MIN as i32, i8::MAX as i32) as i8,
        }
    }

    /// The written key of a concert key. Each semitone moves seven fifths and each
    /// staff step twelve back, so an interval of `d` steps and `c` semitones moves
    /// `7c - 12d` fifths (a major second, 1 and 2, is two sharps). Keys beyond seven
    /// sharps or flats come out as they are (at most 14 either way).
    pub fn written_key(self, k: KeySignature) -> KeySignature {
        let shift = 7 * self.chromatic as i32 - 12 * self.diatonic as i32;
        KeySignature {
            fifths: (k.fifths as i32 + shift).clamp(-14, 14) as i8,
            mode: k.mode,
        }
    }

    /// Whether this is an interval a part could be written at: up to three octaves
    /// either way, no more than doubly augmented or diminished, and going one way.
    pub fn check(self) -> Result<(), String> {
        let (d, c) = (i32::from(self.diatonic), i32::from(self.chromatic));
        if d.abs() > 21 {
            return Err("a transposition is at most three octaves".into());
        }
        let (steps, semis) = if d < 0 || (d == 0 && c < 0) {
            (-d, -c)
        } else {
            (d, c)
        };
        let deviation = semis - natural_semitones(steps);
        if deviation.abs() > 2 || (semis < 0) {
            return Err(format!(
                "{d} staff steps and {c} semitones is not an interval a part is written at"
            ));
        }
        Ok(())
    }

    /// How a part with this transposition is written, in words: "concert pitch",
    /// "written a major second higher".
    pub fn words(self) -> String {
        if self == Transposition::default() {
            return "concert pitch".into();
        }
        let (d, c) = (i32::from(self.diatonic), i32::from(self.chromatic));
        let up = d > 0 || (d == 0 && c > 0);
        let way = if up { "higher" } else { "lower" };
        format!("written a {} {way}", interval_words(d, c))
    }
}

/// Semitones of the major or perfect interval of `steps` staff steps up.
fn natural_semitones(steps: i32) -> i32 {
    const NATURAL: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
    NATURAL[(steps % 7) as usize] + 12 * (steps / 7)
}

/// An interval of `steps` staff steps and `semitones` semitones, either way, by
/// name: "augmented second", "minor third", "perfect fifth", "major tenth".
pub fn interval_words(steps: i32, semitones: i32) -> String {
    let (steps, semis) = if steps < 0 || (steps == 0 && semitones < 0) {
        (-steps, -semitones)
    } else {
        (steps, semitones)
    };
    let deviation = semis - natural_semitones(steps);
    let perfect = matches!(steps % 7, 0 | 3 | 4);
    let quality = match (perfect, deviation) {
        (_, 1) => "augmented",
        (_, d) if d >= 2 => "doubly augmented",
        (true, 0) => "perfect",
        (true, -1) | (false, -2) => "diminished",
        (false, 0) => "major",
        (false, -1) => "minor",
        _ => "doubly diminished",
    };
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
        .get(steps as usize)
        .map_or_else(|| format!("{}th", steps + 1), |s| s.to_string());
    format!("{quality} {size}")
}

/// What length a measure must have (DESIGN §3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MeasureKind {
    /// Exactly the length of the current time signature.
    Regular,
    /// A pickup (anacrusis). Only allowed as the first measure; shorter than a full bar.
    Pickup { length: Fraction },
    /// A deliberately irregular bar of the given length.
    Irregular { length: Fraction },
    /// A cadenza or free-time bar of the given length; beats are not counted metrically.
    Free { length: Fraction },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_named_in_the_plural() {
        assert_eq!(plural("half"), "halves");
        assert_eq!(plural("dotted half"), "dotted halves");
        assert_eq!(plural("quarter"), "quarters");
        assert_eq!(plural("sixteenth"), "sixteenths");
    }

    #[test]
    fn dotted_lengths() {
        let q = NoteValue::plain(BaseValue::Quarter);
        assert_eq!(q.length(), Fraction::new(1, 4));
        assert_eq!(
            NoteValue::new(BaseValue::Quarter, 1).length(),
            Fraction::new(3, 8)
        );
        assert_eq!(
            NoteValue::new(BaseValue::Half, 2).length(),
            Fraction::new(7, 8)
        );
        assert_eq!(
            NoteValue::from_length(Fraction::new(3, 4)),
            Some(NoteValue::new(BaseValue::Half, 1))
        );
        assert_eq!(NoteValue::from_length(Fraction::new(5, 8)), None);
    }

    #[test]
    fn meters() {
        let six_eight = TimeSignature::new(6, 8);
        assert!(six_eight.is_compound());
        assert_eq!(six_eight.beat_length(), Fraction::new(3, 8));
        assert_eq!(TimeSignature::new(3, 4).beat_length(), Fraction::new(1, 4));
        assert!(TimeSignature::new(4, 3).check().is_err());
    }

    #[test]
    fn note_value_json() {
        let v: NoteValue = serde_json::from_str(r#"{"base":"16th","dots":1}"#).unwrap();
        assert_eq!(v, NoteValue::new(BaseValue::Sixteenth, 1));
        let q: NoteValue = serde_json::from_str(r#"{"base":"quarter"}"#).unwrap();
        assert_eq!(q.dots, 0);
    }
}
