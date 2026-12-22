mod common;

use common::*;
use playford_core::*;
use serde_json::{Value, json};

fn triplet_at(doc: &mut Document, beat: &str) -> Applied {
    run(
        doc,
        json!({"command": "create_tuplet", "at": pos("Flute", 1, beat), "actual": 3, "normal": 2,
            "unit": {"base": "eighth"}}),
    )
}

fn eighth() -> Value {
    json!({"base": "eighth"})
}

#[test]
fn creating_a_triplet_replaces_rests() {
    let mut doc = doc_with(&["Flute"], 1);
    let a = triplet_at(&mut doc, "2");
    assert!(matches!(a.outputs[0].created[0], AnyId::Tuplet(_)));
    assert_eq!(a.outputs[0].created.len(), 4, "tuplet plus three rests");
    assert_eq!(
        voice_text(doc.score(), "Flute", 1, 1),
        "r:q r:8t r:8t r:8t r:h"
    );
}

#[test]
fn writing_inside_a_triplet_uses_sounding_beats() {
    let mut doc = doc_with(&["Flute"], 1);
    triplet_at(&mut doc, "2");
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2 1/3"), "value": eighth(), "pitches": ["D5"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": eighth(), "pitches": ["C5"]}),
    );
    assert_eq!(
        voice_text(doc.score(), "Flute", 1, 1),
        "r:q C5:8t D5:8t r:8t r:h"
    );
    // The event after the triplet starts on beat 3 exactly.
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "3"), "value": q(), "pitches": ["E5"]}),
    );
    assert_eq!(
        voice_text(doc.score(), "Flute", 1, 1),
        "r:q C5:8t D5:8t r:8t E5:q r:q"
    );
}

#[test]
fn durations_change_inside_a_triplet() {
    let mut doc = doc_with(&["Flute"], 1);
    triplet_at(&mut doc, "1");
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": eighth(), "pitches": ["C5"]}),
    );
    run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": created(&a)}, "value": q()}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:qt r:8t r:q r:h");
    let err = try_run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": created(&a)}, "value": h()}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::CrossesTuplet);
    assert!(err.hint.unwrap().contains("dotted quarter"));
}

#[test]
fn tuplets_are_obstacles_that_overwrite_replaces_whole() {
    let mut doc = doc_with(&["Flute"], 1);
    triplet_at(&mut doc, "2");
    let err = try_run(&mut doc, json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["C4"]})).unwrap_err();
    assert_eq!(err.code, ErrorCode::Occupied);
    assert!(err.hint.unwrap().contains("remove_tuplet"));
    // Covering only part of it is refused even with overwrite.
    let err = try_run(&mut doc, json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": {"base": "quarter", "dots": 1},
        "pitches": ["C4"], "overwrite": true})).unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["C4"], "overwrite": true}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C4:h r:h");
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn removing_a_tuplet_leaves_rests() {
    let mut doc = doc_with(&["Flute"], 1);
    triplet_at(&mut doc, "2");
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2 2/3"), "value": eighth(), "pitches": ["G5"]}),
    );
    run(
        &mut doc,
        json!({"command": "remove_tuplet", "tuplet": {"event": created(&a)}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:q r:q r:h");
}

#[test]
fn quintuplets_and_bad_ratios() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "create_tuplet", "at": pos("Flute", 1, "1"), "actual": 5, "normal": 4, "unit": {"base": "16th"}}),
    );
    assert_eq!(
        voice_text(doc.score(), "Flute", 1, 1),
        "r:16t r:16t r:16t r:16t r:16t r:q r:h"
    );
    let err = try_run(&mut doc, json!({"command": "create_tuplet", "at": pos("Flute", 1, "3"), "actual": 2, "normal": 2, "unit": {"base": "eighth"}}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = try_run(&mut doc, json!({"command": "create_tuplet", "at": pos("Flute", 1, "1"), "actual": 3, "normal": 2, "unit": {"base": "32nd"}}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported, "no nested tuplets yet");
}

#[test]
fn ties_work_into_and_out_of_tuplets() {
    let mut doc = doc_with(&["Flute"], 1);
    triplet_at(&mut doc, "1");
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1 2/3"), "value": eighth(), "pitches": ["A4"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": q(), "pitches": ["A4"]}),
    );
    run(
        &mut doc,
        json!({"command": "tie", "note": {"event": created(&a)}}),
    );
    assert_eq!(
        voice_text(doc.score(), "Flute", 1, 1),
        "r:8t r:8t A4~:8t A4:q r:h"
    );
}

#[test]
fn triplet_positions_outside_a_tuplet_explain_what_to_do() {
    let mut doc = doc_with(&["Flute"], 1);
    let err = try_run(&mut doc, json!({"command": "write_event", "at": pos("Flute", 1, "1 1/3"), "value": eighth(), "pitches": ["C5"]}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert!(err.message.contains("only be reached inside a tuplet"));
    assert!(err.hint.unwrap().contains("create_tuplet"));
}
