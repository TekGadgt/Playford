//! Clef changes (DESIGN §3.8).
//!
//! A clef change belongs to a staff, not a voice, and is placed in time: a measure and
//! an offset within it. It must sit where an event starts in some voice of the staff,
//! since that is where it is drawn. After every transaction, [`settle`] restores the
//! rules (commands in between may leave a change anywhere in its bar):
//! - a change whose offset no longer starts an event (the note it stood before was
//!   lengthened, deleted or moved) moves forward to the next event start in the bar,
//!   or to the start of the next bar, or is dropped at the end of the score; a change
//!   already at the place it moves to wins;
//! - a change at the very start of the score becomes the staff's own clef;
//! - a change to the clef already in force is dropped.

use std::collections::BTreeSet;

use crate::command::{ClefChangeSpec, MeasureRef, Position, StaffRef};
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::resolve;
use crate::values::Clef;

/// Offsets where an event starts in some voice of a staff in a measure.
pub(crate) fn event_starts(
    score: &Score,
    staff: StaffId,
    measure: MeasureId,
) -> BTreeSet<Fraction> {
    let mut out = BTreeSet::new();
    if let Some(sm) = score.staff_measure(staff, measure) {
        for events in sm.voices.values() {
            let mut pos = Fraction::ZERO;
            for e in events {
                out.insert(pos);
                pos += score.event_duration(&score.events[e]);
            }
        }
    }
    out
}

/// Where a clef command points: a staff, a measure and an offset that starts an event.
fn clef_point(score: &Score, at: &Position) -> Result<resolve::Resolved, CommandError> {
    let r = resolve::position(score, at)?;
    if !event_starts(score, r.staff, r.measure).contains(&r.offset) {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!(
                "no note or rest starts at {} on this staff",
                resolve::describe_position(score, r.measure_index, r.offset)
            ),
        )
        .at(r.measure)
        .hint("a clef change goes just before a note or rest; choose a beat where one starts"));
    }
    Ok(r)
}

/// `set_clef`: at the start of the score, changes the staff's own clef; elsewhere adds
/// or replaces a change.
pub(crate) fn set_clef(score: &mut Score, at: &Position, clef: Clef) -> Result<(), CommandError> {
    let r = clef_point(score, at)?;
    if r.measure_index == 0 && r.offset.is_zero() {
        score.staves.get_mut(&r.staff).expect("staff exists").clef = clef;
    } else {
        score.put_clef_change(r.staff, r.measure, r.offset, Some(clef));
    }
    Ok(())
}

/// `remove_clef`: removes the change at a point.
pub(crate) fn remove_clef(score: &mut Score, at: &Position) -> Result<(), CommandError> {
    let r = resolve::position(score, at)?;
    if r.measure_index == 0 && r.offset.is_zero() {
        return Err(CommandError::invalid(
            "the staff's opening clef can be changed with set_clef but not removed",
        ));
    }
    let here = resolve::describe_position(score, r.measure_index, r.offset);
    if !score
        .clef_changes(r.staff, r.measure)
        .any(|(o, _)| o == r.offset)
    {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!("there is no clef change at {here}"),
        )
        .at(r.measure));
    }
    score.put_clef_change(r.staff, r.measure, r.offset, None);
    Ok(())
}

/// `replace_clefs`: see the command's docs.
pub(crate) fn replace_clefs(
    score: &mut Score,
    staff: &StaffRef,
    from: &MeasureRef,
    count: u32,
    changes: &[ClefChangeSpec],
) -> Result<(), CommandError> {
    let staff = resolve::staff(score, staff)?;
    let (start, _) = resolve::measure(score, from)?;
    let end = start + count as usize;
    if end > score.measure_count() {
        return Err(CommandError::invalid(format!(
            "the score has no {count} measures from bar {}",
            score.measure_number(start)
        )));
    }
    let mut placed = Vec::new();
    for c in changes {
        let (index, mid) = resolve::measure(score, &c.measure)?;
        if !(start..end).contains(&index) {
            return Err(CommandError::invalid(format!(
                "bar {} is outside the measures being replaced",
                score.measure_number(index)
            )));
        }
        let offset = resolve::beat_offset(score, index, c.beat.as_deref())?;
        if !event_starts(score, staff, mid).contains(&offset) {
            return Err(CommandError::new(
                ErrorCode::NotFound,
                format!(
                    "no note or rest starts at {} on this staff",
                    resolve::describe_position(score, index, offset)
                ),
            )
            .at(mid)
            .hint("a clef change goes just before a note or rest"));
        }
        placed.push((index, mid, offset, c.clef));
    }
    for i in start..end {
        let mid = score.measures[i];
        let here: Vec<Fraction> = score.clef_changes(staff, mid).map(|(o, _)| o).collect();
        for o in here {
            score.put_clef_change(staff, mid, o, None);
        }
    }
    for (index, mid, offset, clef) in placed {
        if index == 0 && offset.is_zero() {
            score.staves.get_mut(&staff).expect("staff exists").clef = clef;
        } else {
            score.put_clef_change(staff, mid, offset, Some(clef));
        }
    }
    Ok(())
}

/// Restores the rules in the module docs. Cheap when there are no clef changes.
pub(crate) fn settle(score: &mut Score) {
    if score.clef_changes.is_empty() {
        return;
    }
    let staves: Vec<StaffId> = score.clef_changes.keys().copied().collect();
    for staff in staves {
        settle_staff(score, staff);
    }
}

fn settle_staff(score: &mut Score, staff: StaffId) {
    let Some(per) = score.clef_changes.remove(&staff) else {
        return;
    };
    if !score.staves.contains_key(&staff) {
        return;
    }
    // Changes in time order; those in measures that no longer exist are gone.
    let mut changes: Vec<(usize, Fraction, Clef)> = per
        .iter()
        .filter_map(|(mid, m)| {
            let i = score.measure_index(*mid)?;
            Some(m.iter().map(move |(o, c)| (i, *o, *c)).collect::<Vec<_>>())
        })
        .flatten()
        .collect();
    changes.sort_by_key(|(i, o, _)| (*i, *o));

    // Move each to an event start. A later change already at the new place wins, so
    // walk backwards and keep the first claim on each place.
    let count = score.measure_count();
    let mut placed: Vec<(usize, Fraction, Clef)> = Vec::new();
    let mut taken = BTreeSet::new();
    for (i, o, c) in changes.into_iter().rev() {
        let mid = score.measures[i];
        let target = match event_starts(score, staff, mid).range(o..).next() {
            Some(start) => Some((i, *start)),
            None => (i + 1 < count).then_some((i + 1, Fraction::ZERO)),
        };
        if let Some(t) = target
            && taken.insert(t)
        {
            placed.push((t.0, t.1, c));
        }
    }
    placed.reverse();

    // Fold a change at the very start into the staff's clef, and drop changes to the
    // clef already in force.
    let mut current = score.staves[&staff].clef;
    for (i, o, c) in placed {
        if i == 0 && o.is_zero() {
            score.staves.get_mut(&staff).expect("staff exists").clef = c;
            current = c;
            continue;
        }
        if c != current {
            score.put_clef_change(staff, score.measures[i], o, Some(c));
            current = c;
        }
    }
}

/// Before measures `start..end` are removed: the clef in force at the end of the range
/// carries over to the start of the bar after it, so the music after keeps its clef.
pub(crate) fn carry_over_removed(score: &mut Score, start: usize, end: usize) {
    let Some(next) = score.measure_id_at(end) else {
        return;
    };
    let staves: Vec<StaffId> = score.clef_changes.keys().copied().collect();
    for staff in staves {
        let in_range = (start..end).any(|i| {
            score
                .clef_changes(staff, score.measures[i])
                .next()
                .is_some()
        });
        let has_own = score.clef_changes(staff, next).any(|(o, _)| o.is_zero());
        if in_range && !has_own {
            let clef = score.clef_at(staff, end - 1, score.measure_length(end - 1));
            score.put_clef_change(staff, next, Fraction::ZERO, Some(clef));
        }
        for i in start..end {
            let mid = score.measures[i];
            if let Some(per) = score.clef_changes.get_mut(&staff) {
                per.remove(&mid);
                if per.is_empty() {
                    score.clef_changes.remove(&staff);
                }
            }
        }
    }
}

/// Removes the clef changes in a run of measures, returning them with their times from
/// the start of the run, for [`place_in_run`] after rebarring.
pub(crate) fn take_from_run(
    score: &mut Score,
    measures: &[MeasureId],
    lens: &[Fraction],
) -> Vec<(StaffId, Fraction, Clef)> {
    let mut out = Vec::new();
    let staves: Vec<StaffId> = score.clef_changes.keys().copied().collect();
    for staff in staves {
        let mut base = Fraction::ZERO;
        for (mid, len) in measures.iter().zip(lens) {
            let here: Vec<(Fraction, Clef)> = score.clef_changes(staff, *mid).collect();
            for (o, c) in here {
                out.push((staff, base + o, c));
                score.put_clef_change(staff, *mid, o, None);
            }
            base += *len;
        }
    }
    out
}

/// Puts clef changes taken by [`take_from_run`] back at their times in the re-barred
/// run of `measures`, each `len` long. [`settle`] then moves any that no longer fall
/// on an event start.
pub(crate) fn place_in_run(
    score: &mut Score,
    changes: Vec<(StaffId, Fraction, Clef)>,
    measures: &[MeasureId],
    len: Fraction,
) {
    for (staff, t, c) in changes {
        let k = (t / len).floor();
        let (k, o) = (k as usize, t - len * Fraction::from_int(k));
        match measures.get(k) {
            Some(mid) => score.put_clef_change(staff, *mid, o, Some(c)),
            None => {
                if let Some(last) = measures.last() {
                    // Past the run (it cannot be, as the run holds all its music, but
                    // keep it rather than lose it): the end of the last bar settles
                    // onto the next bar.
                    score.put_clef_change(staff, *last, len, Some(c));
                }
            }
        }
    }
}
