//! Inserting and deleting time: later music moves along and re-flows into the bars.

mod common;

use common::*;
use playford_core::*;
use serde_json::{Value, json};

fn write(
    doc: &mut Document,
    part: &str,
    bar: i64,
    beat: &str,
    value: Value,
    pitches: &[&str],
) -> Applied {
    run(
        doc,
        json!({"command": "write_event", "at": pos(part, bar, beat), "value": value, "pitches": pitches}),
    )
}

fn shift(
    doc: &mut Document,
    verb: &str,
    at: Value,
    value: Value,
    count: u32,
    scope: &str,
) -> Result<Applied, CommandError> {
    try_run(
        doc,
        json!({"command": verb, "at": at, "value": value, "count": count, "scope": scope}),
    )
}

fn bars(doc: &Document, part: &str) -> Vec<String> {
    let s = doc.score();
    (0..s.measure_count())
        .map(|i| voice_text(s, part, s.measure_number(i), 1))
        .collect()
}

/// Flute: C5 D5 E5 F5 quarters in bar 1, a whole G5 in bar 2.
fn tune() -> Document {
    let mut doc = doc_with(&["Flute", "Cello"], 2);
    for (i, p) in ["C5", "D5", "E5", "F5"].iter().enumerate() {
        write(&mut doc, "Flute", 1, &(i + 1).to_string(), q(), &[p]);
    }
    write(&mut doc, "Flute", 2, "1", json!({"base": "whole"}), &["G5"]);
    write(&mut doc, "Cello", 1, "1", json!({"base": "whole"}), &["C3"]);
    doc
}

#[test]
fn inserting_time_pushes_music_along_and_adds_bars() {
    let mut doc = tune();
    let g = doc
        .score()
        .voice(
            doc.score().staves().next().unwrap().id,
            doc.score().measure_id_at(1).unwrap(),
            1,
        )
        .unwrap()[0];
    let applied = shift(
        &mut doc,
        "insert_time",
        pos("Flute", 1, "2"),
        q(),
        1,
        "voice",
    )
    .unwrap();
    assert_eq!(
        bars(&doc, "Flute"),
        ["C5:q r:q D5:q E5:q", "F5:q G5~:h.", "G5:q r:q r:h"]
    );
    // One bar was added, and returned; the cello got rests in it and is otherwise untouched.
    assert_eq!(applied.outputs[0].created.len(), 1);
    assert_eq!(bars(&doc, "Cello"), ["C3:w", "r:w", "r:w"]);
    // The split note keeps its ID on its first piece.
    assert_eq!(
        doc.score().event(g).unwrap().value,
        NoteValue::new(BaseValue::Half, 1)
    );
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn deleting_time_pulls_music_back_and_leaves_rests_at_the_end() {
    let mut doc = tune();
    shift(
        &mut doc,
        "delete_time",
        pos("Flute", 1, "2"),
        q(),
        2,
        "voice",
    )
    .unwrap();
    assert_eq!(bars(&doc, "Flute"), ["C5:q F5:q G5~:h", "G5:h r:h"]);
    assert_eq!(
        doc.score().measure_count(),
        2,
        "deleting never removes bars"
    );
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn the_whole_score_moves_together() {
    let mut doc = tune();
    shift(
        &mut doc,
        "insert_time",
        pos("Flute", 1, "1"),
        h(),
        1,
        "score",
    )
    .unwrap();
    assert_eq!(
        bars(&doc, "Flute"),
        ["r:h C5:q D5:q", "E5:q F5:q G5~:h", "G5:h r:h"]
    );
    assert_eq!(bars(&doc, "Cello"), ["r:h C3~:h", "C3:h r:h", "r:w"]);
    shift(
        &mut doc,
        "delete_time",
        pos("Cello", 1, "1"),
        h(),
        1,
        "score",
    )
    .unwrap();
    // The music is back where it was; the G5 split by the insert stays two tied halves.
    assert_eq!(
        bars(&doc, "Flute"),
        ["C5:q D5:q E5:q F5:q", "G5~:h G5:h", "r:w"]
    );
    assert_eq!(bars(&doc, "Cello"), ["C3~:h C3:h", "r:w", "r:w"]);
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn time_inside_a_note_is_refused() {
    let mut doc = tune();
    let before = doc.score().clone();
    let e = shift(
        &mut doc,
        "insert_time",
        pos("Cello", 1, "2"),
        q(),
        1,
        "voice",
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
    assert!(
        e.message
            .contains("cannot insert time inside C3 whole (at bar 1, beat 1)"),
        "{e}"
    );
    // In the whole score, the cello's whole note is in the way of the flute's beat 2.
    let e = shift(
        &mut doc,
        "insert_time",
        pos("Flute", 1, "2"),
        q(),
        1,
        "score",
    )
    .unwrap_err();
    assert!(e.message.contains("C3 whole"), "{e}");
    let e = shift(
        &mut doc,
        "delete_time",
        pos("Flute", 2, "3"),
        q(),
        1,
        "voice",
    )
    .unwrap_err();
    assert!(e.message.contains("cannot delete part of G5 whole"), "{e}");
    let e = shift(
        &mut doc,
        "delete_time",
        pos("Flute", 2, "1"),
        h(),
        3,
        "voice",
    )
    .unwrap_err();
    assert!(e.message.contains("the score ends before 3 halves"), "{e}");
    assert_eq!(doc.score(), &before);
}

#[test]
fn inserting_inside_rests_playford_filled_is_fine() {
    let mut doc = doc_with(&["Flute"], 1);
    write(&mut doc, "Flute", 1, "4", q(), &["A4"]);
    // Bar 1 is r:h. r:q A4:q; beat 2 is inside the half rest.
    shift(
        &mut doc,
        "insert_time",
        pos("Flute", 1, "2"),
        json!({"base": "eighth"}),
        1,
        "voice",
    )
    .unwrap();
    assert_eq!(
        bars(&doc, "Flute"),
        ["r:h r:q r:8 A4~:8", "A4:8 r:8 r:q r:h"]
    );
}

#[test]
fn other_voices_stay_put_and_tuplets_move_whole() {
    let mut doc = tune();
    run(
        &mut doc,
        json!({"command": "write_event", "at": {"position": {"part": {"name": "Flute"}, "voice": 2, "measure": 1}}, "value": h(), "pitches": ["A4"]}),
    );
    run(
        &mut doc,
        json!({"command": "create_tuplet", "at": pos("Flute", 2, "1"), "actual": 3, "normal": 2, "unit": q(), "overwrite": true}),
    );
    shift(
        &mut doc,
        "insert_time",
        pos("Flute", 1, "1"),
        h(),
        1,
        "voice",
    )
    .unwrap();
    let s = doc.score();
    assert_eq!(
        voice_text(s, "Flute", 1, 2),
        "A4:h r:h",
        "voice 2 did not move"
    );
    assert_eq!(voice_text(s, "Flute", 2, 1), "E5:q F5:q r:qt r:qt r:qt");
    // A quarter more would push the tuplet across the bar line.
    let e = shift(
        &mut doc,
        "insert_time",
        pos("Flute", 1, "1"),
        q(),
        1,
        "voice",
    )
    .unwrap_err();
    assert!(
        e.message
            .contains("tuplet at bar 2, beat 3 would come to cross a bar line"),
        "{e}"
    );
}

#[test]
fn slurs_follow_their_notes_and_clefs_move_with_the_score() {
    let mut doc = tune();
    let staff = doc.score().staves().next().unwrap().id;
    let bar1 = doc.score().measure_id_at(0).unwrap();
    let evs: Vec<EventId> = doc
        .score()
        .voice(staff, bar1, 1)
        .unwrap()
        .iter()
        .copied()
        .collect();
    run(
        &mut doc,
        json!({"command": "add_slur", "from": {"event": evs[1]}, "to": {"event": evs[3]}}),
    );
    run(
        &mut doc,
        json!({"command": "set_clef", "at": {"part": {"name": "Cello"}, "measure": 2}, "clef": "tenor"}),
    );
    shift(
        &mut doc,
        "insert_time",
        pos("Flute", 1, "1"),
        q(),
        1,
        "score",
    )
    .unwrap();
    let s = doc.score();
    let slur = s.slurs().next().unwrap();
    assert_eq!((slur.start.event, slur.end.event), (evs[1], evs[3]));
    let cello = s.staves().nth(1).unwrap().id;
    // The clef was at bar 2, beat 1; now at beat 2, where the cello's music then starts.
    assert_eq!(s.clef_at(cello, 1, Fraction::ZERO), Clef::Treble);
    assert_eq!(s.clef_at(cello, 1, Fraction::new(1, 4)), Clef::Tenor);
    // Deleting the slurred notes takes the slur with them.
    shift(
        &mut doc,
        "delete_time",
        pos("Flute", 1, "2"),
        q(),
        3,
        "voice",
    )
    .unwrap();
    assert_eq!(doc.score().slurs().count(), 0);
    assert!(validate(doc.score()).is_empty());
}
