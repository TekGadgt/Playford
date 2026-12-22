//! The semantic diff: musical changes by stable ID, with filler rests invisible.

mod common;

use common::*;
use playford_core::*;
use serde_json::{Value, json};

fn write(doc: &mut Document, bar: i64, beat: &str, value: Value, pitches: &[&str]) -> Applied {
    run(
        doc,
        json!({"command": "write_event", "at": pos("Flute", bar, beat), "value": value, "pitches": pitches}),
    )
}

/// Applies one command and returns the diff it made.
fn diff_of(doc: &mut Document, command: Value) -> ScoreDiff {
    let before = doc.score().clone();
    run(doc, command);
    diff(&before, doc.score())
}

#[test]
fn identical_scores_have_no_diff() {
    let doc = doc_with(&["Flute"], 2);
    assert!(diff(doc.score(), doc.score()).is_empty());
}

#[test]
fn writing_a_note_is_one_addition_and_rest_regrouping_is_invisible() {
    let mut doc = doc_with(&["Flute"], 1);
    let d = diff_of(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": q(), "pitches": ["C5"]}),
    );
    assert_eq!(d.len(), 1, "{d:#?}");
    let Change::EventAdded { after, .. } = &d.changes[0] else {
        panic!("{d:#?}")
    };
    assert_eq!(after.position, "bar 1, beat 2");
    assert_eq!(after.notes[0].pitch.to_string(), "C5");

    // Deleting it again is one removal, though the rests around it are regrouped.
    let e = doc
        .score()
        .voice(
            doc.score().staves().next().unwrap().id,
            doc.score().measure_id_at(0).unwrap(),
            1,
        )
        .unwrap()[1];
    let d = diff_of(
        &mut doc,
        json!({"command": "delete_event", "event": {"event": e}}),
    );
    assert_eq!(d.len(), 1);
    assert!(matches!(d.changes[0], Change::EventRemoved { .. }));
}

#[test]
fn pitch_duration_and_tie_edits_are_changes_with_before_and_after() {
    let mut doc = doc_with(&["Flute"], 1);
    let a = write(&mut doc, 1, "1", q(), &["C5"]);
    write(&mut doc, 1, "2", q(), &["D5"]);
    let e = created(&a);

    let d = diff_of(
        &mut doc,
        json!({"command": "set_pitch", "note": {"event": e}, "pitch": "D5"}),
    );
    let Change::EventChanged { before, after, .. } = &d.changes[0] else {
        panic!()
    };
    assert_eq!(
        (
            before.notes[0].pitch.to_string(),
            after.notes[0].pitch.to_string()
        ),
        ("C5".into(), "D5".into())
    );
    assert_eq!(
        before.notes[0].id, after.notes[0].id,
        "the note keeps its ID"
    );

    let d = diff_of(&mut doc, json!({"command": "tie", "note": {"event": e}}));
    let Change::EventChanged { after, .. } = &d.changes[0] else {
        panic!()
    };
    assert!(after.notes[0].tie_to.is_some());

    let d = diff_of(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": e}, "value": {"base": "eighth"}}),
    );
    assert_eq!(
        d.len(),
        1,
        "shortening breaks the tie on the same event: {d:#?}"
    );
    let Change::EventChanged { before, after, .. } = &d.changes[0] else {
        panic!()
    };
    assert_eq!(
        (before.value.base, after.value.base),
        (BaseValue::Quarter, BaseValue::Eighth)
    );
    assert!(!after.moved_from(before));
}

#[test]
fn inserting_a_measure_does_not_move_later_music() {
    let mut doc = doc_with(&["Flute"], 2);
    write(&mut doc, 2, "1", q(), &["E5"]);
    let d = diff_of(
        &mut doc,
        json!({"command": "insert_measures", "before": {"number": 1}, "count": 1}),
    );
    assert_eq!(d.len(), 1, "{d:#?}");
    assert!(matches!(&d.changes[0], Change::MeasureAdded { after, .. } if after.number == 1));
}

#[test]
fn rebarring_shows_moves_new_tie_pieces_and_the_meter_change() {
    let mut doc = doc_with(&["Flute"], 2);
    write(&mut doc, 1, "3", h(), &["C5"]);
    let d = diff_of(
        &mut doc,
        json!({"command": "set_time_signature", "measure": {"number": 1},
        "time": {"numerator": 3, "denominator": 4}}),
    );
    let c = d.counts();
    assert_eq!(c.get("measures_changed"), Some(&1));
    assert_eq!(
        c.get("events_changed"),
        Some(&1),
        "the first piece: shorter and tied"
    );
    assert_eq!(c.get("events_added"), Some(&1), "the second piece");
}

#[test]
fn parts_tuplets_and_explicit_rests_appear() {
    let mut doc = doc_with(&["Flute"], 1);
    let d = diff_of(&mut doc, json!({"command": "add_part", "name": "Oboe"}));
    assert_eq!(d.len(), 1, "filler rests in the new part are invisible");
    assert!(
        matches!(&d.changes[0], Change::PartAdded { after, .. } if after.name == "Oboe" && after.index == 1)
    );

    let d = diff_of(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": q(), "pitches": []}),
    );
    assert!(matches!(&d.changes[0], Change::EventAdded { after, .. } if after.is_rest()));

    let d = diff_of(
        &mut doc,
        json!({"command": "create_tuplet", "at": pos("Flute", 1, "3"), "actual": 3, "normal": 2,
        "unit": {"base": "eighth"}}),
    );
    assert_eq!(d.counts().get("tuplets_added"), Some(&1));
    assert_eq!(d.counts().get("events_added"), Some(&3));
}

#[test]
fn changes_come_in_score_order() {
    let mut doc = doc_with(&["Flute"], 2);
    let before = doc.score().clone();
    write(&mut doc, 2, "1", q(), &["G5"]);
    write(&mut doc, 1, "3", q(), &["F5"]);
    write(&mut doc, 1, "1", q(), &["E5"]);
    let d = diff(&before, doc.score());
    let positions: Vec<_> = d
        .changes
        .iter()
        .map(|c| match c {
            Change::EventAdded { after, .. } => after.position.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        positions,
        ["bar 1, beat 1", "bar 1, beat 3", "bar 2, beat 1"]
    );
}

#[test]
fn previews_can_be_diffed_before_accepting() {
    let mut doc = doc_with(&["Flute"], 1);
    let tx = Transaction::single(cmd(
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(),
        "pitches": ["C5", "E5"]}),
    ));
    let p = doc.preview(&tx).unwrap();
    let d = doc.diff_preview(p).unwrap();
    assert_eq!(d.len(), 1);
    let json = serde_json::to_value(&d).unwrap();
    assert_eq!(json["changes"][0]["change"], "event_added");
    assert_eq!(json["changes"][0]["after"]["notes"][1]["pitch"], "E5");
}
