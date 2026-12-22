//! Property tests (DESIGN §3.5): random command sequences never leave the score
//! invalid, failed commands change nothing, and undo/redo replay exact snapshots.

use playford_core::*;
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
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

fn op_strategy() -> impl Strategy<Value = Op> {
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
        1 => (any::<usize>(), 0u8..4, 1i64..24).prop_map(|(at, kind, sixteenths)| Op::Kind { at, kind, sixteenths }),
        1 => (1usize..3).prop_map(|staves| Op::AddPart { staves }),
        1 => any::<usize>().prop_map(|pick| Op::RemovePart { pick }),
        1 => (any::<usize>(), any::<usize>(), 1u8..=2).prop_map(|(staff, measure, voice)| Op::RemoveVoice { staff, measure, voice }),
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

fn sorted_events(score: &Score) -> Vec<EventId> {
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

fn sorted_notes(score: &Score) -> Vec<NoteId> {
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
fn to_transaction(score: &Score, op: &Op) -> Option<Transaction> {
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
    let mi = measure % n;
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
        Op::Tie { .. } | Op::Undo | Op::Redo => return None,
    };
    Some(serde_json::from_value(v).expect("generated command parses"))
}

fn start() -> Document {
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

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn random_edits_keep_the_score_valid_and_undoable(ops in prop::collection::vec(op_strategy(), 1..60)) {
        let mut doc = start();
        // Model of the undo history: the scores undo should return to, and redo targets.
        let mut undo_model: Vec<Score> = Vec::new();
        let mut redo_model: Vec<Score> = Vec::new();

        for op in &ops {
            match op {
                Op::Undo => {
                    if doc.can_undo() && !undo_model.is_empty() {
                        let current = doc.score().clone();
                        doc.undo().unwrap();
                        prop_assert_eq!(doc.score(), &undo_model.pop().unwrap());
                        redo_model.push(current);
                    }
                }
                Op::Redo => {
                    if let Some(expected) = redo_model.pop() {
                        let current = doc.score().clone();
                        doc.redo().unwrap();
                        prop_assert_eq!(doc.score(), &expected);
                        undo_model.push(current);
                    }
                }
                _ => {
                    let Some(tx) = to_transaction(doc.score(), op) else { continue };
                    let before = doc.score().clone();
                    match doc.apply(&tx) {
                        Ok(_) => {
                            // The diff is symmetric: what one direction adds, the other removes.
                            let forward = diff(&before, doc.score()).counts();
                            let backward = diff(doc.score(), &before).counts();
                            for (add, remove) in [("events_added", "events_removed"), ("parts_added", "parts_removed"),
                                ("measures_added", "measures_removed"), ("tuplets_added", "tuplets_removed")] {
                                prop_assert_eq!(forward.get(add), backward.get(remove));
                                prop_assert_eq!(forward.get(remove), backward.get(add));
                            }
                            prop_assert_eq!(forward.get("events_changed"), backward.get("events_changed"));
                            undo_model.push(before);
                            redo_model.clear();
                        }
                        Err(e) => {
                            prop_assert!(e.code != ErrorCode::Internal, "internal error on {:?}: {}", tx, e);
                            prop_assert_eq!(doc.score(), &before, "failed command changed the score");
                        }
                    }
                }
            }
            let problems = validate(doc.score());
            prop_assert!(problems.is_empty(), "invalid after {:?}: {:?}", op, problems);
            prop_assert!(doc.score().max_id() < doc.next_id());
            let messy = unnormalized_voices(doc.score());
            prop_assert!(messy.is_empty(), "rests not grouped after {:?}: {:?}", op, messy);
        }

        // Undo everything this test did, then redo it all.
        let end = doc.score().clone();
        let mut undone = 0;
        while !undo_model.is_empty() {
            doc.undo().unwrap();
            undo_model.pop();
            undone += 1;
        }
        let fresh = start();
        prop_assert_eq!(doc.score(), fresh.score());
        for _ in 0..undone {
            doc.redo().unwrap();
        }
        prop_assert_eq!(doc.score(), &end);
    }
}
