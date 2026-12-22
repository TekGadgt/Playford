//! Slurs (DESIGN §3.7).

mod common;

use common::*;
use playford_core::*;
use serde_json::{Value, json};

/// Flute and two-staff piano, 2 bars of 4/4. Flute bar 1: C5 D5 E5 F5 quarters, bar 2:
/// a whole G5. Piano right hand bar 1: four chords; left hand bar 2: a whole C3.
fn doc() -> Document {
    let mut d = doc_with(&["Flute"], 2);
    run(
        &mut d,
        json!({"command": "add_part", "name": "Piano", "staves": ["treble", "bass"]}),
    );
    for (i, p) in ["C5", "D5", "E5", "F5"].iter().enumerate() {
        write(&mut d, "Flute", 1, 1, &(i + 1).to_string(), q(), &[p]);
        write(
            &mut d,
            "Piano",
            1,
            1,
            &(i + 1).to_string(),
            q(),
            &["C4", "E4", p],
        );
    }
    write(
        &mut d,
        "Flute",
        1,
        2,
        "1",
        json!({"base": "whole"}),
        &["G5"],
    );
    write(
        &mut d,
        "Piano",
        2,
        2,
        "1",
        json!({"base": "whole"}),
        &["C3"],
    );
    d
}

fn write(
    d: &mut Document,
    part: &str,
    staff: u8,
    bar: i64,
    beat: &str,
    value: Value,
    pitches: &[&str],
) {
    run(
        d,
        json!({"command": "write_event", "at": {"position": {"part": {"name": part}, "staff": staff, "measure": bar, "beat": beat}},
               "value": value, "pitches": pitches, "overwrite": true}),
    );
}

fn at(part: &str, staff: u8, bar: i64, beat: &str) -> Value {
    json!({"position": {"part": {"name": part}, "staff": staff, "measure": bar, "beat": beat}})
}

fn slur(d: &mut Document, from: Value, to: Value) -> Result<SlurId, CommandError> {
    let a = try_run(d, json!({"command": "add_slur", "from": from, "to": to}))?;
    match a.outputs[0].created[0] {
        AnyId::Slur(id) => Ok(id),
        other => panic!("created {other:?}"),
    }
}

/// "bar.beat" of a slur's ends, with the narrowed note's pitch if any.
fn ends(d: &Document, id: SlurId) -> (String, String) {
    let s = d.score();
    let sl = s.slur(id).expect("slur exists");
    let show = |e: SlurEnd| {
        let (i, o) = s.event_time(e.event).unwrap();
        let note = e
            .note
            .map(|n| format!(" {}", s.note(n).unwrap().pitch))
            .unwrap_or_default();
        format!("{}@{o}{note}", s.measure_number(i))
    };
    (show(sl.start), show(sl.end))
}

#[test]
fn a_slur_joins_two_notes() {
    let mut d = doc();
    let before = d.score().clone();
    let id = slur(&mut d, at("Flute", 1, 1, "1"), at("Flute", 1, 1, "4")).unwrap();
    assert_eq!(id.to_string().get(..2), Some("sp"));
    assert_eq!(ends(&d, id), ("1@0".into(), "1@3/4".into()));
    let diff = diff(&before, d.score());
    assert!(
        matches!(&diff.changes[..], [Change::SlurAdded { .. }]),
        "{diff:?}"
    );
    run(&mut d, json!({"command": "remove_slur", "slur": id}));
    assert!(d.score().slur(id).is_none());
    d.undo().unwrap();
    assert!(d.score().slur(id).is_some());
}

#[test]
fn a_slur_can_follow_the_top_notes_of_chords() {
    let mut d = doc();
    let id = try_run(
        &mut d,
        json!({"command": "add_slur", "from": at("Piano", 1, 1, "1"), "from_pitch": "C5",
               "to": at("Piano", 1, 1, "3"), "to_pitch": "E5"}),
    )
    .unwrap();
    let AnyId::Slur(id) = id.outputs[0].created[0] else {
        panic!()
    };
    assert_eq!(ends(&d, id), ("1@0 C5".into(), "1@1/2 E5".into()));
    // A pitch on a single note narrows nothing.
    let id = try_run(
        &mut d,
        json!({"command": "add_slur", "from": at("Flute", 1, 1, "1"), "from_pitch": "C5",
               "to": at("Flute", 1, 1, "2")}),
    )
    .unwrap();
    let AnyId::Slur(id) = id.outputs[0].created[0] else {
        panic!()
    };
    assert_eq!(ends(&d, id), ("1@0".into(), "1@1/4".into()));
}

#[test]
fn slurs_may_cross_voices_and_staves_but_not_parts() {
    let mut d = doc();
    slur(&mut d, at("Piano", 1, 1, "4"), at("Piano", 2, 2, "1")).unwrap();
    let err = slur(&mut d, at("Flute", 1, 1, "1"), at("Piano", 1, 1, "2")).unwrap_err();
    assert!(err.message.contains("same part"), "{err}");
    let err = slur(&mut d, at("Flute", 1, 1, "3"), at("Flute", 1, 1, "2")).unwrap_err();
    assert!(err.message.contains("before its end"), "{err}");
    let err = slur(&mut d, at("Flute", 1, 1, "2"), at("Flute", 1, 1, "2")).unwrap_err();
    assert!(err.message.contains("before its end"), "{err}");
    let err = slur(&mut d, at("Piano", 2, 2, "1"), at("Piano", 1, 1, "2")).unwrap_err();
    assert!(err.message.contains("before its end"), "{err}");
}

#[test]
fn slurs_go_from_note_to_note() {
    let mut d = doc();
    run(
        &mut d,
        json!({"command": "delete_event", "event": at("Flute", 1, 1, "2")}),
    );
    let err = slur(&mut d, at("Flute", 1, 1, "1"), at("Flute", 1, 1, "2")).unwrap_err();
    assert!(err.message.contains("is a rest"), "{err}");
}

#[test]
fn deleting_an_end_moves_it_inward() {
    let mut d = doc();
    let id = slur(&mut d, at("Flute", 1, 1, "1"), at("Flute", 1, 2, "1")).unwrap();
    // The end (bar 2) goes: it moves back to the last note inside, F5 on beat 4.
    run(
        &mut d,
        json!({"command": "delete_event", "event": at("Flute", 1, 2, "1")}),
    );
    assert_eq!(ends(&d, id), ("1@0".into(), "1@3/4".into()));
    // The start goes: it moves on to D5.
    run(
        &mut d,
        json!({"command": "delete_event", "event": at("Flute", 1, 1, "1")}),
    );
    assert_eq!(ends(&d, id), ("1@1/4".into(), "1@3/4".into()));
    // Down to one note: the slur goes.
    run(
        &mut d,
        json!({"command": "delete_event", "event": at("Flute", 1, 1, "3")}),
    );
    assert!(d.score().slur(id).is_some());
    run(
        &mut d,
        json!({"command": "delete_event", "event": at("Flute", 1, 1, "4")}),
    );
    assert!(d.score().slur(id).is_none());
    assert!(validate(d.score()).is_empty());
}

#[test]
fn removing_a_narrowed_note_keeps_the_slur_on_its_chord() {
    let mut d = doc();
    run(
        &mut d,
        json!({"command": "add_slur", "from": at("Piano", 1, 1, "1"), "from_pitch": "C5",
               "to": at("Piano", 1, 1, "2"), "to_pitch": "D5"}),
    );
    let id = d.score().slurs().next().unwrap().id;
    run(
        &mut d,
        json!({"command": "remove_note", "note": {"position": at("Piano", 1, 1, "1")["position"], "pitch": "C5"}}),
    );
    assert_eq!(ends(&d, id), ("1@0".into(), "1@1/4 D5".into()));
}

#[test]
fn a_split_note_ends_the_slur_on_its_last_piece() {
    let mut d = doc();
    let id = slur(&mut d, at("Flute", 1, 1, "4"), at("Flute", 1, 2, "1")).unwrap();
    // In 2/4 the whole note in old bar 2 becomes two tied halves, in bars 3 and 4.
    run(
        &mut d,
        json!({"command": "set_time_signature", "measure": {"number": 1}, "time": {"numerator": 2, "denominator": 4}}),
    );
    assert_eq!(ends(&d, id), ("2@1/4".into(), "4@0".into()));
    assert!(validate(d.score()).is_empty());
}

#[test]
fn removing_a_part_removes_its_slurs() {
    let mut d = doc();
    slur(&mut d, at("Piano", 1, 1, "1"), at("Piano", 1, 1, "2")).unwrap();
    run(
        &mut d,
        json!({"command": "remove_part", "part": {"name": "Piano"}}),
    );
    assert_eq!(d.score().slurs().count(), 0);
}
