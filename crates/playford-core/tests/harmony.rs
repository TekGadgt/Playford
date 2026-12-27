//! Harmony spans (DESIGN §3.9).

mod common;

use common::*;
use playford_core::*;
use serde_json::{Value, json};

fn at(bar: i64, beat: &str) -> Value {
    json!({"measure": {"number": bar}, "beat": beat})
}

fn add(d: &mut Document, from: (i64, &str), to: (i64, &str), symbol: &str) -> AnnotationId {
    let a = run(
        d,
        json!({"command": "add_harmony", "from": at(from.0, from.1), "to": at(to.0, to.1),
               "symbol": symbol}),
    );
    match a.outputs[0].created[0] {
        AnyId::Annotation(id) => id,
        other => panic!("{other:?}"),
    }
}

/// Each span as "symbol bar.beat-bar.beat", in time order. An end is shown as the
/// bar and beat where it falls (beat 1 of the next bar at a bar line).
fn spans(s: &Score) -> Vec<String> {
    let time = |m: MeasureId| {
        let i = s.measure_index(m).unwrap();
        (i, s.time_signature_at(i))
    };
    s.harmony_spans()
        .into_iter()
        .map(|(_, h)| {
            let (si, st) = time(h.start.measure);
            let (ei, et) = time(h.end.measure);
            let (ei, eo) = if h.end.offset == s.measure_length(ei) {
                (ei + 1, Fraction::ZERO)
            } else {
                (ei, h.end.offset)
            };
            format!(
                "{} {}.{}-{}.{}",
                h.harmony.symbol,
                s.measure_number(si),
                beat_text(st, h.start.offset),
                s.measure_number(si) + (ei - si) as i64,
                beat_text(et, eo)
            )
        })
        .collect()
}

#[test]
fn spans_are_added_changed_and_removed() {
    let mut d = doc_with(&["Piano"], 4);
    let c = add(&mut d, (1, "1"), (1, "3"), "C");
    add(&mut d, (1, "3"), (3, "1"), "G7");
    add(&mut d, (4, "1"), (5, "1"), "C");
    assert_eq!(spans(d.score()), ["C 1.1-1.3", "G7 1.3-3.1", "C 4.1-5.1"]);

    // Overlaps are refused, with the span they hit.
    let e = try_run(
        &mut d,
        json!({"command": "add_harmony", "from": at(2, "1"), "to": at(4, "1"), "symbol": "F"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Conflict, "{e}");

    // Content changes keep the place; bad content is refused.
    run(
        &mut d,
        json!({"command": "set_harmony", "annotation": c.raw(), "symbol": "C/E",
               "roman": "I6", "key": "C major", "function": "tonic", "confidence": 80}),
    );
    let h = d.score().annotation(c).unwrap().harmony().unwrap();
    assert_eq!(h.harmony.roman.as_deref(), Some("I6"));
    assert_eq!(h.harmony.key.unwrap().to_string(), "C major");
    for bad in [
        json!({"symbol": "C E"}),
        json!({"symbol": "C", "confidence": 101}),
        json!({"symbol": "C", "key": "H major"}),
    ] {
        let mut v = json!({"command": "set_harmony", "annotation": c.raw()});
        v.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        let refused =
            serde_json::from_value::<Command>(v.clone()).is_err() || try_run(&mut d, v).is_err();
        assert!(refused);
    }
    run(
        &mut d,
        json!({"command": "remove_annotation", "annotation": c.raw()}),
    );
    assert_eq!(spans(d.score()), ["G7 1.3-3.1", "C 4.1-5.1"]);
    assert!(validate(d.score()).is_empty());
}

#[test]
fn replace_harmony_cuts_spans_at_the_edges() {
    let mut d = doc_with(&["Piano"], 4);
    add(&mut d, (1, "1"), (3, "1"), "C");
    let g = add(&mut d, (3, "1"), (5, "1"), "G");
    let a = run(
        &mut d,
        json!({"command": "replace_harmony", "from": {"number": 2}, "count": 2, "spans": [
            {"from": at(2, "1"), "to": at(2, "3"), "symbol": "D"},
            {"from": at(3, "3"), "to": at(4, "1"), "symbol": "E"}]}),
    );
    assert_eq!(a.outputs[0].created.len(), 2);
    assert_eq!(
        spans(d.score()),
        ["C 1.1-2.1", "D 2.1-2.3", "E 3.3-4.1", "G 4.1-5.1"]
    );
    assert_eq!(d.score().harmony_spans()[3].0, g);

    // A span written with an existing ID keeps it, wherever it was.
    run(
        &mut d,
        json!({"command": "replace_harmony", "from": {"number": 1}, "count": 1, "spans": [
            {"id": g.raw(), "from": at(1, "1"), "to": at(2, "1"), "symbol": "G7"}]}),
    );
    assert_eq!(spans(d.score()), ["G7 1.1-2.1", "D 2.1-2.3", "E 3.3-4.1"]);
    assert_eq!(d.score().harmony_spans()[0].0, g);

    // Spans outside the range, or overlapping each other, are refused.
    for spans in [
        json!([{"from": at(1, "1"), "to": at(3, "1"), "symbol": "C"}]),
        json!([{"from": at(1, "1"), "to": at(1, "3"), "symbol": "C"},
               {"from": at(1, "2"), "to": at(2, "1"), "symbol": "F"}]),
    ] {
        let e = try_run(
            &mut d,
            json!({"command": "replace_harmony", "from": {"number": 1}, "count": 1, "spans": spans}),
        );
        assert!(e.is_err());
    }
    assert!(validate(d.score()).is_empty());
}

#[test]
fn a_span_across_the_whole_range_is_split() {
    let mut d = doc_with(&["Piano"], 4);
    add(&mut d, (1, "1"), (5, "1"), "C");
    run(
        &mut d,
        json!({"command": "replace_harmony", "from": {"number": 2}, "count": 2,
               "spans": [{"from": at(2, "1"), "to": at(3, "3"), "symbol": "F"}]}),
    );
    assert_eq!(spans(d.score()), ["C 1.1-2.1", "F 2.1-3.3", "C 4.1-5.1"]);
}

#[test]
fn spans_move_with_whole_score_time_and_rebarring() {
    let mut d = doc_with(&["Piano"], 4);
    add(&mut d, (1, "1"), (2, "1"), "C");
    add(&mut d, (2, "1"), (3, "3"), "F");
    add(&mut d, (3, "3"), (5, "1"), "G");

    // Inserting a half note in one voice moves nothing.
    run(
        &mut d,
        json!({"command": "insert_time", "at": pos("Piano", 2, "1"),
               "value": {"base": "half"}, "count": 1}),
    );
    assert_eq!(spans(d.score()), ["C 1.1-2.1", "F 2.1-3.3", "G 3.3-5.1"]);
    d.undo().unwrap();
    // In the whole score, spans from that point on move.
    run(
        &mut d,
        json!({"command": "insert_time", "at": pos("Piano", 2, "1"),
               "value": {"base": "half"}, "count": 1, "scope": "score"}),
    );
    assert_eq!(spans(d.score()), ["C 1.1-2.1", "F 2.3-4.1", "G 4.1-5.1"]);
    // Deleting time cuts a span that falls in it.
    run(
        &mut d,
        json!({"command": "delete_time", "at": pos("Piano", 2, "1"),
               "value": {"base": "whole"}, "count": 1, "scope": "score"}),
    );
    assert_eq!(spans(d.score()), ["C 1.1-2.1", "F 2.1-3.1", "G 3.1-4.1"]);
    d.undo().unwrap();
    d.undo().unwrap();

    // Rebarring into 2/4 keeps every span at its time.
    for bar in 1..=4 {
        run(
            &mut d,
            json!({"command": "write_event", "at": pos("Piano", bar, "1"),
                   "value": {"base": "whole"}, "pitches": ["C4"]}),
        );
    }
    run(
        &mut d,
        json!({"command": "set_time_signature", "measure": {"number": 1},
               "time": {"numerator": 2, "denominator": 4}}),
    );
    assert_eq!(spans(d.score()), ["C 1.1-3.1", "F 3.1-6.1", "G 6.1-9.1"]);
    assert!(validate(d.score()).is_empty());
}

#[test]
fn removing_bars_cuts_spans_back() {
    let mut d = doc_with(&["Piano"], 4);
    add(&mut d, (1, "1"), (2, "3"), "C");
    add(&mut d, (2, "3"), (4, "3"), "F");
    add(&mut d, (4, "3"), (5, "1"), "G");
    run(
        &mut d,
        json!({"command": "remove_measures", "from": {"number": 2}, "count": 2}),
    );
    assert_eq!(spans(d.score()), ["C 1.1-2.1", "F 2.1-2.3", "G 2.3-3.1"]);
    run(
        &mut d,
        json!({"command": "remove_measures", "from": {"number": 2}, "count": 1}),
    );
    assert_eq!(spans(d.score()), ["C 1.1-2.1"]);
    assert!(validate(d.score()).is_empty());
}

#[test]
fn notes_a_span_names_are_dropped_when_they_go() {
    let mut d = doc_with(&["Piano"], 1);
    let a = run(
        &mut d,
        json!({"command": "write_event", "at": pos("Piano", 1, "1"),
               "value": {"base": "whole"}, "pitches": ["C4", "E4"]}),
    );
    let ev = match a.outputs[0].created[0] {
        AnyId::Event(e) => e,
        other => panic!("{other:?}"),
    };
    let notes: Vec<u64> = d
        .score()
        .event(ev)
        .unwrap()
        .notes()
        .map(|n| n.id.raw())
        .collect();
    run(
        &mut d,
        json!({"command": "add_harmony", "from": at(1, "1"), "to": at(2, "1"),
               "symbol": "C", "notes": notes}),
    );
    run(
        &mut d,
        json!({"command": "remove_note", "note": {"note": notes[1]}}),
    );
    let (_, h) = d.score().harmony_spans()[0];
    assert_eq!(
        h.harmony.notes.iter().map(|n| n.raw()).collect::<Vec<_>>(),
        [notes[0]]
    );
}

#[test]
fn diffs_say_what_harmony_changes() {
    let mut d = doc_with(&["Piano"], 2);
    let before = d.score().clone();
    run(
        &mut d,
        json!({"command": "add_harmony", "from": at(1, "1"), "to": at(2, "1"),
               "symbol": "F#m7/A", "roman": "vi7", "key": "A major", "function": "tonic"}),
    );
    let dd = diff(&before, d.score());
    assert_eq!(dd.counts().get("harmony_added"), Some(&1));
    let words = describe_diff(
        &before,
        d.score(),
        &dd,
        DescribeOptions {
            verbosity: Verbosity::Full,
            ..Default::default()
        },
    );
    assert!(
        words.contains("From bar 1, beat 1 to bar 2, beat 1: adds the harmony F sharp minor 7 over A (six minor 7 in A major, tonic)."),
        "{words}"
    );
    let brief = describe_diff(&before, d.score(), &dd, DescribeOptions::default());
    assert!(brief.contains("adds a harmony span"), "{brief}");
}

#[test]
fn points_off_the_grid_and_odd_symbols_are_refused() {
    let mut d = doc_with(&["Piano"], 1);
    for v in [
        json!({"command": "add_harmony", "from": at(1, "1 1/11"), "to": at(2, "1"), "symbol": "C"}),
        json!({"command": "add_harmony", "from": at(1, "1"), "to": at(2, "1"), "symbol": "C,7"}),
        json!({"command": "add_harmony", "from": at(1, "1"), "to": at(2, "1"), "symbol": "C;"}),
    ] {
        assert!(try_run(&mut d, v).is_err());
    }
    add(&mut d, (1, "1 1/3"), (2, "1"), "Cø7");
}

#[test]
fn descriptions_say_the_harmony() {
    let mut d = doc_with(&["Piano"], 4);
    add(&mut d, (1, "1"), (1, "3"), "C");
    let g = add(&mut d, (1, "3"), (3, "1"), "F#m7/A");
    run(
        &mut d,
        json!({"command": "set_harmony", "annotation": g.raw(), "symbol": "F#m7/A", "roman": "vi7", "key": "A major"}),
    );
    let s = d.score();
    let id = |i| s.measure_id_at(i).unwrap();
    let bars = |first, last, verbosity| {
        let target = Target::Bars {
            staves: vec![],
            first: id(first),
            last: id(last),
        };
        let opts = DescribeOptions {
            verbosity,
            ..Default::default()
        };
        describe(s, &target, opts).unwrap()
    };
    let brief = bars(0, 0, Verbosity::Brief);
    assert!(
        brief.contains("Harmony: C from beat 1, F sharp minor 7 over A from beat 3."),
        "{brief}"
    );
    let full = bars(1, 1, Verbosity::Full);
    assert!(
        full.contains("Harmony: F sharp minor 7 over A (six minor 7 in A major) continues."),
        "{full}"
    );
    assert!(!bars(2, 2, Verbosity::Full).contains("Harmony"));
    assert!(bars(0, 3, Verbosity::Brief).contains("Bars 1 to 4. 2 harmony spans."));
    assert!(bars(2, 3, Verbosity::Brief).find("harmony").is_none());
    let score = describe(s, &Target::Score, DescribeOptions::default()).unwrap();
    assert!(
        score.ends_with("2 harmony spans from bar 1 to bar 2."),
        "{score}"
    );
}
