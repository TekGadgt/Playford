//! Inserting and deleting time (DESIGN §10): adding or removing a stretch of time at
//! a point in one voice or in the whole score, moving the music after it and
//! re-flowing it into the bars.
//!
//! The bars stay where they are, with their time signatures, keys and kinds; the
//! music flows through them. As in rebarring, each voice from the point's bar on is
//! flattened into one timeline, shifted, and cut back into bars: notes that come to
//! cross a bar line become tied notes, explicit rests are split, filler rests are
//! dropped and remade, and tuplets move whole and may not cross a bar line. Inserted
//! time that pushes music past the end of the score adds bars, in the time signature
//! in force there. Slurs follow their notes; the transaction's settling repairs slurs
//! whose notes were deleted and ties that no longer join neighbours.

use std::collections::{BTreeMap, HashMap};

use crate::command::{InsertPoint, TimeScope};
use crate::edit::{BarShape, rebuild_voice_in, slots};
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::rebar::{note_pieces, split_event};
use crate::resolve::{self, describe_position};
use crate::values::*;

#[derive(Clone, Copy)]
enum Item {
    Event(EventId),
    Tuplet(TupletId),
}

#[derive(Clone, Copy)]
struct Timed {
    /// From the start of the first bar re-flowed.
    start: Fraction,
    len: Fraction,
    item: Item,
}

/// Runs `insert_time` (or, with `delete`, `delete_time`). Returns added measures.
pub(crate) fn shift(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &InsertPoint,
    value: NoteValue,
    count: Option<u32>,
    scope: TimeScope,
    delete: bool,
) -> Result<Vec<AnyId>, CommandError> {
    value.check().map_err(CommandError::invalid)?;
    let count = count.unwrap_or(1);
    if count == 0 {
        return Err(CommandError::invalid("count must be at least 1"));
    }
    let length = value.length() * Fraction::from_int(count as i64);
    let point = resolve::insert_point(score, at)?;
    let first = point.measure_index;
    let old_count = score.measure_count();
    let staves: Vec<StaffId> = score.staves().map(|s| s.id).collect();
    let shapes = score.measure_shapes();
    let mut lens: Vec<Fraction> = shapes[first..].iter().map(|s| s.1).collect();
    let run = lens.len();
    let mids: Vec<MeasureId> = (first..old_count).map(|i| score.measures[i]).collect();
    let total: Fraction = lens.iter().copied().sum();
    let t0 = point.offset;
    let cut_end = t0 + length;
    if delete && cut_end > total {
        return Err(CommandError::invalid(format!(
            "the score ends before {} of time after {}",
            describe_length(value, count),
            describe_position(score, first, t0)
        ))
        .position(describe_position(score, first, t0))
        .hint("delete less, or remove whole bars with remove_measures"));
    }

    // The voices that move.
    let keys: Vec<(StaffId, u8)> = match scope {
        TimeScope::Voice => vec![(point.staff, point.voice)],
        TimeScope::Score => {
            let mut keys = Vec::new();
            for &staff in &staves {
                let mut voices: Vec<u8> = mids
                    .iter()
                    .filter_map(|m| score.staff_measure(staff, *m))
                    .flat_map(|sm| sm.voices.keys().copied())
                    .collect();
                voices.push(1);
                voices.sort();
                voices.dedup();
                keys.extend(voices.into_iter().map(|v| (staff, v)));
            }
            keys
        }
    };

    // 1. Flatten each voice into a timeline, and move it.
    let mut starts = Vec::with_capacity(run);
    let mut base = Fraction::ZERO;
    for len in &lens {
        starts.push(base);
        base += *len;
    }
    let mut timelines: BTreeMap<(StaffId, u8), Vec<Timed>> = BTreeMap::new();
    let mut gone: Vec<EventId> = Vec::new();
    for &(staff, voice) in &keys {
        let mut line = Vec::new();
        for (k, mid) in mids.iter().enumerate() {
            for s in slots(score, staff, *mid, voice) {
                let ev = &score.events[&s.id];
                let timed = if let Some(t) = ev.tuplet {
                    let tup = &score.tuplets[&t];
                    if tup.events[0] != s.id {
                        continue;
                    }
                    Timed {
                        start: starts[k] + s.start,
                        len: tup.sounding_length(),
                        item: Item::Tuplet(t),
                    }
                } else if ev.is_rest() && !ev.explicit {
                    gone.push(s.id);
                    continue;
                } else {
                    Timed {
                        start: starts[k] + s.start,
                        len: s.end - s.start,
                        item: Item::Event(s.id),
                    }
                };
                let end = timed.start + timed.len;
                if !delete {
                    if timed.start < t0 && t0 < end {
                        return Err(cut(score, &timed, "insert time inside"));
                    }
                    let mut t = timed;
                    if t.start >= t0 {
                        t.start += length;
                    }
                    line.push(t);
                } else if end <= t0 {
                    line.push(timed);
                } else if timed.start >= cut_end {
                    let mut t = timed;
                    t.start -= length;
                    line.push(t);
                } else if timed.start >= t0 && end <= cut_end {
                    match timed.item {
                        Item::Event(id) => gone.push(id),
                        Item::Tuplet(t) => gone.extend(score.tuplets[&t].events.iter().copied()),
                    }
                } else {
                    return Err(cut(score, &timed, "delete part of"));
                }
            }
        }
        timelines.insert((staff, voice), line);
    }

    // 2. Bars at the end, if the music now runs past it.
    let content_end = timelines
        .values()
        .flatten()
        .map(|t| t.start + t.len)
        .max()
        .unwrap_or(Fraction::ZERO);
    let mut added = Vec::new();
    if content_end > total {
        let new_len = shapes[old_count - 1].0.bar_length();
        let q = (content_end - total) / new_len;
        let extra = (q.floor() + i64::from(!q.is_integer())) as usize;
        let new_total = old_count.saturating_add(extra);
        if new_total > MAX_MEASURES {
            return Err(CommandError::invalid(format!(
                "inserting {} would take the score past {MAX_MEASURES} measures",
                describe_length(value, count)
            )));
        }
        if new_total.saturating_mul(staves.len()) > MAX_STAFF_MEASURES {
            return Err(CommandError::invalid(format!(
                "inserting {} would take the score past {MAX_STAFF_MEASURES} staff-measures (staves times measures)",
                describe_length(value, count)
            )));
        }
        for _ in 0..extra {
            starts.push(base);
            base += new_len;
            lens.push(new_len);
        }
        added = (0..extra).map(|_| ids.measure()).collect::<Vec<_>>();
    }
    let bar_of = |t: Fraction| -> (usize, Fraction) {
        let k = starts.partition_point(|s| *s <= t).saturating_sub(1);
        (k, t - starts[k])
    };

    // 3. Plan where everything goes. Nothing is changed until the plan succeeds.
    let mut plan: BTreeMap<(StaffId, usize, u8), Vec<(Fraction, EventId)>> = BTreeMap::new();
    let mut records: HashMap<EventId, Event> = HashMap::new();
    let mut slur_moves: Vec<(Event, Event)> = Vec::new();
    for (&(staff, voice), line) in &timelines {
        for t in line {
            let (k, off) = bar_of(t.start);
            match t.item {
                Item::Tuplet(tid) => {
                    if off + t.len > lens[k] {
                        let first_member = score.tuplets[&tid].events[0];
                        let pos = original_position(score, first_member);
                        return Err(CommandError::new(
                            ErrorCode::Unsupported,
                            format!("the tuplet at {pos} would come to cross a bar line"),
                        )
                        .at(tid)
                        .position(pos)
                        .hint("remove the tuplet first, or move the music by a length that keeps it inside a bar"));
                    }
                    let mut pos = off;
                    for m in &score.tuplets[&tid].events {
                        plan.entry((staff, k, voice)).or_default().push((pos, *m));
                        pos += score.event_duration(&score.events[m]);
                    }
                }
                Item::Event(id) => {
                    if off + t.len <= lens[k] {
                        plan.entry((staff, k, voice)).or_default().push((off, id));
                        continue;
                    }
                    // Split across bar lines.
                    let mut segments: Vec<(usize, Fraction, Vec<NoteValue>)> = Vec::new();
                    let (mut kk, mut o, mut rem) = (k, off, t.len);
                    while rem.is_positive() {
                        let seg = rem.min(lens[kk] - o);
                        segments.push((kk, o, note_pieces(o, seg, lens[kk])?));
                        rem -= seg;
                        kk += 1;
                        o = Fraction::ZERO;
                    }
                    let values: Vec<NoteValue> =
                        segments.iter().flat_map(|s| s.2.iter().copied()).collect();
                    let original = score.events[&id].clone();
                    let pieces = split_event(ids, &original, &values);
                    if let Some(last) = pieces.last() {
                        slur_moves.push((original, last.clone()));
                    }
                    let mut pieces = pieces.into_iter();
                    for (bar, start, vals) in segments {
                        let mut pos = start;
                        for v in vals {
                            let piece = pieces.next().expect("one piece per value");
                            plan.entry((staff, bar, voice))
                                .or_default()
                                .push((pos, piece.id));
                            records.insert(piece.id, piece);
                            pos += v.length();
                        }
                    }
                }
            }
        }
    }
    if score.events.len() + records.len() > MAX_EVENTS {
        return Err(crate::edit::too_many_events());
    }

    // 4. Clef changes move with the music when the whole score moves.
    let mut clefs: Vec<(StaffId, Fraction, Clef)> = Vec::new();
    if scope == TimeScope::Score {
        let with_changes: Vec<StaffId> = score.clef_changes.keys().copied().collect();
        for staff in with_changes {
            for (k, mid) in mids.iter().enumerate() {
                let here: Vec<(Fraction, Clef)> = score.clef_changes(staff, *mid).collect();
                for (o, c) in here {
                    score.put_clef_change(staff, *mid, o, None);
                    let t = starts[k] + o;
                    let t = if delete {
                        if t >= cut_end { t - length } else { t.min(t0) }
                    } else if t >= t0 {
                        t + length
                    } else {
                        t
                    };
                    clefs.push((staff, t, c));
                }
            }
        }
        // In time order, so where several land on one place the last one wins.
        clefs.sort_by_key(|(s, t, _)| (*s, *t));
    }

    // Harmony spans move with the music when the whole score moves.
    let mut spans = Vec::new();
    if scope == TimeScope::Score {
        spans = crate::annotation::take_points(score, &mids, &starts[..run]);
        crate::annotation::map_points(&mut spans, |t, side| {
            use crate::annotation::Side;
            let after = match side {
                Side::Start => t >= t0,
                Side::End => t > t0,
            };
            if !after {
                t
            } else if !delete {
                t + length
            } else if t >= cut_end {
                t - length
            } else {
                t0
            }
        });
    }

    // 5. Apply: clear the moved voices, add bars, put everything back.
    for (original, last) in &slur_moves {
        crate::slur::end_on_last_piece(score, original, last);
    }
    for id in gone {
        score.drop_event(id);
    }
    for &(staff, voice) in &keys {
        if let Some(per) = score.content.get_mut(&staff) {
            for mid in &mids {
                if let Some(sm) = per.get_mut(mid) {
                    sm.voices.remove(&voice);
                }
            }
        }
    }
    for mid in &added {
        score.measure_data.insert(
            *mid,
            Measure {
                id: *mid,
                kind: MeasureKind::Regular,
                time: None,
                key: None,
                tempo: None,
            },
        );
        score.measures.push_back(*mid);
    }
    let all_mids: Vec<MeasureId> = mids.iter().chain(&added).copied().collect();
    let total_now = base;
    for (staff, t, c) in clefs {
        let (k, o) = if t < total_now {
            bar_of(t)
        } else {
            (lens.len() - 1, lens[lens.len() - 1])
        };
        score.put_clef_change(staff, all_mids[k], o, Some(c));
    }
    crate::annotation::place_points(score, spans, &all_mids, &starts, &lens);

    let shapes = score.measure_shapes();
    for (k, mid) in all_mids.iter().enumerate() {
        let index = first + k;
        let shape = BarShape::with_time(score, index, shapes[index].0, lens[k]);
        let new_bar = k >= run;
        for &staff in &staves {
            let mut voices: Vec<u8> = keys
                .iter()
                .filter(|(s, v)| *s == staff && (*v == 1 || plan.contains_key(&(staff, k, *v))))
                .map(|(_, v)| *v)
                .collect();
            if new_bar && !voices.contains(&1) {
                voices.insert(0, 1);
            }
            for v in voices {
                let kept = plan.remove(&(staff, k, v)).unwrap_or_default();
                let loc = EventLoc {
                    staff,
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
    Ok(added.into_iter().map(AnyId::Measure).collect())
}

/// "3 quarters", "a dotted half".
fn describe_length(value: NoteValue, count: u32) -> String {
    if count == 1 {
        format!("a {}", value.describe())
    } else {
        format!("{count} {}", value.describe_plural())
    }
}

/// Where an event is before the change, as people read it.
fn original_position(score: &Score, id: EventId) -> String {
    let loc = score.event_loc(id).expect("placed");
    let index = score.measure_index(loc.measure).expect("measure exists");
    describe_position(score, index, score.event_offset(id).expect("placed"))
}

/// The error for a point or span that would cut through an event or tuplet.
fn cut(score: &Score, t: &Timed, doing: &str) -> CommandError {
    let (what, id, anchor) = match t.item {
        Item::Tuplet(tid) => (
            "a tuplet".to_string(),
            AnyId::Tuplet(tid),
            score.tuplets[&tid].events[0],
        ),
        Item::Event(e) => {
            let ev = &score.events[&e];
            let what = match ev.note_count() {
                0 => format!("a {} rest", ev.value.describe()),
                1 => format!(
                    "{} {}",
                    ev.notes().next().expect("one note").pitch,
                    ev.value.describe()
                ),
                _ => format!("a {} chord", ev.value.describe()),
            };
            (what, AnyId::Event(e), e)
        }
    };
    let pos = original_position(score, anchor);
    CommandError::new(
        ErrorCode::Unsupported,
        format!("cannot {doing} {what} (at {pos})"),
    )
    .at(id)
    .position(pos)
    .hint(
        "start and end the time at the start or end of notes, or delete or shorten the note first",
    )
}
