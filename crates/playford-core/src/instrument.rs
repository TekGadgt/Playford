//! The built-in instrument table: ranges, transposition, default clefs and General
//! MIDI programs for common instruments and voices (DESIGN §6, M2 phase A).
//!
//! A part's `instrument` stays free text, as written in PTF or read from MusicXML. It is
//! matched against this table by ID, name or alias ([`find`]), and a part without a
//! recognized instrument is matched by its name ([`for_part`]), so "Violin II" is a
//! violin. Parts the table does not know simply have no range data.
//!
//! Ranges are sounding (concert) pitches as MIDI key numbers, from standard
//! orchestration references. They are guides for checks and generation, not limits:
//! players differ, and the extremes are often rarely used. `comfortable` is the part of
//! the range most players and singers manage easily.

use serde::Serialize;

use crate::model::Part;
use crate::values::{Clef, Transposition};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Woodwind,
    Brass,
    Percussion,
    Keyboard,
    Plucked,
    Strings,
    Voice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Instrument {
    /// Short stable ID, such as `clarinet-bb`. Lower case, words joined by hyphens.
    pub id: &'static str,
    /// Display name, such as "Clarinet in B♭".
    pub name: &'static str,
    /// Other names it is matched by (compared without regard to case or spacing).
    pub aliases: &'static [&'static str],
    pub family: Family,
    /// Default staves, top to bottom.
    pub clefs: &'static [Clef],
    /// Written pitch relative to concert pitch (as in [`Part::transposition`]).
    pub transposition: Transposition,
    /// Lowest and highest sounding pitch, as MIDI key numbers (middle C = 60).
    pub range: (u8, u8),
    /// The comfortable part of the range, sounding, as MIDI key numbers.
    pub comfortable: (u8, u8),
    /// General MIDI program, 0 to 127 (0 is Acoustic Grand Piano).
    pub program: u8,
    /// Its sound in MusicXML's standard list (`strings.violin`), by which notation
    /// programs recognize it.
    pub sound: &'static str,
}

impl Instrument {
    /// Whether a sounding pitch (MIDI key number) is within the full range.
    pub fn in_range(&self, midi: i32) -> bool {
        (self.range.0 as i32..=self.range.1 as i32).contains(&midi)
    }

    /// Whether a sounding pitch (MIDI key number) is within the comfortable range.
    pub fn is_comfortable(&self, midi: i32) -> bool {
        (self.comfortable.0 as i32..=self.comfortable.1 as i32).contains(&midi)
    }
}

const fn tr(diatonic: i8, chromatic: i8) -> Transposition {
    Transposition {
        diatonic,
        chromatic,
    }
}

const CONCERT: Transposition = tr(0, 0);
/// Written an octave lower than it sounds.
const OCTAVE_UP: Transposition = tr(-7, -12);
/// Written an octave higher than it sounds.
const OCTAVE_DOWN: Transposition = tr(7, 12);

const T: &[Clef] = &[Clef::Treble];
const B: &[Clef] = &[Clef::Bass];
const TB: &[Clef] = &[Clef::Treble, Clef::Bass];

use Family::*;

macro_rules! instrument {
    ($id:literal, $name:literal, [$($alias:literal),*], $family:expr, $clefs:expr,
     $tr:expr, $range:expr, $comfortable:expr, $program:literal, $sound:literal) => {
        Instrument {
            id: $id,
            name: $name,
            aliases: &[$($alias),*],
            family: $family,
            clefs: $clefs,
            transposition: $tr,
            range: $range,
            comfortable: $comfortable,
            program: $program,
            sound: $sound,
        }
    };
}

/// Every instrument the table knows, in score order (woodwinds, brass, percussion,
/// keyboards, plucked strings, voices, strings).
pub static INSTRUMENTS: &[Instrument] = &[
    // Woodwinds.
    instrument!(
        "piccolo",
        "Piccolo",
        [],
        Woodwind,
        T,
        OCTAVE_UP,
        (74, 108),
        (79, 105),
        72,
        "wind.flutes.flute.piccolo"
    ),
    instrument!(
        "flute",
        "Flute",
        [],
        Woodwind,
        T,
        CONCERT,
        (60, 96),
        (67, 91),
        73,
        "wind.flutes.flute"
    ),
    instrument!(
        "alto-flute",
        "Alto Flute",
        ["Alto Flute in G"],
        Woodwind,
        T,
        tr(3, 5),
        (55, 91),
        (57, 86),
        73,
        "wind.flutes.flute.alto"
    ),
    instrument!(
        "recorder",
        "Recorder",
        ["Soprano Recorder", "Descant Recorder"],
        Woodwind,
        T,
        OCTAVE_UP,
        (72, 98),
        (74, 93),
        74,
        "wind.flutes.recorder.soprano"
    ),
    instrument!(
        "oboe",
        "Oboe",
        [],
        Woodwind,
        T,
        CONCERT,
        (58, 93),
        (62, 86),
        68,
        "wind.reed.oboe"
    ),
    instrument!(
        "english-horn",
        "English Horn",
        ["Cor Anglais", "English Horn in F"],
        Woodwind,
        T,
        tr(4, 7),
        (52, 84),
        (55, 79),
        69,
        "wind.reed.english-horn"
    ),
    instrument!(
        "clarinet-eb",
        "Clarinet in E♭",
        ["Eb Clarinet", "E-flat Clarinet", "Clarinet in E-flat"],
        Woodwind,
        T,
        tr(-2, -3),
        (55, 96),
        (58, 91),
        71,
        "wind.reed.clarinet.eflat"
    ),
    instrument!(
        "clarinet-bb",
        "Clarinet in B♭",
        [
            "Clarinet",
            "Bb Clarinet",
            "B-flat Clarinet",
            "Clarinet in B-flat"
        ],
        Woodwind,
        T,
        tr(1, 2),
        (50, 94),
        (52, 89),
        71,
        "wind.reed.clarinet.bflat"
    ),
    instrument!(
        "clarinet-a",
        "Clarinet in A",
        ["A Clarinet"],
        Woodwind,
        T,
        tr(2, 3),
        (49, 93),
        (51, 88),
        71,
        "wind.reed.clarinet.a"
    ),
    instrument!(
        "bass-clarinet",
        "Bass Clarinet",
        ["Bass Clarinet in Bb", "Bass Clarinet in B-flat"],
        Woodwind,
        T,
        tr(8, 14),
        (37, 77),
        (39, 72),
        71,
        "wind.reed.clarinet.bass"
    ),
    instrument!(
        "bassoon",
        "Bassoon",
        [],
        Woodwind,
        B,
        CONCERT,
        (34, 76),
        (36, 70),
        70,
        "wind.reed.bassoon"
    ),
    instrument!(
        "contrabassoon",
        "Contrabassoon",
        ["Double Bassoon"],
        Woodwind,
        B,
        OCTAVE_DOWN,
        (22, 53),
        (24, 48),
        70,
        "wind.reed.contrabassoon"
    ),
    instrument!(
        "soprano-sax",
        "Soprano Saxophone",
        ["Soprano Sax"],
        Woodwind,
        T,
        tr(1, 2),
        (56, 87),
        (58, 84),
        64,
        "wind.reed.saxophone.soprano"
    ),
    instrument!(
        "alto-sax",
        "Alto Saxophone",
        ["Alto Sax"],
        Woodwind,
        T,
        tr(5, 9),
        (49, 80),
        (51, 77),
        65,
        "wind.reed.saxophone.alto"
    ),
    instrument!(
        "tenor-sax",
        "Tenor Saxophone",
        ["Tenor Sax"],
        Woodwind,
        T,
        tr(8, 14),
        (44, 75),
        (46, 72),
        66,
        "wind.reed.saxophone.tenor"
    ),
    instrument!(
        "baritone-sax",
        "Baritone Saxophone",
        ["Baritone Sax", "Bari Sax"],
        Woodwind,
        T,
        tr(12, 21),
        (37, 68),
        (39, 65),
        67,
        "wind.reed.saxophone.baritone"
    ),
    // Brass.
    instrument!(
        "horn",
        "Horn in F",
        ["Horn", "French Horn", "F Horn"],
        Brass,
        T,
        tr(4, 7),
        (35, 77),
        (41, 74),
        60,
        "brass.french-horn"
    ),
    instrument!(
        "trumpet-bb",
        "Trumpet in B♭",
        [
            "Trumpet",
            "Bb Trumpet",
            "B-flat Trumpet",
            "Trumpet in B-flat"
        ],
        Brass,
        T,
        tr(1, 2),
        (52, 84),
        (55, 79),
        56,
        "brass.trumpet.bflat"
    ),
    instrument!(
        "trumpet-c",
        "Trumpet in C",
        ["C Trumpet"],
        Brass,
        T,
        CONCERT,
        (54, 86),
        (57, 81),
        56,
        "brass.trumpet.c"
    ),
    instrument!(
        "cornet",
        "Cornet in B♭",
        ["Cornet", "Bb Cornet", "Cornet in B-flat"],
        Brass,
        T,
        tr(1, 2),
        (52, 84),
        (55, 79),
        56,
        "brass.cornet"
    ),
    instrument!(
        "flugelhorn",
        "Flugelhorn",
        ["Flugelhorn in Bb"],
        Brass,
        T,
        tr(1, 2),
        (52, 82),
        (55, 77),
        56,
        "brass.flugelhorn"
    ),
    instrument!(
        "trombone",
        "Trombone",
        ["Tenor Trombone"],
        Brass,
        B,
        CONCERT,
        (40, 77),
        (43, 70),
        57,
        "brass.trombone"
    ),
    instrument!(
        "bass-trombone",
        "Bass Trombone",
        [],
        Brass,
        B,
        CONCERT,
        (34, 70),
        (36, 65),
        57,
        "brass.trombone.bass"
    ),
    instrument!(
        "euphonium",
        "Euphonium",
        ["Baritone Horn"],
        Brass,
        B,
        CONCERT,
        (34, 70),
        (38, 67),
        58,
        "brass.euphonium"
    ),
    instrument!(
        "tuba",
        "Tuba",
        [],
        Brass,
        B,
        CONCERT,
        (26, 53),
        (29, 50),
        58,
        "brass.tuba"
    ),
    // Pitched percussion.
    instrument!(
        "timpani",
        "Timpani",
        ["Timps"],
        Percussion,
        B,
        CONCERT,
        (38, 60),
        (40, 57),
        47,
        "drum.timpani"
    ),
    instrument!(
        "glockenspiel",
        "Glockenspiel",
        ["Orchestra Bells", "Bells"],
        Percussion,
        T,
        tr(-14, -24),
        (79, 108),
        (79, 108),
        9,
        "pitched-percussion.glockenspiel"
    ),
    instrument!(
        "xylophone",
        "Xylophone",
        [],
        Percussion,
        T,
        OCTAVE_UP,
        (65, 108),
        (65, 108),
        13,
        "pitched-percussion.xylophone"
    ),
    instrument!(
        "vibraphone",
        "Vibraphone",
        ["Vibes"],
        Percussion,
        T,
        CONCERT,
        (53, 89),
        (53, 89),
        11,
        "pitched-percussion.vibraphone"
    ),
    instrument!(
        "marimba",
        "Marimba",
        [],
        Percussion,
        TB,
        CONCERT,
        (36, 96),
        (36, 96),
        12,
        "pitched-percussion.marimba"
    ),
    instrument!(
        "tubular-bells",
        "Tubular Bells",
        ["Chimes"],
        Percussion,
        T,
        CONCERT,
        (60, 77),
        (60, 77),
        14,
        "pitched-percussion.tubular-bells"
    ),
    // Keyboards.
    instrument!(
        "celesta",
        "Celesta",
        ["Celeste"],
        Keyboard,
        TB,
        OCTAVE_UP,
        (60, 108),
        (60, 108),
        8,
        "keyboard.celesta"
    ),
    instrument!(
        "piano",
        "Piano",
        ["Pianoforte", "Grand Piano", "Acoustic Grand Piano"],
        Keyboard,
        TB,
        CONCERT,
        (21, 108),
        (28, 100),
        0,
        "keyboard.piano"
    ),
    instrument!(
        "harpsichord",
        "Harpsichord",
        [],
        Keyboard,
        TB,
        CONCERT,
        (29, 89),
        (29, 89),
        6,
        "keyboard.harpsichord"
    ),
    instrument!(
        "organ",
        "Organ",
        ["Pipe Organ", "Church Organ"],
        Keyboard,
        &[Clef::Treble, Clef::Bass, Clef::Bass],
        CONCERT,
        (36, 96),
        (36, 91),
        19,
        "keyboard.organ"
    ),
    // Plucked strings.
    instrument!(
        "harp",
        "Harp",
        [],
        Plucked,
        TB,
        CONCERT,
        (23, 104),
        (24, 100),
        46,
        "pluck.harp"
    ),
    instrument!(
        "guitar",
        "Guitar",
        ["Classical Guitar", "Acoustic Guitar", "Nylon Guitar"],
        Plucked,
        &[Clef::Treble8vb],
        CONCERT,
        (40, 83),
        (40, 79),
        24,
        "pluck.guitar"
    ),
    instrument!(
        "electric-guitar",
        "Electric Guitar",
        [],
        Plucked,
        &[Clef::Treble8vb],
        CONCERT,
        (40, 86),
        (40, 81),
        27,
        "pluck.guitar.electric"
    ),
    instrument!(
        "bass-guitar",
        "Bass Guitar",
        ["Electric Bass"],
        Plucked,
        B,
        OCTAVE_DOWN,
        (28, 55),
        (28, 52),
        33,
        "pluck.bass.electric"
    ),
    instrument!(
        "ukulele",
        "Ukulele",
        [],
        Plucked,
        T,
        CONCERT,
        (60, 81),
        (60, 77),
        24,
        "pluck.ukulele"
    ),
    instrument!(
        "mandolin",
        "Mandolin",
        [],
        Plucked,
        T,
        CONCERT,
        (55, 88),
        (55, 84),
        25,
        "pluck.mandolin"
    ),
    // Voices.
    instrument!(
        "soprano",
        "Soprano",
        ["Soprano Voice"],
        Voice,
        T,
        CONCERT,
        (60, 84),
        (64, 79),
        52,
        "voice.soprano"
    ),
    instrument!(
        "mezzo-soprano",
        "Mezzo-soprano",
        ["Mezzo", "Mezzo-soprano Voice"],
        Voice,
        T,
        CONCERT,
        (57, 81),
        (60, 77),
        52,
        "voice.mezzo-soprano"
    ),
    instrument!(
        "alto",
        "Alto",
        ["Alto Voice", "Contralto"],
        Voice,
        T,
        CONCERT,
        (53, 77),
        (57, 74),
        52,
        "voice.alto"
    ),
    instrument!(
        "tenor",
        "Tenor",
        ["Tenor Voice"],
        Voice,
        &[Clef::Treble8vb],
        CONCERT,
        (48, 72),
        (52, 67),
        52,
        "voice.tenor"
    ),
    instrument!(
        "baritone",
        "Baritone",
        ["Baritone Voice"],
        Voice,
        B,
        CONCERT,
        (43, 67),
        (47, 64),
        52,
        "voice.baritone"
    ),
    instrument!(
        "bass-voice",
        "Bass",
        ["Bass Voice"],
        Voice,
        B,
        CONCERT,
        (40, 64),
        (43, 60),
        52,
        "voice.bass"
    ),
    // Strings.
    instrument!(
        "violin",
        "Violin",
        ["Fiddle"],
        Strings,
        T,
        CONCERT,
        (55, 103),
        (55, 91),
        40,
        "strings.violin"
    ),
    instrument!(
        "viola",
        "Viola",
        [],
        Strings,
        &[Clef::Alto],
        CONCERT,
        (48, 88),
        (48, 79),
        41,
        "strings.viola"
    ),
    instrument!(
        "cello",
        "Cello",
        ["Violoncello", "Violoncell"],
        Strings,
        B,
        CONCERT,
        (36, 81),
        (36, 72),
        42,
        "strings.cello"
    ),
    instrument!(
        "double-bass",
        "Double Bass",
        ["Contrabass", "String Bass", "Upright Bass"],
        Strings,
        B,
        OCTAVE_DOWN,
        (28, 62),
        (28, 55),
        43,
        "strings.contrabass"
    ),
];

/// The table's form of a name: lower case, words split on spaces, hyphens and
/// underscores, flat and sharp signs and the words "flat" and "sharp" after a note
/// letter written as `b` and `#`.
fn normalize(s: &str) -> String {
    let s = s.to_lowercase().replace('♭', "b").replace('♯', "#");
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|w| !w.is_empty())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for w in words {
        let letter = out
            .last()
            .filter(|l| l.len() == 1 && ('a'..='g').contains(&l.chars().next().unwrap()));
        match (letter.is_some(), w) {
            (true, "flat") => out.last_mut().unwrap().push('b'),
            (true, "sharp") => out.last_mut().unwrap().push('#'),
            _ => out.push(w.to_string()),
        }
    }
    out.join(" ")
}

/// The instrument with this ID, name or alias, compared without regard to case,
/// spacing, hyphens, or the spelling of flats and sharps ("Clarinet in B-flat",
/// "clarinet in b♭" and "clarinet-bb" all find the B♭ clarinet).
pub fn find(text: &str) -> Option<&'static Instrument> {
    let key = normalize(text);
    if key.is_empty() {
        return None;
    }
    INSTRUMENTS.iter().find(|i| {
        normalize(i.id) == key
            || normalize(i.name) == key
            || i.aliases.iter().any(|a| normalize(a) == key)
    })
}

/// The instrument a part is for: its `instrument` if the table knows it, otherwise its
/// name, with a trailing number ("Violin II", "Horn 2", "Flute 1.") taken off if need be.
pub fn for_part(part: &Part) -> Option<&'static Instrument> {
    if let Some(i) = part.instrument.as_deref().and_then(find) {
        return Some(i);
    }
    find(&part.name).or_else(|| find(strip_number(&part.name)))
}

/// A name without a trailing player number in Arabic or Roman numerals.
fn strip_number(name: &str) -> &str {
    let trimmed = name.trim_end().trim_end_matches('.');
    match trimmed.rsplit_once(char::is_whitespace) {
        Some((rest, last))
            if !last.is_empty()
                && (last.chars().all(|c| c.is_ascii_digit())
                    || last.chars().all(|c| matches!(c, 'I' | 'V' | 'X'))) =>
        {
            rest.trim_end()
        }
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn every_name_finds_its_own_instrument_and_no_name_is_shared() {
        let mut seen: HashMap<String, &str> = HashMap::new();
        for i in INSTRUMENTS {
            for name in [i.id, i.name].iter().chain(i.aliases) {
                assert_eq!(find(name).map(|f| f.id), Some(i.id), "{name}");
                if let Some(other) = seen.insert(normalize(name), i.id) {
                    assert_eq!(other, i.id, "{name} names both {other} and {}", i.id);
                }
            }
        }
    }

    #[test]
    fn ids_are_lower_case_words_joined_by_hyphens() {
        for i in INSTRUMENTS {
            assert!(
                i.id.split('-')
                    .all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase())),
                "{}",
                i.id
            );
        }
    }

    #[test]
    fn ranges_are_ordered_and_playable() {
        for i in INSTRUMENTS {
            let (lo, hi) = i.range;
            let (clo, chi) = i.comfortable;
            assert!(lo < hi && lo <= clo && clo < chi && chi <= hi, "{}", i.id);
            assert!(lo >= 12 && hi <= 120, "{}", i.id);
            assert!(
                i.program <= 127 && (1..=4).contains(&i.clefs.len()),
                "{}",
                i.id
            );
        }
    }

    #[test]
    fn spellings_of_flats_and_sharps_agree() {
        for text in [
            "Clarinet in Bb",
            "clarinet in b♭",
            "Clarinet in B-flat",
            "CLARINET  IN  B FLAT",
            "clarinet_bb",
        ] {
            assert_eq!(find(text).map(|i| i.id), Some("clarinet-bb"), "{text}");
        }
        assert!(find("").is_none() && find("kazoo").is_none());
    }

    #[test]
    fn parts_are_matched_by_instrument_then_name() {
        let part = |name: &str, instrument: Option<&str>| Part {
            id: crate::ids::PartId(1),
            name: name.to_string(),
            instrument: instrument.map(str::to_string),
            transposition: Transposition::default(),
            staves: Default::default(),
        };
        let id = |p: &Part| for_part(p).map(|i| i.id);
        assert_eq!(id(&part("Solo", Some("violin"))), Some("violin"));
        assert_eq!(id(&part("Violin II", None)), Some("violin"));
        assert_eq!(id(&part("Horn 2", None)), Some("horn"));
        assert_eq!(id(&part("Flute 1.", None)), Some("flute"));
        assert_eq!(id(&part("Melody", Some("theremin"))), None);
        assert_eq!(id(&part("Cello", Some("theremin"))), Some("cello"));
    }
}
