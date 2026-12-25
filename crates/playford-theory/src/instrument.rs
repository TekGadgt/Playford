//! Instrument ranges (DESIGN §7.2, ensemble harmonization): for each common
//! instrument, the range it plays comfortably and the most it can do, at concert
//! pitch as MIDI keys. The voicer keeps to the comfortable range.
//!
//! The figures are the usual orchestration-book ranges, rounded toward what an
//! amateur player manages; they are defaults, not limits a score must obey.

use playford_core::{Part, Score};

/// Where an instrument plays, at concert pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    /// The instrument's common name.
    pub name: &'static str,
    /// Lowest and highest MIDI key it plays comfortably.
    pub comfortable: (i32, i32),
    /// Lowest and highest it can play at all.
    pub extreme: (i32, i32),
    /// A keyboard or harp, written on two staves and able to play chords.
    pub keyboard: bool,
}

const fn r(name: &'static str, comfortable: (i32, i32), extreme: (i32, i32)) -> Range {
    Range {
        name,
        comfortable,
        extreme,
        keyboard: false,
    }
}

const fn k(name: &'static str, comfortable: (i32, i32), extreme: (i32, i32)) -> Range {
    Range {
        name,
        comfortable,
        extreme,
        keyboard: true,
    }
}

/// The instruments Playford knows, with the names they go by. Longer names are
/// tried first, so "bass clarinet" is not read as "clarinet".
const TABLE: &[(&[&str], Range)] = &[
    (&["piccolo", "picc"], r("piccolo", (79, 103), (74, 108))),
    (&["alto flute"], r("alto flute", (57, 84), (55, 91))),
    (&["flute", "fl"], r("flute", (62, 91), (60, 98))),
    (&["oboe", "ob"], r("oboe", (60, 88), (58, 93))),
    (
        &["english horn", "cor anglais", "eng hn"],
        r("english horn", (55, 79), (52, 84)),
    ),
    (
        &["bass clarinet", "bcl"],
        r("bass clarinet", (38, 72), (34, 77)),
    ),
    (
        &["clarinet", "cl", "clar"],
        r("clarinet", (52, 84), (50, 94)),
    ),
    (
        &["contrabassoon", "contra bassoon", "cbsn"],
        r("contrabassoon", (26, 55), (22, 60)),
    ),
    (
        &["bassoon", "bsn", "fagott"],
        r("bassoon", (36, 70), (34, 76)),
    ),
    (
        &["soprano sax", "soprano saxophone", "sop sax"],
        r("soprano saxophone", (58, 84), (56, 88)),
    ),
    (
        &["alto sax", "alto saxophone", "a sax", "saxophone", "sax"],
        r("alto saxophone", (51, 77), (49, 80)),
    ),
    (
        &["tenor sax", "tenor saxophone", "t sax"],
        r("tenor saxophone", (46, 72), (44, 76)),
    ),
    (
        &["baritone sax", "baritone saxophone", "bari sax", "bari"],
        r("baritone saxophone", (38, 65), (37, 68)),
    ),
    (
        &["french horn", "horn", "hn", "cor"],
        r("horn", (43, 72), (35, 77)),
    ),
    (
        &["piccolo trumpet"],
        r("piccolo trumpet", (64, 86), (61, 91)),
    ),
    (
        &["trumpet", "tpt", "tp", "cornet", "flugelhorn", "flugel"],
        r("trumpet", (55, 79), (52, 84)),
    ),
    (&["bass trombone"], r("bass trombone", (36, 65), (34, 70))),
    (
        &["trombone", "tbn", "trb", "tb"],
        r("trombone", (43, 70), (40, 77)),
    ),
    (
        &["euphonium", "euph", "baritone horn"],
        r("euphonium", (40, 70), (34, 74)),
    ),
    (
        &["tuba", "tba", "sousaphone"],
        r("tuba", (28, 58), (26, 65)),
    ),
    (
        &["violin", "vln", "vn", "vl", "fiddle"],
        r("violin", (55, 88), (55, 103)),
    ),
    (&["viola", "vla", "va"], r("viola", (48, 79), (48, 91))),
    (
        &["violoncello", "cello", "vc", "vlc"],
        r("cello", (36, 69), (36, 81)),
    ),
    (
        &[
            "double bass",
            "contrabass",
            "string bass",
            "upright bass",
            "cb",
            "db",
        ],
        r("double bass", (28, 55), (28, 67)),
    ),
    (
        &["bass guitar", "electric bass", "bass gtr"],
        r("bass guitar", (28, 55), (28, 67)),
    ),
    (&["guitar", "gtr", "gt"], r("guitar", (40, 76), (40, 83))),
    (&["mandolin", "mand"], r("mandolin", (55, 84), (55, 91))),
    (&["soprano", "sop", "s"], r("soprano", (60, 79), (60, 84))),
    (
        &["mezzo soprano", "mezzo", "mezzo-soprano"],
        r("mezzo-soprano", (57, 77), (55, 81)),
    ),
    (&["alto", "contralto", "a"], r("alto", (55, 74), (53, 77))),
    (&["tenor", "t"], r("tenor", (48, 67), (48, 72))),
    (&["baritone", "bar"], r("baritone", (43, 64), (41, 67))),
    (&["bass", "b"], r("bass", (40, 60), (38, 64))),
    (&["marimba", "mar"], r("marimba", (45, 96), (45, 96))),
    (
        &["vibraphone", "vibes", "vib"],
        r("vibraphone", (53, 89), (53, 89)),
    ),
    (&["xylophone", "xyl"], r("xylophone", (65, 108), (65, 108))),
    (
        &["glockenspiel", "glock", "bells"],
        r("glockenspiel", (79, 108), (79, 108)),
    ),
    (&["harp", "hp"], k("harp", (31, 96), (24, 103))),
    (&["organ", "org"], k("organ", (36, 84), (24, 96))),
    (
        &["harpsichord", "hpsd"],
        k("harpsichord", (36, 84), (29, 89)),
    ),
    (
        &["piano", "pno", "pf", "keyboard", "keys", "kbd"],
        k("piano", (36, 84), (21, 108)),
    ),
];

/// Lower case, with punctuation, digits and Roman part numbers taken out, so
/// "Violin I", "Vln. 2" and "Trumpet in B♭" read as "violin", "vln" and "trumpet".
fn words(name: &str) -> Vec<String> {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphabetic() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let mut out: Vec<String> = cleaned.split_whitespace().map(String::from).collect();
    // "in Bb", "in F": the key of a transposing instrument says nothing here.
    if let Some(i) = out.iter().position(|w| w == "in") {
        out.truncate(i);
    }
    out.retain(|w| {
        !matches!(
            w.as_str(),
            "i" | "ii" | "iii" | "iv" | "v" | "vi" | "solo" | "the"
        )
    });
    out
}

/// The range of an instrument by name ("Violin I", "Bb Clarinet", "Vc."), if known.
pub fn lookup(name: &str) -> Option<Range> {
    let w = words(name);
    if w.is_empty() {
        return None;
    }
    let mut best: Option<(usize, Range)> = None;
    for (aliases, range) in TABLE {
        for alias in *aliases {
            let a: Vec<&str> = alias.split_whitespace().collect();
            let found = w
                .windows(a.len())
                .any(|win| win.iter().zip(&a).all(|(x, y)| x == y));
            // One-letter names (S, A, T, B) count only when they are the whole name.
            let ok = if a.len() == 1 && a[0].len() == 1 {
                w.len() == 1 && w[0] == a[0]
            } else {
                found
            };
            if ok && best.is_none_or(|(n, _)| alias.len() > n) {
                best = Some((alias.len(), *range));
            }
        }
    }
    best.map(|(_, r)| r)
}

/// The range of a part: by its instrument, else by its name.
pub fn of_part(part: &Part) -> Option<Range> {
    part.instrument
        .as_deref()
        .and_then(lookup)
        .or_else(|| lookup(&part.name))
}

/// The range of a part of a score, by ID.
pub fn of(score: &Score, part: playford_core::PartId) -> Option<Range> {
    score.part(part).and_then(of_part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_as_players_write_them() {
        let name = |s: &str| lookup(s).map(|r| r.name);
        assert_eq!(name("Violin I"), Some("violin"));
        assert_eq!(name("Vln. 2"), Some("violin"));
        assert_eq!(name("Clarinet in B♭"), Some("clarinet"));
        assert_eq!(name("Bass Clarinet"), Some("bass clarinet"));
        assert_eq!(name("Double Bass"), Some("double bass"));
        assert_eq!(name("Bass"), Some("bass"));
        assert_eq!(name("Horn in F"), Some("horn"));
        assert_eq!(name("Piano"), Some("piano"));
        assert_eq!(name("Violoncello"), Some("cello"));
        assert_eq!(name("S"), Some("soprano"));
        assert_eq!(name("Tenor Sax"), Some("tenor saxophone"));
        assert_eq!(name("B♭ Cl."), Some("clarinet"));
        assert_eq!(name("Alto Flute"), Some("alto flute"));
        assert_eq!(name("Theremin"), None);
    }

    #[test]
    fn comfortable_ranges_lie_inside_the_extremes() {
        for (_, r) in TABLE {
            assert!(r.comfortable.0 < r.comfortable.1, "{}", r.name);
            assert!(
                r.extreme.0 <= r.comfortable.0 && r.comfortable.1 <= r.extreme.1,
                "{}",
                r.name
            );
        }
    }
}
