//! Rebarring: meter changes re-flow music into bars of the new length.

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

fn meter(doc: &mut Document, bar: i64, n: u8, d: u8) -> Result<Applied, CommandError> {
    try_run(
        doc,
        json!({"command": "set_time_signature", "measure": {"number": bar},
        "time": {"numerator": n, "denominator": d}}),
    )
}

fn bars(doc: &Document) -> Vec<String> {
    let s = doc.score();
    (0..s.measure_count())
        .map(|i| voice_text(s, "Flute", s.measure_number(i), 1))
        .collect()
}

#[test]
fn notes_crossing_new_bar_lines_are_tied() {
    let mut doc = doc_with(&["Flute"], 2);
    let c = write(&mut doc, 1, "3", h(), &["C5"]);
    write(&mut doc, 2, "1", q(), &["D5"]);
    meter(&mut doc, 1, 3, 4).unwrap();
    assert_eq!(bars(&doc), ["r:q r:q C5~:q", "C5:q D5:q r:q"]);
    // The first piece keeps the event's ID.
    assert_eq!(
        doc.score().event(EventId(created(&c))).unwrap().value.base,
        BaseValue::Quarter
    );
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn the_bar_count_is_kept_when_the_music_fits() {
    let mut doc = doc_with(&["Flute"], 4);
    meter(&mut doc, 1, 3, 4).unwrap();
    for bar in 1..=4 {
        write(&mut doc, bar, "1", q(), &["E5"]);
    }
    let first_measure = doc.score().measure_id_at(0);
    meter(&mut doc, 1, 4, 4).unwrap();
    assert_eq!(
        bars(&doc),
        ["E5:q r:q r:q E5:q", "r:h E5:q r:q", "r:q E5:q r:h", "r:w"]
    );
    assert_eq!(
        doc.score().measure_id_at(0),
        first_measure,
        "the run keeps its measure IDs"
    );
}

#[test]
fn existing_ties_survive_and_move_to_the_last_piece() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = write(&mut doc, 1, "3", h(), &["G4"]);
    write(&mut doc, 2, "1", q(), &["G4"]);
    run(
        &mut doc,
        json!({"command": "tie", "note": {"event": created(&a)}}),
    );
    meter(&mut doc, 1, 3, 4).unwrap();
    assert_eq!(bars(&doc), ["r:q r:q G4~:q", "G4~:q G4:q r:q"]);
}

#[test]
fn tuplets_move_whole_or_the_change_is_refused() {
    let mut doc = doc_with(&["Flute"], 2);
    let triplet =
        json!({"command": "create_tuplet", "actual": 3, "normal": 2, "unit": {"base": "eighth"}});
    let mut t = triplet.clone();
    t["at"] = pos("Flute", 1, "4");
    run(&mut doc, t);
    // In 3/4 the triplet (beat 4 of 4/4) starts bar 2: it fits.
    meter(&mut doc, 1, 3, 4).unwrap();
    assert_eq!(bars(&doc)[1], "r:8t r:8t r:8t r:q r:q");
    doc.undo().unwrap();

    // In 7/8 it would straddle the bar line.
    let before = doc.score().clone();
    let err = meter(&mut doc, 1, 7, 8).unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert!(err.message.contains("bar 1, beat 4"), "{}", err.message);
    assert_eq!(doc.score(), &before);
}

#[test]
fn key_changes_move_with_the_music() {
    let mut doc = doc_with(&["Flute"], 4);
    run(
        &mut doc,
        json!({"command": "set_key_signature", "measure": {"number": 3}, "key": {"fifths": -3}}),
    );
    meter(&mut doc, 1, 3, 4).unwrap();
    // The change was 2 whole notes in: 3/4 bars 1-2 end at 1 1/2, so it applies from bar 4.
    let s = doc.score();
    assert_eq!(s.measure_count(), 4);
    assert_eq!(s.key_signature_at(2).fifths, 0);
    assert_eq!(s.key_signature_at(3).fifths, -3);
}

#[test]
fn second_voices_reflow_too() {
    let mut doc = doc_with(&["Flute"], 2);
    let mut at = pos("Flute", 2, "2");
    at["position"]["voice"] = json!(2);
    run(
        &mut doc,
        json!({"command": "write_event", "at": at, "value": q(), "pitches": ["A4"]}),
    );
    meter(&mut doc, 1, 2, 4).unwrap();
    let s = doc.score();
    assert_eq!(s.measure_count(), 3, "the music needs one more bar");
    assert_eq!(voice_text(s, "Flute", 3, 2), "r:q A4:q");
    assert_eq!(
        voice_text(s, "Flute", 1, 2),
        "-",
        "voices that held only filler rests are dropped"
    );
}

#[test]
fn empty_bars_are_neither_invented_nor_deleted() {
    let mut doc = doc_with(&["Flute"], 32);
    write(&mut doc, 1, "1", h(), &["C5"]);
    meter(&mut doc, 1, 3, 4).unwrap();
    assert_eq!(doc.score().measure_count(), 32);
    meter(&mut doc, 1, 7, 8).unwrap();
    assert_eq!(doc.score().measure_count(), 32);
}

#[test]
fn rebarring_is_one_undo_step() {
    let mut doc = doc_with(&["Flute"], 3);
    write(&mut doc, 1, "2", h(), &["C5"]);
    write(
        &mut doc,
        3,
        "1",
        json!({"base": "half", "dots": 1}),
        &["B4"],
    );
    let before = doc.score().clone();
    meter(&mut doc, 1, 5, 8).unwrap();
    assert!(validate(doc.score()).is_empty());
    doc.undo().unwrap();
    assert_eq!(doc.score(), &before);
}

fn write_split(
    doc: &mut Document,
    bar: i64,
    beat: &str,
    value: Value,
    pitches: &[&str],
) -> Result<Applied, CommandError> {
    try_run(
        doc,
        json!({"command": "write_event", "at": pos("Flute", bar, beat), "value": value,
        "pitches": pitches, "split_at_barlines": true}),
    )
}

#[test]
fn long_notes_can_be_tied_into_the_next_bar() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = write_split(&mut doc, 1, "3", json!({"base": "whole"}), &["C5"]).unwrap();
    assert_eq!(bars(&doc), ["r:h C5~:h", "C5:h r:h"]);
    // Event and note of the first piece, then of the second.
    assert_eq!(a.outputs[0].created.len(), 4);

    let mut doc = doc_with(&["Flute"], 2);
    write_split(
        &mut doc,
        1,
        "2",
        json!({"base": "half", "dots": 2}),
        &["D5"],
    )
    .unwrap();
    assert_eq!(bars(&doc), ["r:q D5~:h.", "D5:8 r:8 r:q r:h"]);
}

#[test]
fn without_the_option_the_error_suggests_it() {
    let mut doc = doc_with(&["Flute"], 2);
    let err = try_run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "4"),
        "value": h(), "pitches": ["C5"]}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::CrossesBarline);
    assert!(err.hint.unwrap().contains("split_at_barlines"));
}

#[test]
fn splitting_past_the_last_bar_or_into_notes_fails_cleanly() {
    let mut doc = doc_with(&["Flute"], 1);
    let err = write_split(&mut doc, 1, "4", h(), &["C5"]).unwrap_err();
    assert_eq!(err.code, ErrorCode::CrossesBarline);
    assert!(err.hint.unwrap().contains("insert measures"));

    let mut doc = doc_with(&["Flute"], 2);
    write(&mut doc, 2, "1", q(), &["E5"]);
    let before = doc.score().clone();
    let err = write_split(&mut doc, 1, "4", h(), &["C5"]).unwrap_err();
    assert_eq!(err.code, ErrorCode::Occupied);
    assert_eq!(doc.score(), &before);
}

#[test]
fn set_duration_can_split_too() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = write(&mut doc, 1, "4", q(), &["G4"]);
    let r = run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": created(&a)},
        "value": {"base": "whole"}, "split_at_barlines": true}),
    );
    assert_eq!(bars(&doc), ["r:h r:q G4~:q", "G4:h. r:q"]);
    assert_eq!(r.outputs[0].created.len(), 2);
}

#[test]
fn split_rests_stay_rests_without_ties() {
    let mut doc = doc_with(&["Flute"], 2);
    write(&mut doc, 1, "1", h(), &["C5"]);
    write_split(&mut doc, 1, "3", json!({"base": "whole"}), &[]).unwrap();
    assert_eq!(bars(&doc), ["C5:h r:h", "r:h r:h"]);
}

#[test]
fn meter_changes_cannot_grow_the_score_without_bound() {
    let mut doc = doc_with(&["Flute"], 200);
    write(&mut doc, 200, "4", q(), &["C5"]);
    let before = doc.score().clone();
    // 200 bars of 4/4 in 1/64 would need 51,200 bars.
    let err = meter(&mut doc, 1, 1, 64).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert!(err.message.contains(&MAX_MEASURES.to_string()));
    assert_eq!(doc.score(), &before);
}

#[test]
fn inserting_measures_is_capped_in_total() {
    let mut doc = doc_with(&["Flute"], 0);
    run(
        &mut doc,
        json!({"command": "insert_measures", "count": 10000}),
    );
    let err = try_run(&mut doc, json!({"command": "insert_measures", "count": 1})).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[test]
fn parts_are_capped() {
    let mut doc = Document::new();
    for i in 0..MAX_PARTS {
        run(
            &mut doc,
            json!({"command": "add_part", "name": format!("P{i}")}),
        );
    }
    let err = try_run(
        &mut doc,
        json!({"command": "add_part", "name": "One too many"}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}
