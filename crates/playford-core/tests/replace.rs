//! replace_bars: how PTF chunks are applied.

mod common;

use common::edits::*;
use common::*;
use playford_core::*;
use proptest::prelude::*;
use serde_json::{Value, json};

fn ev(value: &str, pitches: &[&str]) -> Value {
    let base = match value {
        "w" => "whole",
        "h" => "half",
        "q" => "quarter",
        _ => "eighth",
    };
    let notes: Vec<Value> = pitches.iter().map(|p| json!({"pitch": p})).collect();
    json!({"value": {"base": base}, "notes": notes})
}

fn replace(
    doc: &mut Document,
    part: &str,
    from: i64,
    bars: Value,
) -> Result<Applied, CommandError> {
    try_run(
        doc,
        json!({"command": "replace_bars", "staff": {"part": {"name": part}},
               "from": {"number": from}, "bars": bars}),
    )
}

fn first_event(doc: &Document, bar: i64) -> &Event {
    let s = doc.score();
    let staff = s.parts().next().unwrap().staves[0];
    let mid = s
        .measure_id_at(s.measure_index_for_number(bar).unwrap())
        .unwrap();
    s.event(s.voice(staff, mid, 1).unwrap()[0]).unwrap()
}

#[test]
fn new_music_replaces_the_bars_and_rests_are_regrouped() {
    let mut doc = doc_with(&["Flute"], 3);
    replace(
        &mut doc,
        "Flute",
        2,
        json!([[ev("q", &["C5"]), {"value": {"base": "quarter"}}, {"value": {"base": "half"}}],
               [ev("h", &["E5", "G5"]), ev("h", &["D5"])]]),
    )
    .unwrap();
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "r:w");
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "C5:q r:q r:h");
    assert_eq!(voice_text(doc.score(), "Flute", 3, 1), "E5+G5:h D5:h");
}

#[test]
fn ids_keep_identity_and_missing_events_are_removed() {
    let mut doc = doc_with(&["Flute"], 1);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "1"), "value": h(), "pitches": ["C5", "E5"]}),
    );
    let b = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 1, "3"), "value": h(), "pitches": ["G5"]}),
    );
    let chord = a.outputs[0].created[0].raw();
    let e5 = a.outputs[0].created[2].raw();
    let g = created(&b);
    // Keep the chord's ID, drop C5, keep E5 (by pitch), add A5; G5's event is left out.
    replace(
        &mut doc,
        "Flute",
        1,
        json!([[{"id": chord, "value": {"base": "quarter"}, "notes": [{"pitch": "E5"}, {"pitch": "A5"}]},
                ev("q", &["B5"]), {"value": {"base": "half"}}]]),
    )
    .unwrap();
    let first = first_event(&doc, 1);
    assert_eq!(first.id.raw(), chord);
    assert_eq!(first.notes().next().unwrap().id.raw(), e5);
    assert!(doc.score().event(EventId(g)).is_none());
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "E5+A5:q B5:q r:h");
}

#[test]
fn ids_from_elsewhere_move_and_unknown_ids_are_refused() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 2, "1"), "value": {"base": "whole"}, "pitches": ["C5"]}),
    );
    let id = created(&a);
    // Naming an event from bar 2 moves it into bar 1 and leaves a rest behind.
    replace(
        &mut doc,
        "Flute",
        1,
        json!([[{"id": id, "value": {"base": "whole"}, "notes": [{"pitch": "C5"}]}]]),
    )
    .unwrap();
    assert_eq!(first_event(&doc, 1).id.raw(), id);
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:w");
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "r:w");

    let err = replace(
        &mut doc,
        "Flute",
        1,
        json!([[{"id": 999_999, "value": {"base": "whole"}, "notes": [{"pitch": "C5"}]}]]),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(err.hint.unwrap().contains("without an ID"));
}

#[test]
fn a_note_and_the_rest_beside_it_move_together() {
    let mut doc = doc_with(&["Flute"], 2);
    let a = run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 2, "1"), "value": {"base": "quarter"}, "pitches": ["C5"]}),
    );
    let note = created(&a);
    // Bar 2 is now C5:q r:q r:h; move the note and the quarter rest after it.
    let bar2: Vec<u64> = doc
        .score()
        .voice(
            doc.score().staves().next().unwrap().id,
            doc.score().measure_id_at(1).unwrap(),
            1,
        )
        .unwrap()
        .iter()
        .map(|e| e.raw())
        .collect();
    assert_eq!(bar2[0], note);
    replace(
        &mut doc,
        "Flute",
        1,
        json!([[{"id": note, "value": {"base": "quarter"}, "notes": [{"pitch": "C5"}]},
                {"id": bar2[1], "value": {"base": "quarter"}},
                {"value": {"base": "half"}}]]),
    )
    .unwrap();
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:q r:q r:h");
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "r:w");
    assert!(validate(doc.score()).is_empty());
}

#[test]
fn bars_must_add_up() {
    let mut doc = doc_with(&["Flute"], 2);
    let before = doc.score().clone();
    let err = replace(
        &mut doc,
        "Flute",
        1,
        json!([[ev("w", &["C5"])], [ev("h", &["C5"])]]),
    )
    .unwrap_err();
    assert_eq!(err.position.as_deref(), Some("bar 2"));
    assert!(err.message.contains("adds up to 1/2, but it is 1 long"));
    assert_eq!(doc.score(), &before);
    let err = replace(&mut doc, "Flute", 2, json!([[], []])).unwrap_err();
    assert!(err.message.contains("run past the end"));
}

#[test]
fn ties_reach_past_the_range_and_into_it() {
    let mut doc = doc_with(&["Flute"], 3);
    run(
        &mut doc,
        json!({"command": "write_event", "at": pos("Flute", 3, "1"), "value": {"base": "whole"}, "pitches": ["D5"]}),
    );
    // Bar 2 ties into bar 3, which is not replaced.
    replace(
        &mut doc,
        "Flute",
        2,
        json!([[{"value": {"base": "whole"}, "notes": [{"pitch": "D5", "tie": true}]}]]),
    )
    .unwrap();
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "D5~:w");
    // Replace bar 3 keeping its event's ID: the tie into it survives.
    let kept = first_event(&doc, 3).id.raw();
    replace(
        &mut doc,
        "Flute",
        3,
        json!([[{"id": kept, "value": {"base": "half"}, "notes": [{"pitch": "D5"}]}, {"value": {"base": "half"}}]]),
    )
    .unwrap();
    assert_eq!(voice_text(doc.score(), "Flute", 2, 1), "D5~:w");
    // A tie with nothing to go to fails.
    let err = replace(
        &mut doc,
        "Flute",
        1,
        json!([[{"value": {"base": "whole"}, "notes": [{"pitch": "C5", "tie": true}]}]]),
    )
    .unwrap_err();
    assert!(err.message.contains("no C5 in the next event"));
}

#[test]
fn tuplets_and_other_voices() {
    let mut doc = doc_with(&["Flute"], 1);
    let applied = try_run(
        &mut doc,
        json!({"command": "replace_bars", "staff": {"part": {"name": "Flute"}}, "voice": 2,
               "from": {"number": 1},
               "bars": [[{"tuplet": {"actual": 3, "normal": 2, "unit": {"base": "eighth"},
                          "events": [ev("8", &["C4"]), ev("8", &["D4"]), ev("8", &["E4"])]}},
                         ev("h.", &[]), ]]}),
    );
    // A dotted half is written {"base":"half","dots":1}; "h." is not a value, so this fails.
    assert!(applied.is_err());
    run(
        &mut doc,
        json!({"command": "replace_bars", "staff": {"part": {"name": "Flute"}}, "voice": 2,
               "from": {"number": 1},
               "bars": [[{"tuplet": {"actual": 3, "normal": 2, "unit": {"base": "eighth"},
                          "events": [ev("8", &["C4"]), ev("8", &["D4"]), ev("8", &["E4"])]}},
                         {"value": {"base": "half", "dots": 1}}]]}),
    );
    assert_eq!(
        voice_text(doc.score(), "Flute", 1, 2),
        "C4:8t D4:8t E4:8t r:q r:h"
    );
    run(
        &mut doc,
        json!({"command": "replace_bars", "staff": {"part": {"name": "Flute"}}, "voice": 2,
               "from": {"number": 1}, "bars": [null]}),
    );
    assert_eq!(voice_text(doc.score(), "Flute", 1, 2), "-");
    let err = replace(&mut doc, "Flute", 1, json!([null])).unwrap_err();
    assert!(err.message.contains("voice 1 cannot be left out"));
}

/// The bars of one voice as replace_bars items, with every ID.
fn as_items(score: &Score, staff: StaffId, measure: MeasureId, voice: u8) -> Value {
    let Some(events) = score.voice(staff, measure, voice) else {
        return Value::Null;
    };
    let spec = |e: &Event| {
        let notes: Vec<Value> = e
            .notes()
            .map(|n| {
                let mut v = json!({"pitch": n.pitch.to_string(), "id": n.id});
                if let Some(t) = n.tie_to {
                    v["tie_to"] = json!(t);
                }
                v
            })
            .collect();
        json!({"id": e.id, "value": e.value, "notes": notes, "explicit": e.explicit})
    };
    let mut items = Vec::new();
    for id in events {
        let e = score.event(*id).unwrap();
        match e.tuplet.and_then(|t| score.tuplet(t)) {
            Some(t) if t.events.front() == Some(id) => {
                let members: Vec<Value> = t
                    .events
                    .iter()
                    .map(|m| spec(score.event(*m).unwrap()))
                    .collect();
                items.push(
                    json!({"tuplet": {"id": t.id, "actual": t.actual, "normal": t.normal,
                    "unit": t.unit, "events": members}}),
                );
            }
            Some(_) => {}
            None => items.push(spec(e)),
        }
    }
    Value::Array(items)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Replacing any run of bars with their own content, IDs included, changes nothing.
    #[test]
    fn replacing_bars_with_themselves_changes_nothing(
        ops in prop::collection::vec(op_strategy(), 1..40),
        pick in any::<usize>(),
        start in any::<usize>(),
        len in 1usize..4,
    ) {
        let mut doc = start_doc(&ops);
        let s = doc.score().clone();
        let n = s.measure_count();
        let staves: Vec<StaffId> = s.staves().map(|st| st.id).collect();
        if n == 0 || staves.is_empty() {
            return Ok(());
        }
        let staff = staves[pick % staves.len()];
        let first = start % n;
        let last = (first + len).min(n);
        for voice in 1..=MAX_VOICES {
            let bars: Vec<Value> = (first..last)
                .map(|i| as_items(&s, staff, s.measure_id_at(i).unwrap(), voice))
                .collect();
            if bars.iter().all(Value::is_null) {
                continue;
            }
            let cmd = json!({"command": "replace_bars", "staff": {"id": staff}, "voice": voice,
                "from": {"id": s.measure_id_at(first).unwrap()}, "bars": bars});
            let r = try_run(&mut doc, cmd.clone());
            prop_assert!(r.is_ok(), "{:?} for {}", r, cmd);
        }
        prop_assert_eq!(doc.score(), &s);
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
