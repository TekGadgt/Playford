//! Voice editing primitives shared by the commands.
//!
//! The rule from DESIGN §3.5: empty space in a bar is rests. Every primitive here
//! finishes by rebuilding a voice and filling its gaps with rests, so voices always
//! add up to the bar length.
//!
//! Commands run on a scratch copy of the score inside a transaction, so a primitive
//! may fail part way through: the copy is thrown away and the real score is untouched.

use imbl::Vector;

use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::resolve::{Resolved, describe_position};
use crate::values::*;

/// An event's place in a voice.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slot {
    pub start: Fraction,
    pub end: Fraction,
    pub id: EventId,
}

/// The events of a voice with their start and end offsets. Empty if the voice is absent.
pub(crate) fn slots(score: &Score, staff: StaffId, measure: MeasureId, voice: u8) -> Vec<Slot> {
    let mut pos = Fraction::ZERO;
    let mut out = Vec::new();
    if let Some(v) = score.voice(staff, measure, voice) {
        for id in v {
            let d = score.event_duration(&score.events[id]);
            out.push(Slot {
                start: pos,
                end: pos + d,
                id: *id,
            });
            pos += d;
        }
    }
    out
}

pub(crate) fn rest(ids: &mut IdAllocator, value: NoteValue) -> Event {
    Event {
        id: ids.event(),
        value,
        tuplet: None,
        kind: EventKind::Rest,
    }
}

/// Rest values that fill `[start, start + len)` of a bar of length `bar`, written so
/// each rest starts on a multiple of its own length.
pub(crate) fn rest_values(
    start: Fraction,
    len: Fraction,
    bar: Fraction,
) -> Result<Vec<NoteValue>, CommandError> {
    if start.is_zero()
        && len == bar
        && let Some(v) = NoteValue::from_length(len)
    {
        return Ok(vec![v]);
    }
    let mut out = Vec::new();
    let mut p = start;
    let end = start + len;
    while p < end {
        let r = end - p;
        let v = BaseValue::ALL
            .iter()
            .find(|b| b.length() <= r && p.is_multiple_of(b.length()))
            .map(|b| NoteValue::plain(*b))
            .or_else(|| NoteValue::from_length(r))
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::Unsupported,
                    format!("cannot fill a gap of {r} with rests at offset {p}"),
                )
            })?;
        out.push(v);
        p += v.length();
    }
    Ok(out)
}

/// Sets a voice to the given events (by start offset), filling every gap with new
/// rests. The events must already have records; rests are created here.
pub(crate) fn rebuild_voice(
    score: &mut Score,
    ids: &mut IdAllocator,
    staff: StaffId,
    measure: MeasureId,
    voice: u8,
    mut kept: Vec<(Fraction, EventId)>,
    bar: Fraction,
) -> Result<(), CommandError> {
    kept.sort_by_key(|(start, _)| *start);
    let loc = EventLoc {
        staff,
        measure,
        voice,
    };
    let mut order = Vector::new();
    let mut pos = Fraction::ZERO;
    let mut fill =
        |score: &mut Score, order: &mut Vector<EventId>, from: Fraction, to: Fraction| {
            for v in rest_values(from, to - from, bar)? {
                let r = rest(ids, v);
                order.push_back(r.id);
                score.put_event(r, loc);
            }
            Ok::<(), CommandError>(())
        };
    for (start, id) in kept {
        if start < pos {
            return Err(CommandError::new(
                ErrorCode::Internal,
                format!("events overlap in staff {staff}, measure {measure}, voice {voice}"),
            ));
        }
        if start > pos {
            fill(score, &mut order, pos, start)?;
        }
        order.push_back(id);
        let ev = score.events[&id].clone();
        pos = start + score.event_duration(&ev);
        score.put_event(ev, loc);
    }
    if pos < bar {
        fill(score, &mut order, pos, bar)?;
    }
    score
        .staff_measure_mut(staff, measure)
        .voices
        .insert(voice, order);
    Ok(())
}

/// Fills one staff in one measure with a single voice of rests.
pub(crate) fn fill_with_rests(
    score: &mut Score,
    ids: &mut IdAllocator,
    staff: StaffId,
    measure: MeasureId,
    bar: Fraction,
) -> Result<(), CommandError> {
    score.clear_staff_measure(staff, measure);
    rebuild_voice(score, ids, staff, measure, 1, Vec::new(), bar)
}

/// Places `event` at `at`, replacing rests in its span. If the event already exists in
/// this voice (a duration change), it is moved rather than duplicated. Pitched events in
/// the way cause an error unless `overwrite` is set; with `overwrite`, an event that
/// starts before `at` is shortened and the rest are replaced.
pub(crate) fn place(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &Resolved,
    event: Event,
    overwrite: bool,
) -> Result<(), CommandError> {
    let bar = score.measure_length(at.measure_index);
    let len = event.value.length();
    let end = at.offset + len;
    let here = describe_position(score, at.measure_index, at.offset);
    if end > bar {
        let left = bar - at.offset;
        return Err(CommandError::new(
            ErrorCode::CrossesBarline,
            format!(
                "a {} needs {len} but bar {} has only {left} left from beat {}",
                event.value.describe(),
                score.measure_number(at.measure_index),
                crate::resolve::format_beat(score, at.measure_index, at.offset),
            ),
        )
        .at(at.measure)
        .position(here)
        .hint(match NoteValue::from_length(left) {
            Some(v) => format!(
                "use a {} or shorter, or split the note and tie it across the bar line",
                v.describe()
            ),
            None => {
                "use a shorter value, or split the note and tie it across the bar line".to_string()
            }
        }));
    }

    let mut kept = Vec::new();
    let mut to_drop = Vec::new();
    let mut shortened = Vec::new();
    for slot in slots(score, at.staff, at.measure, at.voice) {
        if slot.id == event.id {
            continue;
        }
        if slot.end <= at.offset || slot.start >= end {
            kept.push((slot.start, slot.id));
            continue;
        }
        let other = &score.events[&slot.id];
        if other.tuplet.is_some() {
            return Err(CommandError::new(
                ErrorCode::Unsupported,
                "editing inside tuplets is not supported yet",
            )
            .at(slot.id)
            .position(here));
        }
        if other.is_rest() {
            to_drop.push(slot.id);
            continue;
        }
        let other_pos = describe_position(score, at.measure_index, slot.start);
        if !overwrite {
            return Err(CommandError::new(
                ErrorCode::Occupied,
                format!("a note at {other_pos} is in the way"),
            )
            .at(slot.id)
            .position(other_pos)
            .hint("use a shorter value, remove that note first, or set overwrite to replace it"));
        }
        if slot.start < at.offset {
            let head = at.offset - slot.start;
            let value = NoteValue::from_length(head).ok_or_else(|| {
                CommandError::new(
                    ErrorCode::Unsupported,
                    format!("the note at {other_pos} would have to be cut to {head}, which is not a single note value"),
                )
                .at(slot.id)
                .hint("start the new note where the old one can be cut to a plain or dotted value")
            })?;
            let mut cut = other.clone();
            cut.value = value;
            shortened.push(cut);
            kept.push((slot.start, slot.id));
        } else {
            to_drop.push(slot.id);
        }
    }

    for id in to_drop {
        score.drop_event(id);
    }
    for ev in shortened {
        score.update_event(ev);
    }
    let loc = EventLoc {
        staff: at.staff,
        measure: at.measure,
        voice: at.voice,
    };
    kept.push((at.offset, event.id));
    score.put_event(event, loc);
    rebuild_voice(score, ids, at.staff, at.measure, at.voice, kept, bar)
}

/// Brings every voice of a measure to `new_len` after its length changed. Material
/// past the new end must be rests; it is dropped. Voices that become shorter or
/// longer are refilled with rests.
pub(crate) fn resize_measure(
    score: &mut Score,
    ids: &mut IdAllocator,
    measure_index: usize,
    new_len: Fraction,
) -> Result<(), CommandError> {
    let measure = score.measure_id_at(measure_index).expect("measure exists");
    let staves: Vec<StaffId> = score.staves().map(|s| s.id).collect();
    for staff in staves {
        let voices: Vec<u8> = score
            .staff_measure(staff, measure)
            .map(|sm| sm.voices.keys().copied().collect())
            .unwrap_or_default();
        for v in voices {
            let mut kept = Vec::new();
            for slot in slots(score, staff, measure, v) {
                if slot.end <= new_len {
                    kept.push((slot.start, slot.id));
                    continue;
                }
                let ev = &score.events[&slot.id];
                if !ev.is_rest() || ev.tuplet.is_some() {
                    let pos = describe_position(score, measure_index, slot.start);
                    return Err(CommandError::new(
                        ErrorCode::Occupied,
                        format!("the measure would cut off a note at {pos}"),
                    )
                    .at(slot.id)
                    .position(pos)
                    .hint("remove or shorten the notes at the end of the bar first"));
                }
                score.drop_event(slot.id);
            }
            rebuild_voice(score, ids, staff, measure, v, kept, new_len)?;
        }
    }
    Ok(())
}

/// Removes ties that no longer connect a note to an equal pitch in the next event of
/// its voice. Run after every command, since edits can separate tied notes.
pub(crate) fn prune_ties(score: &mut Score) {
    let mut broken: Vec<(EventId, NoteId)> = Vec::new();
    for ev in score.events.values() {
        for n in ev.notes() {
            let Some(target) = n.tie_to else { continue };
            let next = score.next_in_voice(ev.id);
            let ok = next.is_some()
                && score.note_event(target) == next
                && score
                    .note(target)
                    .is_some_and(|t| t.pitch.midi() == n.pitch.midi());
            if !ok {
                broken.push((ev.id, n.id));
            }
        }
    }
    for (e, n) in broken {
        let mut ev = score.events[&e].clone();
        if let EventKind::Pitched { notes } = &mut ev.kind {
            for note in notes.iter_mut() {
                if note.id == n {
                    note.tie_to = None;
                }
            }
        }
        score.update_event(ev);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(n: i64, d: i64) -> Fraction {
        Fraction::new(n, d)
    }

    #[test]
    fn whole_bar_rest_uses_one_value_when_it_can() {
        let v = rest_values(Fraction::ZERO, f(3, 4), f(3, 4)).unwrap();
        assert_eq!(v, vec![NoteValue::new(BaseValue::Half, 1)]);
    }

    #[test]
    fn partial_rests_align_to_their_own_length() {
        // From beat 1.5 to the end of a 4/4 bar: eighth, quarter, half.
        let v = rest_values(f(1, 8), f(7, 8), Fraction::ONE).unwrap();
        let bases: Vec<_> = v.iter().map(|v| v.base).collect();
        assert_eq!(
            bases,
            vec![BaseValue::Eighth, BaseValue::Quarter, BaseValue::Half]
        );
        let total: Fraction = v.iter().map(|v| v.length()).sum();
        assert_eq!(total, f(7, 8));
    }
}
