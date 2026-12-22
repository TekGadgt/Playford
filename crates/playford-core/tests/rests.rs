//! Rest normalization: filler rests are regrouped by the meter after every edit;
//! rests written on purpose are kept as written.

mod common;

use common::*;
use playford_core::*;
use serde_json::json;

fn write(
    doc: &mut Document,
    part: &str,
    bar: i64,
    beat: &str,
    value: serde_json::Value,
    pitches: &[&str],
) -> Applied {
    run(
        doc,
        json!({"command": "write_event", "at": pos(part, bar, beat), "value": value, "pitches": pitches}),
    )
}

fn time(doc: &mut Document, n: u8, d: u8) {
    run(
        doc,
        json!({"command": "set_time_signature", "measure": {"number": 1}, "time": {"numerator": n, "denominator": d}}),
    );
}

#[test]
fn deleting_notes_merges_rests_by_the_meter() {
    let mut doc = doc_with(&["Flute"], 1);
    let mut ids = Vec::new();
    for (beat, p) in [("1", "C5"), ("2", "D5"), ("3", "E5"), ("4", "F5")] {
        ids.push(created(&write(&mut doc, "Flute", 1, beat, q(), &[p])));
    }
    run(
        &mut doc,
        json!({"command": "delete_event", "event": {"event": ids[1]}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:q r:q E5:q F5:q");
    assert!(
        doc.score().event(EventId(ids[1])).is_some(),
        "an unchanged rest keeps its ID"
    );

    // Beats 2 and 3 are not a half bar, so they stay two quarter rests.
    run(
        &mut doc,
        json!({"command": "delete_event", "event": {"event": ids[2]}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:q r:q r:q F5:q");

    // Beats 3 and 4 are, so they become a half rest.
    run(
        &mut doc,
        json!({"command": "delete_event", "event": {"event": ids[3]}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:q r:q r:h");

    // An empty bar gets one rest.
    run(
        &mut doc,
        json!({"command": "delete_event", "event": {"event": ids[0]}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:w");
}

#[test]
fn explicit_rests_are_kept_as_written() {
    let mut doc = doc_with(&["Flute"], 1);
    write(&mut doc, "Flute", 1, "1", q(), &[]);
    write(&mut doc, "Flute", 1, "2", q(), &[]);
    write(&mut doc, "Flute", 1, "4", q(), &["C5"]);
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:q r:q r:q C5:q");

    let mut plain = doc_with(&["Flute"], 1);
    write(&mut plain, "Flute", 1, "4", q(), &["C5"]);
    assert_eq!(voice_text(plain.score(), "Flute", 1, 1), "r:h r:q C5:q");
}

#[test]
fn three_four_does_not_use_half_rests_for_two_beats() {
    let mut doc = doc_with(&["Flute"], 1);
    time(&mut doc, 3, 4);
    write(&mut doc, "Flute", 1, "3", q(), &["C5"]);
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:q r:q C5:q");
}

#[test]
fn compound_meters_use_dotted_beat_rests() {
    let mut doc = doc_with(&["Flute"], 1);
    time(&mut doc, 12, 8);
    write(
        &mut doc,
        "Flute",
        1,
        "4",
        json!({"base": "quarter", "dots": 1}),
        &["C5"],
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:h. r:q. C5:q.");

    let mut six = doc_with(&["Flute"], 1);
    time(&mut six, 6, 8);
    write(
        &mut six,
        "Flute",
        1,
        "1",
        json!({"base": "eighth"}),
        &["C5"],
    );
    assert_eq!(voice_text(six.score(), "Flute", 1, 1), "C5:8 r:8 r:8 r:q.");
}

#[test]
fn pickup_rests_follow_the_end_of_a_full_bar() {
    let mut doc = doc_with(&["Flute"], 2);
    run(
        &mut doc,
        json!({"command": "set_measure_kind", "measure": {"number": 1},
        "kind": {"kind": "pickup", "length": "3/8"}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 0, 1), "r:q.");
    // The pickup covers beats 3.5 to 4.5 of a 4/4 bar; rests show beat 4.
    write(
        &mut doc,
        "Flute",
        0,
        "2",
        json!({"base": "eighth"}),
        &["G4"],
    );
    assert_eq!(voice_text(doc.score(), "Flute", 0, 1), "r:8 r:8 G4:8");
}

#[test]
fn meter_changes_regroup_rests_in_irregular_bars() {
    let mut doc = doc_with(&["Flute"], 2);
    run(
        &mut doc,
        json!({"command": "set_measure_kind", "measure": {"number": 2},
        "kind": {"kind": "irregular", "length": "5/8"}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "r:h r:8");
    time(&mut doc, 3, 4);
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "r:q r:q r:8");
}
