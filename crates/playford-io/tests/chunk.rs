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
        (
            "part vln \"Violin\"\nvln 5: | R |",
            "bar 5 is past the end of the score, but bar 4 is not in the chunk",
        ),
        ("part vln \"Violin\"\nglobal 2: | @m99 |", "not m99"),
        (
            "part vln \"Violin\"\nglobal 2: | new @m3 |",
            "bar 2 is new, so it has no ID",
        ),
        (
            "part vln \"Violin\"\nglobal 0: | new |",
            "before the pickup",
        ),
        (
            "part vln \"Violin\"\nglobal 2: | pickup 1/4 |",
            "cannot make bar 2 a pickup",
        ),
        (
            "part vln \"Violin\"\nglobal 0: | regular |",
            "cannot turn the pickup",
        ),
        (
            "part vln \"Violin\" @p99\nvln 1: | R |",
            "the score has no part p99",
        ),
        (
            "part vln \"Violin\"\nvln 2: | {time 2/4} R |",
            "but it is in 3/4",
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
    // Bar 3's first triplet eighth, written into the piano: tuplet members cannot move.
    let text = violin_chunk(&doc, 3..4);
    let e = text
        .split("A5:8@")
        .nth(1)
        .unwrap()
        .split([' ', '|'])
        .next()
        .unwrap()
        .to_string();
    let bad = format!("part pno \"Piano\"\n\npno.1 3: | <G4 B4 D5>:2.@{e} |");
    let errs = ptf::preview_chunk(&mut doc, &bad).unwrap_err();
    assert_eq!(errs[0].line, Some(3), "{errs:#?}");
    assert!(
        errs[0].message.contains("in a tuplet elsewhere"),
        "{errs:#?}"
    );
}

fn apply(doc: &mut Document, text: &str) -> String {
    let id = ptf::preview_chunk(doc, text).unwrap_or_else(|e| panic!("{e:#?}\n{text}"));
    doc.accept_preview(id).unwrap();
    ptf::write(doc.score(), &WriteOptions::default())
}

#[test]
fn chunks_add_bars_at_the_end_and_inside() {
    let mut doc = minuet();
    let out = apply(
        &mut doc,
        "part vln \"Violin\"\nvln 4-5: | D5:2. | G4:2. |\npno.1 4: | <B3 D4 G4>:2. |\npart pno \"Piano\"",
    );
    assert!(out.contains("violin 0-5:  | D5:4 | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F#5:8] G5:2 | D5:2. | G4:2. |"), "{out}");
    assert!(
        out.contains(
            "piano.1 0-5: | R | <G4 B4 D5>:2. | <G4 B4 D5>:2 r:4 | R | <B3 D4 G4>:2. | R |"
        ),
        "{out}"
    );
    assert_eq!(doc.undo_label(), Some("rewrite bars 4-5"));
    // Two bars inserted after bar 1: the old bar 2 is now bar 4.
    let out = apply(
        &mut doc,
        "part vln \"Violin\"\nglobal 2-3: | new | new |\nvln 2-3: | E5:2. | F#5:2. |",
    );
    assert!(
        out.contains(
            "violin 0-7:  | D5:4 | G5:4 A5:8 B5:8 C6:4 | E5:2. | F#5:2. | B5:2~ B5:8 r:8 |"
        ),
        "{out}"
    );
    assert!(
        out.contains("piano.2 0-7: | R | G3:2. | R | R | R |"),
        "{out}"
    );
}

#[test]
fn chunks_add_parts_where_they_are_named() {
    let mut doc = minuet();
    let out = apply(
        &mut doc,
        "part vln \"Violin\"\npart vla \"Viola\" clefs alto\npart pno \"Piano\"\nvla 1-2: | D4:2. | D4:2 r:4 |",
    );
    let parts: Vec<&str> = doc.score().parts().map(|p| p.name.as_str()).collect();
    assert_eq!(parts, ["Violin", "Viola", "Piano"]);
    assert!(out.contains("part viola \"Viola\" clefs alto"), "{out}");
    assert!(
        out.contains("viola 0-3:   | R | D4:2. | D4:2 r:4 | R |"),
        "{out}"
    );
}

#[test]
fn a_chunks_meter_and_key_last_to_its_end() {
    let mut doc = minuet();
    let out = apply(
        &mut doc,
        "part vln \"Violin\"\npart pno \"Piano\"\nglobal 1-2: | time 2/4 key D major | |\nvln 1-2: | F#5:4 E5:4 | D5:2 |\npno.1 1-2: | R | R |\npno.2 1-2: | R | R |",
    );
    // 3/4 and G major are back at bar 3, which the chunk did not touch.
    assert!(
        out.contains("global 0-3:  | pickup 1/4 time 3/4 key G major | time 2/4 key D major | | time 3/4 key G major |"),
        "{out}"
    );
    assert!(
        out.contains("violin 0-3:  | D5:4 | F#5:4 E5:4 | D5:2 | [3:2/8 A5:8 G5:8 F#5:8] G5:2 |"),
        "{out}"
    );
}

#[test]
fn a_new_meter_may_not_push_other_music_into_more_bars() {
    let doc = minuet();
    // Bar 1 to 2/4 with only the violin given: the piano's dotted halves would need more room.
    let errs = chunk_errors(
        &doc,
        "part vln \"Violin\"\nglobal 1: | time 2/4 |\nvln 1: | G5:2 |",
    );
    assert!(errs[0].message.contains("into more bars"), "{errs:#?}");
}

#[test]
fn events_move_between_voices_and_staves() {
    let mut doc = minuet();
    let text = ptf::write(
        doc.score(),
        &WriteOptions {
            ids: IdMode::Edit,
            measures: Some(1..2),
            ..WriteOptions::default()
        },
    );
    let line = |alias: &str| {
        text.lines()
            .find(|l| l.starts_with(alias))
            .unwrap()
            .to_string()
    };
    let (vln, pno1) = (line("violin "), line("piano.1 "));
    let music = |l: &str| l.split_once(':').unwrap().1.to_string();
    // Swap the violin's bar and the piano's right hand: each takes the other's events.
    let swapped = text
        .replace(&vln, &format!("violin 1:  {}", music(&pno1).trim_start()))
        .replace(&pno1, &format!("piano.1 1: {}", music(&vln).trim_start()));
    let before = doc.score().clone();
    let id = ptf::preview_chunk(&mut doc, &swapped).unwrap_or_else(|e| panic!("{e:#?}\n{swapped}"));
    let d = doc.diff_preview(id).unwrap();
    doc.accept_preview(id).unwrap();
    let out = ptf::write(doc.score(), &WriteOptions::default());
    assert!(
        out.contains("violin 0-3:  | D5:4 | <G4 B4 D5>:2. |"),
        "{out}"
    );
    assert!(
        out.contains("piano.1 0-3: | R | G5:4 A5:8 B5:8 C6:4 |"),
        "{out}"
    );
    // One side moves (kept IDs); in the ring, the other is written as new.
    let counts = d.counts();
    assert!(
        counts.get("events_changed").is_some_and(|n| *n >= 1),
        "{d:#?}"
    );
    assert!(validate(doc.score()).is_empty());
    let _ = before;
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

/// One bar's music lines as plain text, without bar numbers, ties and slurs (which a
/// chunk may legitimately cut where they reach into its bars), or clef marks (the clef in
/// force depends on the clef changes before the bar, which a chunk may change, and a
/// change that comes to restate the clef in force is dropped). A line of plain rests
/// counts as a bar rest (rests a clef change split may regroup), and a later voice
/// holding only a bar rest counts as empty, as rebarring leaves it.
fn bar_music(score: &Score, i: usize) -> Vec<String> {
    let text = ptf::write(
        score,
        &WriteOptions {
            ids: IdMode::None,
            measures: Some(i..i + 1),
            ..WriteOptions::default()
        },
    );
    text.lines()
        .filter(|l| {
            !["ptf", "title", "composer", "part", "global"]
                .iter()
                .any(|w| l.starts_with(w))
                && l.contains(':')
        })
        .filter_map(|l| {
            let (_, music) = l.split_once(':').unwrap();
            let mut music = music
                .trim()
                .trim_start_matches('|')
                .trim_start()
                .to_string();
            while let Some(a) = music.find("{clef ") {
                let b = music[a..].find('}').map_or(music.len(), |b| a + b + 1);
                music.replace_range(a..b, "");
            }
            let music = music
                .replace(['(', ')', '~'], "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let music = if music
                .split_whitespace()
                .all(|t| t == "|" || t.starts_with("r:"))
            {
                "R |".to_string()
            } else {
                music
            };
            let label = l.split_whitespace().next().unwrap_or("");
            (!(label.contains("/v") && music == "R |")).then_some(music)
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Random structural chunks (new bars, bars past the end, a new meter or key, a new
    /// part) either are refused with an error or apply cleanly: the score stays valid,
    /// has the bars the chunk says, and its music outside the chunk is unchanged.
    #[test]
    fn structural_chunks_apply_cleanly_or_are_refused(
        ops in prop::collection::vec(op_strategy(), 1..30),
        lo in any::<usize>(),
        len in 1usize..4,
        marks in any::<u8>(),
        meter in prop::option::of((1u8..7, prop::sample::select(vec![2u8, 4, 8]))),
        key in prop::option::of(-7i8..=7),
        part in any::<usize>(),
    ) {
        let mut doc = start_doc(&ops);
        let s = doc.score().clone();
        let n = s.measure_count();
        if n == 0 || s.part_count() == 0 {
            return Ok(());
        }
        let first: i64 = if s.has_pickup() { 0 } else { 1 };
        let lo = first + (lo % (n + 1)) as i64;
        let hi = lo + len as i64 - 1;
        let marked: Vec<bool> = (0..len).map(|k| marks >> k & 1 == 1).collect();
        let cells: Vec<String> = (0..len).map(|k| {
            let mut c = Vec::new();
            if marked[k] { c.push("new".to_string()); }
            if k == 0 {
                if let Some((num, den)) = meter { c.push(format!("time {num}/{den}")); }
                if let Some(f) = key { c.push(format!("key {}{}", f.abs(), if f < 0 { "b" } else { "#" })); }
            }
            c.join(" ")
        }).collect();
        // One part's staves, or a new part, given as rests.
        let parts: Vec<&Part> = s.parts().collect();
        let (decl, staves) = if part % 4 == 3 {
            ("part a \"Added part\" clefs treble bass".to_string(), 2)
        } else {
            let p = parts[part % parts.len()];
            (format!("part a \"{}\"", p.name), p.staves.len())
        };
        let mut text = format!("{decl}\nglobal {lo}-{hi}: |{}|\n", cells.iter().map(|c| format!(" {c} ")).collect::<Vec<_>>().join("|"));
        for st in 1..=staves {
            text += &format!("a.{st} {lo}-{hi}: |{}|\n", vec![" R "; len].join("|"));
        }
        let Ok(ch) = ptf::chunk(&s, &text) else { return Ok(()) };
        let applied = doc.apply(&ch.transaction);
        prop_assert!(applied.is_ok(), "{:?}\n{}", applied.err().map(|e| ch.locate(&e)), text);
        let after = doc.score();
        prop_assert!(validate(after).is_empty());
        let new_bars = marked.iter().filter(|m| **m).count();
        let want = (n + new_bars).max((hi - first + 1) as usize);
        prop_assert_eq!(after.measure_count(), want, "{}", text);
        for i in 0..n {
            let mid = s.measure_id_at(i).unwrap();
            let Some(j) = after.measure_index(mid) else {
                prop_assert!(false, "bar {} was lost\n{}", i, text);
                unreachable!()
            };
            let number = after.measure_number(j);
            if (lo..=hi).contains(&number) {
                continue;
            }
            let (was, now) = (bar_music(&s, i), bar_music(after, j));
            // A new part adds a line; the old lines are unchanged.
            prop_assert!(now.starts_with(&was) || was.iter().all(|l| now.contains(l)), "bar {} changed:\n{:?}\n{:?}\n{}", number, was, now, text);
        }
    }
}

#[test]
fn chunks_set_and_remove_tempo_marks() {
    let mut doc = minuet();
    let out = apply(
        &mut doc,
        "part vln \"Violin\"\nglobal 1-2: | tempo 4=100 \"Lively\" | tempo 4=90 |\nvln 1-2: | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 |",
    );
    assert!(
        out.contains(
            r#"| pickup 1/4 time 3/4 key G major | tempo 4=100 "Lively" | tempo 4=90 | |"#
        ),
        "{out}"
    );
    // The chunk states every mark in the bars of its global lines.
    let out = apply(
        &mut doc,
        "part vln \"Violin\"\nglobal 1-2: | tempo 4=100 \"Lively\" | |\nvln 1-2: | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 |",
    );
    assert!(
        out.contains(r#"| pickup 1/4 time 3/4 key G major | tempo 4=100 "Lively" | | |"#),
        "{out}"
    );
}

#[test]
fn a_chunk_can_set_the_check_groups() {
    let mut doc = minuet();
    let text =
        "ptf 1\npart vln \"Violin\"\npart pno \"Piano\" clefs treble bass\ngroups vln | pno\n";
    let c = ptf::chunk(doc.score(), text).unwrap();
    doc.apply(&c.transaction).unwrap();
    assert_eq!(doc.score().check_groups().len(), 2);
    // A chunk without a groups line leaves them as they are.
    let c = ptf::chunk(doc.score(), &violin_chunk(&doc, 1..2)).unwrap();
    doc.apply(&c.transaction).unwrap();
    assert_eq!(doc.score().check_groups().len(), 2);
    let e = chunk_errors(&doc, "ptf 1\npart vln \"Violin\"\ngroups vln | zz\n");
    assert!(
        e.iter()
            .any(|e| e.to_string().contains("no part has the alias")),
        "{e:?}"
    );
}

#[test]
fn a_chunk_building_an_empty_score_may_start_with_a_pickup() {
    // As `playford new` makes it, with its bars removed: no bars and no parts.
    let mut doc = ptf::load("ptf 1\nglobal 1: | time 4/4 |\n").unwrap();
    doc.apply(&Transaction::single(Command::RemoveMeasures {
        from: MeasureRef::Number { number: 1 },
        count: 1,
    }))
    .unwrap();
    let out = apply(
        &mut doc,
        "ptf 1\npart vln \"Violin\" clefs treble\nglobal 0-2: | pickup 1/4 time 3/4 key G major | | |\nvln 0-2: | D5:4 | G5:2. | B5:2 r:4 |\n",
    );
    assert!(
        out.contains("| pickup 1/4 time 3/4 key G major | | |"),
        "{out}"
    );
    assert!(out.contains("| D5:4 | G5:2. | B5:2 r:4 |"), "{out}");

    // A score with bars cannot be given one by a chunk.
    let doc = minuet_without_pickup();
    let errors = chunk_errors(&doc, "global 0: | pickup 1/4 |\n");
    assert!(
        errors[0]
            .to_string()
            .contains("only to a score with no bars"),
        "{errors:?}"
    );
}

fn minuet_without_pickup() -> Document {
    ptf::load("ptf 1\npart vln \"Violin\"\nglobal 1-2: | time 3/4 | |\nvln 1-2: | R | R |\n")
        .unwrap()
}
