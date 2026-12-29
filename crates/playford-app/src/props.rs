//! The properties at the caret, for the sidebar: the part's name and transposition,
//! and the clef, key, time and tempo in force, each changeable, each change one
//! command and so one undo step.

use playford_core::{
    BaseValue, Clef, Command, KeySignature, MeasureRef, Mode, NoteValue, PartId, PartRef, Position,
    Tempo, TimeSignature, Transposition,
};

/// What is in force at the caret.
#[derive(Clone, Debug, PartialEq)]
pub struct Props {
    pub part_id: PartId,
    pub part: String,
    pub transposition: Transposition,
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
    /// The part's new name.
    Name(String),
    Transposition(Transposition),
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
            Change::Name(name) => Command::SetPart {
                part: PartRef::Id { id: p.part_id },
                name: Some(name),
                transposition: None,
            },
            Change::Transposition(t) => Command::SetPart {
                part: PartRef::Id { id: p.part_id },
                name: None,
                transposition: Some(t),
            },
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

/// The transpositions parts are commonly written at, for choosing: concert
/// pitch, then higher (B flat and A instruments, F horn, E flat alto saxophone,
/// guitar, tenor and baritone saxophones), then lower (E flat clarinet, piccolo).
pub const TRANSPOSITIONS: [(i8, i8); 13] = [
    (0, 0),
    (1, 2),
    (2, 3),
    (3, 5),
    (4, 7),
    (5, 9),
    (7, 12),
    (8, 14),
    (12, 21),
    (-1, -2),
    (-2, -3),
    (-7, -12),
    (-14, -24),
];

pub fn transposition((diatonic, chromatic): (i8, i8)) -> Transposition {
    Transposition {
        diatonic,
        chromatic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_people_write_them_and_the_transpositions_are_real() {
        assert_eq!(parse_time(" 6 / 8"), Some(TimeSignature::new(6, 8)));
        assert_eq!(parse_time("6"), None);
        assert_eq!(keys().len(), 30);
        for t in TRANSPOSITIONS {
            assert!(transposition(t).check().is_ok(), "{t:?}");
        }
    }
}
