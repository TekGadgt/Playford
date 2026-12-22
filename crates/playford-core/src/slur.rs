//! Slurs (DESIGN §3.7).
//!
//! A slur has two ends, each an event, optionally narrowed to one of its notes. Both
//! ends are notes or chords of one part, the start strictly before the end; they may be
//! in different voices or on different staves. After every transaction, [`settle`]
//! restores the rules:
//! - an end narrowed to a note that is gone, or narrowed on an event with one note, is
//!   widened to its event;
//! - an end whose event is gone or became a rest moves to the nearest note or chord
//!   inside the slur in the same staff and voice, found from where the end was before
//!   the transaction;
//! - a slur left with its start not before its end (fewer than two events) is removed;
//! - a slur left with the same ends as another is removed (the lower ID stays).
//!
//! No two slurs have the same ends.

use std::collections::HashSet;

use crate::command::{EventRef, SlurRegion, SlurSpec};
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::pitch::SpelledPitch;
use crate::resolve;

/// Resolves one end. A note reference narrows the end to that note, as does a pitch.
fn end(score: &Score, r: &EventRef, pitch: Option<SpelledPitch>) -> Result<SlurEnd, CommandError> {
    let event = resolve::event(score, r)?;
    let ev = &score.events[&event];
    if ev.is_rest() {
        return Err(CommandError::invalid(format!(
            "{event} is a rest; a slur goes from a note or chord to a note or chord"
        ))
        .at(event));
    }
    let note = match (r, pitch) {
        (_, Some(p)) => Some(
            ev.notes()
                .find(|n| n.pitch == p)
                .ok_or_else(|| {
                    CommandError::new(ErrorCode::NotFound, format!("{event} has no {p}")).at(event)
                })?
                .id,
        ),
        (EventRef::Note { note }, None) => Some(*note),
        _ => None,
    };
    Ok(SlurEnd {
        event,
        note: note.filter(|_| ev.note_count() > 1),
    })
}

/// Checks that two ends make a slur: one part, the start strictly first.
fn check(score: &Score, start: SlurEnd, end: SlurEnd) -> Result<(), CommandError> {
    let part = |e: SlurEnd| {
        score
            .event_loc(e.event)
            .and_then(|l| score.staff(l.staff))
            .map(|s| s.part)
    };
    if part(start) != part(end) {
        return Err(
            CommandError::invalid("a slur's ends must be in the same part")
                .at(start.event)
                .at(end.event),
        );
    }
    if score.event_time(start.event) >= score.event_time(end.event) {
        return Err(
            CommandError::invalid("a slur's start must come before its end")
                .at(start.event)
                .at(end.event)
                .hint("a slur covers at least two notes or chords, from earlier to later"),
        );
    }
    Ok(())
}

/// `add_slur`. Returns the new slur's ID.
pub(crate) fn add_slur(
    score: &mut Score,
    ids: &mut IdAllocator,
    from: &EventRef,
    from_pitch: Option<SpelledPitch>,
    to: &EventRef,
    to_pitch: Option<SpelledPitch>,
) -> Result<Vec<AnyId>, CommandError> {
    let start = end(score, from, from_pitch)?;
    let finish = end(score, to, to_pitch)?;
    check(score, start, finish)?;
    if let Some(other) = score
        .slurs
        .values()
        .find(|s| s.start == start && s.end == finish)
    {
        return Err(
            CommandError::invalid(format!("slur {} already joins these notes", other.id))
                .at(start.event)
                .at(finish.event),
        );
    }
    let id = ids.slur();
    score.slurs.insert(
        id,
        Slur {
            id,
            start,
            end: finish,
        },
    );
    Ok(vec![AnyId::Slur(id)])
}

/// `remove_slur`.
pub(crate) fn remove_slur(score: &mut Score, id: SlurId) -> Result<(), CommandError> {
    score
        .slurs
        .remove(&id)
        .map(|_| ())
        .ok_or_else(|| CommandError::new(ErrorCode::NotFound, format!("there is no slur {id}")))
}

/// `replace_slurs`: every slur with an end in the regions is removed, then the given
/// slurs are added. A slur given with an ID keeps it; an end it leaves out keeps where
/// it was, which must be outside the regions (an end inside them must be stated). An
/// end whose event no longer exists counts as inside the regions: this command follows
/// `replace_bars`, which may have replaced it.
pub(crate) fn replace_slurs(
    score: &mut Score,
    ids: &mut IdAllocator,
    regions: &[SlurRegion],
    specs: &[SlurSpec],
) -> Result<Vec<AnyId>, CommandError> {
    let mut slots: HashSet<(StaffId, u8, MeasureId)> = HashSet::new();
    for r in regions {
        let staff = resolve::staff(score, &r.staff)?;
        let voice = resolve::check_voice(r.voice.unwrap_or(1))?;
        let (start, _) = resolve::measure(score, &r.from)?;
        let end = start + r.count as usize;
        if end > score.measure_count() {
            return Err(CommandError::invalid(format!(
                "the score has no {} measures from bar {}",
                r.count,
                score.measure_number(start)
            )));
        }
        for i in start..end {
            slots.insert((staff, voice, score.measures[i]));
        }
    }
    // An end whose event is gone counts as inside: its bars were just replaced.
    let inside = |score: &Score, e: SlurEnd| {
        score
            .event_loc(e.event)
            .is_none_or(|l| slots.contains(&(l.staff, l.voice, l.measure)))
    };

    // Resolve everything before changing anything.
    let mut resolved = Vec::new();
    let mut seen = HashSet::new();
    for s in specs {
        let start = s
            .from
            .as_ref()
            .map(|r| end(score, r, s.from_pitch))
            .transpose()?;
        let finish =
            s.to.as_ref()
                .map(|r| end(score, r, s.to_pitch))
                .transpose()?;
        if let Some(id) = s.id {
            if !seen.insert(id) {
                return Err(CommandError::invalid(format!("slur {id} is given twice")));
            }
            let old = score.slurs.get(&id).copied().ok_or_else(|| {
                CommandError::new(ErrorCode::NotFound, format!("there is no slur {id}"))
                    .hint("the score may have changed; ask for the bars again")
            })?;
            for (given, kept, which) in [(start, old.start, "start"), (finish, old.end, "end")] {
                if given.is_none() && inside(score, kept) {
                    return Err(CommandError::invalid(format!(
                        "slur {id} has its {which} in the bars being replaced, but it is not given"
                    ))
                    .at(kept.event)
                    .hint("mark both ends of the slur, or neither to remove it"));
                }
            }
            resolved.push((
                Some(id),
                start.unwrap_or(old.start),
                finish.unwrap_or(old.end),
            ));
        } else {
            match (start, finish) {
                (Some(a), Some(b)) => resolved.push((None, a, b)),
                _ => {
                    return Err(CommandError::invalid(
                        "a new slur needs both its start and its end",
                    ));
                }
            }
        }
    }
    for (_, a, b) in &resolved {
        check(score, *a, *b)?;
    }

    let touched: Vec<SlurId> = score
        .slurs
        .values()
        .filter(|s| inside(score, s.start) || inside(score, s.end))
        .map(|s| s.id)
        .collect();
    // Slurs given by ID are replaced too, wherever they were.
    let given = resolved.iter().filter_map(|(id, _, _)| *id);
    for id in touched.into_iter().chain(given) {
        score.slurs.remove(&id);
    }
    let mut ends: HashSet<(SlurEnd, SlurEnd)> =
        score.slurs.values().map(|s| (s.start, s.end)).collect();
    for (_, a, b) in &resolved {
        if !ends.insert((*a, *b)) {
            return Err(CommandError::invalid("two slurs join the same notes")
                .at(a.event)
                .at(b.event));
        }
    }
    let mut created = Vec::new();
    for (id, start, finish) in resolved {
        let id = id.unwrap_or_else(|| {
            let id = ids.slur();
            created.push(AnyId::Slur(id));
            id
        });
        score.slurs.insert(
            id,
            Slur {
                id,
                start,
                end: finish,
            },
        );
    }
    Ok(created)
}

/// After an event was split into tied pieces (rebarring, or a long note continued into
/// the next bars), a slur ending on it ends on the last piece. The first piece keeps
/// the event's ID, so slurs starting on it need nothing.
pub(crate) fn end_on_last_piece(score: &mut Score, original: &Event, last: &Event) {
    if original.id == last.id {
        return;
    }
    for (_, s) in score.slurs.iter_mut() {
        if s.end.event == original.id {
            let index = s
                .end
                .note
                .and_then(|n| original.notes().position(|m| m.id == n));
            s.end = SlurEnd {
                event: last.id,
                note: index.and_then(|i| last.notes().nth(i)).map(|n| n.id),
            };
        }
    }
}

/// Restores the rules in the module docs. `base` is the score before the transaction,
/// where ends that lost their event are looked up.
pub(crate) fn settle(score: &mut Score, base: &Score) {
    if score.slurs.is_empty() {
        return;
    }
    let mut ids: Vec<SlurId> = score.slurs.keys().copied().collect();
    ids.sort();
    let mut kept: HashSet<(SlurEnd, SlurEnd)> = HashSet::new();
    for id in ids {
        let s = score.slurs[&id];
        let start = repair(score, base, s.start, true);
        let finish = repair(score, base, s.end, false);
        match (start, finish) {
            (Some(a), Some(b)) if check(score, a, b).is_ok() && kept.insert((a, b)) => {
                score.slurs.insert(
                    id,
                    Slur {
                        id,
                        start: a,
                        end: b,
                    },
                );
            }
            _ => {
                score.slurs.remove(&id);
            }
        }
    }
}

/// An end as it should be now, or `None` if nothing is left for it.
fn repair(score: &Score, base: &Score, e: SlurEnd, is_start: bool) -> Option<SlurEnd> {
    if let Some(ev) = score.event(e.event)
        && !ev.is_rest()
    {
        let note = e
            .note
            .filter(|n| ev.notes().any(|m| m.id == *n) && ev.note_count() > 1);
        return Some(SlurEnd {
            event: e.event,
            note,
        });
    }
    // The event is gone or became a rest: find the nearest note or chord inward, in the
    // same staff and voice, from where the end was.
    let loc = base.event_loc(e.event)?;
    let index = score.measure_index(loc.measure)?;
    let offset = base.event_offset(e.event)?;
    let pitched_in = |i: usize| -> Vec<(Fraction, EventId)> {
        let mut out = Vec::new();
        let mut pos = Fraction::ZERO;
        for id in score
            .voice(loc.staff, score.measures[i], loc.voice)
            .into_iter()
            .flatten()
        {
            let ev = &score.events[id];
            if !ev.is_rest() {
                out.push((pos, *id));
            }
            pos += score.event_duration(ev);
        }
        out
    };
    let found = if is_start {
        (index..score.measure_count()).find_map(|i| {
            pitched_in(i)
                .into_iter()
                .find(|(o, _)| i > index || *o >= offset)
        })
    } else {
        (0..=index).rev().find_map(|i| {
            pitched_in(i)
                .into_iter()
                .rev()
                .find(|(o, _)| i < index || *o <= offset)
        })
    };
    found.map(|(_, event)| SlurEnd { event, note: None })
}
