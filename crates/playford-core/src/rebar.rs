//! Rebarring: re-flowing music into bars of a different length (DESIGN §10).
//!
//! A run of regular bars is flattened into one timeline per staff and voice, then cut
//! into bars of the new length. Notes that cross a new bar line become tied notes;
//! explicit rests are split; filler rests are dropped and remade. Tuplets move as
//! whole blocks and may not cross a bar line. The run keeps its measure IDs and its
//! number of bars; bars are added at its end only when the music needs more.

use std::collections::{BTreeMap, HashMap};

use crate::edit::{BarShape, rebuild_voice_in, rest_values, slots};
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::values::*;

/// Values for a note of length `len` starting `offset` into a bar of length `bar`:
/// one value when one fits, otherwise aligned pieces to be tied together.
pub(crate) fn note_pieces(
    offset: Fraction,
    len: Fraction,
    bar: Fraction,
) -> Result<Vec<NoteValue>, CommandError> {
    match NoteValue::from_length(len) {
        Some(v) => Ok(vec![v]),
        None => rest_values(offset, len, bar),
    }
}

/// Splits an event into consecutive pieces with the given values. The first piece keeps
/// the event's and notes' IDs; the others get new ones. Notes are tied from piece to
/// piece, and the last piece takes over the original notes' ties.
pub(crate) fn split_event(ids: &mut IdAllocator, ev: &Event, values: &[NoteValue]) -> Vec<Event> {
    let mut pieces: Vec<Event> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut p = ev.clone();
            p.value = *v;
            if i > 0 {
                p.id = ids.event();
                if let EventKind::Pitched { notes } = &mut p.kind {
                    for n in notes.iter_mut() {
                        n.id = ids.note();
                    }
                }
            }
            p
        })
        .collect();
    let original_ties: Vec<Option<NoteId>> = ev.notes().map(|n| n.tie_to).collect();
    let count = pieces.len();
    for i in 0..count {
        let targets: Vec<Option<NoteId>> = if i + 1 < count {
            pieces[i + 1].notes().map(|n| Some(n.id)).collect()
        } else {
            original_ties.clone()
        };
        if let EventKind::Pitched { notes } = &mut pieces[i].kind {
            for (n, t) in notes.iter_mut().zip(targets) {
                n.tie_to = t;
            }
        }
    }
    pieces
}

enum Item {
    Event(EventId),
    Tuplet(TupletId),
}

struct Timed {
    start: Fraction,
    len: Fraction,
    item: Item,
}

/// Re-flows the regular bars starting at index `first`, whose old lengths are
/// `old_lens`, into bars of `new_len`. The new time signature must already be in force.
pub(crate) fn rebar_run(
    score: &mut Score,
    ids: &mut IdAllocator,
    first: usize,
    old_lens: &[Fraction],
    old_time: TimeSignature,
    new_len: Fraction,
) -> Result<(), CommandError> {
    let count = old_lens.len();
    let old_measures: Vec<MeasureId> = (first..first + count).map(|i| score.measures[i]).collect();
    let staves: Vec<StaffId> = score.staves().map(|s| s.id).collect();

    let clefs = crate::clef::take_from_run(score, &old_measures, old_lens);
    let spans = crate::annotation::take_from_run(score, &old_measures, old_lens);

    // 1. Flatten every staff and voice of the run into a timeline.
    let mut timelines: BTreeMap<(StaffId, u8), Vec<Timed>> = BTreeMap::new();
    let mut fillers = Vec::new();
    let mut keys = Vec::new();
    let mut tempos = Vec::new();
    let mut base = Fraction::ZERO;
    for (k, mid) in old_measures.iter().enumerate() {
        if k > 0
            && let Some(key) = score.measure_data[mid].key
        {
            keys.push((base, key));
        }
        if k > 0
            && let Some(tempo) = score.measure_data[mid].tempo.clone()
        {
            tempos.push((base, tempo));
        }
        for sid in &staves {
            let voices: Vec<u8> = score
                .staff_measure(*sid, *mid)
                .map(|sm| sm.voices.keys().copied().collect())
                .unwrap_or_default();
            for v in voices {
                let line = timelines.entry((*sid, v)).or_default();
                for s in slots(score, *sid, *mid, v) {
                    let ev = &score.events[&s.id];
                    if let Some(t) = ev.tuplet {
                        let tup = &score.tuplets[&t];
                        if tup.events[0] == s.id {
                            line.push(Timed {
                                start: base + s.start,
                                len: tup.sounding_length(),
                                item: Item::Tuplet(t),
                            });
                        }
                    } else if ev.is_rest() && !ev.explicit {
                        fillers.push(s.id);
                    } else {
                        line.push(Timed {
                            start: base + s.start,
                            len: s.end - s.start,
                            item: Item::Event(s.id),
                        });
                    }
                }
            }
        }
        base += old_lens[k];
    }

    // The run keeps its number of bars unless the music needs more.
    let content_end = timelines
        .values()
        .flatten()
        .map(|t| t.start + t.len)
        .max()
        .unwrap_or(Fraction::ZERO);
    let q = content_end / new_len;
    let bars = ((q.floor() + i64::from(!q.is_integer())) as usize).max(count);
    let total = score.measure_count() - count + bars;
    if total.saturating_mul(staves.len()) > MAX_STAFF_MEASURES {
        return Err(CommandError::invalid(format!(
            "the new meter would need {bars} bars here, taking the score past {MAX_STAFF_MEASURES} staff-measures (staves times measures)"
        )));
    }
    if total > MAX_MEASURES {
        return Err(CommandError::invalid(format!(
            "the new meter would need {bars} bars here, taking the score past {MAX_MEASURES} measures"
        ))
        .hint("choose a longer meter, or shorten the score first"));
    }

    // 2. Plan where everything goes. Nothing is changed until the plan succeeds.
    let mut plan: BTreeMap<(StaffId, usize, u8), Vec<(Fraction, EventId)>> = BTreeMap::new();
    let mut records: HashMap<EventId, Event> = HashMap::new();
    let bar_of = |t: Fraction| -> (usize, Fraction) {
        let k = (t / new_len).floor();
        (k as usize, t - new_len * Fraction::from_int(k))
    };
    for ((sid, v), line) in &timelines {
        for t in line {
            let (k, off) = bar_of(t.start);
            match t.item {
                Item::Tuplet(tid) => {
                    if off + t.len > new_len {
                        // Describe it in the old meter: that is the score the user sees.
                        let first_member = score.tuplets[&tid].events[0];
                        let loc = score.event_loc(first_member).expect("placed");
                        let index = score.measure_index(loc.measure).expect("measure exists");
                        let pos = format!(
                            "bar {}, beat {}",
                            score.measure_number(index),
                            crate::resolve::format_beat_in(
                                old_time,
                                score.event_offset(first_member).expect("placed")
                            )
                        );
                        return Err(CommandError::new(
                            ErrorCode::Unsupported,
                            format!("the tuplet at {pos} would cross a bar line in the new meter"),
                        )
                        .at(tid)
                        .position(pos)
                        .hint("remove the tuplet first, or choose a meter it fits in"));
                    }
                    let mut pos = off;
                    for m in &score.tuplets[&tid].events {
                        plan.entry((*sid, k, *v)).or_default().push((pos, *m));
                        pos += score.event_duration(&score.events[m]);
                    }
                }
                Item::Event(id) => {
                    if off + t.len <= new_len {
                        plan.entry((*sid, k, *v)).or_default().push((off, id));
                        continue;
                    }
                    // Split across bar lines.
                    let mut segments: Vec<(usize, Fraction, Vec<NoteValue>)> = Vec::new();
                    let (mut kk, mut o, mut rem) = (k, off, t.len);
                    while rem.is_positive() {
                        let seg = rem.min(new_len - o);
                        segments.push((kk, o, note_pieces(o, seg, new_len)?));
                        rem -= seg;
                        kk += 1;
                        o = Fraction::ZERO;
                    }
                    let values: Vec<NoteValue> =
                        segments.iter().flat_map(|s| s.2.iter().copied()).collect();
                    let original = score.events[&id].clone();
                    let pieces = split_event(ids, &original, &values);
                    if let Some(last) = pieces.last() {
                        crate::slur::end_on_last_piece(score, &original, last);
                    }
                    let mut pieces = pieces.into_iter();
                    for (bar, start, vals) in segments {
                        let mut pos = start;
                        for v_len in vals.iter().map(|v| v.length()) {
                            let piece = pieces.next().expect("one piece per value");
                            plan.entry((*sid, bar, *v))
                                .or_default()
                                .push((pos, piece.id));
                            records.insert(piece.id, piece);
                            pos += v_len;
                        }
                    }
                }
            }
        }
    }

    // 3. Measures: keep the run's IDs from the start, add or remove at its end.
    for sid in &staves {
        if let Some(per) = score.content.get_mut(sid) {
            for mid in &old_measures {
                per.remove(mid);
            }
        }
    }
    for f in fillers {
        score.drop_event(f);
    }
    let mut measures: Vec<MeasureId> = old_measures.iter().take(bars).copied().collect();
    for extra in old_measures.iter().skip(bars) {
        score.measure_data.remove(extra);
        score.measures.retain(|m| m != extra);
    }
    for k in count..bars {
        let mid = ids.measure();
        score.measure_data.insert(
            mid,
            Measure {
                id: mid,
                kind: MeasureKind::Regular,
                time: None,
                key: None,
                tempo: None,
            },
        );
        score.measures.insert(first + k, mid);
        measures.push(mid);
    }
    for mid in measures.iter().skip(1) {
        let m = score.measure_mut(*mid);
        m.key = None;
        m.tempo = None;
    }
    for (t, key) in keys {
        // A key change applies from the bar where it now starts, or the next one. If
        // that is past the run, it moves to the bar after the run.
        let q = t / new_len;
        let k = (q.floor() + i64::from(!q.is_integer())).max(1) as usize;
        if k < bars {
            score.measure_mut(measures[k]).key = Some(key);
        } else if let Some(after) = score.measure_id_at(first + bars)
            && score.measure_data[&after].key.is_none()
        {
            score.measure_mut(after).key = Some(key);
        }
    }
    for (t, tempo) in tempos {
        // Tempo marks move the same way.
        let q = t / new_len;
        let k = (q.floor() + i64::from(!q.is_integer())).max(1) as usize;
        if k < bars {
            score.measure_mut(measures[k]).tempo = Some(tempo);
        } else if let Some(after) = score.measure_id_at(first + bars)
            && score.measure_data[&after].tempo.is_none()
        {
            score.measure_mut(after).tempo = Some(tempo);
        }
    }

    crate::clef::place_in_run(score, clefs, &measures, new_len);
    crate::annotation::place_in_run(score, spans, &measures, new_len);

    // 4. Rebuild every staff in every new bar.
    let time = score.time_signature_at(first);
    for (b, mid) in measures.iter().enumerate() {
        let shape = BarShape::with_time(score, first + b, time, new_len);
        for sid in &staves {
            let mut voices: Vec<u8> = plan
                .range((*sid, b, 0)..=(*sid, b, u8::MAX))
                .map(|((_, _, v), _)| *v)
                .collect();
            if !voices.contains(&1) {
                voices.insert(0, 1);
            }
            for v in voices {
                let kept = plan.remove(&(*sid, b, v)).unwrap_or_default();
                let loc = EventLoc {
                    staff: *sid,
                    measure: *mid,
                    voice: v,
                };
                for (_, id) in &kept {
                    let ev = records
                        .remove(id)
                        .unwrap_or_else(|| score.events[id].clone());
                    score.put_event(ev, loc);
                }
                rebuild_voice_in(score, ids, loc, kept, shape)?;
            }
        }
    }
    Ok(())
}
