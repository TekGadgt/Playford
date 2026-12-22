//! Test helpers. Commands are written as JSON, the same way a model would write them.
#![allow(dead_code)]

pub mod edits;

use playford_core::*;
use serde_json::{Value, json};

pub fn cmd(v: Value) -> Command {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("bad command {v}: {e}"))
}

pub fn try_run(doc: &mut Document, v: Value) -> Result<Applied, CommandError> {
    doc.apply(&Transaction::single(cmd(v)))
}

pub fn run(doc: &mut Document, v: Value) -> Applied {
    try_run(doc, v.clone()).unwrap_or_else(|e| panic!("command {v} failed: {e}"))
}

/// The first created ID of one command.
pub fn created(applied: &Applied) -> u64 {
    applied.outputs[0].created[0].raw()
}

/// A document with the named single-staff parts and `measures` bars of 4/4.
pub fn doc_with(parts: &[&str], measures: u32) -> Document {
    let mut doc = Document::new();
    for p in parts {
        run(&mut doc, json!({"command": "add_part", "name": p}));
    }
    if measures > 0 {
        run(
            &mut doc,
            json!({"command": "insert_measures", "count": measures}),
        );
    }
    doc
}

fn short_value(v: NoteValue) -> String {
    let base = match v.base {
        BaseValue::Breve => "b",
        BaseValue::Whole => "w",
        BaseValue::Half => "h",
        BaseValue::Quarter => "q",
        BaseValue::Eighth => "8",
        BaseValue::Sixteenth => "16",
        BaseValue::ThirtySecond => "32",
        BaseValue::SixtyFourth => "64",
        BaseValue::OneHundredTwentyEighth => "128",
    };
    format!("{base}{}", ".".repeat(v.dots as usize))
}

/// One voice as text, e.g. "r:q C4:q C4+E4:h". A `~` marks a tie and a `t` a tuplet member.
pub fn voice_text(score: &Score, part: &str, bar: i64, voice: u8) -> String {
    let p = score.parts().find(|p| p.name == part).expect("part");
    let mi = score.measure_index_for_number(bar).expect("bar");
    let mid = score.measure_id_at(mi).unwrap();
    let Some(events) = score.voice(p.staves[0], mid, voice) else {
        return "-".into();
    };
    events
        .iter()
        .map(|e| {
            let ev = score.event(*e).unwrap();
            let pitches = if ev.is_rest() {
                "r".to_string()
            } else {
                ev.notes()
                    .map(|n| format!("{}{}", n.pitch, if n.tie_to.is_some() { "~" } else { "" }))
                    .collect::<Vec<_>>()
                    .join("+")
            };
            let t = if ev.tuplet.is_some() { "t" } else { "" };
            format!("{pitches}:{}{t}", short_value(ev.value))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn pos(part: &str, measure: i64, beat: &str) -> Value {
    json!({"position": {"part": {"name": part}, "measure": measure, "beat": beat}})
}

pub fn q() -> Value {
    json!({"base": "quarter"})
}

pub fn h() -> Value {
    json!({"base": "half"})
}
