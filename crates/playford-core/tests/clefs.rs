//! Clef changes (DESIGN §3.8).

mod common;

use common::*;
use playford_core::*;
use serde_json::{Value, json};

fn at(part: &str, measure: i64, beat: &str) -> Value {
    json!({"part": {"name": part}, "measure": measure, "beat": beat})
}

fn set_clef(
    doc: &mut Document,
    measure: i64,
    beat: &str,
    clef: &str,
) -> Result<Applied, CommandError> {
    try_run(
        doc,
        json!({"command": "set_clef", "at": at("Bassoon", measure, beat), "clef": clef}),
    )
}

/// Every clef change of the first staff, as "bar:offset=clef".
fn changes(doc: &Document) -> Vec<String> {
    let s = doc.score();
    let staff = s.staves().next().unwrap().id;
    let mut out = Vec::new();
    for i in 0..s.measure_count() {
        for (o, c) in s.clef_changes(staff, s.measure_id_at(i).unwrap()) {
            out.push(format!("{}:{o}={c:?}", s.measure_number(i)));
        }
    }
    out
}

fn opening(doc: &Document) -> Clef {
    doc.score().staves().next().unwrap().clef
}

fn bassoon(bars: u32) -> Document {
    let mut doc = Document::new();
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Bassoon", "staves": ["bass"]}),
    );
    run(
        &mut doc,
        json!({"command": "insert_measures", "count": bars}),
    );
    doc
}

fn write(doc: &mut Document, measure: i64, beat: &str, value: Value, pitch: &str) {
    run(
        doc,
        json!({"command": "write_event", "at": pos("Bassoon", measure, beat), "value": value, "pitches": [pitch], "overwrite": true}),
    );
}

#[test]
fn a_clef_change_goes_before_a_note_mid_bar() {
    let mut doc = bassoon(2);
    write(&mut doc, 1, "2", q(), "D4");
    let before = doc.score().clone();
    set_clef(&mut doc, 1, "2", "tenor").unwrap();
    assert_eq!(changes(&doc), ["1:1/4=Tenor"]);
    let s = doc.score();
    let staff = s.staves().next().unwrap().id;
    assert_eq!(s.clef_at(staff, 0, Fraction::ZERO), Clef::Bass);
    assert_eq!(s.clef_at(staff, 0, Fraction::new(1, 4)), Clef::Tenor);
    assert_eq!(s.clef_at(staff, 1, Fraction::ZERO), Clef::Tenor);
    let d = diff(&before, s);
    assert!(
        matches!(&d.changes[..], [Change::ClefAdded { clef: Clef::Tenor, at }] if at.position == "bar 1, beat 2"),
        "{d:?}"
    );
}

#[test]
fn a_clef_change_needs_a_note_or_rest_starting_there() {
    let mut doc = bassoon(1);
    write(&mut doc, 1, "1", h(), "D3");
    let err = set_clef(&mut doc, 1, "2", "tenor").unwrap_err();
    assert!(err.message.contains("no note or rest starts"), "{err}");
}

#[test]
fn the_start_of_the_score_is_the_staffs_own_clef() {
    let mut doc = bassoon(2);
    set_clef(&mut doc, 1, "1", "tenor").unwrap();
    assert_eq!(opening(&doc), Clef::Tenor);
    assert!(changes(&doc).is_empty());
    let err = try_run(
        &mut doc,
        json!({"command": "remove_clef", "at": at("Bassoon", 1, "1")}),
    )
    .unwrap_err();
    assert!(err.message.contains("opening clef"), "{err}");
}

#[test]
fn changes_to_the_clef_in_force_are_dropped() {
    let mut doc = bassoon(3);
    // The clef already in force: nothing to do.
    set_clef(&mut doc, 2, "1", "bass").unwrap();
    assert!(changes(&doc).is_empty());
    set_clef(&mut doc, 2, "1", "tenor").unwrap();
    set_clef(&mut doc, 3, "1", "bass").unwrap();
    assert_eq!(changes(&doc), ["2:0=Tenor", "3:0=Bass"]);
    // Removing the tenor clef leaves a change back to bass that changes nothing.
    run(
        &mut doc,
        json!({"command": "remove_clef", "at": at("Bassoon", 2, "1")}),
    );
    assert!(changes(&doc).is_empty());
}

#[test]
fn a_clef_moves_forward_when_its_note_is_covered() {
    let mut doc = bassoon(2);
    write(&mut doc, 1, "2", q(), "D4");
    set_clef(&mut doc, 1, "2", "tenor").unwrap();
    // A half note from beat 1 covers beat 2: the clef moves to the next start, beat 3.
    write(&mut doc, 1, "1", h(), "D3");
    assert_eq!(changes(&doc), ["1:1/2=Tenor"]);
    // A whole note covers the bar: the clef moves to the next bar.
    write(&mut doc, 1, "1", json!({"base": "whole"}), "D3");
    assert_eq!(changes(&doc), ["2:0=Tenor"]);
}

#[test]
fn removing_bars_keeps_the_clef_for_the_music_after() {
    let mut doc = bassoon(4);
    set_clef(&mut doc, 2, "1", "tenor").unwrap();
    run(
        &mut doc,
        json!({"command": "remove_measures", "from": {"number": 2}, "count": 1}),
    );
    assert_eq!(changes(&doc), ["2:0=Tenor"]);
    // Removing the first bar makes it the opening clef.
    run(
        &mut doc,
        json!({"command": "remove_measures", "from": {"number": 1}, "count": 1}),
    );
    assert_eq!(opening(&doc), Clef::Tenor);
    assert!(changes(&doc).is_empty());
}

#[test]
fn rebarring_moves_clefs_with_the_music() {
    let mut doc = bassoon(3);
    set_clef(&mut doc, 2, "1", "tenor").unwrap();
    run(
        &mut doc,
        json!({"command": "set_time_signature", "measure": {"number": 1}, "time": {"numerator": 2, "denominator": 4}}),
    );
    // What was the start of bar 2 in 4/4 is the start of bar 3 in 2/4.
    assert_eq!(changes(&doc), ["3:0=Tenor"]);
    // And back again.
    run(
        &mut doc,
        json!({"command": "set_time_signature", "measure": {"number": 1}, "time": {"numerator": 4, "denominator": 4}}),
    );
    assert_eq!(changes(&doc), ["2:0=Tenor"]);
}

#[test]
fn removing_a_part_removes_its_clef_changes() {
    let mut doc = bassoon(2);
    set_clef(&mut doc, 2, "1", "tenor").unwrap();
    run(
        &mut doc,
        json!({"command": "remove_part", "part": {"name": "Bassoon"}}),
    );
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn undo_restores_clef_changes() {
    let mut doc = bassoon(2);
    set_clef(&mut doc, 2, "1", "tenor").unwrap();
    write(&mut doc, 1, "1", json!({"base": "whole"}), "D3");
    let snapshot = changes(&doc);
    run(
        &mut doc,
        json!({"command": "remove_clef", "at": at("Bassoon", 2, "1")}),
    );
    assert!(changes(&doc).is_empty());
    doc.undo().unwrap();
    assert_eq!(changes(&doc), snapshot);
}
