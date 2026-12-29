//! PTF: loading, writing, round trips and error reports.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use edits::*;
use playford_core::*;
use playford_io::ptf::{self, IdMode, PtfError, WriteOptions};
use proptest::prelude::*;

const MINUET: &str = r#"ptf 1
title "Minuet in G"
composer "Anon."

part vln "Violin" clefs treble
part pno "Piano" clefs treble bass

global 0-3: | pickup 1/4 time 3/4 key G major | | | |

vln 0-3:   | D5:4 | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F#5:8] G5:2 |
pno.1 0-3: | r:4 | <G4 B4 D5>:2. | <G4 B4 D5>:2 r:4 | R |
pno.2 0-3: | r:4 | G3:2. | R | R |
"#;

fn load(text: &str) -> Document {
    ptf::load(text).unwrap_or_else(|e| {
        panic!(
            "load failed:\n{}",
            e.iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        )
    })
}

fn errors(text: &str) -> Vec<PtfError> {
    match ptf::load(text) {
        Ok(_) => panic!("expected errors loading:\n{text}"),
        Err(e) => e,
    }
}

fn plain(score: &Score) -> String {
    ptf::write(score, &WriteOptions::default())
}

fn with(ids: IdMode) -> WriteOptions {
    WriteOptions {
        ids,
        ..WriteOptions::default()
    }
}

#[test]
fn minuet_loads_and_writes_canonically() {
    let doc = load(MINUET);
    let score = doc.score();
    assert_eq!(score.measure_count(), 4);
    assert!(score.has_pickup());
    assert_eq!(
        score.key_signature_at(2),
        KeySignature::new(1, Some(Mode::Major))
    );
    assert_eq!(
        plain(score),
        r#"ptf 1
title "Minuet in G"
composer "Anon."

part violin "Violin" clefs treble
part piano "Piano" clefs treble bass

global 0-3:  | pickup 1/4 time 3/4 key G major | | | |
violin 0-3:  | D5:4 | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F#5:8] G5:2 |
piano.1 0-3: | R | <G4 B4 D5>:2. | <G4 B4 D5>:2 r:4 | R |
piano.2 0-3: | R | G3:2. | R | R |
"#
    );
}

#[test]
fn save_is_lossless() {
    let doc = load(MINUET);
    let text = ptf::save(&doc);
    assert!(text.contains("next-id "));
    assert!(text.contains("D5:4@e10n11"), "{text}");
    let again = load(&text);
    assert_eq!(again.score(), doc.score());
    assert_eq!(again.next_id(), doc.next_id());
    assert_eq!(ptf::save(&again), text);
}

#[test]
fn ties_join_the_same_pitch_in_the_next_event() {
    let doc = load(
        "part a \"A\"\nglobal 1-2: | time 2/4 | |\na 1-2: | <C4~ E4 G4>:2 | <C4 E4>:4~ <C4 E4>:4 |",
    );
    let s = doc.score();
    let tied: Vec<String> = s
        .staves()
        .flat_map(|st| s.measures().map(move |m| (st.id, m.id)))
        .flat_map(|(st, m)| {
            s.voice(st, m, 1)
                .unwrap()
                .iter()
                .copied()
                .collect::<Vec<_>>()
        })
        .flat_map(|e| s.event(e).unwrap().notes().cloned().collect::<Vec<_>>())
        .filter(|n| n.tie_to.is_some())
        .map(|n| n.pitch.to_string())
        .collect();
    assert_eq!(tied, ["C4", "C4", "E4"]);
    assert!(plain(s).contains("| <C4~ E4 G4>:2 | <C4 E4>:4~ <C4 E4>:4 |"));
}

#[test]
fn unusual_tie_targets_are_written_explicitly() {
    // Tie Gb4 to the Gb4 of the chord, then respell the first note as F#4: the tie
    // still goes to Gb4, although a plain ~ would now pick the chord's F#4.
    let mut doc = load("part a \"A\"\na 1-2: | Gb4:1~ | <F#4 Gb4>:1 |");
    let s = doc.score();
    let staff = s.staves().next().unwrap().id;
    let first = s.voice(staff, s.measure_id_at(0).unwrap(), 1).unwrap()[0];
    let note = doc.score().event(first).unwrap().notes().next().unwrap().id;
    let tx = Transaction::single(
        serde_json::from_value(
            serde_json::json!({"command": "set_pitch", "note": {"note": note}, "pitch": "F#4"}),
        )
        .unwrap(),
    );
    doc.apply(&tx).unwrap();
    let saved = ptf::save(&doc);
    assert!(saved.contains("F#4:1~n"), "{saved}");
    assert_eq!(load(&saved).score(), doc.score());
    // Without IDs the plain rule applies, which still gives a valid score.
    let plain_text = plain(doc.score());
    assert!(
        plain_text.contains("| F#4:1~ | <F#4 Gb4>:1 |"),
        "{plain_text}"
    );
    load(&plain_text);

    let errs = errors("part a \"A\"\na 1-2: | C4:1~n99 | C4:1 |");
    assert!(errs[0].message.contains("goes to n99"));
}

#[test]
fn other_voices_may_be_absent() {
    let doc = load("part a \"A\"\na 1-2: | C5:1 | D5:1 |\na/v2 1-2: | | E4:2 r!:2 |");
    let s = doc.score();
    let staff = s.staves().next().unwrap().id;
    let m: Vec<_> = s.measures().map(|m| m.id).collect();
    assert!(s.voice(staff, m[0], 2).is_none());
    assert_eq!(s.voice(staff, m[1], 2).unwrap().len(), 2);
    assert!(
        plain(s).contains("a/v2 1-2:   | | E4:2 r!:2 |"),
        "{}",
        plain(s)
    );
}

#[test]
fn echoes_that_agree_are_accepted() {
    load(
        "part a \"A\" clefs bass\nglobal 1-2: | time 3/4 key Bb major | |\na 1-2: | {time 3/4} {key 2b} {clef bass} C3:2. | {key Bb major} R |",
    );
}

#[test]
fn a_chunk_states_the_signatures_in_force() {
    let doc = load(MINUET);
    let text = ptf::write(
        doc.score(),
        &WriteOptions {
            measures: Some(2..4),
            parts: Some(vec![doc.score().parts().next().unwrap().id]),
            ..WriteOptions::default()
        },
    );
    assert!(
        text.contains("global 2-3: | time 3/4 key G major | |"),
        "{text}"
    );
    assert!(!text.contains("piano"));
}

#[test]
fn every_short_or_long_bar_is_reported() {
    let errs = errors("part a \"A\"\na 1-3: | C4:2 | C4:1 | C4:1 C4:4 |");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert_eq!(errs[0].bar, Some(1));
    assert!(
        errs[0]
            .message
            .contains("adds up to 1/2, but the bar is 1 long")
    );
    assert_eq!(errs[0].hint.as_deref(), Some("the bar is short by a half"));
    assert_eq!(errs[1].bar, Some(3));
    assert_eq!(
        errs[1].hint.as_deref(),
        Some("the bar is long by a quarter")
    );
}

#[test]
fn echoes_that_disagree_name_the_global_line() {
    let errs =
        errors("part a \"A\"\nglobal 1-2: | time 3/4 | |\na 1-2: | C4:2. | {time 4/4} C4:2. |");
    assert_eq!(errs.len(), 1);
    assert!(
        errs[0]
            .message
            .contains("says bar 2 is in 4/4, but it is in 3/4")
    );
    assert!(
        errs[0]
            .hint
            .as_ref()
            .unwrap()
            .contains("line 2 sets it at bar 1")
    );

    let errs = errors("part a \"A\"\na 1: | {key D major} C4:1 |");
    assert!(errs[0].hint.as_ref().unwrap().contains("default"));
}

const BASSOON: &str = r#"ptf 1
part bsn "Bassoon" clefs bass
part pno "Piano" clefs treble bass
global 1-4: | time 4/4 | | | |
bsn 1-4:  | D3:4 {clef tenor} D4:4 E4:2 | F4:1 | {clef bass} [3:2/4 C3:4 {clef tenor} D4:4 E4:4] F4:2 | {clef tenor} G4:1 |
pno.1 1-4: | R | R | R | R |
pno.2 1-4: | C3:2 C3:2 | R | {clef treble} R | R |
pno.2/v2 1-4: | | E2:4 {clef treble} G4:4 r:2 | | |
"#;

#[test]
fn clef_changes_go_anywhere_in_a_bar() {
    let doc = load(BASSOON);
    // Clefs that restate the clef in force (bassoon bar 4, piano bar 3) are dropped.
    insta::assert_snapshot!(plain(doc.score()), @r#"
    ptf 1

    part bassoon "Bassoon" clefs bass
    part piano "Piano" clefs treble bass

    global 1-4:     | time 4/4 key C major | | | |
    bassoon 1-4:    | D3:4 {clef tenor} D4:4 E4:2 | F4:1 | {clef bass} [3:2/4 C3:4 {clef tenor} D4:4 E4:4] F4:2 | G4:1 |
    piano.1 1-4:    | R | R | R | R |
    piano.2 1-4:    | C3:2 C3:2 | R | R | R |
    piano.2/v2 1-4: | | E2:4 {clef treble} G4:4 r:2 | | |
    "#);
    let s = doc.score();
    let bsn = s.staves().next().unwrap().id;
    assert_eq!(s.clef_at(bsn, 1, Fraction::ZERO), Clef::Tenor);
    // Bar 3: bass from the start, tenor from the second triplet quarter.
    assert_eq!(s.clef_at(bsn, 2, Fraction::ZERO), Clef::Bass);
    assert_eq!(s.clef_at(bsn, 2, Fraction::new(1, 6)), Clef::Tenor);
    // Losslessly through the native format.
    let again = ptf::load(&ptf::save(&doc)).unwrap();
    assert_eq!(again.score(), doc.score());
}

#[test]
fn a_chunk_restates_the_clef_in_force() {
    let doc = load(BASSOON);
    let chunk = ptf::write(
        doc.score(),
        &WriteOptions {
            measures: Some(1..2),
            ..WriteOptions::default()
        },
    );
    // The bassoon went into tenor clef in bar 1, so bar 2 says so. The piano's left
    // hand is still in its opening bass clef at the start of bar 2: nothing to restate.
    assert!(
        chunk.contains("bassoon 2:    | {clef tenor} F4:1 |"),
        "{chunk}"
    );
    assert!(chunk.contains("piano.2 2:    | R |"), "{chunk}");
}

#[test]
fn clef_mistakes_are_reported() {
    let cases = [
        (
            "part a \"A\" clefs bass\na 1: | {clef tenor} C4:1 |",
            "starts in bass clef",
        ),
        (
            "part a \"A\"\na 1: | C4:1 {clef bass} |",
            "cannot end a bar",
        ),
        (
            "part a \"A\"\na 1: | C4:2 {clef bass} C4:2 |\na/v2 1: | C4:2 {clef tenor} C4:2 |",
            "disagrees with the bass clef",
        ),
        (
            "part a \"A\"\na 1: | C4:2 {time 4/4} C4:2 |",
            "must open the bar",
        ),
        (
            "part a \"A\"\na 1: | [3:2/8 C4:8 {key C} D4:8 E4:8] r:4 r:2 |",
            "only a clef change",
        ),
    ];
    for (text, want) in cases {
        let errs = errors(text);
        assert!(errs[0].message.contains(want), "{text}: {errs:?}");
    }
}

#[test]
fn dangling_ties_are_reported() {
    let errs = errors("part a \"A\"\na 1-2: | C4:1~ | D4:1 |");
    assert!(errs[0].message.contains("tie from C4 has no C4"));
    assert_eq!(errs[0].bar, Some(1));
    let errs = errors("part a \"A\"\na 1: | C4:1~ |");
    assert_eq!(errs.len(), 1);
}

#[test]
fn structural_mistakes_are_reported() {
    let cases = [
        ("a 1: | C4:1 |", "no part has the alias"),
        (
            "part a \"A\"\na 0: | C4:4 |",
            "bar 0 exists only when it is a pickup",
        ),
        ("part a \"A\"\na 1: | |", "is empty"),
        (
            "part a \"A\"\na 1: | C4:1 |\na 1: | C4:1 |",
            "also written on line 2",
        ),
        ("part a \"A\"\na.2 1: | C4:1 |", "no staff 2"),
        (
            "part a \"A\"\nglobal 1: | time 5/4 |\na 1: | R@e9 |",
            "no single rest fills",
        ),
        (
            "part a \"A\"\na 1-2: | C4:1 |",
            "has 2 bar(s), but the line has 1",
        ),
        (
            "part a \"A\"\na 1: | [3:2/8 C4:8 C4:8] C4:2. |",
            "must hold 3/8",
        ),
        ("part a \"A\"\npart b \"a\"", "two parts are named"),
        ("part a \"A\"\na 1: | <C4 C4>:1 |", "in this chord twice"),
        (
            "part a \"A\"\na 1: | C4:1@e5 |\npart b \"B\" @p5",
            "used more than once",
        ),
        ("part a \"A\"\na 1: | C4 |", "expected \":\" and a value"),
        ("part a \"A\"\na 1: | H4:1 |", "not a pitch"),
        ("part a \"A\"\na 1: | C4:1 ", "not closed"),
        ("ptf 2", "not supported"),
        ("part a \"A\tB\"", "control character"),
        ("title \"a\\nb\"", "unknown escape"),
    ];
    for (text, want) in cases {
        let errs = errors(text);
        assert!(
            errs.iter().any(|e| e.message.contains(want)),
            "{text:?}: wanted {want:?}, got {errs:#?}"
        );
    }
}

#[test]
fn errors_have_lines_and_columns() {
    let errs = errors("part a \"A\"\na 1: | C4:1 | % ok\na 2: | C4:3 |");
    assert_eq!(errs[0].line, Some(3));
    assert_eq!(errs[0].column, Some(11));
    assert_eq!(
        errs[0].to_string(),
        "line 3, column 11: bar 2: \"3\" is not a note value (hint: values are breve 1 2 4 8 16 32 64 128, with up to 3 dots: 4. is a dotted quarter)"
    );
}

#[test]
fn huge_ids_are_refused() {
    let errs = errors("part a \"A\" @p9007199254740993");
    assert!(errs[0].message.contains("not an ID"));
    let errs = errors("next-id 99999999999999999999");
    assert!(errs[0].message.contains("not a valid next ID"));
}

/// IDs of parts, measures, tuplets and events other than filler rests.
fn kept_ids(s: &Score) -> Vec<u64> {
    let mut v: Vec<u64> = s.parts().map(|p| p.id.raw()).collect();
    v.extend(s.measures().map(|m| m.id.raw()));
    for e in sorted_events(s) {
        let ev = s.event(e).unwrap();
        if !(ev.is_rest() && !ev.explicit && ev.tuplet.is_none()) {
            v.push(e.raw());
        }
        if let Some(t) = ev.tuplet {
            v.push(t.raw());
        }
    }
    v.sort_unstable();
    v.dedup();
    v
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Whatever commands make, PTF carries: saving and loading gives back the identical
    /// score, and writing without IDs (or with edit IDs) is stable.
    #[test]
    fn scores_round_trip_through_ptf(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        let saved = ptf::save(&doc);
        let loaded = ptf::load(&saved).map_err(|e| TestCaseError::fail(format!("{e:#?}\n{saved}")))?;
        prop_assert_eq!(loaded.score(), doc.score(), "{}", saved);
        prop_assert_eq!(loaded.next_id(), doc.next_id());
        prop_assert_eq!(ptf::save(&loaded), saved);

        for mode in [IdMode::None, IdMode::Edit] {
            let text = ptf::write(doc.score(), &with(mode));
            let again = ptf::load(&text).map_err(|e| TestCaseError::fail(format!("{e:#?}\n{text}")))?;
            prop_assert_eq!(ptf::write(again.score(), &with(mode)), text);
            if mode == IdMode::Edit {
                // Edit IDs keep every part, measure, tuplet and non-filler event.
                prop_assert_eq!(kept_ids(doc.score()), kept_ids(again.score()));
            }
        }
    }
}

#[test]
fn tiny_documents_cannot_ask_for_huge_scores() {
    let mut text = String::new();
    for i in 0..200 {
        text += &format!("part p{i} \"P{i}\" clefs treble bass treble bass\n");
    }
    text += "global 10000: | |\n";
    let start = std::time::Instant::now();
    let errs = errors(&text);
    assert!(errs[0].message.contains("staff-measures"), "{errs:?}");
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn documents_at_the_id_limit_are_renumbered_and_reload() {
    let top = 1u64 << 53;
    let text = format!(
        "next-id {top}\npart a \"A\" @p{}\na 1-2: | C4:1~@e{}n{} | C4:1@e{}n{} |",
        top - 5,
        top - 4,
        top - 3,
        top - 2,
        top - 1
    );
    let mut doc = load(&text);
    assert!(doc.next_id() < 100, "renumbered from 1");
    let s = doc.score();
    let staff = s.staves().next().unwrap().id;
    let first = s.voice(staff, s.measure_id_at(0).unwrap(), 1).unwrap()[0];
    assert!(
        s.event(first)
            .unwrap()
            .notes()
            .next()
            .unwrap()
            .tie_to
            .is_some()
    );
    // Edit, save, reload.
    let tx = Transaction::single(
        serde_json::from_value(
            serde_json::json!({"command": "set_pitch", "note": {"event": first}, "pitch": "B#3"}),
        )
        .unwrap(),
    );
    doc.apply(&tx).unwrap();
    let again = load(&ptf::save(&doc));
    assert_eq!(again.score(), doc.score());

    // At the threshold nothing is renumbered; the new part takes it past, so the
    // saved copy is renumbered on reload, and loads.
    let doc = load("next-id 4503599627370496\npart a \"A\"\na 1: | C4:1 |");
    assert!(doc.next_id() > 1 << 52);
    let again = load(&ptf::save(&doc));
    assert!(again.next_id() < 100);
    assert_eq!(plain(again.score()), plain(doc.score()));
}

#[test]
fn slurs_load_from_brackets_and_ids() {
    let doc = load(
        r#"ptf 1
part fl "Flute"
part pno "Piano" clefs treble bass
fl 1-2:    | C5:4( D5:4 E5:4) F5:4( | G5:1) |
pno.1 1-2: | <C4 E4 G4(>:2 <D4 F4 A4)>:2 | C5:4(sp9 D5:4 r:2 |
pno.2 1-2: | C3:1 | E3:4 F3:4)sp9 r:2 |
"#,
    );
    let s = doc.score();
    assert_eq!(s.slurs().count(), 4);
    let mut lengths: Vec<_> = s
        .slurs()
        .map(|sl| {
            let (a, b) = (
                s.event_time(sl.start.event).unwrap(),
                s.event_time(sl.end.event).unwrap(),
            );
            (a, b, sl.start.note.is_some(), sl.end.note.is_some())
        })
        .collect();
    lengths.sort();
    // The chord slur is narrowed to G4 and A4; the others are whole events.
    assert!(lengths.iter().any(|x| x.2 && x.3));
    assert_eq!(lengths.iter().filter(|x| !x.2 && !x.3).count(), 3);
    // The cross-staff slur keeps its ID.
    assert!(s.slur(SlurId(9)).is_some());
}

#[test]
fn slur_mistakes_are_reported() {
    for (text, want) in [
        ("part a \"A\"\na 1: | C4:2 D4:2) |", "never started"),
        ("part a \"A\"\na 1: | C4:2( D4:2 |", "never ended"),
        (
            "part a \"A\"\na 1: | C4:2(sp3 D4:2(sp3 |",
            "one ( and one )",
        ),
        ("part a \"A\"\na 1: | r:2( D4:2) |", "rest"),
        ("part a \"A\"\na 1: | C4:2()D4:2 |", "later note"),
        (
            "part a \"A\"\npart b \"B\"\na 1: | C4:2(sp4 r:2 |\nb 1: | r:2 D4:2)sp4 |",
            "part",
        ),
        (
            "part a \"A\" clefs treble bass\na.1 1: | r:2 C4:2(sp4 |\na.2 1: | C3:2)sp4 r:2 |",
            "before",
        ),
    ] {
        let e = errors(text);
        let all = e
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all.contains(want), "{text}\nwanted {want:?} in:\n{all}");
    }
}

#[test]
fn tempo_marks_round_trip_and_bad_ones_are_reported() {
    let text = "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1-3: | time 6/8 key C major tempo 4.=60 \"Andante \\\"con moto\\\"\" | | tempo 8=144 |\nfl 1-3: | R | R | R |\n";
    let doc = load(text);
    let s = doc.score();
    let t = s.tempo_at(1).unwrap();
    assert_eq!(
        (t.beat.dots, t.per_minute, t.text.as_deref()),
        (1, 60, Some("Andante \"con moto\""))
    );
    assert_eq!(s.tempo_at(2).unwrap().per_minute, 144);
    let global = text.lines().find(|l| l.starts_with("global")).unwrap();
    assert!(plain(s).contains(global), "{}", plain(s));
    for (bad, want) in [
        ("tempo 4", "not a metronome mark"),
        ("tempo q=60", "not a metronome mark"),
        ("tempo 4=0", "out of range"),
        ("tempo 4=60 tempo 4=70", "given twice"),
    ] {
        let errs = errors(&format!(
            "ptf 1\npart fl \"Flute\"\nglobal 1: | {bad} |\nfl 1: | R |\n"
        ));
        assert!(errs[0].message.contains(want), "{bad}: {errs:#?}");
    }
}

const TRIO: &str = r#"ptf 1
part pno "Piano" clefs treble bass
part vln "Violin"
part vc "Cello" clefs bass
groups pno | vln vc
global 1: | time 4/4 key C major |
vln 1: | C5:2 D5:2 |
"#;

#[test]
fn check_groups_load_and_write() {
    let doc = load(TRIO);
    let s = doc.score();
    let names: Vec<Vec<&str>> = s
        .check_groups()
        .iter()
        .map(|g| {
            g.iter()
                .map(|p| s.part(*p).unwrap().name.as_str())
                .collect()
        })
        .collect();
    assert_eq!(names, [vec!["Piano"], vec!["Violin", "Cello"]]);
    let text = plain(s);
    assert!(text.contains("\ngroups piano | violin cello\n"), "{text}");
    assert_eq!(load(&text).score().check_groups().len(), 2);
    // A chunk of some parts leaves the groups out.
    let some = ptf::write(
        s,
        &WriteOptions {
            parts: Some(vec![s.parts().nth(1).unwrap().id]),
            ..WriteOptions::default()
        },
    );
    assert!(!some.contains("groups"), "{some}");
    // No groups line, no groups.
    assert!(!plain(load(MINUET).score()).contains("groups"));
}

#[test]
fn check_group_mistakes_are_reported() {
    for (line, message) in [
        ("groups pno | vln pno", "pno is in two groups"),
        ("groups pno | zz", "no part has the alias \"zz\""),
        ("groups pno | | vln", "names no parts"),
        ("groups pno\ngroups vln", "groups is given twice"),
    ] {
        let text = TRIO.replace("groups pno | vln vc", line);
        let e = errors(&text);
        assert!(
            e.iter().any(|e| e.to_string().contains(message)),
            "{line}: {e:?}"
        );
    }
}

#[test]
fn the_paper_is_part_of_the_score() {
    let body = "part p \"P\" clefs treble\nglobal 1: | time 4/4 |\np 1: | C5:1 |\n";
    // Letter unless it says otherwise, and Letter goes unsaid.
    let letter = load(&format!("ptf 1\n{body}"));
    assert_eq!(letter.score().metadata().paper, Paper::Letter);
    assert!(!plain(letter.score()).contains("paper"));
    let a4 = load(&format!("ptf 1\ntitle \"T\"\npaper a4\n{body}"));
    assert_eq!(a4.score().metadata().paper, Paper::A4);
    let text = plain(a4.score());
    assert!(text.contains("title \"T\"\npaper a4\n"), "{text}");
    assert_eq!(load(&text).score().metadata().paper, Paper::A4);
    // A chunk can change it, and says nothing about it when it is the same.
    let ch = ptf::chunk(letter.score(), "paper A4\n").unwrap();
    assert_eq!(
        ch.transaction.commands,
        vec![Command::SetMetadata {
            title: None,
            composer: None,
            paper: Some(Paper::A4),
        }]
    );
    assert!(
        ptf::chunk(a4.score(), "paper a4\n")
            .unwrap()
            .transaction
            .commands
            .is_empty()
    );
    // Anything else is an error, as is saying it twice.
    let e = errors(&format!("ptf 1\npaper legal\n{body}"));
    assert!(e[0].message.contains("not a paper"), "{}", e[0].message);
    let e = errors(&format!("ptf 1\npaper a4\npaper letter\n{body}"));
    assert!(e[0].message.contains("twice"), "{}", e[0].message);
}
