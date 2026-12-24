//! Chord identification: every way the sounding pitch names can be read as a chord,
//! ranked.
//!
//! Each pitch name sounding is tried as the root of each chord template. A reading
//! scores for the chord tones it explains and loses for tones it needs that are
//! missing, for sounding notes it cannot explain, and for tones that only match by
//! respelling (G♯ read as the A♭ of an F minor chord). A root in the bass helps, and
//! among equals the simpler chord wins. Roots that are not sounding are not tried:
//! which absent root a passage implies is interpretation, left to the reader.

use playford_core::Mode;
use serde::Serialize;

use crate::key::Key;
use crate::name::{Interval, PitchName};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Major,
    Minor,
    Diminished,
    Augmented,
    Power,
    Sus2,
    Sus4,
    Major6,
    Minor6,
    Dominant7,
    Major7,
    Minor7,
    HalfDiminished7,
    Diminished7,
    MinorMajor7,
    Dominant7Sus4,
    Add9,
    Dominant9,
    Major9,
    Minor9,
}

impl Quality {
    pub const ALL: [Quality; 20] = [
        Quality::Major,
        Quality::Minor,
        Quality::Diminished,
        Quality::Augmented,
        Quality::Power,
        Quality::Sus2,
        Quality::Sus4,
        Quality::Major6,
        Quality::Minor6,
        Quality::Dominant7,
        Quality::Major7,
        Quality::Minor7,
        Quality::HalfDiminished7,
        Quality::Diminished7,
        Quality::MinorMajor7,
        Quality::Dominant7Sus4,
        Quality::Add9,
        Quality::Dominant9,
        Quality::Major9,
        Quality::Minor9,
    ];

    /// The chord's tones above the root, in stacking order (root first), with whether
    /// each is essential (a fifth usually is not).
    pub fn intervals(self) -> Vec<(Interval, bool)> {
        self.template()
            .iter()
            .map(|t| (t.interval, t.required))
            .collect()
    }

    /// The chord-symbol suffix after the root: "m", "7", "m7b5".
    pub fn suffix(self) -> &'static str {
        match self {
            Quality::Major => "",
            Quality::Minor => "m",
            Quality::Diminished => "dim",
            Quality::Augmented => "aug",
            Quality::Power => "5",
            Quality::Sus2 => "sus2",
            Quality::Sus4 => "sus4",
            Quality::Major6 => "6",
            Quality::Minor6 => "m6",
            Quality::Dominant7 => "7",
            Quality::Major7 => "maj7",
            Quality::Minor7 => "m7",
            Quality::HalfDiminished7 => "m7b5",
            Quality::Diminished7 => "dim7",
            Quality::MinorMajor7 => "m(maj7)",
            Quality::Dominant7Sus4 => "7sus4",
            Quality::Add9 => "add9",
            Quality::Dominant9 => "9",
            Quality::Major9 => "maj9",
            Quality::Minor9 => "m9",
        }
    }

    /// In words: "dominant seventh".
    pub fn words(self) -> &'static str {
        match self {
            Quality::Major => "major",
            Quality::Minor => "minor",
            Quality::Diminished => "diminished",
            Quality::Augmented => "augmented",
            Quality::Power => "fifth (no third)",
            Quality::Sus2 => "suspended second",
            Quality::Sus4 => "suspended fourth",
            Quality::Major6 => "major sixth",
            Quality::Minor6 => "minor sixth",
            Quality::Dominant7 => "dominant seventh",
            Quality::Major7 => "major seventh",
            Quality::Minor7 => "minor seventh",
            Quality::HalfDiminished7 => "half-diminished seventh",
            Quality::Diminished7 => "diminished seventh",
            Quality::MinorMajor7 => "minor-major seventh",
            Quality::Dominant7Sus4 => "dominant seventh suspended fourth",
            Quality::Add9 => "major add nine",
            Quality::Dominant9 => "dominant ninth",
            Quality::Major9 => "major ninth",
            Quality::Minor9 => "minor ninth",
        }
    }

    /// Whether the chord has a seventh above the root, which wants to fall by step.
    pub fn has_seventh(self) -> bool {
        self.seventh().is_some()
    }

    /// The seventh above the root, for chords that have one.
    pub fn seventh(self) -> Option<Interval> {
        match self {
            Quality::Dominant7
            | Quality::Minor7
            | Quality::HalfDiminished7
            | Quality::Dominant7Sus4
            | Quality::Dominant9
            | Quality::Minor9 => Some(M7_MINOR),
            Quality::Major7 | Quality::MinorMajor7 | Quality::Major9 => Some(M7_MAJOR),
            Quality::Diminished7 => Some(D7),
            _ => None,
        }
    }

    fn template(self) -> &'static [Tone] {
        TEMPLATES
            .iter()
            .find(|(q, _)| *q == self)
            .map(|(_, t)| *t)
            .expect("every quality has a template")
    }

    fn is_minor_like(self) -> bool {
        matches!(
            self,
            Quality::Minor
                | Quality::Diminished
                | Quality::Minor6
                | Quality::Minor7
                | Quality::HalfDiminished7
                | Quality::Diminished7
                | Quality::MinorMajor7
                | Quality::Minor9
        )
    }
}

/// A chord tone: its interval above the root, and whether a chord without it is still
/// this chord (a missing fifth hardly matters; a missing third does).
#[derive(Clone, Copy, Debug)]
struct Tone {
    interval: Interval,
    required: bool,
}

const fn req(steps: u8, semitones: u8) -> Tone {
    Tone {
        interval: Interval::new(steps, semitones),
        required: true,
    }
}
const fn opt(steps: u8, semitones: u8) -> Tone {
    Tone {
        interval: Interval::new(steps, semitones),
        required: false,
    }
}

const M7_MINOR: Interval = Interval::new(6, 10);
const M7_MAJOR: Interval = Interval::new(6, 11);
const D7: Interval = Interval::new(6, 9);

const R: Tone = req(0, 0);
const M2: Tone = req(1, 2);
const MIN3: Tone = req(2, 3);
const MAJ3: Tone = req(2, 4);
const P4: Tone = req(3, 5);
const D5: Tone = req(4, 6);
const P5: Tone = req(4, 7);
const P5_OPT: Tone = opt(4, 7);
const A5: Tone = req(4, 8);
const MAJ6: Tone = req(5, 9);
const DIM7: Tone = req(6, 9);
const MIN7: Tone = req(6, 10);
const MAJ7: Tone = req(6, 11);

/// Chord tones in stacking order, so a tone's place says the inversion when it is in
/// the bass. Ninths come last.
const TEMPLATES: &[(Quality, &[Tone])] = &[
    (Quality::Major, &[R, MAJ3, P5_OPT]),
    (Quality::Minor, &[R, MIN3, P5_OPT]),
    (Quality::Diminished, &[R, MIN3, D5]),
    (Quality::Augmented, &[R, MAJ3, A5]),
    (Quality::Power, &[R, P5]),
    (Quality::Sus2, &[R, M2, P5_OPT]),
    (Quality::Sus4, &[R, P4, P5_OPT]),
    (Quality::Major6, &[R, MAJ3, P5_OPT, MAJ6]),
    (Quality::Minor6, &[R, MIN3, P5_OPT, MAJ6]),
    (Quality::Dominant7, &[R, MAJ3, P5_OPT, MIN7]),
    (Quality::Major7, &[R, MAJ3, P5_OPT, MAJ7]),
    (Quality::Minor7, &[R, MIN3, P5_OPT, MIN7]),
    (Quality::HalfDiminished7, &[R, MIN3, D5, MIN7]),
    (Quality::Diminished7, &[R, MIN3, D5, DIM7]),
    (Quality::MinorMajor7, &[R, MIN3, P5_OPT, MAJ7]),
    (Quality::Dominant7Sus4, &[R, P4, P5_OPT, MIN7]),
    (Quality::Add9, &[R, MAJ3, P5_OPT, M2]),
    (Quality::Dominant9, &[R, MAJ3, P5_OPT, MIN7, M2]),
    (Quality::Major9, &[R, MAJ3, P5_OPT, MAJ7, M2]),
    (Quality::Minor9, &[R, MIN3, P5_OPT, MIN7, M2]),
];

/// One way of reading the sounding notes as a chord.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reading {
    pub root: PitchName,
    pub quality: Quality,
    /// The lowest sounding note's name.
    pub bass: PitchName,
    /// Which chord tone is in the bass: 0 the root, 1 the third (or the tone in its
    /// place), 2 the fifth, 3 the seventh or sixth, 4 the ninth; absent when the bass
    /// is not a chord tone.
    pub inversion: Option<u8>,
    /// "D7/F#".
    pub symbol: String,
    /// Chord tones not sounding, spelled from the root.
    pub missing: Vec<PitchName>,
    /// Sounding names the chord does not explain.
    pub extra: Vec<PitchName>,
    /// Sounding names that are chord tones only when respelled.
    pub respelled: Vec<PitchName>,
    /// Explains every sounding note and lacks none of the chord's essential tones
    /// (only a fifth may be missing).
    pub complete: bool,
    /// Higher is better; only for comparing readings of the same notes.
    pub score: f64,
}

impl Reading {
    /// Chord tones present and the seventh's name, if the chord has one.
    pub fn seventh(&self) -> Option<PitchName> {
        self.quality.seventh().map(|i| self.root.up(i))
    }

    /// Whether a name is one of the chord's tones, by pitch class.
    pub fn contains(&self, name: PitchName) -> bool {
        self.quality
            .template()
            .iter()
            .any(|t| self.root.up(t.interval).pitch_class() == name.pitch_class())
    }

    /// The Roman numeral in a key: "V65", "ii°", "bVI", "viiø7".
    pub fn roman(&self, key: Key) -> String {
        roman(self, key)
    }
}

/// Every reading of a set of pitch names over a bass, best first, at most `limit`.
/// Fewer than two distinct pitch classes have no reading.
pub fn identify(names: &[PitchName], bass: PitchName, limit: usize) -> Vec<Reading> {
    let mut classes: Vec<u8> = names.iter().map(|n| n.pitch_class()).collect();
    classes.sort_unstable();
    classes.dedup();
    if classes.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &root in names {
        for (quality, tones) in TEMPLATES {
            if let Some(r) = read(names, bass, root, *quality, tones) {
                out.push(r);
            }
        }
    }
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.quality.template().len().cmp(&b.quality.template().len()))
            .then_with(|| (a.root.fifths().abs()).cmp(&b.root.fifths().abs()))
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
    out.dedup_by(|a, b| a.symbol == b.symbol);
    // Once some reading explains every note, readings that leave notes unexplained or
    // need tones that are not there say less: keep only the complete ones.
    if out.iter().any(|r| r.complete) {
        out.retain(|r| r.complete);
    }
    out.truncate(limit);
    out
}

fn read(
    names: &[PitchName],
    bass: PitchName,
    root: PitchName,
    quality: Quality,
    tones: &[Tone],
) -> Option<Reading> {
    let mut score = 0.0;
    let mut matched_beyond_root = 0;
    let mut missing = Vec::new();
    let mut lacks_essential = false;
    let mut respelled = Vec::new();
    let mut used = vec![false; names.len()];
    let mut inversion = None;
    for (place, tone) in tones.iter().enumerate() {
        let want = root.up(tone.interval);
        let exact = names.iter().position(|n| *n == want);
        let near = exact.or_else(|| {
            names
                .iter()
                .position(|n| n.pitch_class() == want.pitch_class())
        });
        // Every name of the tone's pitch class belongs to it, however spelled.
        for (i, n) in names.iter().enumerate() {
            if n.pitch_class() == want.pitch_class() {
                used[i] = true;
                if *n != want && !respelled.contains(n) {
                    respelled.push(*n);
                }
                if bass.pitch_class() == want.pitch_class() {
                    inversion.get_or_insert(place as u8);
                }
            }
        }
        match near {
            Some(_) => {
                score += if tone.required { 1.0 } else { 0.5 };
                if place > 0 && tone.required {
                    matched_beyond_root += 1;
                }
            }
            None => {
                score -= if tone.required { 1.0 } else { 0.1 };
                lacks_essential |= tone.required;
                missing.push(want);
            }
        }
    }
    if matched_beyond_root == 0 {
        return None;
    }
    let mut extra: Vec<PitchName> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        if !used[i] && !extra.contains(n) {
            extra.push(*n);
        }
    }
    if extra.len() > matched_beyond_root {
        return None;
    }
    score -= 1.0 * extra.len() as f64;
    // More than a root in the bass earns, so the spelling decides between readings
    // that differ only in it (C–E–A♭ is A♭ augmented over C, not C augmented).
    score -= 0.5 * respelled.len() as f64;
    score -= 0.15 * tones.len().saturating_sub(3) as f64;
    if inversion == Some(0) {
        score += 0.4;
    }
    let mut symbol = format!("{root}{}", quality.suffix());
    if bass != root {
        symbol.push('/');
        symbol.push_str(&bass.to_string());
    }
    Some(Reading {
        root,
        quality,
        bass,
        inversion,
        symbol,
        missing,
        complete: extra.is_empty() && !lacks_essential,
        extra,
        respelled,
        score: (score * 100.0).round() / 100.0,
    })
}

/// Whether every tone of a chord is in a key: the major scale, or natural minor with
/// its raised seventh (the leading tone).
pub fn diatonic(r: &Reading, key: Key) -> bool {
    r.quality.template().iter().all(|t| {
        let pc = (r.root.up(t.interval).pitch_class() as i32 - key.tonic.pitch_class() as i32)
            .rem_euclid(12);
        match key.mode {
            Mode::Major => MAJOR.contains(&pc),
            Mode::Minor => MINOR.contains(&pc) || pc == 11,
        }
    })
}

/// An applied (secondary) chord: a chromatic dominant or leading-tone chord followed by
/// the diatonic chord it leads to, other than the tonic. Its numeral is read in the
/// key of that chord, then "/" and that chord's degree: A7 then Dm in C major is
/// "V7/ii", F#dim7 then G is "vii°7/V". A dominant's root is a fifth above its
/// target's, a leading-tone chord's a semitone below. `None` for anything else,
/// including a resolution elsewhere (a deceptive one, say), which takes a reading of
/// intent this does not try.
pub fn applied(r: &Reading, next: &Reading, key: Key) -> Option<String> {
    if diatonic(r, key) || !diatonic(next, key) {
        return None;
    }
    if matches!(
        next.quality,
        Quality::Diminished | Quality::HalfDiminished7 | Quality::Diminished7
    ) {
        return None;
    }
    let degree = (next.root.step.index() - key.tonic.step.index()).rem_euclid(7) as usize;
    if degree == 0 {
        return None;
    }
    let steps = (r.root.step.index() - next.root.step.index()).rem_euclid(7);
    let semis = (r.root.pitch_class() as i32 - next.root.pitch_class() as i32).rem_euclid(12);
    let dominant = matches!(
        r.quality,
        Quality::Major | Quality::Dominant7 | Quality::Dominant9
    ) && (steps, semis) == (4, 7);
    let leading = matches!(
        r.quality,
        Quality::Diminished | Quality::Diminished7 | Quality::HalfDiminished7
    ) && (steps, semis) == (6, 11);
    if !dominant && !leading {
        return None;
    }
    let local = Key {
        tonic: next.root,
        mode: if next.quality.is_minor_like() {
            Mode::Minor
        } else {
            Mode::Major
        },
    };
    let target = if next.quality.is_minor_like() {
        NUMERALS[degree].to_lowercase()
    } else {
        NUMERALS[degree].to_string()
    };
    Some(format!("{}/{target}", roman(r, local)))
}

/// Semitones above the tonic of each degree: the major scale, and natural minor.
const MAJOR: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
const MINOR: [i32; 7] = [0, 2, 3, 5, 7, 8, 10];
const NUMERALS: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];

fn roman(r: &Reading, key: Key) -> String {
    let degree = (r.root.step.index() - key.tonic.step.index()).rem_euclid(7) as usize;
    let actual = (r.root.pitch_class() as i32 - key.tonic.pitch_class() as i32).rem_euclid(12);
    let scale = match key.mode {
        Mode::Major => MAJOR,
        Mode::Minor => MINOR,
    };
    let mut shift = (actual - scale[degree] + 6).rem_euclid(12) - 6;
    // The raised seventh of minor is its leading tone: vii°, not #vii°.
    if key.mode == Mode::Minor && degree == 6 && shift == 1 {
        shift = 0;
    }
    let mut s = String::new();
    for _ in 0..shift.unsigned_abs() {
        s.push(if shift < 0 { 'b' } else { '#' });
    }
    let numeral = NUMERALS[degree];
    if r.quality.is_minor_like() {
        s.push_str(&numeral.to_lowercase());
    } else {
        s.push_str(numeral);
    }
    let triad = |inv: Option<u8>| match inv {
        Some(1) => "6",
        Some(2) => "64",
        _ => "",
    };
    let seventh = |inv: Option<u8>| match inv {
        Some(1) => "65",
        Some(2) => "43",
        Some(3) => "42",
        _ => "7",
    };
    let inv = r.inversion;
    let tail = match r.quality {
        Quality::Major | Quality::Minor => triad(inv).to_string(),
        Quality::Diminished => format!("°{}", triad(inv)),
        Quality::Augmented => format!("+{}", triad(inv)),
        Quality::Dominant7 | Quality::Minor7 => seventh(inv).to_string(),
        Quality::Major7 | Quality::MinorMajor7 => format!("M{}", seventh(inv)),
        Quality::HalfDiminished7 => format!("ø{}", seventh(inv)),
        Quality::Diminished7 => format!("°{}", seventh(inv)),
        Quality::Dominant9 | Quality::Minor9 => "9".into(),
        Quality::Major9 => "M9".into(),
        Quality::Power => "(no3)".into(),
        Quality::Sus2 => "(sus2)".into(),
        Quality::Sus4 => "(sus4)".into(),
        Quality::Dominant7Sus4 => "7(sus4)".into(),
        Quality::Major6 | Quality::Minor6 => "(add6)".into(),
        Quality::Add9 => "(add9)".into(),
    };
    s.push_str(&tail);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<PitchName> {
        s.split_whitespace()
            .map(|n| PitchName::of(format!("{n}4").parse().unwrap()))
            .collect()
    }

    fn best(s: &str) -> Reading {
        let n = names(s);
        identify(&n, n[0], 5).remove(0)
    }

    fn key(tonic: &str, mode: Mode) -> Key {
        Key {
            tonic: names(tonic)[0],
            mode,
        }
    }

    #[test]
    fn triads_and_sevenths_are_named_from_their_spelling() {
        assert_eq!(best("C E G").symbol, "C");
        assert_eq!(best("E G C").symbol, "C/E");
        assert_eq!(best("E G C").inversion, Some(1));
        assert_eq!(best("F# A D").symbol, "D/F#");
        assert_eq!(best("A C E").symbol, "Am");
        assert_eq!(best("B D F").symbol, "Bdim");
        assert_eq!(best("G B D F").symbol, "G7");
        assert_eq!(best("F G B D").symbol, "G7/F");
        assert_eq!(best("F G B D").inversion, Some(3));
        assert_eq!(best("B D F A").symbol, "Bm7b5");
        assert_eq!(best("C# E G Bb").symbol, "C#dim7");
        assert_eq!(best("C E G#").symbol, "Caug");
        assert_eq!(best("Ab C E").symbol, "Abaug");
        // The spelling, not the bass, says which note of an augmented triad is the root.
        let r = best("C E Ab");
        assert_eq!((r.symbol.as_str(), r.inversion), ("Abaug/C", Some(1)));
        let r = best("E Ab C");
        assert_eq!((r.symbol.as_str(), r.inversion), ("Abaug/E", Some(2)));
        assert_eq!(best("C E G#").inversion, Some(0));
        assert_eq!(best("C E G A").symbol, "C6");
        assert_eq!(best("A C E G").symbol, "Am7");
        assert_eq!(best("C G").symbol, "C5");
        assert_eq!(best("C F G").symbol, "Csus4");
    }

    #[test]
    fn missing_fifths_and_extra_notes_are_reported() {
        let r = best("G B F");
        assert_eq!(r.symbol, "G7");
        assert_eq!(r.missing, names("D"));
        let r = best("C E G D");
        assert!(r.symbol == "Cadd9", "{r:?}");
        let n = names("C E G F#");
        let all = identify(&n, n[0], 5);
        assert!(
            all.iter()
                .any(|r| r.symbol == "C" && r.extra == names("F#"))
        );
        assert!(identify(&names("C C"), names("C")[0], 5).is_empty());
    }

    #[test]
    fn respelled_tones_count_for_less() {
        // G# read as Ab: F minor over G#, below C augmented-ish readings of E G# C.
        let n = names("F G# C");
        let all = identify(&n, n[0], 5);
        assert_eq!(all[0].symbol, "Fm");
        assert_eq!(all[0].respelled, names("G#"));
        assert!(all[0].score < best("F Ab C").score);
    }

    #[test]
    fn roman_numerals_follow_the_key() {
        let c = key("C", Mode::Major);
        let a = key("A", Mode::Minor);
        assert_eq!(best("C E G").roman(c), "I");
        assert_eq!(best("B D F G").roman(c), "V65");
        assert_eq!(best("D F A C").roman(c), "ii7");
        assert_eq!(best("B D F").roman(c), "vii°");
        assert_eq!(best("Ab C Eb").roman(c), "bVI");
        assert_eq!(best("D F# A C").roman(c), "II7");
        assert_eq!(best("E G# B").roman(a), "V");
        assert_eq!(best("G# B D F").roman(a), "vii°7");
        assert_eq!(best("G B D").roman(a), "VII");
        assert_eq!(best("B D F A").roman(a), "iiø7");
        assert_eq!(best("C E G").roman(a), "III");
        assert_eq!(best("G C E").roman(c), "I64");
        assert_eq!(best("F G B D").roman(c), "V42");
    }

    #[test]
    fn applied_chords_are_read_in_the_key_they_lead_to() {
        let c = key("C", Mode::Major);
        let a = key("A", Mode::Minor);
        let applied = |x: &str, y: &str, k: Key| applied(&best(x), &best(y), k);
        assert_eq!(applied("A C# E G", "D F A", c).as_deref(), Some("V7/ii"));
        assert_eq!(applied("D F# A", "G B D", c).as_deref(), Some("V/V"));
        assert_eq!(applied("F# A C Eb", "G B D", c).as_deref(), Some("vii°7/V"));
        assert_eq!(applied("E G# B D", "A C E", c).as_deref(), Some("V7/vi"));
        assert_eq!(
            applied("C# E G Bb", "D F A", c).as_deref(),
            Some("vii°7/ii")
        );
        assert_eq!(applied("G B D F", "C E G", c), None, "V7 to I is V7");
        assert_eq!(applied("A C# E G", "F A C", c), None, "a deceptive move");
        assert_eq!(applied("C E G", "F A C", c), None, "I to IV is diatonic");
        assert_eq!(applied("E G# B", "A C E", a), None, "V to i");
        assert_eq!(
            applied("G B D", "C E G", a),
            None,
            "VII is diatonic in minor"
        );
        assert_eq!(applied("G B D F", "C E G", a), None);
        assert_eq!(applied("B D# F# A", "E G# B", a).as_deref(), Some("V7/V"));
        assert_eq!(
            applied("C# E G A", "D F A", c).as_deref(),
            Some("V65/ii"),
            "inversions are kept"
        );
    }
}
