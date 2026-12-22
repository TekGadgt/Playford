//! Applying PTF chunks to existing scores.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use edits::*;
use playford_core::*;
use playford_io::ptf::{self, IdMode, WriteOptions};
use proptest::prelude::*;

const MINUET: &str = r#"ptf 1
title "Minuet in G"
part vln "Violin" clefs treble
part pno "Piano" clefs treble bass
global 0-3: | pickup 1/4 time 3/4 key G major | | | |
vln 0-3:   | D5:4 | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F#5:8] G5:2 |
pno.1 0-3: | r:4 | <G4 B4 D5>:2. | <G4 B4 D5>:2 r:4 | R |
pno.2 0-3: | r:4 | G3:2. | R | R |
"#;

fn minuet() -> Document {
    ptf::load(MINUET).unwrap()
}

fn violin_chunk(doc: &Document, bars: std::ops::Range<usize>) -> String {
    ptf::write(
        doc.score(),
        &WriteOptions {
            ids: IdMode::Edit,
            parts: Some(vec![doc.score().parts().next().unwrap().id]),
            measures: Some(bars),
            ..WriteOptions::default()
        },
    )
}

fn chunk_errors(doc: &Document, text: &str) -> Vec<ptf::PtfError> {
    match ptf::chunk(doc.score(), text) {
        Ok(c) => panic!("expected errors, got {:?}", c.transaction),
        Err(e) => e,
    }
}

#[test]
fn an_edited_chunk_changes_only_what_was_edited() {
    let mut doc = minuet();
    let text = violin_chunk(&doc, 1..3);
    assert!(text.contains("global 1-2:"), "{text}");
    // A model rewrites bar 1's eighths as a quarter and changes the last note.
    let a = text.find(" A5:8@").unwrap();
    let edited = {
        let line = text.lines().find(|l| l.starts_with("violin")).unwrap();
        let ids: Vec<&str> = line
            .split('@')
            .skip(1)
            .map(|s| s.split([' ', '|', ']', '~']).next().unwrap())
            .collect();
        // ids: e(G5) e(A5) e(B5) e(C6) e(B5~) e(B5) ...
        let new_line = line
            .replacen(
                &format!("A5:8@{} B5:8@{}", ids[1], ids[2]),
                &format!("A5:4@{}", ids[1]),
                1,
            )
            .replacen("C6:4", "D6:4", 1);
        text.replace(line, &new_line)
    };
    assert!(a > 0);
    let id = ptf::preview_chunk(&mut doc, &edited).unwrap_or_else(|e| panic!("{e:#?}\n{edited}"));
    let d = doc.diff_preview(id).unwrap();
    let counts = d.counts();
    assert_eq!(counts.get("events_removed"), Some(&1), "{d:#?}");
    assert_eq!(counts.get("events_changed"), Some(&2), "{d:#?}");
    assert_eq!(counts.get("events_added"), None, "{d:#?}");
    doc.accept_preview(id).unwrap();
    assert!(ptf::write(doc.score(), &WriteOptions::default()).contains("| G5:4 A5:4 D6:4 |"));
    assert_eq!(doc.undo_label(), Some("replace bars 1-2"));
}

#[test]
fn new_music_without_ids_and_other_voices() {
    let mut doc = minuet();
    let id = ptf::preview_chunk(
        &mut doc,
        "part pno \"Piano\"\npno.1/v2 2-3: | D4:2. | |\npno.2 3: | <G2 G3>:2. |",
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    doc.accept_preview(id).unwrap();
    let text = ptf::write(doc.score(), &WriteOptions::default());
    assert!(text.contains("piano.1/v2 0-3: | | | D4:2. | |"), "{text}");
    assert!(
        text.contains("piano.2 0-3:    | R | G3:2. | R | <G2 G3>:2. |"),
        "{text}"
    );
}

#[test]
fn chunks_must_agree_with_the_score() {
    let doc = minuet();
    let cases = [
        ("part vln \"Violin\"\nvln 4: | R |", "bar 4 does not exist"),
        (
            "part vln \"Violin\"\nglobal 2: | time 4/4 |\nvln 2: | R |",
            "is in 3/4, not 4/4",
        ),
        (
            "part vln \"Violin\"\nglobal 2: | key D major |",
            "is in G major, not D major",
        ),
        ("part vln \"Violin\"\nglobal 2: | @m99 |", "not m99"),
        (
            "part vln \"Violin\"\nvln 2: | {time 2/4} R |",
            "but it is in 3/4",
        ),
        (
            "part vla \"Viola\"\nvla 1: | R |",
            "no part named \"Viola\"",
        ),
        (
            "part vln \"Violin\"\nvln 1: | C5:2 |",
            "adds up to 1/2, but the bar is 3/4 long",
        ),
        ("part vln \"Violin\"\nvln 1: | |", "is empty"),
        (
            "next-id 5\npart vln \"Violin\"",
            "next-id belongs to whole files",
        ),
    ];
    for (text, want) in cases {
        let errs = chunk_errors(&doc, text);
        assert!(
            errs.iter().any(|e| e.message.contains(want)),
            "{text:?}: wanted {want:?}, got {errs:#?}"
        );
    }
}

#[test]
fn command_errors_point_at_their_line() {
    let mut doc = minuet();
    // Bar 1's first violin event, written into the piano: IDs cannot move.
    let text = violin_chunk(&doc, 1..2);
    let e = text
        .split("G5:4@")
        .nth(1)
        .unwrap()
        .split([' ', '|'])
        .next()
        .unwrap()
        .to_string();
    let bad = format!("part pno \"Piano\"\n\npno.1 1: | <G4 B4 D5>:2.@{e} |");
    let errs = ptf::preview_chunk(&mut doc, &bad).unwrap_err();
    assert_eq!(errs[0].line, Some(3), "{errs:#?}");
    assert!(errs[0].message.contains("not in the bars being replaced"));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Any bars of any parts, written as a chunk and applied back, change nothing: with
    /// every ID the score is identical; with edit IDs only filler rests' IDs differ, so
    /// the semantic diff is empty.
    #[test]
    fn writing_and_applying_a_chunk_changes_nothing(
        ops in prop::collection::vec(op_strategy(), 1..40),
        start in any::<usize>(),
        len in 1usize..5,
        pick in any::<usize>(),
    ) {
        let mut doc = start_doc(&ops);
        let s = doc.score().clone();
        let n = s.measure_count();
        let parts: Vec<PartId> = s.parts().map(|p| p.id).collect();
        if n == 0 || parts.is_empty() {
            return Ok(());
        }
        let first = start % n;
        let range = first..(first + len).min(n);
        let only = if pick % 3 == 0 { None } else { Some(vec![parts[pick % parts.len()]]) };
        for mode in [IdMode::Full, IdMode::Edit] {
            let text = ptf::write(&s, &WriteOptions {
                ids: mode,
                parts: only.clone(),
                measures: Some(range.clone()),
                bars_per_line: 2,
            });
            let ch = ptf::chunk(doc.score(), &text)
                .map_err(|e| TestCaseError::fail(format!("{e:#?}\n{text}")))?;
            let applied = doc.apply(&ch.transaction);
            prop_assert!(applied.is_ok(), "{:?}\n{}", applied.err().map(|e| ch.locate(&e)), text);
            if mode == IdMode::Full {
                prop_assert_eq!(doc.score(), &s, "{}", text);
            } else {
                let d = diff(&s, doc.score());
                prop_assert!(d.is_empty(), "{:#?}\n{}", d, text);
            }
            doc.undo().unwrap();
        }
    }
}

fn start_doc(ops: &[Op]) -> Document {
    let mut doc = start();
    for op in ops {
        if let Some(tx) = to_transaction(doc.score(), op) {
            let _ = doc.apply(&tx);
        }
    }
    doc
}

#[test]
fn chunks_add_move_and_remove_clef_changes() {
    let mut doc =
        ptf::load("ptf 1\npart bsn \"Bassoon\" clefs bass\nbsn 1-3: | D3:2 D3:2 | E3:1 | F3:1 |\n")
            .unwrap();
    let apply = |doc: &mut Document, text: &str| {
        let c = ptf::chunk(doc.score(), text).unwrap_or_else(|e| panic!("{e:?}"));
        let before = doc.score().clone();
        doc.apply(&c.transaction).unwrap();
        diff(&before, doc.score())
    };
    let changes = |doc: &Document| {
        let s = doc.score();
        let st = s.staves().next().unwrap().id;
        (0..s.measure_count())
            .flat_map(|i| {
                s.clef_changes(st, s.measure_id_at(i).unwrap())
                    .map(move |(o, c)| format!("{}:{o}={c:?}", i + 1))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    // Into tenor clef on beat 3 of bar 1.
    let d = apply(
        &mut doc,
        "part bsn \"Bassoon\"\nbsn 1: | D3:2 {clef tenor} D4:2 |\n",
    );
    assert_eq!(changes(&doc), ["1:1/2=Tenor"]);
    assert!(d.changes.iter().any(|c| matches!(
        c,
        Change::ClefAdded {
            clef: Clef::Tenor,
            ..
        }
    )));
    // Bar 1 rewritten without the clef: the chunk states bar 1's clefs in full, so the
    // tenor clef goes, rather than drifting into bar 2 when its note is covered.
    apply(&mut doc, "part bsn \"Bassoon\"\nbsn 1: | D3:1 |\n");
    assert!(changes(&doc).is_empty());
    apply(
        &mut doc,
        "part bsn \"Bassoon\"\nbsn 2: | {clef tenor} E4:1 |\n",
    );
    assert_eq!(changes(&doc), ["2:0=Tenor"]);
    // A chunk restating the clef in force at its start changes nothing.
    let d = apply(
        &mut doc,
        "part bsn \"Bassoon\"\nbsn 3: | {clef tenor} F4:1 |\n",
    );
    assert!(
        d.changes
            .iter()
            .all(|c| !matches!(c, Change::ClefAdded { .. } | Change::ClefRemoved { .. })),
        "{d:?}"
    );
    // Leaving the clef out of bar 2 removes it.
    apply(&mut doc, "part bsn \"Bassoon\"\nbsn 2: | E3:1 |\n");
    assert!(changes(&doc).is_empty());
}

#[test]
fn chunks_add_keep_and_remove_slurs() {
    let mut doc = ptf::load(
        "ptf 1\npart pno \"Piano\" clefs treble bass\npno.1 1-3: | C5:2( D5:2 | E5:2 F5:2) | G5:1 |\npno.2 1-3: | C3:1 | C3:1 | C3:1 |\n",
    )
    .unwrap();
    let apply = |doc: &mut Document, text: &str| {
        let c = ptf::chunk(doc.score(), text).unwrap_or_else(|e| panic!("{e:?}"));
        doc.apply(&c.transaction)
            .unwrap_or_else(|e| panic!("{:?}", c.locate(&e)));
    };
    let first = doc.score().slurs().next().unwrap().id;
    // Rewriting bar 2 with the slur's end named by ID keeps the slur, moved to F5's
    // replacement in bar 2.
    apply(
        &mut doc,
        &format!("part pno \"Piano\"\npno.1 2: | E5:4 E5:4 F5:2){first} |\n"),
    );
    let s = doc.score();
    assert_eq!(s.slurs().count(), 1);
    let sl = s.slur(first).unwrap();
    assert_eq!(s.event_time(sl.end.event), Some((1, Fraction::new(1, 2))));
    // Bare brackets add a new slur inside the chunk; a cross-staff slur pairs by an ID
    // the score does not have.
    apply(
        &mut doc,
        "part pno \"Piano\"\npno.1 3: | G5:2(sp900( A5:2) |\npno.2 3: | C3:2 D3:2)sp900 |\n",
    );
    assert_eq!(
        doc.score().slurs().count(),
        3,
        "{}",
        ptf::write(doc.score(), &WriteOptions::default())
    );
    assert!(doc.score().slur(SlurId(900)).is_none());
    // Rewriting bar 2 without the end removes the first slur.
    apply(&mut doc, "part pno \"Piano\"\npno.1 2: | E5:1 |\n");
    assert!(doc.score().slur(first).is_none());
    assert_eq!(doc.score().slurs().count(), 2);
}

#[test]
fn chunk_slur_mistakes_are_reported() {
    let doc = ptf::load("ptf 1\npart fl \"Flute\"\nfl 1-2: | C5:1 | D5:1 |\n").unwrap();
    for (text, want) in [
        ("part fl \"Flute\"\nfl 1: | C5:1( |", "never ended"),
        ("part fl \"Flute\"\nfl 2: | D5:1) |", "never started"),
        ("part fl \"Flute\"\nfl 2: | D5:1)sp77 |", "no slur sp77"),
    ] {
        let e = chunk_errors(&doc, text);
        let all = e
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all.contains(want), "{text}\nwanted {want:?} in:\n{all}");
    }
}
