//! `replace_bars`: replace what one voice of one staff holds in consecutive measures.
//! This is how a PTF chunk is applied (crates/playford-cli/docs/PTF.md, "How documents are used").
//!
//! Everything is checked before anything changes. Then the old events are removed,
//! the new ones placed (keeping the IDs the caller named), rests regrouped and ties
//! resolved. Ties from the bar before the range into it survive if their target keeps
//! its ID and pitch; `execute` prunes the rest.

use std::collections::{HashMap, HashSet};

use imbl::Vector;

use crate::command::{BarItem, EventSpec, MeasureRef, StaffRef, TupletSpec};
use crate::edit::{BarShape, rebuild_voice_in, slots};
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::pitch::SpelledPitch;
use crate::resolve::{self, describe_position};
use crate::values::NoteValue;

/// Largest number accepted on either side of a tuplet ratio (as for create_tuplet).
const MAX_TUPLET_NUMBER: u8 = 32;

/// IDs claimed by the specs, checked before anything changes.
struct Claims<'a> {
    old_events: &'a HashMap<EventId, Event>,
    old_notes: &'a HashMap<NoteId, EventId>,
    old_tuplets: &'a HashSet<TupletId>,
    events: HashSet<EventId>,
    notes: HashSet<NoteId>,
    tuplets: HashSet<TupletId>,
    /// Events from elsewhere in the score, moved here.
    moved: HashMap<EventId, Event>,
    moved_notes: HashMap<NoteId, EventId>,
}

struct TieRequest {
    event: EventId,
    note: NoteId,
    pitch: SpelledPitch,
    explicit: Option<NoteId>,
    measure_index: usize,
}

fn bar_error(score: &Score, mi: usize, message: String) -> CommandError {
    CommandError::invalid(message).position(format!("bar {}", score.measure_number(mi)))
}

fn check_value(value: NoteValue) -> Result<(), CommandError> {
    value.check().map_err(CommandError::invalid)
}

impl Claims<'_> {
    fn event(&mut self, score: &Score, mi: usize, spec: &EventSpec) -> Result<(), CommandError> {
        check_value(spec.value)?;
        if let Some(id) = spec.id {
            if !self.old_events.contains_key(&id) {
                match score.event(id) {
                    None => {
                        return Err(CommandError::new(
                            ErrorCode::NotFound,
                            format!("the score has no event {id}"),
                        )
                        .at(id)
                        .position(format!("bar {}", score.measure_number(mi)))
                        .hint("write it without an ID to make a new event"));
                    }
                    Some(ev) if ev.tuplet.is_some() => {
                        return Err(CommandError::new(
                            ErrorCode::Unsupported,
                            format!("event {id} is in a tuplet elsewhere, and tuplet members cannot move"),
                        )
                        .at(id)
                        .position(format!("bar {}", score.measure_number(mi)))
                        .hint("write it without an ID to make a new event"));
                    }
                    Some(ev) => {
                        for n in ev.notes() {
                            self.moved_notes.insert(n.id, id);
                        }
                        self.moved.insert(id, ev.clone());
                    }
                }
            }
            if !self.events.insert(id) {
                return Err(CommandError::new(
                    ErrorCode::Conflict,
                    format!("event {id} is given twice"),
                )
                .at(id));
            }
        }
        for (i, n) in spec.notes.iter().enumerate() {
            n.pitch.check().map_err(CommandError::invalid)?;
            if spec.notes[..i].iter().any(|m| m.pitch == n.pitch) {
                return Err(bar_error(
                    score,
                    mi,
                    format!("{} is in a chord twice", n.pitch),
                ));
            }
            if let Some(nid) = n.id {
                let owner = self.old_notes.get(&nid).or(self.moved_notes.get(&nid));
                if owner.is_none() || owner != spec.id.as_ref() {
                    return Err(CommandError::new(
                        ErrorCode::NotFound,
                        format!("note {nid} is not a note of the event given with it"),
                    )
                    .at(nid)
                    .hint("a note keeps its ID only inside its own event; leave the ID out for a new note"));
                }
                if !self.notes.insert(nid) {
                    return Err(CommandError::new(
                        ErrorCode::Conflict,
                        format!("note {nid} is given twice"),
                    )
                    .at(nid));
                }
            }
        }
        Ok(())
    }

    fn tuplet(&mut self, score: &Score, mi: usize, t: &TupletSpec) -> Result<(), CommandError> {
        check_value(t.unit)?;
        if !(2..=MAX_TUPLET_NUMBER).contains(&t.actual)
            || !(1..=MAX_TUPLET_NUMBER).contains(&t.normal)
            || t.actual == t.normal
        {
            return Err(bar_error(
                score,
                mi,
                format!("a {}:{} tuplet is not allowed", t.actual, t.normal),
            )
            .hint(format!("actual must be 2 to {MAX_TUPLET_NUMBER}, normal 1 to {MAX_TUPLET_NUMBER}, and they must differ")));
        }
        if t.events.is_empty() {
            return Err(bar_error(
                score,
                mi,
                "a tuplet needs at least one event".into(),
            ));
        }
        let written = t
            .events
            .iter()
            .fold(Fraction::ZERO, |a, e| a + e.value.length());
        let want = t.unit.length() * Fraction::from_int(i64::from(t.actual));
        if written != want {
            return Err(bar_error(
                score,
                mi,
                format!(
                    "a {}:{} tuplet of {} must hold {want} of written values, but its events add up to {written}",
                    t.actual,
                    t.normal,
                    t.unit.describe()
                ),
            ));
        }
        if let Some(id) = t.id {
            if !self.old_tuplets.contains(&id) {
                return Err(CommandError::new(
                    ErrorCode::NotFound,
                    format!("tuplet {id} is not in the bars being replaced"),
                )
                .at(id)
                .hint("write it without an ID to make a new tuplet"));
            }
            if !self.tuplets.insert(id) {
                return Err(CommandError::new(
                    ErrorCode::Conflict,
                    format!("tuplet {id} is given twice"),
                )
                .at(id));
            }
        }
        for e in &t.events {
            self.event(score, mi, e)?;
        }
        Ok(())
    }
}

pub(crate) fn replace_bars(
    score: &mut Score,
    ids: &mut IdAllocator,
    staff: &StaffRef,
    voice: Option<u8>,
    from: &MeasureRef,
    bars: &[Option<Vec<BarItem>>],
) -> Result<Vec<AnyId>, CommandError> {
    let staff = resolve::staff(score, staff)?;
    let voice = resolve::check_voice(voice.unwrap_or(1))?;
    let (first, _) = resolve::measure(score, from)?;
    if bars.is_empty() {
        return Err(CommandError::invalid("bars is empty"));
    }
    let end = first + bars.len();
    if end > score.measure_count() {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!(
                "{} bars from bar {} run past the end of the score, which has {} measures",
                bars.len(),
                score.measure_number(first),
                score.measure_count()
            ),
        )
        .hint("insert measures at the end first"));
    }
    let shapes = score.measure_shapes();
    let measure_ids: Vec<MeasureId> = (first..end).map(|i| score.measures[i]).collect();

    // What is there now.
    let mut old_events = HashMap::new();
    let mut old_notes = HashMap::new();
    let mut old_tuplets = HashSet::new();
    for mid in &measure_ids {
        for e in score.voice(staff, *mid, voice).into_iter().flatten() {
            let ev = score.events[e].clone();
            for n in ev.notes() {
                old_notes.insert(n.id, ev.id);
            }
            if let Some(t) = ev.tuplet {
                old_tuplets.insert(t);
            }
            old_events.insert(ev.id, ev);
        }
    }

    // Check everything first.
    let mut claims = Claims {
        old_events: &old_events,
        old_notes: &old_notes,
        old_tuplets: &old_tuplets,
        events: HashSet::new(),
        notes: HashSet::new(),
        tuplets: HashSet::new(),
        moved: HashMap::new(),
        moved_notes: HashMap::new(),
    };
    for (k, bar) in bars.iter().enumerate() {
        let mi = first + k;
        let Some(items) = bar else {
            if voice == 1 {
                return Err(
                    bar_error(score, mi, "voice 1 cannot be left out of a bar".into())
                        .hint("use an empty list for a bar of rests"),
                );
            }
            continue;
        };
        let mut total = Fraction::ZERO;
        for item in items {
            match item {
                BarItem::Event(e) => {
                    claims.event(score, mi, e)?;
                    total += e.value.length();
                }
                BarItem::Tuplet { tuplet: t } => {
                    claims.tuplet(score, mi, t)?;
                    total += t.unit.length() * Fraction::from_int(i64::from(t.normal));
                }
            }
        }
        let len = shapes[mi].1;
        if !items.is_empty() && total != len {
            return Err(bar_error(
                score,
                mi,
                format!("the bar adds up to {total}, but it is {len} long"),
            )
            .hint(if total < len {
                format!("add {} more", len - total)
            } else {
                format!("remove {}", total - len)
            }));
        }
    }
    let mut claimed_notes = claims.notes;
    let moved = claims.moved;

    // Events moved here leave rests behind. Every moved event is taken out before
    // any rests are regrouped, since regrouping may remove a rest that also moves.
    let mut moved_ids: Vec<EventId> = moved.keys().copied().collect();
    moved_ids.sort();
    let mut left = Vec::new();
    for id in moved_ids {
        left.push(vacate(score, ids, id)?);
    }
    let mut regrouped = HashSet::new();
    for (loc, rest) in left {
        if regrouped.insert((loc.staff, loc.measure, loc.voice)) {
            crate::edit::normalize_around(score, ids, rest)?;
        }
    }

    // Remove the old content.
    for mid in &measure_ids {
        let old: Vec<EventId> = score
            .voice(staff, *mid, voice)
            .map(|v| v.iter().copied().collect())
            .unwrap_or_default();
        for e in old {
            score.drop_event(e);
        }
        score.staff_measure_mut(staff, *mid).voices.remove(&voice);
    }

    // Place the new content.
    let mut created = Vec::new();
    let mut ties = Vec::new();
    for (k, bar) in bars.iter().enumerate() {
        let Some(items) = bar else { continue };
        let mi = first + k;
        let loc = EventLoc {
            staff,
            measure: measure_ids[k],
            voice,
        };
        let mut order = Vector::new();
        let mut build = |score: &mut Score,
                         ids: &mut IdAllocator,
                         spec: &EventSpec,
                         tuplet: Option<TupletId>,
                         created: &mut Vec<AnyId>,
                         ties: &mut Vec<TieRequest>| {
            let id = spec.id.unwrap_or_else(|| {
                let id = ids.event();
                created.push(AnyId::Event(id));
                id
            });
            let old = spec
                .id
                .and_then(|e| old_events.get(&e).or_else(|| moved.get(&e)));
            let mut notes = Vector::new();
            for n in &spec.notes {
                // A kept event's note of the same pitch keeps its ID; so does the only
                // note of a single-note event that stays a single note.
                let reuse = n.id.or_else(|| {
                    let old = old?;
                    old.notes()
                        .find(|o| o.pitch == n.pitch && !claimed_notes.contains(&o.id))
                        .or_else(|| {
                            (spec.notes.len() == 1 && old.note_count() == 1)
                                .then(|| old.notes().next())
                                .flatten()
                                .filter(|o| !claimed_notes.contains(&o.id))
                        })
                        .map(|o| o.id)
                });
                let nid = reuse.unwrap_or_else(|| {
                    let nid = ids.note();
                    created.push(AnyId::Note(nid));
                    nid
                });
                claimed_notes.insert(nid);
                if n.tie || n.tie_to.is_some() {
                    ties.push(TieRequest {
                        event: id,
                        note: nid,
                        pitch: n.pitch,
                        explicit: n.tie_to,
                        measure_index: mi,
                    });
                }
                notes.push_back(Note {
                    id: nid,
                    pitch: n.pitch,
                    tie_to: None,
                });
            }
            let kind = if notes.is_empty() {
                EventKind::Rest
            } else {
                EventKind::Pitched { notes }
            };
            let explicit = matches!(kind, EventKind::Rest) && spec.explicit;
            score.put_event(
                Event {
                    id,
                    value: spec.value,
                    tuplet,
                    kind,
                    explicit,
                },
                loc,
            );
            id
        };
        for item in items {
            match item {
                BarItem::Event(e) => {
                    order.push_back(build(score, ids, e, None, &mut created, &mut ties));
                }
                BarItem::Tuplet { tuplet: t } => {
                    let tid = t.id.unwrap_or_else(|| {
                        let tid = ids.tuplet();
                        created.push(AnyId::Tuplet(tid));
                        tid
                    });
                    let mut members = Vector::new();
                    for e in &t.events {
                        let id = build(score, ids, e, Some(tid), &mut created, &mut ties);
                        members.push_back(id);
                        order.push_back(id);
                    }
                    score.tuplets.insert(
                        tid,
                        Tuplet {
                            id: tid,
                            actual: t.actual,
                            normal: t.normal,
                            unit: t.unit,
                            events: members,
                        },
                    );
                }
            }
        }
        score
            .staff_measure_mut(staff, loc.measure)
            .voices
            .insert(voice, order);
        let kept = slots(score, staff, loc.measure, voice)
            .into_iter()
            .map(|s| (s.start, s.id))
            .collect();
        let (time, len) = shapes[mi];
        rebuild_voice_in(
            score,
            ids,
            loc,
            kept,
            BarShape::with_time(score, mi, time, len),
        )?;
    }

    // Ties: to the same spelling, else the same sounding pitch, in the next event; a
    // note ends at most one tie.
    let mut taken: HashSet<NoteId> = HashSet::new();
    for t in ties {
        let next = score
            .next_in_voice(t.event)
            .and_then(|e| score.events.get(&e));
        let free = |n: &&Note| !taken.contains(&n.id);
        let target = match t.explicit {
            Some(want) => next
                .and_then(|ev| ev.notes().filter(free).find(|n| n.id == want))
                .filter(|n| n.pitch.midi() == t.pitch.midi())
                .map(|n| n.id),
            None => next.and_then(|ev| {
                ev.notes()
                    .filter(free)
                    .find(|n| n.pitch == t.pitch)
                    .or_else(|| {
                        ev.notes()
                            .filter(free)
                            .find(|n| n.pitch.midi() == t.pitch.midi())
                    })
                    .map(|n| n.id)
            }),
        };
        let Some(target) = target else {
            let offset = score.event_offset(t.event).unwrap_or(Fraction::ZERO);
            return Err(CommandError::new(
                ErrorCode::NotFound,
                match t.explicit {
                    Some(want) => format!("the tie from {} cannot go to {want}", t.pitch),
                    None => format!(
                        "the tie from {} has no {} in the next event to go to",
                        t.pitch, t.pitch
                    ),
                },
            )
            .at(t.note)
            .position(describe_position(score, t.measure_index, offset))
            .hint("a tie joins a note to the same pitch in the very next event of the voice"));
        };
        taken.insert(target);
        let mut ev = score.events[&t.event].clone();
        if let EventKind::Pitched { notes } = &mut ev.kind
            && let Some(n) = notes.iter_mut().find(|n| n.id == t.note)
        {
            n.tie_to = Some(target);
        }
        score.update_event(ev);
    }
    Ok(created)
}

/// Takes an event out of its voice to be placed elsewhere, leaving a rest of its
/// length. Returns where the rest is, to be regrouped once every moved event is out.
fn vacate(
    score: &mut Score,
    ids: &mut IdAllocator,
    id: EventId,
) -> Result<(EventLoc, EventId), CommandError> {
    let gone =
        || CommandError::new(ErrorCode::NotFound, format!("the score has no event {id}")).at(id);
    let loc = score.event_loc(id).ok_or_else(gone)?;
    let at = score
        .staff_measure(loc.staff, loc.measure)
        .and_then(|sm| sm.voices.get(&loc.voice))
        .and_then(|v| v.index_of(&id))
        .ok_or_else(gone)?;
    let ev = score.drop_event(id).ok_or_else(gone)?;
    let rest = crate::edit::rest(ids, ev.value);
    let rid = rest.id;
    let sm = score.staff_measure_mut(loc.staff, loc.measure);
    if let Some(voice) = sm.voices.get_mut(&loc.voice) {
        voice.set(at, rid);
    }
    score.put_event(rest, loc);
    Ok((loc, rid))
}
