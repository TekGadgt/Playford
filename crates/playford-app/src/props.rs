//! The properties at the caret, for the sidebar: the part's name and transposition,
//! and the clef, key, time and tempo in force, the last four changeable, each change
//! one command and so one undo step.

use playford_core::{
    BaseValue, Clef, Command, KeySignature, MeasureRef, Mode, NoteValue, Position, Tempo,
    TimeSignature, Transposition,
};

/// What is in force at the caret.
#[derive(Clone, Debug, PartialEq)]
pub struct Props {
    pub part: String,
    /// "concert pitch", "written a major second higher".
    pub transposition: String,
    /// The caret's bar number.
    pub bar: i64,
    pub clef: Clef,
    pub key: KeySignature,
    pub time: TimeSignature,
    /// The tempo in force, and whether its mark is in this bar.
    pub tempo: Option<(Tempo, bool)>,
    /// Where a clef change would go: the caret's event.
    pub at: Position,
}

/// A change made in the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Clef(Clef),
    Key(KeySignature),
    Time(TimeSignature),
    /// A tempo mark in this bar, or none.
    Tempo(Option<Tempo>),
}

impl Change {
    /// The command for it, at the caret.
    pub fn command(self, p: &Props) -> Command {
        let measure = MeasureRef::Number { number: p.bar };
        match self {
            Change::Clef(clef) => Command::SetClef {
                at: p.at.clone(),
                clef,
            },
            Change::Key(key) => Command::SetKeySignature { measure, key },
            Change::Time(time) => Command::SetTimeSignature { measure, time },
            Change::Tempo(tempo) => Command::SetTempo { measure, tempo },
        }
    }
}

/// Every clef, for choosing.
pub const CLEFS: [Clef; 6] = [
    Clef::Treble,
    Clef::Bass,
    Clef::Alto,
    Clef::Tenor,
    Clef::Treble8vb,
    Clef::Percussion,
];

/// Every key with a mode, for choosing: the majors, flats to sharps, then the
/// minors.
pub fn keys() -> Vec<KeySignature> {
    [Mode::Major, Mode::Minor]
        .into_iter()
        .flat_map(|m| (-7..=7).map(move |f| KeySignature::new(f, Some(m))))
        .collect()
}

/// The beats a tempo mark may count, for choosing.
pub const BEATS: [(BaseValue, u8); 7] = [
    (BaseValue::Quarter, 0),
    (BaseValue::Quarter, 1),
    (BaseValue::Half, 0),
    (BaseValue::Half, 1),
    (BaseValue::Eighth, 0),
    (BaseValue::Eighth, 1),
    (BaseValue::Whole, 0),
];

pub fn beat(b: (BaseValue, u8)) -> NoteValue {
    NoteValue::new(b.0, b.1)
}

/// "3/4" as a time signature; the command checks the rest.
pub fn parse_time(text: &str) -> Option<TimeSignature> {
    let (n, d) = text.trim().split_once('/')?;
    Some(TimeSignature::new(
        n.trim().parse().ok()?,
        d.trim().parse().ok()?,
    ))
}

/// A transposition in words: how its written notes stand to how they sound.
pub fn transposition_words(t: Transposition) -> String {
    if t == Transposition::default() {
        return "concert pitch".into();
    }
    let d = playford_theory::Distance {
        steps: i32::from(t.diatonic),
        semitones: i32::from(t.chromatic),
    };
    let up = t.diatonic > 0 || (t.diatonic == 0 && t.chromatic > 0);
    let way = if up { "higher" } else { "lower" };
    format!("written a {} {way}", d.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_transpositions_read_as_people_say_them() {
        assert_eq!(parse_time(" 6 / 8"), Some(TimeSignature::new(6, 8)));
        assert_eq!(parse_time("6"), None);
        let clarinet = Transposition {
            diatonic: 1,
            chromatic: 2,
        };
        assert_eq!(
            transposition_words(clarinet),
            "written a major second higher"
        );
        let bass = Transposition {
            diatonic: -7,
            chromatic: -12,
        };
        assert_eq!(transposition_words(bass), "written a perfect octave lower");
        assert_eq!(keys().len(), 30);
    }
}
