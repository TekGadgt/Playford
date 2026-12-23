//! The theory engine (DESIGN §6) on scores written in PTF: chords, keys, regions
//! and checks on small pieces whose answers are known, and a property that analysis
//! of any score accounts for every note.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use std::collections::HashMap;

use edits::*;
use playford_core::*;
use playford_io::ptf;
use playford_theory::{Analysis, Options, Rule, analyze};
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
            (4, "1", "E/G#", Some("III6")),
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
        ("D7", Some("II7"))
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
}
