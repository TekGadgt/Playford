//! The theory engine (DESIGN §6) on scores written in PTF: chords, keys, regions
//! and checks on small pieces whose answers are known, and a property that analysis
//! of any score accounts for every note.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use std::collections::HashMap;

use edits::*;
use playford_core::*;
use playford_io::ptf;
use playford_theory::{
    Analysis, Options, PartPattern, Pattern, Rest, Rule, Texture, VoiceOptions, Weights, analyze,
    voice,
};
use proptest::prelude::*;

/// Four voices in C with mistakes written in on purpose.
const CHORALE: &str = r#"ptf 1
title "Test chorale"

part s "Soprano" clefs treble
part a "Alto" clefs treble
part t "Tenor" clefs treble8vb
part b "Bass" clefs bass

global 1-4: | time 4/4 key C major | | | |

s 1-4: | C5:4 C5:4 B4:4 C5:4 | C5:4 D5:4 B4:4 C5:4 | E4:2 C6:2 | B4:2 C5:2 |
a 1-4: | G4:4 A4:4 G4:4 G4:4 | E4:4 F4:4 F4:4 G4:4 | G4:2 A4:2 | E4:2 E4:2 |
t 1-4: | E4:4 F4:4 D4:4 E4:4 | G3:4 A3:4 B3:4 C4:4 | C4:2 F3:2 | B3:2 C4:2 |
b 1-4: | C3:4 F3:4 G3:4 C3:4 | C3:4 D3:4 G3:4 C3:4 | C3:2 F2:2 | G#2:2 A2:2 |
"#;

/// C major, then G major (with F sharps and its own cadence), then C again.
const MODULATE: &str = r#"ptf 1
part p "Piano" clefs treble bass
global 1-12: | time 4/4 key C major | | | | | | | | | | | |
p.1 1-12: | <E4 G4 C5>:2 <F4 A4 C5>:2 | <D4 G4 B4>:2 <E4 G4 C5>:2 | <F4 A4 D5>:2 <D4 G4 B4>:2 | <E4 G4 C5>:1 | <D4 G4 B4>:2 <D4 F#4 A4>:2 | <D4 G4 B4>:2 <E4 A4 C5>:2 | <D4 F#4 A4>:2 <C4 F#4 A4>:2 | <B3 D4 G4>:1 | <C4 E4 G4>:2 <C4 F4 A4>:2 | <B3 D4 G4>:2 <B3 D4 F4>:2 | <C4 E4 G4>:2 <B3 D4 F4>:2 | <C4 E4 G4>:1 |
p.2 1-12: | C3:2 F3:2 | G2:2 C3:2 | D3:2 G2:2 | C3:1 | G2:2 D3:2 | G2:2 A2:2 | D3:2 D3:2 | G2:1 | C3:2 F3:2 | G2:2 G2:2 | C3:2 G2:2 | C3:1 |
"#;

/// C major throughout, with one secondary dominant (D7 in bar 6).
const TONICIZE: &str = r#"ptf 1
part p "Piano" clefs treble bass
global 1-8: | time 4/4 key C major | | | | | | | |
p.1 1-8: | <E4 G4 C5>:1 | <F4 A4 C5>:2 <D4 G4 B4>:2 | <E4 G4 C5>:2 <E4 A4 C5>:2 | <F4 A4 D5>:2 <D4 G4 B4>:2 | <E4 G4 C5>:2 <F4 A4 C5>:2 | <F#4 A4 C5>:2 <D4 G4 B4>:2 | <E4 G4 C5>:2 <D4 F4 B4>:2 | <E4 G4 C5>:1 |
p.2 1-8: | C3:1 | F3:2 G2:2 | C3:2 A2:2 | D3:2 G2:2 | C3:2 F3:2 | D3:2 G2:2 | C3:2 G2:2 | C3:1 |
"#;

/// A minor, then a key signature change to G major in bar 4.
const MINOR: &str = r#"ptf 1
part v "Violin" clefs treble
part c "Cello" clefs bass
global 1-6: | time 3/4 key A minor | | | key G major | | |
v 1-6: | A4:4 C5:4 E5:4 | D5:4 B4:4 G#4:4 | A4:2. | B4:4 D5:4 G5:4 | F#5:4 E5:4 D5:4 | G5:2. |
c 1-6: | A2:2. | E3:2. | A2:2. | G2:2. | D3:2. | G2:2. |
"#;

fn run(text: &str, opts: &Options) -> (Document, Analysis) {
    let doc = ptf::load(text).unwrap_or_else(|e| panic!("{e:?}"));
    let a = analyze(doc.score(), opts);
    (doc, a)
}

fn regions(a: &Analysis) -> Vec<(i64, i64, String)> {
    a.regions
        .iter()
        .map(|r| (r.first_bar, r.last_bar, r.key.to_string()))
        .collect()
}

fn found(a: &Analysis) -> Vec<(String, i64, String)> {
    a.issues
        .iter()
        .map(|i| (i.rule.id().to_string(), i.at.bar, i.at.beat.clone()))
        .collect()
}

#[test]
fn chromatic_half_steps_are_not_augmented_leaps() {
    let text = r#"ptf 1
part pno "Piano" clefs treble bass
global 1-1: | time 4/4 key C major |
pno.1 1-1: | <G4 C5 E5>:2 <G4 C#5 E5>:2 |
pno.2 1-1: | C3:2 A2:2 |
"#;
    let (_, a) = run(text, &Options::default());
    assert!(
        !found(&a).iter().any(|(r, ..)| r == "augmented_interval"),
        "{:?}",
        found(&a)
    );
}

#[test]
fn a_chorale_is_named_and_its_mistakes_are_found() {
    let (doc, a) = run(CHORALE, &Options::default());
    assert_eq!(a.key[0].key.to_string(), "C major");
    assert!(a.key[0].matches_signature);
    let chords: Vec<(i64, &str, &str, Option<&str>)> = a
        .chords
        .iter()
        .map(|c| {
            (
                c.at.bar,
                c.at.beat.as_str(),
                c.symbol.as_str(),
                c.roman.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        chords,
        [
            (1, "1", "C", Some("I")),
            (1, "2", "F", Some("IV")),
            (1, "3", "G", Some("V")),
            (1, "4", "C", Some("I")),
            (2, "2", "Dm", Some("ii")),
            (2, "3", "G7", Some("V7")),
            (2, "4", "C5", Some("I(no3)")),
            (3, "1", "C", Some("I")),
            (3, "3", "F", Some("IV")),
            (4, "1", "E/G#", Some("V6/vi")),
            (4, "3", "Am", Some("vi")),
        ]
    );
    let f = |r: &str, bar: i64, beat: &str| (r.to_string(), bar, beat.to_string());
    assert_eq!(
        found(&a),
        [
            f("parallel_fifths", 2, "2"),
            f("parallel_octaves", 2, "2"),
            f("unresolved_seventh", 2, "3"),
            f("parallel_octaves", 2, "4"),
            f("voice_crossing", 3, "1"),
            f("parallel_octaves", 3, "3"),
            f("spacing", 3, "3"),
            f("spacing", 3, "3"),
            f("large_leap", 3, "3"),
            f("outside_comfortable_range", 3, "3"),
            f("outside_comfortable_range", 3, "3"),
            f("augmented_interval", 4, "1"),
            f("augmented_interval", 4, "1"),
            f("large_leap", 4, "1"),
            f("parallel_octaves", 4, "3"),
        ]
    );
    // Issues point at the notes they are about.
    let s = doc.score();
    let fifths = &a.issues[0];
    let pitches: Vec<String> = fifths
        .notes
        .iter()
        .map(|n| s.note(*n).unwrap().pitch.to_string())
        .collect();
    assert_eq!(pitches, ["G3", "A3", "C3", "D3"]);
    assert!(fifths.message.contains("Tenor") && fifths.message.contains("Bass"));

    // Checks can be turned off.
    let mut opts = Options::default();
    opts.rules.turn_off(Rule::ParallelOctaves);
    opts.rules.turn_off(Rule::OutsideComfortableRange);
    let (_, quiet) = run(CHORALE, &opts);
    assert_eq!(quiet.issues.len(), a.issues.len() - 6);
    assert!(quiet.issues.iter().all(|i| i.rule != Rule::ParallelOctaves));
}

#[test]
fn key_regions_follow_modulations_but_not_tonicizations() {
    let (_, a) = run(MODULATE, &Options::default());
    assert_eq!(
        regions(&a),
        [
            (1, 4, "C major".to_string()),
            (5, 8, "G major".to_string()),
            (9, 12, "C major".to_string()),
        ]
    );
    let roman = |bar: i64, beat: &str| {
        a.chords
            .iter()
            .find(|c| c.at.bar == bar && c.at.beat == beat)
            .and_then(|c| c.roman.clone())
            .unwrap()
    };
    assert_eq!(roman(1, "3"), "IV");
    assert_eq!(roman(7, "3"), "V7");
    assert_eq!(roman(8, "1"), "I");

    let (_, a) = run(TONICIZE, &Options::default());
    assert_eq!(regions(&a), [(1, 8, "C major".to_string())]);
    let d7 = a.chords.iter().find(|c| c.at.bar == 6).unwrap();
    assert_eq!(
        (d7.symbol.as_str(), d7.roman.as_deref()),
        ("D7", Some("V7/V"))
    );
}

#[test]
fn minor_keys_and_key_signature_changes() {
    let (_, a) = run(MINOR, &Options::default());
    assert_eq!(
        regions(&a),
        [(1, 3, "A minor".to_string()), (4, 6, "G major".to_string())]
    );
    let e = a.chords.iter().find(|c| c.symbol == "E").unwrap();
    assert_eq!(e.roman.as_deref(), Some("V"));
    // A scale passing over a held chord is not an unresolved leading tone.
    assert!(
        a.issues
            .iter()
            .all(|i| i.rule != Rule::UnresolvedLeadingTone)
    );

    // Some bars only.
    let doc = ptf::load(MINOR).unwrap();
    let s = doc.score();
    let opts = Options {
        bars: Some(s.measure_index_for_number(4).unwrap()..s.measure_count()),
        ..Options::default()
    };
    let a = analyze(s, &opts);
    assert_eq!(a.bars, (4, 6));
    assert_eq!(a.key[0].key.to_string(), "G major");
    assert!(a.slices.iter().all(|sl| sl.at.bar >= 4));
}

#[test]
fn an_empty_score_has_no_key() {
    let doc =
        ptf::load("ptf 1\npart p \"Piano\" clefs treble\nglobal 1-2: | | |\np 1-2: | R | R |\n")
            .unwrap();
    let a = analyze(doc.score(), &Options::default());
    assert!(a.key.is_empty() && a.slices.is_empty() && a.chords.is_empty());
    assert!(a.text(true).contains("Nothing sounds"));
}

fn write_chords(doc: &mut Document, opts: &Options) -> ScoreDiff {
    let before = doc.score().clone();
    let Some(command) = analyze(&before, opts).harmony_command(&before) else {
        assert_eq!(before.measure_count(), 0);
        return diff(&before, &before);
    };
    doc.apply(&Transaction {
        label: String::new(),
        commands: vec![command],
    })
    .unwrap_or_else(|e| panic!("{e}"));
    diff(&before, doc.score())
}

#[test]
fn chords_are_written_as_spans_and_written_ones_are_kept() {
    let text = MODULATE.replace(
        "p.1 1-12:",
        "harmony 1-2: | {key C major} C=I:2{cad authentic conf 70} F:2 | r:1 |\np.1 1-12:",
    );
    let mut doc = ptf::load(&text).unwrap_or_else(|e| panic!("{e:?}"));
    let opts = Options {
        bars: Some(0..2),
        ..Default::default()
    };
    write_chords(&mut doc, &opts);
    let s = doc.score();
    let spans = s.harmony_spans();
    let got: Vec<_> = spans
        .iter()
        .map(|(_, h)| {
            let h = &h.harmony;
            format!("{} {}", h.symbol, h.roman.as_deref().unwrap_or("-"))
        })
        .collect();
    assert_eq!(got, ["C I", "F IV", "G V", "C I"]);
    // The span written by hand keeps what was written on it, and gains notes.
    let first = &spans[0].1.harmony;
    assert_eq!(first.cadence, Some(Cadence::Authentic));
    assert_eq!(first.confidence, Some(70));
    assert_eq!(first.notes.len(), 4);
    for n in &first.notes {
        assert!(s.note(*n).is_some());
    }
    // Bars outside the range are left alone, and writing again changes nothing.
    assert!(
        spans
            .iter()
            .all(|(_, h)| s.measure_index(h.end.measure) < Some(2))
    );
    assert!(write_chords(&mut doc, &opts).changes.is_empty());
}

/// A progression in C, with nothing written yet.
const PROGRESSION: &str = r#"ptf 1
part pno "Piano" clefs treble bass
global 1-4: | time 4/4 key C major | | | |
harmony 1-4: | {key C major} C=I:2 Am=vi:2 | F=IV:2 Dm7=ii7:2 | G7=V7:1 | C=I:2 r:2 |
pno.1 1-4: | R | R | R | R |
pno.2 1-4: | R | R | R | R |
"#;

fn voiced(text: &str, chorale: bool) -> Document {
    let mut doc = ptf::load(text).unwrap_or_else(|e| panic!("{e:?}"));
    let s = doc.score();
    let p = s.parts().next().unwrap();
    let (upper, lower) = (p.staves[0], p.staves[1]);
    let texture = if chorale {
        Texture::chorale(upper, lower)
    } else {
        Texture::keyboard(upper, lower)
    };
    let opts = VoiceOptions {
        bars: None,
        texture,
        weights: Weights::default(),
        around: None,
        rests: Vec::new(),
        patterns: Vec::new(),
    };
    let v = voice(s, &opts).unwrap();
    assert!(v.skipped.is_empty() && v.moved == 0);
    doc.apply(&v.transaction).unwrap_or_else(|e| panic!("{e}"));
    doc
}

#[test]
fn harmony_is_voiced_for_piano_and_for_four_voices() {
    let doc = voiced(PROGRESSION, false);
    let text = ptf::write(doc.score(), &ptf::WriteOptions::default());
    assert!(
        text.contains("| <C4 E4 G4>:2 <C4 E4 A4>:2 | <C4 F4 A4>:2 <C4 F4 A4>:2 | <B3 F4 G4>:1 | <C4 E4 G4>:2 r:2 |"),
        "{text}"
    );
    assert!(
        text.contains("| C3:2 A2:2 | F3:2 D3:2 | G2:1 | C3:2 r:2 |"),
        "{text}"
    );

    // Four voices: the analysis reads back the chords written, and the checks find
    // nothing wrong.
    let doc = voiced(PROGRESSION, true);
    let a = analyze(doc.score(), &Options::default());
    let symbols: Vec<&str> = a.chords.iter().map(|c| c.symbol.as_str()).collect();
    assert_eq!(symbols, ["C", "Am", "F", "Dm7", "G7", "C"]);
    assert!(a.issues.is_empty(), "{:?}", a.issues);
}

#[test]
fn held_chords_tie_over_bar_lines_and_voices_in_use_are_refused() {
    let text = PROGRESSION.replace(
        "harmony 1-4: | {key C major} C=I:2 Am=vi:2 | F=IV:2 Dm7=ii7:2 | G7=V7:1 | C=I:2 r:2 |",
        "harmony 1-4: | C:2 G:2 | ~:1 | ~:4 F:2. | C:1 |",
    );
    let doc = voiced(&text, false);
    let out = ptf::write(doc.score(), &ptf::WriteOptions::default());
    assert!(
        out.contains("piano.2 1-4: | C3:2 G3:2~ | G3:1~ | G3:4 F3:2. | C3:1 |"),
        "{out}"
    );

    let busy = text.replace(
        "pno.2 1-4: | R | R | R | R |",
        "pno.2 1-4: | R | R | R | R |\npno.2/v2 1-4: | R | C3:1 | R | R |",
    );
    let doc = ptf::load(&busy).unwrap_or_else(|e| panic!("{e:?}"));
    let p = doc.score().parts().next().unwrap();
    let opts = VoiceOptions {
        bars: None,
        texture: Texture::keyboard(p.staves[0], p.staves[1]),
        weights: Weights::default(),
        around: None,
        rests: Vec::new(),
        patterns: Vec::new(),
    };
    let e = voice(doc.score(), &opts).unwrap_err();
    assert!(
        e.contains("bar 2 has music in voice 2 of Piano staff 2"),
        "{e}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Analysis of any score succeeds, its slices follow each other without overlap
    /// inside the bars, every note sounds in slices for exactly its own length, and
    /// every ID it reports is in the score.
    #[test]
    fn analysis_accounts_for_every_note(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        let s = doc.score();
        let a = analyze(s, &Options::default());
        for w in a.slices.windows(2) {
            prop_assert!(w[0].start + w[0].duration <= w[1].start);
        }
        let mut heard: HashMap<NoteId, Fraction> = HashMap::new();
        for sl in &a.slices {
            prop_assert!(sl.duration.is_positive());
            prop_assert!(!sl.notes.is_empty());
            for n in &sl.notes {
                *heard.entry(n.note).or_insert(Fraction::ZERO) += sl.duration;
                prop_assert_eq!(s.note_event(n.note), Some(n.event));
            }
        }
        let notes = sorted_notes(s);
        prop_assert_eq!(heard.len(), notes.len());
        for n in notes {
            let ev = s.event(s.note_event(n).unwrap()).unwrap();
            prop_assert_eq!(heard[&n], s.event_duration(ev));
        }
        for i in &a.issues {
            for e in &i.events {
                prop_assert!(s.event(*e).is_some());
            }
            for n in &i.notes {
                prop_assert!(s.note(*n).is_some());
            }
        }
        let json = serde_json::to_string(&a).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        prop_assert!(parsed.is_object(), "not an object");
        let _ = a.text(true);
    }

    /// The chords of any score can be written into it as spans, one for each chord,
    /// and writing them again changes nothing.
    #[test]
    fn chords_can_always_be_written(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        let opts = Options::default();
        let chords = analyze(doc.score(), &opts).chords.len();
        write_chords(&mut doc, &opts);
        let spans = doc.score().harmony_spans();
        prop_assert!(spans.len() <= chords);
        prop_assert!(validate(doc.score()).is_empty());
        let d = write_chords(&mut doc, &opts);
        prop_assert!(d.changes.is_empty(), "{:?}", d.changes);
    }

    /// The harmony of any score can be voiced into the piano, as chords or as four
    /// voices, resting for some bars or not, in any pattern, unless a voice the texture does not write
    /// is in use; the result is valid, and every voiced chord sounds.
    #[test]
    fn harmony_can_always_be_voiced(
        ops in prop::collection::vec(op_strategy(), 1..40),
        chorale in any::<bool>(),
        rest in prop::option::of((0usize..6, 1usize..4)),
        pattern in prop::sample::select(vec!["held", "repeated 8", "broken 16", "broken down 8", "alberti 8", "alberti 4."]),
    ) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        let s = doc.score();
        let Some(p) = s.parts().find(|p| p.name == "Piano") else { return Ok(()) };
        let (upper, lower) = (p.staves[0], p.staves[1]);
        let texture = if chorale {
            Texture::chorale(upper, lower)
        } else {
            Texture::keyboard(upper, lower)
        };
        let rests = match rest {
            Some((a, n)) => vec![Rest { part: p.id, bars: a..a + n }],
            None => Vec::new(),
        };
        let opts = VoiceOptions { bars: None, texture, weights: Weights::default(), around: None, rests,
            patterns: vec![PartPattern { part: None, pattern: Pattern::parse(pattern).unwrap() }] };
        let v = match voice(s, &opts) {
            Ok(v) => v,
            Err(e) => {
                prop_assert!(e.contains("has music in voice") || e.contains("no bars"), "{e}");
                return Ok(());
            }
        };
        doc.apply(&v.transaction).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert!(validate(doc.score()).is_empty());
        let sounding = v.voicings.iter().filter(|v| !v.pitches.is_empty()).count();
        let a = analyze(doc.score(), &Options::default());
        prop_assert!(sounding == 0 || !a.slices.is_empty());
    }
}

/// The progression an agent found confusing: C Am | Dm7 G7 | Em A7 | Dm, in C major.
const SHORT_ENDING: &str = r#"ptf 1
part p "Piano" clefs treble bass
global 1-4: | time 4/4 key C major | | | |
p.1 1-4: | <C4 E4 G4>:2 <C4 E4 A4>:2 | <C4 F4 A4>:2 <B3 F4 G4>:2 | <B3 E4 G4>:2 <C#4 E4 G4>:2 | <A3 D4 F4>:1 |
p.2 1-4: | C3:2 A2:2 | D3:2 G3:2 | E3:2 A2:2 | D3:1 |
"#;

#[test]
fn a_named_mode_breaks_ties_and_a_tonicization_is_not_a_key() {
    let (_, a) = run(SHORT_ENDING, &Options::default());
    // A minor fits a little better, but the signature says C major.
    assert_eq!(a.key[0].key.to_string(), "C major");
    assert!(a.key[0].matches_signature);
    assert!(
        a.key
            .iter()
            .filter(|e| e.key.to_string() == "A minor")
            .all(|e| !e.matches_signature)
    );
    assert!(
        a.text(false)
            .contains("The signature breaks a near tie with A minor")
    );
    // Em A7 | Dm is a tonicization of ii, not a key of its own: A7 is V7/ii.
    assert_eq!(regions(&a), [(1, 4, "C major".to_string())]);
    let roman = |bar: i64, beat: &str| {
        a.chords
            .iter()
            .find(|c| c.at.bar == bar && c.at.beat == beat)
            .and_then(|c| c.roman.clone())
            .unwrap()
    };
    assert_eq!(roman(3, "3"), "V7/ii");
    assert_eq!(roman(4, "1"), "ii");
}

#[test]
fn a_region_is_never_a_single_bar() {
    // Two bars of C, then one of D minor that is not explained by C (a Bb).
    let text = r#"ptf 1
part p "Piano" clefs treble bass
global 1-3: | time 4/4 key C major | | |
p.1 1-3: | <C4 E4 G4>:1 | <B3 F4 G4>:1 | <A3 D4 F4>:2 <Bb3 D4 G4>:2 |
p.2 1-3: | C3:1 | G2:1 | D3:2 G2:2 |
"#;
    let (_, a) = run(text, &Options::default());
    assert!(
        a.regions.iter().all(|r| r.last_bar > r.first_bar),
        "{:?}",
        regions(&a)
    );
}

/// A wind quintet's melody in the flute, the other four voicing the chords, with the
/// bassoon resting in bar 2 and the oboe in bars 3 and 4.
const TACET: &str = r#"ptf 1
part fl "Flute"
part ob "Oboe"
part cl "Clarinet in B flat" transpose 1/2
part hn "Horn in F" transpose 5/7
part bn "Bassoon" clefs bass
global 1-4: | time 4/4 key C major | | | |
harmony 1-4: | C:2 F:2 | G7:1 | Am:2 Dm:2 | G7:2 C:2 |
fl 1-4: | E5:2 F5:2 | D5:1 | C5:2 D5:2 | B4:2 C5:2 |
"#;

#[test]
fn parts_that_rest_leave_the_chord_to_the_others() {
    let mut doc = ptf::load(TACET).unwrap_or_else(|e| panic!("{e:?}"));
    let s = doc.score();
    let parts: Vec<PartId> = s.parts().skip(1).map(|p| p.id).collect();
    let texture = Texture::for_parts(s, &parts, false).unwrap();
    let rests = ["Bassoon: 2", "oboe: 3-4"]
        .iter()
        .map(|r| Rest::parse(s, r).unwrap())
        .collect();
    let opts = VoiceOptions {
        bars: None,
        texture,
        weights: Weights::default(),
        around: None,
        rests,
        patterns: Vec::new(),
    };
    let v = voice(s, &opts).unwrap();
    assert!(v.skipped.is_empty(), "{:?}", v.skipped);
    doc.apply(&v.transaction).unwrap_or_else(|e| panic!("{e}"));
    let out = ptf::save(&doc);
    let line = |name: &str| {
        out.lines()
            .find(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("{out}"))
            .to_string()
    };
    // Rests where the parts sit out; music everywhere else.
    let bassoon = line("bassoon");
    let cells: Vec<&str> = bassoon.split('|').map(str::trim).collect();
    assert!(cells[2].starts_with("R@"), "{bassoon}");
    assert!(
        !cells[1].starts_with('R') && !cells[3].starts_with('R'),
        "{bassoon}"
    );
    let oboe = line("oboe");
    let cells: Vec<&str> = oboe.split('|').map(str::trim).collect();
    assert!(
        cells[3].starts_with("R@") && cells[4].starts_with("R@"),
        "{oboe}"
    );
    // In bar 2 the horn, lowest of those playing, has the G7's root.
    let horn = line("horn");
    let bar2 = horn.split('|').nth(2).unwrap().trim();
    assert!(bar2.starts_with('G'), "{horn}");
    // Every chord still has its third and seventh, and the checks find nothing.
    let a = analyze(doc.score(), &Options::default());
    assert!(a.issues.is_empty(), "{:?}", a.issues);
    for v in &v.voicings {
        assert!(v.pitches.len() + v.resting.len() == 4);
    }
}

#[test]
fn a_chord_held_through_a_rest_is_tied_in_the_parts_that_play_on() {
    let mut doc = ptf::load(
        "ptf 1\npart fl \"Flute\"\npart ob \"Oboe\"\npart bn \"Bassoon\" clefs bass\n\
         global 1-3: | time 4/4 key C major | | |\n\
         harmony 1-3: | C:1 | ~:1 | G7:2 C:2 |\n\
         fl 1-3: | E5:1 | E5:2 D5:2 | C5:1 |\n",
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let before = doc.score().clone();
    let s = &before;
    let parts: Vec<PartId> = s.parts().skip(1).map(|p| p.id).collect();
    let opts = VoiceOptions {
        bars: None,
        texture: Texture::for_parts(s, &parts, false).unwrap(),
        weights: Weights::default(),
        around: None,
        rests: vec![Rest::parse(s, "Oboe: 2").unwrap()],
        patterns: Vec::new(),
    };
    let v = voice(s, &opts).unwrap();
    doc.apply(&v.transaction).unwrap_or_else(|e| panic!("{e}"));
    let out = ptf::save(&doc);
    let bassoon = out.lines().find(|l| l.starts_with("bassoon")).unwrap();
    let oboe = out.lines().find(|l| l.starts_with("oboe")).unwrap();
    // The C goes on in the bassoon, tied into bar 2, while the oboe stops.
    assert!(bassoon.contains("C3:1~"), "{bassoon}");
    assert!(
        oboe.split('|').nth(2).unwrap().trim().starts_with("R@"),
        "{oboe}"
    );
    assert!(!oboe.contains('~'), "{oboe}");
    // A part that is not being voiced cannot rest.
    let mut wrong = opts.clone();
    wrong.rests = vec![Rest::parse(s, "Flute: 1").unwrap()];
    let e = voice(s, &wrong).unwrap_err();
    assert!(
        e.contains("Flute rests, but it is not one of the parts"),
        "{e}"
    );
    assert!(Rest::parse(s, "Oboe 2").unwrap_err().contains("a colon"));
    assert!(
        Rest::parse(s, "Oboe: 9")
            .unwrap_err()
            .contains("bar 9 does not exist")
    );
}

/// A live run's chords for a flute melody (I I6 ii6 V65/V V7 I in F), voiced in the
/// other four. The melody moves between chord changes, and reaches the sevenths of
/// both dominants itself: the voices must follow it there.
const FLUTE_TUNE: &str = r#"ptf 1
part fl "Flute"
part ob "Oboe"
part cl "Clarinet"
part hn "Horn"
part bn "Bassoon" clefs bass
global 1-4: | time 3/4 key F major | | | |
harmony 1-4: | F:2 F/A:4 | Gm/Bb:2 G7/B:4 | C7:2. | F:2. |
fl 1-4: | A5:4 C6:4 A5:4 | G5:2 F5:4 | E5:4 G5:4 Bb5:4 | A5:2. |
"#;

#[test]
fn the_voices_follow_the_melody_between_chord_changes() {
    let mut doc = ptf::load(FLUTE_TUNE).unwrap_or_else(|e| panic!("{e:?}"));
    let s = doc.score().clone();
    let parts: Vec<PartId> = s.parts().skip(1).map(|p| p.id).collect();
    let opts = VoiceOptions {
        bars: None,
        texture: Texture::for_parts(&s, &parts, false).unwrap(),
        weights: Weights::default(),
        around: None,
        rests: Vec::new(),
        patterns: Vec::new(),
    };
    let v = voice(&s, &opts).unwrap();
    doc.apply(&v.transaction).unwrap_or_else(|e| panic!("{e}"));
    // No direct octave into the flute's leap, no seventh left hanging or doubled,
    // and no gap of more than an octave under the flute's B flat.
    let a = analyze(doc.score(), &Options::default());
    assert!(a.issues.is_empty(), "{:?}", a.issues);
    // The bass climbs by step from the I6 to the dominant: A, B flat, B, C.
    let bass: Vec<i32> = v.voicings.iter().map(|v| v.pitches[0].midi()).collect();
    for pair in bass[1..5].windows(2) {
        assert!(pair[1] - pair[0] == 1, "{bass:?}");
    }
}

/// A violin tune over a piano: the right hand in figures, the left hand under it.
const ACCOMPANIED: &str = r#"ptf 1
part vln "Violin"
part pno "Piano" clefs treble bass
global 1-2: | time 4/4 key C major | |
harmony 1-2: | C:2 Am:2 | G7:2 C:2 |
vln 1-2: | E5:2 C5:2 | D5:2 C5:2 |
"#;

fn figured(pattern: &str) -> (String, playford_theory::Voiced) {
    let mut doc = ptf::load(ACCOMPANIED).unwrap_or_else(|e| panic!("{e:?}"));
    let s = doc.score().clone();
    let piano = s.parts().nth(1).unwrap();
    let opts = VoiceOptions {
        bars: None,
        texture: Texture::keyboard(piano.staves[0], piano.staves[1]),
        weights: Weights::default(),
        around: None,
        rests: Vec::new(),
        patterns: vec![PartPattern::parse(&s, pattern).unwrap()],
    };
    let v = voice(&s, &opts).unwrap();
    doc.apply(&v.transaction).unwrap_or_else(|e| panic!("{e}"));
    assert!(validate(doc.score()).is_empty());
    let out = ptf::write(doc.score(), &ptf::WriteOptions::default());
    (out, v)
}

fn line_of(out: &str, name: &str) -> String {
    out.lines()
        .find(|l| l.starts_with(name))
        .unwrap_or_else(|| panic!("{out}"))
        .to_string()
}

#[test]
fn an_alberti_right_hand_over_a_held_bass() {
    let (out, v) = figured("Piano: alberti 8");
    let rh = line_of(&out, "piano.1");
    let lh = line_of(&out, "piano.2");
    let bar1: Vec<&str> = rh.split('|').nth(1).unwrap().split_whitespace().collect();
    assert_eq!(bar1.len(), 8, "{rh}");
    // Low, high, middle, high for each chord, starting again at the Am.
    let at = |i: usize| bar1[i].split(':').next().unwrap();
    assert_eq!(at(1), at(3));
    assert_eq!(at(5), at(7));
    assert!(at(0) < at(1) || at(0).len() == 2, "{rh}");
    // The bass, a single voice, holds.
    assert_eq!(
        lh.split('|').nth(1).unwrap().split_whitespace().count(),
        2,
        "{lh}"
    );
    // The checks are to read the chords under the figure.
    assert!(v.held.is_some());
}

#[test]
fn repeated_chords_strike_every_line_again() {
    let (out, v) = figured("repeated 4");
    for line in ["piano.1", "piano.2"] {
        let l = line_of(&out, line);
        assert_eq!(l.split('|').nth(1).unwrap().matches(':').count(), 4, "{l}");
        assert!(!l.contains('~'), "{l}");
    }
    assert!(line_of(&out, "piano.1").contains("<"), "{out}");
    // Repeated chords are still chords: nothing to check differently.
    assert!(v.held.is_none());
}

#[test]
fn a_pattern_must_name_a_part_being_voiced() {
    let doc = ptf::load(ACCOMPANIED).unwrap();
    let s = doc.score();
    let piano = s.parts().nth(1).unwrap();
    let opts = VoiceOptions {
        bars: None,
        texture: Texture::keyboard(piano.staves[0], piano.staves[1]),
        weights: Weights::default(),
        around: None,
        rests: Vec::new(),
        patterns: vec![PartPattern::parse(s, "Violin: alberti 8").unwrap()],
    };
    let e = voice(s, &opts).unwrap_err();
    assert!(
        e.contains("Violin has a pattern, but it is not one of the parts"),
        "{e}"
    );
    assert!(
        PartPattern::parse(s, "Cello: alberti")
            .unwrap_err()
            .contains("no part is named")
    );
}

/// Horn and bassoon in octaves, in a quintet and in a larger score.
fn octaves_found(extra_parts: usize) -> bool {
    octaves_grouped(extra_parts, None)
}

fn octaves_grouped(extra_parts: usize, groups: Option<&str>) -> bool {
    let mut text = String::from(
        "ptf 1\npart fl \"Flute\"\npart ob \"Oboe\"\npart cl \"Clarinet\"\npart hn \"Horn\"\npart bn \"Bassoon\" clefs bass\n",
    );
    for i in 0..extra_parts {
        text += &format!("part x{i} \"Violin {}\"\n", i + 1);
    }
    if let Some(g) = groups {
        text += &format!("groups {g}\n");
    }
    text += "global 1: | time 4/4 key C major |\n\
             hn 1: | C4:2 D4:2 |\n\
             bn 1: | C3:2 D3:2 |\n";
    let (_, a) = run(&text, &Options::default());
    a.issues.iter().any(|i| i.rule == Rule::ParallelOctaves)
}

#[test]
fn chamber_music_is_one_texture_and_larger_scores_go_by_family() {
    // A wind quintet's horn is brass, the rest woodwinds: it is still checked
    // against them.
    assert!(octaves_found(0));
    assert!(octaves_found(3), "an octet is chamber music");
    // Past an octet, doublings across families are orchestration.
    assert!(!octaves_found(4));
}

#[test]
fn the_score_can_say_which_parts_are_checked_together() {
    // The horn set apart from the quintet: its octaves with the bassoon are allowed.
    assert!(!octaves_grouped(0, Some("hn | fl ob cl bn")));
    // In a large score, horn and bassoon grouped together are checked together.
    assert!(octaves_grouped(4, Some("hn bn")));
    // Parts in no group follow the default.
    assert!(octaves_grouped(0, Some("fl ob")));
}

#[test]
fn awkward_leaps_are_a_hint_when_asked_for() {
    // A minor seventh, a sixth, a diminished octave and a major seventh.
    let text = "ptf 1\npart vln \"Violin\"\nglobal 1-2: | time 4/4 key C major | |\n\
                vln 1-2: | C4:4 Bb4:4 D4:4 B4:4 | C#4:4 C5:4 C4:4 B4:4 |\n";
    let awkward = |opts: &Options| {
        let (_, a) = run(text, opts);
        a.issues
            .iter()
            .filter(|i| i.rule == Rule::AwkwardLeap)
            .map(|i| (i.severity, i.message.clone()))
            .collect::<Vec<_>>()
    };
    assert!(awkward(&Options::default()).is_empty(), "off by default");
    let mut opts = Options::default();
    opts.rules.turn_on(Rule::AwkwardLeap);
    let found = awkward(&opts);
    let messages: Vec<&str> = found.iter().map(|(_, m)| m.as_str()).collect();
    assert_eq!(
        messages,
        [
            "Violin leaps a minor seventh from C4 to B♭4.",
            // Down a seventh is a seventh too.
            "Violin leaps a minor seventh from B4 to C♯4.",
            "Violin leaps a diminished octave from C♯4 to C5.",
            "Violin leaps a major seventh from C4 to B4.",
        ]
    );
    assert!(
        found
            .iter()
            .all(|(s, _)| *s == playford_theory::Severity::Info)
    );
}
