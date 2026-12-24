//! A generator of random edits, shared by the core property tests and the PTF
//! round-trip tests in playford-io (which include this file by path).
#![allow(dead_code)]

use playford_core::*;
use proptest::prelude::*;

#[derive(Clone, Debug)]
pub enum Op {
    Write {
        staff: usize,
        measure: usize,
        voice: u8,
        step: i64,
        triplet_grid: bool,
        value: (usize, u8),
        pitches: Vec<(usize, i8, i8)>,
        overwrite: bool,
        split: bool,
    },
    SetDuration {
        pick: usize,
        value: (usize, u8),
        overwrite: bool,
    },
    SetPitch {
        pick: usize,
        pitch: (usize, i8, i8),
    },
    AddNote {
        pick: usize,
        pitch: (usize, i8, i8),
    },
    RemoveNote {
        pick: usize,
    },
    Delete {
        pick: usize,
    },
    Tie {
        pick: usize,
    },
    Untie {
        pick: usize,
    },
    InsertMeasures {
        at: usize,
        count: u32,
    },
    RemoveMeasures {
        at: usize,
        count: u32,
    },
    TimeSig {
        at: usize,
        num: u8,
        den: u8,
    },
    KeySig {
        at: usize,
        fifths: i8,
    },
    /// Set a tempo mark (`per_minute` 0 removes it).
    Tempo {
        at: usize,
        per_minute: u16,
        dotted: bool,
        text: bool,
    },
    Kind {
        at: usize,
        kind: u8,
        sixteenths: i64,
    },
    AddPart {
        staves: usize,
    },
    RemovePart {
        pick: usize,
    },
    RemoveVoice {
        staff: usize,
        measure: usize,
        voice: u8,
    },
    CreateTuplet {
        staff: usize,
        measure: usize,
        step: i64,
        kind: usize,
        overwrite: bool,
    },
    RemoveTuplet {
        pick: usize,
    },
    /// A clef change just before a picked event.
    SetClef {
        pick: usize,
        clef: usize,
    },
    RemoveClef {
        pick: usize,
    },
    /// A slur from a picked note or chord to a later one in the same part, often a
    /// near one. `narrow` bit 0 narrows the start to a chord note, bit 1 the end.
    AddSlur {
        from: usize,
        to: usize,
        near: bool,
        narrow: u8,
    },
    RemoveSlur {
        pick: usize,
    },
    /// A harmony span from `start` eighths into a picked bar, `len` eighths long,
    /// sometimes naming a picked note.
    AddHarmony {
        measure: usize,
        start: u32,
        len: u32,
        note: Option<usize>,
    },
    /// Replace the harmony in `count` bars from a picked one with spans at these
    /// (start, length) in eighths from the first bar's start.
    ReplaceHarmony {
        measure: usize,
        count: u32,
        spans: Vec<(u32, u32)>,
    },
    RemoveAnnotation {
        pick: usize,
    },
    /// Insert or delete time at the start of a picked event, in its voice or in the
    /// whole score.
    ShiftTime {
        pick: usize,
        value: (usize, u8),
        count: u32,
        whole_score: bool,
        delete: bool,
    },
    Undo,
    Redo,
}

/// (actual, normal, unit index into BaseValue::ALL)
const TUPLET_KINDS: [(u8, u8, usize); 4] = [(3, 2, 4), (3, 2, 3), (5, 4, 5), (6, 4, 5)];

fn value_strategy() -> impl Strategy<Value = (usize, u8)> {
    // Whole to 32nd, up to two dots.
    (1usize..7, 0u8..3)
}

fn pitch_strategy() -> impl Strategy<Value = (usize, i8, i8)> {
    (0usize..7, -2i8..=2, 2i8..7)
}

pub fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (any::<usize>(), any::<usize>(), 1u8..=2, 0i64..32, any::<bool>(), value_strategy(),
              prop::collection::vec(pitch_strategy(), 0..3), any::<bool>(), any::<bool>())
            .prop_map(|(staff, measure, voice, step, triplet_grid, value, pitches, overwrite, split)|
                Op::Write { staff, measure, voice, step, triplet_grid, value, pitches, overwrite, split }),
        2 => (any::<usize>(), any::<usize>(), 0i64..16, 0usize..TUPLET_KINDS.len(), any::<bool>())
            .prop_map(|(staff, measure, step, kind, overwrite)|
                Op::CreateTuplet { staff, measure, step, kind, overwrite }),
        1 => any::<usize>().prop_map(|pick| Op::RemoveTuplet { pick }),
        2 => (any::<usize>(), value_strategy(), any::<bool>())
            .prop_map(|(pick, value, overwrite)| Op::SetDuration { pick, value, overwrite }),
        2 => (any::<usize>(), pitch_strategy()).prop_map(|(pick, pitch)| Op::SetPitch { pick, pitch }),
        2 => (any::<usize>(), pitch_strategy()).prop_map(|(pick, pitch)| Op::AddNote { pick, pitch }),
        1 => any::<usize>().prop_map(|pick| Op::RemoveNote { pick }),
        1 => any::<usize>().prop_map(|pick| Op::Delete { pick }),
        2 => any::<usize>().prop_map(|pick| Op::Tie { pick }),
        1 => any::<usize>().prop_map(|pick| Op::Untie { pick }),
        1 => (any::<usize>(), 1u32..3).prop_map(|(at, count)| Op::InsertMeasures { at, count }),
        1 => (any::<usize>(), 1u32..3).prop_map(|(at, count)| Op::RemoveMeasures { at, count }),
        1 => (any::<usize>(), 1u8..8, prop::sample::select(vec![2u8, 4, 8]))
            .prop_map(|(at, num, den)| Op::TimeSig { at, num, den }),
        1 => (any::<usize>(), -7i8..=7).prop_map(|(at, fifths)| Op::KeySig { at, fifths }),
        1 => (any::<usize>(), prop_oneof![Just(0u16), 1u16..=1000], any::<bool>(), any::<bool>())
            .prop_map(|(at, per_minute, dotted, text)| Op::Tempo { at, per_minute, dotted, text }),
        1 => (any::<usize>(), 0u8..4, 1i64..24).prop_map(|(at, kind, sixteenths)| Op::Kind { at, kind, sixteenths }),
        1 => (1usize..3).prop_map(|staves| Op::AddPart { staves }),
        1 => any::<usize>().prop_map(|pick| Op::RemovePart { pick }),
        1 => (any::<usize>(), any::<usize>(), 1u8..=2).prop_map(|(staff, measure, voice)| Op::RemoveVoice { staff, measure, voice }),
        2 => (any::<usize>(), 0usize..5).prop_map(|(pick, clef)| Op::SetClef { pick, clef }),
        1 => any::<usize>().prop_map(|pick| Op::RemoveClef { pick }),
        5 => (any::<usize>(), any::<usize>(), any::<bool>(), 0u8..4)
            .prop_map(|(from, to, near, narrow)| Op::AddSlur { from, to, near, narrow }),
        1 => any::<usize>().prop_map(|pick| Op::RemoveSlur { pick }),
        3 => (any::<usize>(), value_strategy(), 1u32..3, any::<bool>(), any::<bool>())
            .prop_map(|(pick, value, count, whole_score, delete)| Op::ShiftTime { pick, value, count, whole_score, delete }),
        3 => (any::<usize>(), 0u32..12, 1u32..20, prop::option::of(any::<usize>()))
            .prop_map(|(measure, start, len, note)| Op::AddHarmony { measure, start, len, note }),
        2 => (any::<usize>(), 1u32..3, prop::collection::vec((0u32..16, 1u32..8), 0..4))
            .prop_map(|(measure, count, spans)| Op::ReplaceHarmony { measure, count, spans }),
        1 => any::<usize>().prop_map(|pick| Op::RemoveAnnotation { pick }),
        2 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

fn note_value((base, dots): (usize, u8)) -> NoteValue {
    NoteValue::new(BaseValue::ALL[base], dots)
}

fn pitch((step, alter, octave): (usize, i8, i8)) -> SpelledPitch {
    SpelledPitch::new(Step::ALL[step], alter, octave)
}

pub fn sorted_events(score: &Score) -> Vec<EventId> {
    let mut v: Vec<EventId> = score
        .staves()
        .flat_map(|st| score.measures().map(move |m| (st.id, m.id)))
        .flat_map(|(s, m)| {
            score
                .staff_measure(s, m)
                .map(|sm| {
                    sm.voices
                        .values()
                        .flat_map(|v| v.iter().copied())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .collect();
    v.sort();
    v
}

pub fn sorted_notes(score: &Score) -> Vec<NoteId> {
    sorted_events(score)
        .into_iter()
        .flat_map(|e| {
            score
                .event(e)
                .unwrap()
                .notes()
                .map(|n| n.id)
                .collect::<Vec<_>>()
        })
        .collect()
}

fn pick<T: Copy>(items: &[T], i: usize) -> Option<T> {
    (!items.is_empty()).then(|| items[i % items.len()])
}

fn measure_ref(score: &Score, at: usize) -> Option<serde_json::Value> {
    let n = score.measure_count();
    (n > 0).then(|| serde_json::json!({"id": score.measure_id_at(at % n).unwrap()}))
}

/// Turns an abstract op into a transaction against the current score, if it can.
pub fn to_transaction(score: &Score, op: &Op) -> Option<Transaction> {
    if let Op::Tie { pick: p } = op {
        // Make the next event contain the same pitch, then tie: two commands, one step.
        let note = pick(&sorted_notes(score), *p)?;
        let event = score.note_event(note)?;
        let next = score.next_in_voice(event)?;
        let pitch = score.note(note)?.pitch;
        let mut commands = Vec::new();
        if !score
            .event(next)?
            .notes()
            .any(|n| n.pitch.midi() == pitch.midi())
        {
            commands.push(
                serde_json::from_value(serde_json::json!(
                {"command": "add_note", "event": {"event": next}, "pitch": pitch.to_string()}))
                .unwrap(),
            );
        }
        commands.push(
            serde_json::from_value(serde_json::json!({"command": "tie", "note": {"note": note}}))
                .unwrap(),
        );
        return Some(Transaction::new("tie", commands));
    }
    to_command(score, op).map(Transaction::single)
}

/// A position JSON value for a picked staff and measure, at `offset` (wrapped to 0
/// if past the end of the bar), as beats.
fn position_json(
    score: &Score,
    staff: usize,
    measure: usize,
    voice: u8,
    offset: Fraction,
) -> Option<serde_json::Value> {
    let staves: Vec<StaffId> = score.staves().map(|s| s.id).collect();
    let st = pick(&staves, staff)?;
    let n = score.measure_count();
    if n == 0 {
        return None;
    }
    position_at(score, st, measure % n, voice, offset)
}

fn position_at(
    score: &Score,
    st: StaffId,
    mi: usize,
    voice: u8,
    offset: Fraction,
) -> Option<serde_json::Value> {
    let part = score.staff(st).unwrap().part;
    let staff_no = score.part(part).unwrap().staves.index_of(&st).unwrap() + 1;
    let offset = if offset >= score.measure_length(mi) {
        Fraction::ZERO
    } else {
        offset
    };
    let beats = offset / score.time_signature_at(mi).beat_length() + Fraction::ONE;
    let whole = beats.floor();
    let frac = beats - Fraction::from_int(whole);
    let beat = if frac.is_zero() {
        whole.to_string()
    } else {
        format!("{whole} {frac}")
    };
    Some(
        serde_json::json!({"position": {"part": {"id": part}, "staff": staff_no, "voice": voice,
        "measure": score.measure_number(mi), "beat": beat}}),
    )
}

/// A time point JSON value `t` whole notes from the start of bar `first`, for a span's
/// start or (with `end`) its end, or `None` if it is past the score.
fn time_json(score: &Score, first: usize, t: Fraction, end: bool) -> Option<serde_json::Value> {
    let shapes = score.measure_shapes();
    let mut start = Fraction::ZERO;
    for (k, (time, len)) in shapes.iter().enumerate().skip(first) {
        let bar_end = start + *len;
        if t < bar_end {
            return Some(
                serde_json::json!({"measure": {"number": score.measure_number(k)},
                "beat": beat_text(*time, t - start)}),
            );
        }
        if end && t == bar_end {
            // Beat 1 of the next bar, which may be the bar after the last.
            return Some(serde_json::json!({"measure": {"number": score.measure_number(k) + 1}}));
        }
        start = bar_end;
    }
    None
}

fn to_command(score: &Score, op: &Op) -> Option<Command> {
    use serde_json::json;
    let events = sorted_events(score);
    let notes = sorted_notes(score);
    let staves: Vec<StaffId> = score.staves().map(|s| s.id).collect();
    let v = match op {
        Op::Write {
            staff,
            measure,
            voice,
            step,
            triplet_grid,
            value,
            pitches,
            overwrite,
            split,
        } => {
            // Offsets on a 16th grid, or a triplet-eighth grid to land inside triplets.
            let offset = if *triplet_grid {
                Fraction::new(*step, 12)
            } else {
                Fraction::new(*step, 16)
            };
            let at = position_json(score, *staff, *measure, *voice, offset)?;
            let ps: Vec<String> = pitches.iter().map(|p| pitch(*p).to_string()).collect();
            json!({"command": "write_event", "at": at, "value": note_value(*value), "pitches": ps, "overwrite": overwrite, "split_at_barlines": split})
        }
        Op::CreateTuplet {
            staff,
            measure,
            step,
            kind,
            overwrite,
        } => {
            let (actual, normal, unit) = TUPLET_KINDS[*kind];
            let at = position_json(score, *staff, *measure, 1, Fraction::new(*step, 16))?;
            json!({"command": "create_tuplet", "at": at, "actual": actual, "normal": normal,
                "unit": NoteValue::plain(BaseValue::ALL[unit]), "overwrite": overwrite})
        }
        Op::RemoveTuplet { pick: p } => {
            let mut tuplets: Vec<TupletId> = events
                .iter()
                .filter_map(|e| score.event(*e).unwrap().tuplet)
                .collect();
            tuplets.sort();
            tuplets.dedup();
            json!({"command": "remove_tuplet", "tuplet": {"tuplet": pick(&tuplets, *p)?}})
        }
        Op::SetDuration {
            pick: p,
            value,
            overwrite,
        } => {
            json!({"command": "set_duration", "event": {"event": pick(&events, *p)?}, "value": note_value(*value), "overwrite": overwrite})
        }
        Op::SetPitch { pick: p, pitch: pp } => {
            json!({"command": "set_pitch", "note": {"note": pick(&notes, *p)?}, "pitch": pitch(*pp).to_string()})
        }
        Op::AddNote { pick: p, pitch: pp } => {
            json!({"command": "add_note", "event": {"event": pick(&events, *p)?}, "pitch": pitch(*pp).to_string()})
        }
        Op::RemoveNote { pick: p } => {
            json!({"command": "remove_note", "note": {"note": pick(&notes, *p)?}})
        }
        Op::Delete { pick: p } => {
            json!({"command": "delete_event", "event": {"event": pick(&events, *p)?}})
        }
        Op::Untie { pick: p } => json!({"command": "untie", "note": {"note": pick(&notes, *p)?}}),
        Op::InsertMeasures { at, count } => match measure_ref(score, *at) {
            Some(m) if at % 2 == 0 => {
                json!({"command": "insert_measures", "before": m, "count": count})
            }
            _ => json!({"command": "insert_measures", "count": count}),
        },
        Op::RemoveMeasures { at, count } => {
            json!({"command": "remove_measures", "from": measure_ref(score, *at)?, "count": count})
        }
        Op::TimeSig { at, num, den } => {
            json!({"command": "set_time_signature", "measure": measure_ref(score, *at)?,
            "time": {"numerator": num, "denominator": den}})
        }
        Op::KeySig { at, fifths } => {
            json!({"command": "set_key_signature", "measure": measure_ref(score, *at)?, "key": {"fifths": fifths}})
        }
        Op::Tempo {
            at,
            per_minute,
            dotted,
            text,
        } => {
            let measure = measure_ref(score, *at)?;
            if *per_minute == 0 {
                json!({"command": "set_tempo", "measure": measure})
            } else {
                let mut tempo = json!({"beat": {"base": "quarter", "dots": u8::from(*dotted)}, "per_minute": per_minute});
                if *text {
                    tempo["text"] = json!("Allegro \"ma non troppo\"");
                }
                json!({"command": "set_tempo", "measure": measure, "tempo": tempo})
            }
        }
        Op::Kind {
            at,
            kind,
            sixteenths,
        } => {
            let length = Fraction::new(*sixteenths, 16).to_string();
            let kind = match kind {
                0 => json!({"kind": "regular"}),
                1 => json!({"kind": "pickup", "length": length}),
                2 => json!({"kind": "irregular", "length": length}),
                _ => json!({"kind": "free", "length": length}),
            };
            // Pickups mostly target the first bar so they can succeed.
            let at = if matches!(op, Op::Kind { kind: 1, .. }) {
                0
            } else {
                *at
            };
            json!({"command": "set_measure_kind", "measure": measure_ref(score, at)?, "kind": kind})
        }
        Op::AddPart { staves } => {
            let name = format!("Part {}", score.part_count() + 1 + score.event_count());
            let clefs = vec!["treble"; *staves];
            json!({"command": "add_part", "name": name, "staves": clefs})
        }
        Op::RemovePart { pick: p } => {
            let parts: Vec<PartId> = score.parts().map(|p| p.id).collect();
            json!({"command": "remove_part", "part": {"id": pick(&parts, *p)?}})
        }
        Op::RemoveVoice {
            staff,
            measure,
            voice,
        } => json!({"command": "remove_voice",
            "staff": {"id": pick(&staves, *staff)?}, "measure": measure_ref(score, *measure)?, "voice": voice}),
        Op::SetClef { pick: p, clef } => {
            let e = pick(&events, *p)?;
            let loc = score.event_loc(e)?;
            let mi = score.measure_index(loc.measure)?;
            let at = position_at(score, loc.staff, mi, 1, score.event_offset(e)?)?;
            let clef = ["treble", "bass", "alto", "tenor", "treble8vb"][*clef];
            json!({"command": "set_clef", "at": at["position"], "clef": clef})
        }
        Op::RemoveClef { pick: p } => {
            let mut changes = Vec::new();
            for st in &staves {
                for mi in 0..score.measure_count() {
                    for (o, _) in score.clef_changes(*st, score.measure_id_at(mi)?) {
                        changes.push((*st, mi, o));
                    }
                }
            }
            let (st, mi, o) = pick(&changes, *p)?;
            let at = position_at(score, st, mi, 1, o)?;
            json!({"command": "remove_clef", "at": at["position"]})
        }
        Op::AddSlur {
            from,
            to,
            near,
            narrow,
        } => {
            let pitched: Vec<EventId> = events
                .iter()
                .copied()
                .filter(|e| !score.event(*e).unwrap().is_rest())
                .collect();
            let a = pick(&pitched, *from)?;
            let part = |e: EventId| score.staff(score.event_loc(e).unwrap().staff).unwrap().part;
            let mut later: Vec<EventId> = pitched
                .iter()
                .copied()
                .filter(|e| part(*e) == part(a) && score.event_time(*e) > score.event_time(a))
                .collect();
            later.sort_by_key(|e| (score.event_time(*e), *e));
            if *near {
                later.truncate(4);
            }
            let b = pick(&later, *to)?;
            let end = |e: EventId, bit: u8| {
                let ev = score.event(e).unwrap();
                let notes: Vec<NoteId> = ev.notes().map(|n| n.id).collect();
                if narrow & bit != 0 && notes.len() > 1 {
                    json!({"note": notes[from.wrapping_add(*to) % notes.len()]})
                } else {
                    json!({"event": e})
                }
            };
            json!({"command": "add_slur", "from": end(a, 1), "to": end(b, 2)})
        }
        Op::RemoveSlur { pick: p } => {
            let mut slurs: Vec<SlurId> = score.slurs().map(|s| s.id).collect();
            slurs.sort();
            json!({"command": "remove_slur", "slur": pick(&slurs, *p)?})
        }
        Op::AddHarmony {
            measure,
            start,
            len,
            note,
        } => {
            let n = score.measure_count();
            let first = (n > 0).then(|| measure % n)?;
            let eighth = Fraction::new(1, 8);
            let s = eighth * Fraction::from_int(*start as i64);
            let e = s + eighth * Fraction::from_int(*len as i64);
            let notes: Vec<NoteId> = note.and_then(|p| pick(&notes, p)).into_iter().collect();
            json!({"command": "add_harmony", "from": time_json(score, first, s, false)?,
                   "to": time_json(score, first, e, true)?, "symbol": "C7/E", "roman": "I7",
                   "key": "C major", "notes": notes})
        }
        Op::ReplaceHarmony {
            measure,
            count,
            spans,
        } => {
            let n = score.measure_count();
            let first = (n > 0).then(|| measure % n)?;
            let count = (*count as usize).min(n - first);
            let eighth = Fraction::new(1, 8);
            let specs: Vec<serde_json::Value> = spans
                .iter()
                .filter_map(|(s, l)| {
                    let s = eighth * Fraction::from_int(*s as i64);
                    let e = s + eighth * Fraction::from_int(*l as i64);
                    Some(json!({"from": time_json(score, first, s, false)?,
                                "to": time_json(score, first, e, true)?, "symbol": "Dm"}))
                })
                .collect();
            json!({"command": "replace_harmony", "from": {"number": score.measure_number(first)},
                   "count": count, "spans": specs})
        }
        Op::RemoveAnnotation { pick: p } => {
            let mut all: Vec<AnnotationId> = score.annotations().map(|a| a.id).collect();
            all.sort();
            json!({"command": "remove_annotation", "annotation": pick(&all, *p)?})
        }
        Op::ShiftTime {
            pick: p,
            value,
            count,
            whole_score,
            delete,
        } => json!({
            "command": if *delete { "delete_time" } else { "insert_time" },
            "at": {"event": pick(&events, *p)?},
            "value": note_value(*value),
            "count": count,
            "scope": if *whole_score { "score" } else { "voice" },
        }),
        Op::Tie { .. } | Op::Undo | Op::Redo => return None,
    };
    Some(serde_json::from_value(v).expect("generated command parses"))
}

pub fn start() -> Document {
    let mut doc = Document::new();
    for c in [
        r#"{"command":"add_part","name":"Flute"}"#,
        r#"{"command":"add_part","name":"Piano","staves":["treble","bass"]}"#,
        r#"{"command":"insert_measures","count":3}"#,
    ] {
        doc.apply(&Transaction::single(serde_json::from_str(c).unwrap()))
            .unwrap();
    }
    doc
}
