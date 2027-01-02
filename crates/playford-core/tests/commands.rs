mod common;

use common::*;
use playford_core::*;
use serde_json::json;

#[test]
fn new_parts_and_measures_are_full_of_rests() {
    let mut doc = doc_with(&["Flute"], 2);
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Cello", "staves": ["bass"]}),
    );
    let s = doc.score();
    assert_eq!(voice_text(s, "Flute", 1, 1), "r:w");
    assert_eq!(voice_text(s, "Cello", 2, 1), "r:w");
    assert!(validate(s).is_empty());
}

#[test]
fn known_instruments_supply_staves_and_transposition() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Clarinet", "instrument": "Clarinet in B-flat"}),
    );
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Keys", "instrument": "piano"}),
    );
    // What is given wins over the table.
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Horn", "instrument": "horn", "staves": ["bass"],
               "transposition": {"diatonic": 0, "chromatic": 0}}),
    );
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Theremin", "instrument": "theremin"}),
    );
    let s = doc.score();
    let part = |name: &str| s.parts().find(|p| p.name == name).unwrap();
    let clefs = |name: &str| -> Vec<Clef> {
        part(name)
            .staves
            .iter()
            .map(|id| s.staff(*id).unwrap().clef)
            .collect()
    };
    let clarinet = part("Clarinet");
    assert_eq!(clarinet.instrument.as_deref(), Some("Clarinet in B-flat"));
    assert_eq!(
        clarinet.transposition,
        Transposition {
            diatonic: 1,
            chromatic: 2
        }
    );
    assert_eq!(instrument::for_part(clarinet).unwrap().id, "clarinet-bb");
    assert_eq!(clefs("Keys"), [Clef::Treble, Clef::Bass]);
    assert_eq!(clefs("Horn"), [Clef::Bass]);
    assert_eq!(part("Horn").transposition, Transposition::default());
    assert_eq!(clefs("Theremin"), [Clef::Treble]);
    assert!(instrument::for_part(part("Theremin")).is_none());
    assert!(validate(s).is_empty());
}

#[test]
fn writing_a_note_replaces_part_of_a_rest() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": q(), "pitches": ["C5"]}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:q C5:q r:h");
}

#[test]
fn write_event_returns_event_and_note_ids() {
    let mut doc = doc_with(&["Flute"], 1);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["C4", "E4"]}),
    );
    let created = &a.outputs[0].created;
    assert!(matches!(created[0], AnyId::Event(_)));
    assert!(matches!(created[1], AnyId::Note(_)) && matches!(created[2], AnyId::Note(_)));
}

#[test]
fn notes_in_the_way_fail_unless_overwrite() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": q(), "pitches": ["C5"]}),
    );
    let before = doc.score().clone();
    let err = try_run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["D5"]}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::Occupied);
    assert_eq!(err.position.as_deref(), Some("bar 1, beat 2"));
    assert!(err.hint.unwrap().contains("overwrite"));
    assert_eq!(
        doc.score(),
        &before,
        "a failed command leaves the score untouched"
    );

    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["D5"], "overwrite": true}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "D5:h r:h");
}

#[test]
fn overwrite_shortens_a_note_that_starts_earlier() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["C5"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1.5"), "value": q(), "pitches": ["D5"], "overwrite": true}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:8 D5:q r:8 r:h");
}

#[test]
fn notes_cannot_cross_the_bar_line() {
    let mut doc = doc_with(&["Flute"], 2);
    let err = try_run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "4"), "value": h(), "pitches": ["C5"]}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::CrossesBarline);
    assert!(err.message.contains("only 1/4 left"), "{}", err.message);
    assert!(err.hint.unwrap().contains("quarter"));
}

#[test]
fn set_duration_shortens_and_lengthens() {
    let mut doc = doc_with(&["Flute"], 1);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["C5"]}),
    );
    let e = created(&a);
    run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": e}, "value": q()}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:q r:q r:h");
    run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": e}, "value": {"base": "half", "dots": 1}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:h. r:q");
    assert!(
        doc.score().event(EventId(e)).is_some(),
        "the event keeps its ID"
    );
}

#[test]
fn lengthening_into_a_note_fails_without_overwrite() {
    let mut doc = doc_with(&["Flute"], 1);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": q(), "pitches": ["C5"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": q(), "pitches": ["D5"]}),
    );
    let e = created(&a);
    let err = try_run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": e}, "value": h()}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::Occupied);
    run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": e}, "value": h(), "overwrite": true}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:h r:h");
}

#[test]
fn adding_and_removing_notes_keeps_the_event_id() {
    let mut doc = doc_with(&["Piano"], 1);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Piano", 1, "1"), "value": q(), "pitches": ["E4"]}),
    );
    let e = created(&a);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Piano", 1, "2"), "value": q(), "pitches": ["D5"]}),
    );
    run(
        &mut doc,
        json!({"command": "add_note", "event": {"event": e}, "pitch": "G4"}),
    );
    run(
        &mut doc,
        json!({"command": "add_note", "event": {"event": e}, "pitch": "C4"}),
    );
    assert_eq!(
        voice_text(doc.score(), "Piano", 1, 1),
        "C4+E4+G4:q D5:q r:h",
        "chords are kept low to high"
    );

    for p in ["C4", "E4", "G4"] {
        run(
            &mut doc,
            json!({"command": "remove_note", "note": {"event": e, "pitch": p}}),
        );
    }
    assert_eq!(voice_text(doc.score(), "Piano", 1, 1), "r:q D5:q r:h");
    assert!(doc.score().event(EventId(e)).unwrap().is_rest());

    // A rest becomes a note again with the same ID.
    run(
        &mut doc,
        json!({"command": "add_note", "event": {"event": e}, "pitch": "A4"}),
    );
    assert_eq!(voice_text(doc.score(), "Piano", 1, 1), "A4:q D5:q r:h");
}

#[test]
fn an_event_id_names_a_note_only_when_it_is_not_a_chord() {
    let mut doc = doc_with(&["Piano"], 1);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Piano", 1, "1"), "value": q(), "pitches": ["E4"]}),
    );
    let e = created(&a);
    run(
        &mut doc,
        json!({"command": "set_pitch", "note": {"event": e}, "pitch": "F4"}),
    );
    run(
        &mut doc,
        json!({"command": "add_note", "event": {"event": e}, "pitch": "A4"}),
    );
    let err = try_run(
        &mut doc,
        json!({"command": "set_pitch", "note": {"event": e}, "pitch": "G4"}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::Ambiguous);
    assert!(err.hint.unwrap().contains("F4, A4"));
    run(
        &mut doc,
        json!({"command": "set_pitch", "note": {"event": e, "pitch": "F4"}, "pitch": "G4"}),
    );
    assert_eq!(voice_text(doc.score(), "Piano", 1, 1), "G4+A4:q r:q r:h");
}

#[test]
fn positions_must_land_on_an_event_start() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["C5"]}),
    );
    let err = try_run(
        &mut doc,
        json!({"command": "delete_event", "event": pos("Flute", 1, "2")}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::PositionInsideEvent);
    assert_eq!(err.hint.as_deref(), Some("that event starts at beat 1"));
    run(
        &mut doc,
        json!({"command": "delete_event", "event": pos("Flute", 1, "1")}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:w");
}

#[test]
fn bad_references_explain_themselves() {
    let mut doc = doc_with(&["Flute"], 4);
    let err = try_run(
        &mut doc,
        json!({"command": "delete_event", "event": pos("Oboe", 1, "1")}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(err.hint.as_deref(), Some("parts are: Flute"));
    let err = try_run(
        &mut doc,
        json!({"command": "delete_event", "event": pos("flute", 9, "1")}),
    )
    .unwrap_err();
    assert_eq!(err.hint.as_deref(), Some("bars run from 1 to 4"));
    let err = try_run(
        &mut doc,
        json!({"command": "delete_event", "event": pos("Flute", 1, "5")}),
    )
    .unwrap_err();
    assert!(err.message.contains("past the end"));
}

#[test]
fn ties_join_equal_pitches_and_break_when_pitch_changes() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "3"), "value": h(), "pitches": ["C5"]}),
    );
    let b = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 2, "1"), "value": q(), "pitches": ["C5"]}),
    );
    let first = created(&a);
    run(
        &mut doc,
        json!({"command": "tie", "note": {"event": first}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:h C5~:h");

    // Respelling keeps the tie (same sound); changing the pitch breaks it.
    run(
        &mut doc,
        json!({"command": "set_pitch", "note": {"event": created(&b)}, "pitch": "B#4"}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:h C5~:h");
    run(
        &mut doc,
        json!({"command": "set_pitch", "note": {"event": created(&b)}, "pitch": "D5"}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:h C5:h");

    let err = try_run(
        &mut doc,
        json!({"command": "tie", "note": {"event": first}}),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[test]
fn shortening_a_tied_note_breaks_the_tie() {
    let mut doc = doc_with(&["Flute"], 1);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": q(), "pitches": ["C5"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": q(), "pitches": ["C5"]}),
    );
    run(
        &mut doc,
        json!({"command": "tie", "note": {"event": created(&a)}}),
    );
    run(
        &mut doc,
        json!({"command": "set_duration", "event": {"event": created(&a)}, "value": {"base": "eighth"}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:8 r:8 C5:q r:h");
}

#[test]
fn time_signature_changes_refill_empty_bars() {
    let mut doc = doc_with(&["Flute"], 3);
    run(
        &mut doc,
        json!({"command": "set_time_signature", "measure": {"number": 2}, "time": {"numerator": 3, "denominator": 4}}),
    );
    let s = doc.score();
    assert_eq!(voice_text(s, "Flute", 1, 1), "r:w");
    assert_eq!(voice_text(s, "Flute", 2, 1), "r:h.");
    assert_eq!(voice_text(s, "Flute", 3, 1), "r:h.");
    assert_eq!(s.time_signature_at(2), TimeSignature::new(3, 4));
}

#[test]
fn compound_meters_count_dotted_beats() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "set_time_signature", "measure": {"number": 1}, "time": {"numerator": 6, "denominator": 8}}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "2"), "value": {"base": "eighth"}, "pitches": ["G4"]}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:q. G4:8 r:8 r:8");
}

#[test]
fn pickup_bars_are_bar_zero() {
    let mut doc = doc_with(&["Flute"], 3);
    run(
        &mut doc,
        json!({"command": "set_measure_kind", "measure": {"number": 1}, "kind": {"kind": "pickup", "length": "1/4"}}),
    );
    let s = doc.score();
    assert!(s.has_pickup());
    assert_eq!(voice_text(s, "Flute", 0, 1), "r:q");
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 0, "1"), "value": q(), "pitches": ["D5"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 2, "1"), "value": q(), "pitches": ["E5"]}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "E5:q r:q r:h");

    let err = try_run(&mut doc, json!({"command": "set_measure_kind", "measure": {"number": 2}, "kind": {"kind": "pickup", "length": "1/4"}}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = try_run(
        &mut doc,
        json!({"command": "insert_measures", "before": {"number": 0}, "count": 1}),
    )
    .unwrap_err();
    assert!(err.message.contains("pickup"));
}

#[test]
fn shortening_a_bar_cannot_cut_off_notes() {
    let mut doc = doc_with(&["Flute"], 1);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "4"), "value": q(), "pitches": ["C5"]}),
    );
    let err = try_run(&mut doc, json!({"command": "set_measure_kind", "measure": {"number": 1}, "kind": {"kind": "irregular", "length": "3/4"}}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Occupied);
    run(
        &mut doc,
        json!({"command": "set_measure_kind", "measure": {"number": 1}, "kind": {"kind": "irregular", "length": "5/4"}}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:h r:q C5:q r:q");
}

#[test]
fn removing_measures_keeps_later_signatures() {
    let mut doc = doc_with(&["Flute"], 4);
    run(
        &mut doc,
        json!({"command": "set_time_signature", "measure": {"number": 2}, "time": {"numerator": 3, "denominator": 4}}),
    );
    run(
        &mut doc,
        json!({"command": "set_key_signature", "measure": {"number": 2}, "key": {"fifths": 2}}),
    );
    run(
        &mut doc,
        json!({"command": "remove_measures", "from": {"number": 1}, "count": 2}),
    );
    let s = doc.score();
    assert_eq!(s.measure_count(), 2);
    assert_eq!(s.time_signature_at(0), TimeSignature::new(3, 4));
    assert_eq!(s.key_signature_at(1).fifths, 2);
    assert!(validate(s).is_empty());
}

#[test]
fn second_voices_are_created_on_demand_and_removable() {
    let mut doc = doc_with(&["Piano"], 1);
    let mut at = pos("Piano", 1, "3");
    at["position"]["voice"] = json!(2);
    run(
        &mut doc,
        json!({"command": "write_event", "at": at, "value": q(), "pitches": ["G3"]}),
    );
    assert_eq!(voice_text(doc.score(), "Piano", 1, 2), "r:h G3:q r:q");
    assert_eq!(voice_text(doc.score(), "Piano", 1, 1), "r:w");
    run(
        &mut doc,
        json!({"command": "remove_voice", "staff": {"part": {"name": "Piano"}}, "measure": {"number": 1}, "voice": 2}),
    );
    assert_eq!(voice_text(doc.score(), "Piano", 1, 2), "-");
    let err = try_run(&mut doc, json!({"command": "remove_voice", "staff": {"part": {"name": "Piano"}}, "measure": {"number": 1}, "voice": 1}))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[test]
fn part_names_are_unique_and_matched_without_case() {
    let mut doc = doc_with(&["Violin I"], 1);
    let err = try_run(&mut doc, json!({"command": "add_part", "name": "violin i"})).unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Viola", "staves": ["alto"]}),
    );
    run(
        &mut doc,
        json!({"command": "add_part", "name": "Violin II", "before": {"name": "viola"}}),
    );
    let names: Vec<_> = doc.score().parts().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["Violin I", "Violin II", "Viola"]);
    run(
        &mut doc,
        json!({"command": "remove_part", "part": {"name": "VIOLIN I"}}),
    );
    assert_eq!(doc.score().part_count(), 2);
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn transactions_are_all_or_nothing() {
    let mut doc = doc_with(&["Flute"], 1);
    let before = doc.score().clone();
    let tx = Transaction::new(
        "two notes",
        vec![
            cmd(
                json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": q(), "pitches": ["C5"]}),
            ),
            cmd(
                json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": q(), "pitches": ["D5"]}),
            ),
        ],
    );
    let err = doc.apply(&tx).unwrap_err();
    assert_eq!(err.command_index, Some(1));
    assert_eq!(err.code, ErrorCode::Occupied);
    assert_eq!(doc.score(), &before);
}

#[test]
fn metadata_can_be_set_and_cleared() {
    let mut doc = Document::new();
    run(
        &mut doc,
        json!({"command": "set_metadata", "title": "Air", "composer": "Anon."}),
    );
    assert_eq!(doc.score().metadata().title.as_deref(), Some("Air"));
    run(&mut doc, json!({"command": "set_metadata", "composer": ""}));
    assert_eq!(doc.score().metadata().composer, None);
    assert_eq!(doc.score().metadata().title.as_deref(), Some("Air"));
}

#[test]
fn hostile_fractions_are_rejected_not_crashed_on() {
    let mut doc = doc_with(&["Flute"], 2);
    let kind = |length: &str| {
        json!({"command": "set_measure_kind", "measure": {"number": 2},
            "kind": {"kind": "irregular", "length": length}})
    };
    // Oversized numbers are refused while the command is parsed.
    for length in ["1/3000000019", "3/1000000007", "9223372036854775807/2"] {
        assert!(
            serde_json::from_value::<Command>(kind(length)).is_err(),
            "{length}"
        );
    }
    // Lengths off the note-value grid are refused by the command.
    for length in ["5/12", "1/999983"] {
        let err = try_run(&mut doc, kind(length)).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{length}");
    }
    // Beats with absurd precision are refused too.
    let err = try_run(
        &mut doc,
        json!({"command": "delete_event", "event": pos("Flute", 1, "1.0000001")}),
    );
    assert_eq!(err.unwrap_err().code, ErrorCode::InvalidArgument);
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn a_note_ends_at_most_one_tie() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": {"base": "whole"}, "pitches": ["F#4", "Gb4"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 2, "1"), "value": {"base": "whole"}, "pitches": ["F#4"]}),
    );
    let notes = &a.outputs[0].created;
    let (sharp, flat) = (notes[1].raw(), notes[2].raw());
    run(&mut doc, json!({"command": "tie", "note": {"note": sharp}}));
    let err = try_run(&mut doc, json!({"command": "tie", "note": {"note": flat}})).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(err.hint.unwrap().contains("only one tie"));
}

#[test]
fn names_cannot_hold_control_characters() {
    let mut doc = doc_with(&[], 0);
    let err = try_run(
        &mut doc,
        json!({"command": "add_part", "name": "Evil\u{1b}[2J"}),
    )
    .unwrap_err();
    assert!(err.message.contains("control character"));
    let err = try_run(
        &mut doc,
        json!({"command": "set_metadata", "title": "a\nb"}),
    )
    .unwrap_err();
    assert!(err.message.contains("control character"));
    let long = "x".repeat(MAX_TEXT_LEN + 1);
    assert!(try_run(&mut doc, json!({"command": "add_part", "name": long})).is_err());
}

#[test]
fn names_cannot_reorder_how_they_are_shown() {
    let mut doc = doc_with(&[], 0);
    // "Violin" with a right-to-left override, shown as something else.
    let err = try_run(
        &mut doc,
        json!({"command": "add_part", "name": "Vio\u{202E}nil"}),
    )
    .unwrap_err();
    assert!(err.message.contains("reorders text"), "{}", err.message);
    // Scripts that need joiners are fine.
    try_run(
        &mut doc,
        json!({"command": "add_part", "name": "می\u{200C}خواهم"}),
    )
    .unwrap();
}

#[test]
fn transaction_labels_cannot_hold_control_characters() {
    let mut doc = doc_with(&[], 0);
    let tx: Transaction = serde_json::from_value(json!({
        "label": "evil\u{1b}[2J",
        "commands": [{"command": "set_metadata", "title": "T"}],
    }))
    .unwrap();
    assert!(
        doc.apply(&tx)
            .unwrap_err()
            .message
            .contains("control character")
    );
    assert!(doc.preview(&tx).is_err());
    assert!(!doc.can_undo());
}

#[test]
fn tempo_marks_are_checked_and_survive_bar_changes() {
    let mut doc = doc_with(&["Flute"], 4);
    let set = |bar: i64, per_minute: u16| {
        json!({"command": "set_tempo", "measure": {"number": bar},
        "tempo": {"beat": {"base": "quarter"}, "per_minute": per_minute}})
    };
    for bad in [
        set(1, 0),
        set(1, 1001),
        json!({"command": "set_tempo", "measure": {"number": 1},
               "tempo": {"beat": {"base": "quarter"}, "per_minute": 60, "text": " "}}),
    ] {
        assert_eq!(
            try_run(&mut doc, bad).unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
    run(&mut doc, set(2, 90));
    let s = doc.score();
    assert!(s.tempo_at(0).is_none());
    assert_eq!(s.tempo_at(3).unwrap().per_minute, 90);
    // Removing the bar with the mark carries it to the next bar.
    run(
        &mut doc,
        json!({"command": "remove_measures", "from": {"number": 2}, "count": 1}),
    );
    let s = doc.score();
    assert_eq!(
        s.measure(s.measure_id_at(1).unwrap())
            .unwrap()
            .tempo
            .as_ref()
            .unwrap()
            .per_minute,
        90
    );
    // Rebarring to 2/4 doubles the bars; the mark moves with the music, to old bar 2's start.
    run(
        &mut doc,
        json!({"command": "set_time_signature", "measure": {"number": 1},
        "time": {"numerator": 2, "denominator": 4}}),
    );
    let s = doc.score();
    let marked: Vec<i64> = (0..s.measure_count())
        .filter(|i| {
            s.measure(s.measure_id_at(*i).unwrap())
                .unwrap()
                .tempo
                .is_some()
        })
        .map(|i| s.measure_number(i))
        .collect();
    assert_eq!(marked, [3]);
    run(
        &mut doc,
        json!({"command": "set_tempo", "measure": {"number": 3}}),
    );
    assert!(doc.score().tempo_at(5).is_none());
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn check_groups_are_kept_in_the_score() {
    let mut doc = doc_with(&["Piano", "Violin", "Cello"], 1);
    let groups = |doc: &Document| -> Vec<Vec<String>> {
        let s = doc.score();
        s.check_groups()
            .iter()
            .map(|g| g.iter().map(|p| s.part(*p).unwrap().name.clone()).collect())
            .collect()
    };
    let before = doc.score().clone();
    run(
        &mut doc,
        json!({"command": "set_check_groups", "groups": [
            [{"name": "piano"}],
            [{"name": "Violin"}, {"name": "Cello"}],
        ]}),
    );
    assert_eq!(groups(&doc), [vec!["Piano"], vec!["Violin", "Cello"]]);
    assert!(validate(doc.score()).is_empty());
    let d = diff(&before, doc.score());
    assert_eq!(
        d.changes,
        [Change::Metadata {
            field: "grouping for the checks".into(),
            before: None,
            after: Some("Piano | Violin, Cello".into()),
        }]
    );

    // A part in two groups, or an empty group, is refused and changes nothing.
    let e = try_run(
        &mut doc,
        json!({"command": "set_check_groups", "groups": [
            [{"name": "Piano"}, {"name": "Violin"}],
            [{"name": "Violin"}],
        ]}),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("Violin is in two check groups"),
        "{e}"
    );
    let e = try_run(
        &mut doc,
        json!({"command": "set_check_groups", "groups": [[]]}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("names no parts"), "{e}");
    assert!(
        try_run(
            &mut doc,
            json!({"command": "set_check_groups", "groups": [[{"name": "Oboe"}]]}),
        )
        .is_err()
    );
    assert_eq!(groups(&doc), [vec!["Piano"], vec!["Violin", "Cello"]]);

    // Removing a part takes it out of its group, and a group left empty goes.
    run(
        &mut doc,
        json!({"command": "remove_part", "part": {"name": "Piano"}}),
    );
    assert_eq!(groups(&doc), [vec!["Violin", "Cello"]]);
    assert!(validate(doc.score()).is_empty());
    doc.undo().unwrap();
    assert_eq!(groups(&doc), [vec!["Piano"], vec!["Violin", "Cello"]]);

    // An empty list goes back to the default.
    run(
        &mut doc,
        json!({"command": "set_check_groups", "groups": []}),
    );
    assert!(doc.score().check_groups().is_empty());
}

#[test]
fn a_part_is_renamed_and_its_transposition_changed_keeping_what_sounds() {
    let mut doc = doc_with(&["Flute", "Oboe"], 1);
    let before = doc.score().clone();
    run(
        &mut doc,
        json!({"command": "set_part", "part": {"name": "flute"}, "name": " Clarinet ",
               "transposition": {"diatonic": 1, "chromatic": 2}}),
    );
    let part = doc.score().parts().next().unwrap().clone();
    assert_eq!(part.name, "Clarinet");
    assert_eq!(part.transposition.words(), "written a major second higher");
    assert!(validate(doc.score()).is_empty());
    let d = diff(&before, doc.score());
    let full = DescribeOptions {
        verbosity: Verbosity::Full,
        ..DescribeOptions::default()
    };
    let said = describe_diff(&before, doc.score(), &d, full);
    assert!(said.contains("renamed Clarinet"), "{said}");
    assert!(said.contains("now written a major second higher"), "{said}");
    // The music's concert pitches are kept.
    assert_eq!(
        voice_text(doc.score(), "Clarinet", 1, 1),
        voice_text(&before, "Flute", 1, 1)
    );

    // A name another part has, an empty one or an impossible interval is refused.
    let e = try_run(
        &mut doc,
        json!({"command": "set_part", "part": {"name": "Clarinet"}, "name": "OBOE"}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("already a part named"), "{e}");
    assert!(
        try_run(
            &mut doc,
            json!({"command": "set_part", "part": {"name": "Clarinet"}, "name": "  "}),
        )
        .is_err()
    );
    let e = try_run(
        &mut doc,
        json!({"command": "set_part", "part": {"name": "Clarinet"},
               "transposition": {"diatonic": 1, "chromatic": 7}}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("not an interval"), "{e}");
    // Renaming a part to its own name in other letters is allowed.
    run(
        &mut doc,
        json!({"command": "set_part", "part": {"name": "Clarinet"}, "name": "clarinet"}),
    );
    doc.undo().unwrap();
    doc.undo().unwrap();
    assert_eq!(doc.score().parts().next().unwrap().name, "Flute");
}

#[test]
fn transpositions_are_named_and_checked() {
    let t = |d, c| Transposition {
        diatonic: d,
        chromatic: c,
    };
    assert_eq!(t(0, 0).words(), "concert pitch");
    assert_eq!(t(-7, -12).words(), "written a perfect octave lower");
    assert_eq!(t(5, 9).words(), "written a major sixth higher");
    assert_eq!(t(-2, -3).words(), "written a minor third lower");
    assert!(t(8, 14).check().is_ok(), "a bass clarinet's major ninth");
    assert!(
        t(1, -2).check().is_err(),
        "a step up and two semitones down"
    );
    assert!(t(22, 38).check().is_err());
    assert_eq!(interval_words(2, 3), "minor third");
}

#[test]
fn a_tie_made_or_taken_away_is_said() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "3"), "value": h(), "pitches": ["C5"]}),
    );
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 2, "1"), "value": q(), "pitches": ["C5"]}),
    );
    let full = DescribeOptions {
        verbosity: Verbosity::Full,
        ..DescribeOptions::default()
    };
    let before = doc.score().clone();
    run(
        &mut doc,
        json!({"command": "tie", "note": {"event": created(&a)}}),
    );
    let said = describe_diff(&before, doc.score(), &diff(&before, doc.score()), full);
    assert!(said.contains("C 5, half becomes C 5, half, tied"), "{said}");
    let before = doc.score().clone();
    run(
        &mut doc,
        json!({"command": "untie", "note": {"event": created(&a)}}),
    );
    let said = describe_diff(&before, doc.score(), &diff(&before, doc.score()), full);
    assert!(said.contains("C 5, half, tied becomes C 5, half"), "{said}");
}
