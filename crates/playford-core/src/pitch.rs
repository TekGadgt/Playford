//! Spelled pitch (DESIGN §3.2).
//!
//! A pitch is a step (A–G), an alteration in semitones and an octave in scientific
//! pitch notation (middle C is C4). It is never stored as a MIDI number; MIDI numbers
//! are computed when needed. In JSON a pitch is a string such as `"C#4"`, `"Bb3"`,
//! `"F##5"` or `"Ebb2"`.
//!
//! Pitches in the score are concert pitch. Written pitch for transposing instruments
//! is derived from the part's transposition.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

impl Step {
    pub const ALL: [Step; 7] = [
        Step::C,
        Step::D,
        Step::E,
        Step::F,
        Step::G,
        Step::A,
        Step::B,
    ];

    /// Semitones above C within the octave.
    pub fn semitones(self) -> i32 {
        match self {
            Step::C => 0,
            Step::D => 2,
            Step::E => 4,
            Step::F => 5,
            Step::G => 7,
            Step::A => 9,
            Step::B => 11,
        }
    }

    /// Index 0 (C) to 6 (B).
    pub fn index(self) -> i32 {
        self as i32
    }

    pub fn letter(self) -> char {
        ['C', 'D', 'E', 'F', 'G', 'A', 'B'][self as usize]
    }

    fn from_letter(c: char) -> Option<Step> {
        Some(match c.to_ascii_uppercase() {
            'C' => Step::C,
            'D' => Step::D,
            'E' => Step::E,
            'F' => Step::F,
            'G' => Step::G,
            'A' => Step::A,
            'B' => Step::B,
            _ => return None,
        })
    }
}

/// Largest supported alteration, in semitones (double sharp / double flat).
/// Microtones will extend this later.
pub const MAX_ALTER: i8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpelledPitch {
    pub step: Step,
    /// Semitones: -2 double flat, -1 flat, 0 natural, 1 sharp, 2 double sharp.
    pub alter: i8,
    /// Scientific octave: middle C is C4.
    pub octave: i8,
}

impl SpelledPitch {
    pub fn new(step: Step, alter: i8, octave: i8) -> Self {
        SpelledPitch {
            step,
            alter,
            octave,
        }
    }

    /// MIDI key number (middle C = 60). May fall outside 0..=127 for unusual
    /// pitches; [`SpelledPitch::check`] rejects those.
    pub fn midi(self) -> i32 {
        (self.octave as i32 + 1) * 12 + self.step.semitones() + self.alter as i32
    }

    /// Diatonic step count from C0, ignoring alteration.
    pub fn diatonic_index(self) -> i32 {
        self.octave as i32 * 7 + self.step.index()
    }

    /// Checks the alteration and that the pitch is in the MIDI range.
    pub fn check(self) -> Result<(), String> {
        if self.alter.unsigned_abs() > MAX_ALTER.unsigned_abs() {
            return Err(format!(
                "{self}: alterations beyond double sharp or flat are not supported"
            ));
        }
        if !(0..=127).contains(&self.midi()) {
            return Err(format!("{self}: outside the playable range C-1 to G9"));
        }
        Ok(())
    }

    /// Text with ♯ and ♭ signs, for descriptions.
    pub fn to_unicode(self) -> String {
        let acc = match self.alter {
            -2 => "𝄫",
            -1 => "♭",
            1 => "♯",
            2 => "𝄪",
            _ => "",
        };
        format!("{}{}{}", self.step.letter(), acc, self.octave)
    }
}

impl fmt::Display for SpelledPitch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let acc = if self.alter >= 0 {
            "#".repeat(self.alter as usize)
        } else {
            "b".repeat(self.alter.unsigned_abs() as usize)
        };
        write!(f, "{}{}{}", self.step.letter(), acc, self.octave)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsePitchError(pub String);

impl fmt::Display for ParsePitchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "not a pitch: {:?} (expected a letter A-G, optional # or b signs, and an octave, e.g. \"C#4\" or \"Bb3\")",
            self.0
        )
    }
}

impl std::error::Error for ParsePitchError {}

impl FromStr for SpelledPitch {
    type Err = ParsePitchError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParsePitchError(s.to_string());
        let mut chars = s.trim().chars().peekable();
        let step = chars.next().and_then(Step::from_letter).ok_or_else(err)?;
        let mut alter: i8 = 0;
        while let Some(&c) = chars.peek() {
            match c {
                '#' | '♯' => alter += 1,
                'b' | '♭' => alter -= 1,
                _ => break,
            }
            chars.next();
            if alter.abs() > MAX_ALTER {
                return Err(err());
            }
        }
        let rest: String = chars.collect();
        let octave: i8 = rest.parse().map_err(|_| err())?;
        let p = SpelledPitch {
            step,
            alter,
            octave,
        };
        p.check().map_err(|_| err())?;
        Ok(p)
    }
}

impl Serialize for SpelledPitch {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SpelledPitch {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = Cow::<str>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for SpelledPitch {
    fn schema_name() -> Cow<'static, str> {
        "Pitch".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^[A-G](##|#|bb|b)?-?[0-9]$",
            "description": "A spelled concert pitch: letter, optional # / ## / b / bb, and octave, where middle C is C4. Examples: \"C4\", \"F#5\", \"Bb3\"."
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> SpelledPitch {
        s.parse().unwrap()
    }

    #[test]
    fn midi_numbers() {
        assert_eq!(p("C4").midi(), 60);
        assert_eq!(p("A4").midi(), 69);
        assert_eq!(p("B#3").midi(), 60);
        assert_eq!(p("Cb4").midi(), 59);
        assert_eq!(p("C-1").midi(), 0);
    }

    #[test]
    fn spelling_is_preserved() {
        assert_ne!(p("C#4"), p("Db4"));
        assert_eq!(p("C#4").midi(), p("Db4").midi());
        assert_eq!(p("F##5").to_string(), "F##5");
        assert_eq!(p("Ebb2").to_unicode(), "E𝄫2");
    }

    #[test]
    fn rejects_bad_input() {
        assert!(SpelledPitch::new(Step::C, i8::MIN, 4).check().is_err());
        for s in ["H4", "C", "C###4", "G#9", "Cb-1", ""] {
            assert!(s.parse::<SpelledPitch>().is_err(), "{s} should fail");
        }
    }
}
