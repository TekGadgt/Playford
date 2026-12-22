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
use crate::resolve::{Resolved, describe_position, format_beat};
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
        explicit: false,
    }
}

/// Filler rests for `[from, to)` in a measure of length `len`, grouped by the meter:
///
/// - an empty measure gets one rest if a single value fits it exactly;
/// - otherwise rests do not cross a beat, except that a rest may fill half the bar in
///   meters with an even number of beats, four or more (4/4, 12/8);
/// - a whole beat gets one rest (a dotted rest in compound meters);
/// - within a beat, each rest starts on a multiple of its own length from the beat.
///
/// `phase` shifts metric positions: a pickup bar is counted from the end of a full bar.
pub(crate) fn metric_rests(
    time: TimeSignature,
    len: Fraction,
    phase: Fraction,
    from: Fraction,
    to: Fraction,
) -> Result<Vec<NoteValue>, CommandError> {
    if from.is_zero()
        && to == len
        && let Some(v) = NoteValue::from_length(len)
    {
        return Ok(vec![v]);
    }
    let beat = time.beat_length();
    let beats = time.bar_length() / beat;
    let half_bar = (beats.is_integer() && beats.numer() >= 4 && beats.numer() % 2 == 0)
        .then(|| time.bar_length() / Fraction::from_int(2));
    let mut out = Vec::new();
    let mut p = from;
    while p < to {
        let m = p + phase;
        let beat_start = beat * Fraction::from_int((m / beat).floor());
        let rel = m - beat_start;
        if rel.is_zero() {
            if let Some(g) = half_bar
                && m.is_multiple_of(g)
                && p + g <= to
                && let Some(v) = NoteValue::from_length(g)
            {
                out.push(v);
                p += g;
                continue;
            }
            if p + beat <= to
                && let Some(v) = NoteValue::from_length(beat)
            {
                out.push(v);
                p += beat;
                continue;
            }
        }
        // Part of a beat: fill to the end of the beat (or the gap) with aligned rests.
        let seg_end = (beat_start + beat - phase).min(to);
        if seg_end <= p {
            return Err(CommandError::new(
                ErrorCode::Internal,
                format!("rest grouping made no progress at offset {p}"),
            ));
        }
        while p < seg_end {
            let r = seg_end - p;
            let rel = p + phase - beat_start;
            let v = BaseValue::ALL
                .iter()
                .find(|b| b.length() <= r && rel.is_multiple_of(b.length()))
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
    }
    Ok(out)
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

/// Sets a voice to the given events (by start offset), then remakes its filler rests:
/// filler rests passed in `kept` are dropped and every gap is filled with rests grouped
/// by the meter (see [`metric_rests`]). A filler rest that comes out with the same start
/// and value keeps its ID. Explicit rests, notes and tuplet members stay as they are.
/// The events in `kept` must already have records.
pub(crate) fn rebuild_voice(
    score: &mut Score,
    ids: &mut IdAllocator,
    staff: StaffId,
    measure: MeasureId,
    voice: u8,
    kept: Vec<(Fraction, EventId)>,
    bar: Fraction,
) -> Result<(), CommandError> {
    let index = score.measure_index(measure).expect("measure exists");
    let shape = BarShape::of(score, index, bar);
    let loc = EventLoc {
        staff,
        measure,
        voice,
    };
    rebuild_voice_in(score, ids, loc, kept, shape)
}

/// What rest grouping needs to know about one bar. Computing it walks back through
/// the measures, so callers that rebuild many bars compute it once per bar.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BarShape {
    pub time: TimeSignature,
    /// The bar's length.
    pub len: Fraction,
    /// How far into a full bar the bar starts (non-zero only for a pickup).
    pub phase: Fraction,
}

impl BarShape {
    pub(crate) fn of(score: &Score, index: usize, len: Fraction) -> Self {
        let time = score.time_signature_at(index);
        Self::with_time(score, index, time, len)
    }

    pub(crate) fn with_time(
        score: &Score,
        index: usize,
        time: TimeSignature,
        len: Fraction,
    ) -> Self {
        let phase = match score.measure_data[&score.measures[index]].kind {
            MeasureKind::Pickup { length } => time.bar_length() - length,
            _ => Fraction::ZERO,
        };
        BarShape { time, len, phase }
    }
}

/// [`rebuild_voice`] with the bar's shape already known.
pub(crate) fn rebuild_voice_in(
    score: &mut Score,
    ids: &mut IdAllocator,
    loc: EventLoc,
    kept: Vec<(Fraction, EventId)>,
    shape: BarShape,
) -> Result<(), CommandError> {
    let EventLoc {
        staff,
        measure,
        voice,
    } = loc;
    let BarShape {
        time,
        len: bar,
        phase,
    } = shape;
    let (old_fillers, mut fixed): (Vec<_>, Vec<_>) = kept.into_iter().partition(|(_, id)| {
        let ev = &score.events[id];
        ev.is_rest() && !ev.explicit && ev.tuplet.is_none()
    });
    fixed.sort_by_key(|(start, _)| *start);
    let mut order = Vector::new();
    let mut reused = Vec::new();
    let mut pos = Fraction::ZERO;
    let mut gaps = Vec::new();
    for (start, id) in &fixed {
        if *start < pos {
            return Err(CommandError::new(
                ErrorCode::Internal,
                format!("events overlap in staff {staff}, measure {measure}, voice {voice}"),
            ));
        }
        if *start > pos {
            gaps.push((pos, *start));
        }
        pos = *start + score.event_duration(&score.events[id]);
    }
    if pos < bar {
        gaps.push((pos, bar));
    }

    // Walk events and gaps in order, filling gaps with grouped rests.
    let mut fixed_iter = fixed.into_iter().peekable();
    let mut gap_iter = gaps.into_iter().peekable();
    loop {
        let next_fixed = fixed_iter.peek().map(|(s, _)| *s);
        let next_gap = gap_iter.peek().map(|(s, _)| *s);
        match (next_fixed, next_gap) {
            (None, None) => break,
            (Some(f), g) if g.is_none_or(|g| f < g) => {
                let (_, id) = fixed_iter.next().expect("peeked");
                order.push_back(id);
                let ev = score.events[&id].clone();
                score.put_event(ev, loc);
            }
            _ => {
                let (from, to) = gap_iter.next().expect("peeked");
                let mut p = from;
                for v in metric_rests(time, bar, phase, from, to)? {
                    let same = old_fillers
                        .iter()
                        .find(|(s, id)| *s == p && score.events[id].value == v)
                        .map(|(_, id)| *id);
                    match same {
                        Some(id) => {
                            reused.push(id);
                            order.push_back(id);
                        }
                        None => {
                            if score.events.len() >= MAX_EVENTS {
                                return Err(too_many_events());
                            }
                            let r = rest(ids, v);
                            order.push_back(r.id);
                            score.put_event(r, loc);
                        }
                    }
                    p += v.length();
                }
            }
        }
    }
    for (_, id) in old_fillers {
        if !reused.contains(&id) {
            score.drop_event(id);
        }
    }
    score
        .staff_measure_mut(staff, measure)
        .voices
        .insert(voice, order);
    Ok(())
}

pub(crate) fn too_many_events() -> CommandError {
    CommandError::invalid(format!("a score can hold at most {MAX_EVENTS} events"))
        .hint("this score is already very large; remove measures or parts first")
}

/// Regroups the filler rests of the voice holding `event`, unless it is inside a
/// tuplet (rests inside tuplets are left as they are).
pub(crate) fn normalize_around(
    score: &mut Score,
    ids: &mut IdAllocator,
    event: EventId,
) -> Result<(), CommandError> {
    if score.events[&event].tuplet.is_some() {
        return Ok(());
    }
    let loc = score.event_loc(event).expect("event is placed");
    let index = score.measure_index(loc.measure).expect("measure exists");
    let bar = score.measure_length(index);
    let kept = slots(score, loc.staff, loc.measure, loc.voice)
        .into_iter()
        .map(|s| (s.start, s.id))
        .collect();
    rebuild_voice(score, ids, loc.staff, loc.measure, loc.voice, kept, bar)
}

/// Voices whose filler rests are not grouped the way [`rebuild_voice`] would group
/// them. Always empty after a command; used by tests to check that.
#[doc(hidden)]
pub fn unnormalized_voices(score: &Score) -> Vec<(StaffId, MeasureId, u8)> {
    let mut out = Vec::new();
    let shapes = score.measure_shapes();
    for staff in score.staves().map(|s| s.id) {
        for (index, measure) in score.measures.iter().enumerate() {
            let (time, len) = shapes[index];
            let phase = match score.measure_data[measure].kind {
                MeasureKind::Pickup { length } => time.bar_length() - length,
                _ => Fraction::ZERO,
            };
            let Some(sm) = score.staff_measure(staff, *measure) else {
                continue;
            };
            for voice in sm.voices.keys() {
                let all = slots(score, staff, *measure, *voice);
                // Runs of consecutive filler rests and the values they hold.
                let mut runs: Vec<(Fraction, Fraction, Vec<NoteValue>)> = Vec::new();
                let mut open = false;
                for s in &all {
                    let ev = &score.events[&s.id];
                    if ev.is_rest() && !ev.explicit && ev.tuplet.is_none() {
                        if !open {
                            runs.push((s.start, s.start, Vec::new()));
                            open = true;
                        }
                        let run = runs.last_mut().expect("open run");
                        run.1 = s.end;
                        run.2.push(ev.value);
                    } else {
                        open = false;
                    }
                }
                let ok = runs.iter().all(|(from, to, values)| {
                    metric_rests(time, len, phase, *from, *to).is_ok_and(|want| &want == values)
                });
                if !ok {
                    out.push((staff, *measure, *voice));
                }
            }
        }
    }
    out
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

/// What clearing a span decided: events to keep (with their starts), events to drop,
/// and events to shorten.
#[derive(Default)]
struct Clearing {
    kept: Vec<(Fraction, EventId)>,
    drop: Vec<EventId>,
    shorten: Vec<Event>,
}

/// Decides how to make room for the span `[ls, le)` among `items`, without changing anything.
///
/// Coordinates are the region's: offsets in the bar for a whole voice, or written
/// offsets from the tuplet's start inside a tuplet (`inside`). In a whole voice, a
/// tuplet is an obstacle that can only be replaced as a whole. `skip` is the event
/// being placed, when it already exists (a duration change).
fn clear_span(
    score: &Score,
    items: &[Slot],
    (ls, le): (Fraction, Fraction),
    overwrite: bool,
    skip: EventId,
    inside: Option<TupletId>,
    describe: &dyn Fn(Fraction) -> String,
) -> Result<Clearing, CommandError> {
    let mut c = Clearing::default();
    let mut hit_tuplets: Vec<TupletId> = Vec::new();
    for s in items {
        if s.id == skip {
            continue;
        }
        if s.end <= ls || s.start >= le {
            c.kept.push((s.start, s.id));
            continue;
        }
        let other = &score.events[&s.id];
        if inside.is_none()
            && let Some(t) = other.tuplet
        {
            if !overwrite {
                let pos = describe(s.start);
                return Err(CommandError::new(
                    ErrorCode::Occupied,
                    format!("a tuplet at {pos} is in the way"),
                )
                .at(t)
                .position(pos)
                .hint("remove it with remove_tuplet, or set overwrite to replace it"));
            }
            if !hit_tuplets.contains(&t) {
                hit_tuplets.push(t);
            }
            c.drop.push(s.id);
            continue;
        }
        if other.is_rest() {
            c.drop.push(s.id);
            continue;
        }
        let other_pos = describe(s.start);
        if !overwrite {
            return Err(CommandError::new(
                ErrorCode::Occupied,
                format!("a note at {other_pos} is in the way"),
            )
            .at(s.id)
            .position(other_pos)
            .hint("use a shorter value, remove that note first, or set overwrite to replace it"));
        }
        if s.start < ls {
            let head = ls - s.start;
            let value = NoteValue::from_length(head).ok_or_else(|| {
                CommandError::new(
                    ErrorCode::Unsupported,
                    format!(
                        "the note at {other_pos} would have to be cut to {head}, which is not a single note value"
                    ),
                )
                .at(s.id)
                .hint("start the new note where the old one can be cut to a plain or dotted value")
            })?;
            let mut cut = other.clone();
            cut.value = value;
            c.shorten.push(cut);
            c.kept.push((s.start, s.id));
        } else {
            c.drop.push(s.id);
        }
    }
    // A tuplet can only be replaced as a whole.
    for t in hit_tuplets {
        let members = items
            .iter()
            .filter(|s| score.events[&s.id].tuplet == Some(t));
        if let Some(cut) = members.clone().find(|s| s.start < ls || s.end > le) {
            let pos = describe(members.map(|s| s.start).min().unwrap_or(cut.start));
            return Err(CommandError::new(
                ErrorCode::Unsupported,
                format!("this would cut through the tuplet at {pos}"),
            )
            .at(t)
            .position(pos)
            .hint("remove the tuplet with remove_tuplet first, or cover all of it"));
        }
    }
    Ok(c)
}

fn apply_clearing(score: &mut Score, c: &Clearing) {
    for id in &c.drop {
        score.drop_event(*id);
    }
    for ev in &c.shorten {
        score.update_event(ev.clone());
    }
}

/// Places `event` at `at`, replacing rests in its span. If the event already exists (a
/// duration change), it is moved rather than duplicated. When `at` falls inside a
/// tuplet, the event is written into the tuplet. Notes in the way cause an error unless
/// `overwrite` is set; with `overwrite`, an event that starts before `at` is shortened
/// and the rest are replaced.
pub(crate) fn place(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &Resolved,
    event: Event,
    overwrite: bool,
) -> Result<(), CommandError> {
    let tuplet = slots(score, at.staff, at.measure, at.voice)
        .into_iter()
        .find(|s| s.start <= at.offset && at.offset < s.end)
        .and_then(|s| score.events[&s.id].tuplet);
    match tuplet {
        Some(t) => place_in_tuplet(score, ids, at, event, overwrite, t),
        None => {
            let len = event.value.length();
            let what = format!("a {}", event.value.describe());
            place_block(score, ids, at, vec![event], len, &what, overwrite)
        }
    }
}

/// Places consecutive events (`len` long in all, in bar time) at `at` in a whole voice.
/// Tuplet members in `block` need their tuplet record in place already.
pub(crate) fn place_block(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &Resolved,
    block: Vec<Event>,
    len: Fraction,
    what: &str,
    overwrite: bool,
) -> Result<(), CommandError> {
    let bar = score.measure_length(at.measure_index);
    let end = at.offset + len;
    let here = describe_position(score, at.measure_index, at.offset);
    if end > bar {
        let left = bar - at.offset;
        return Err(CommandError::new(
            ErrorCode::CrossesBarline,
            format!(
                "{what} needs {len} but bar {} has only {left} left from beat {}",
                score.measure_number(at.measure_index),
                format_beat(score, at.measure_index, at.offset),
            ),
        )
        .at(at.measure)
        .position(here)
        .hint(match NoteValue::from_length(left) {
            Some(v) => format!(
                "use a {} or shorter, or set split_at_barlines to tie it into the next bar",
                v.describe()
            ),
            None => "use a shorter value, or set split_at_barlines to tie it into the next bar"
                .to_string(),
        }));
    }

    // Outside a tuplet, only positions on the plain note-value grid can be reached.
    let grid = BaseValue::OneHundredTwentyEighth.length();
    if !at.offset.is_multiple_of(grid) {
        return Err(CommandError::new(
            ErrorCode::InvalidArgument,
            format!("{here} can only be reached inside a tuplet"),
        )
        .position(here)
        .hint("create a tuplet there first with create_tuplet, then write into it"));
    }
    let items = slots(score, at.staff, at.measure, at.voice);
    let skip = block[0].id;
    let mi = at.measure_index;
    let c = clear_span(
        score,
        &items,
        (at.offset, end),
        overwrite,
        skip,
        None,
        &|p| describe_position(score, mi, p),
    )?;
    apply_clearing(score, &c);
    let loc = EventLoc {
        staff: at.staff,
        measure: at.measure,
        voice: at.voice,
    };
    let mut kept = c.kept;
    let mut pos = at.offset;
    for ev in block {
        kept.push((pos, ev.id));
        pos += score.event_duration(&ev);
        score.put_event(ev, loc);
    }
    rebuild_voice(score, ids, at.staff, at.measure, at.voice, kept, bar)
}

/// Places `event` inside tuplet `t`. Offsets inside a tuplet are written lengths from
/// its start, so a triplet of eighths has room for three eighths.
fn place_in_tuplet(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &Resolved,
    mut event: Event,
    overwrite: bool,
    t: TupletId,
) -> Result<(), CommandError> {
    let tup = score.tuplets[&t].clone();
    let members: Vec<Slot> = slots(score, at.staff, at.measure, at.voice)
        .into_iter()
        .filter(|s| tup.events.contains(&s.id))
        .collect();
    let tstart = members[0].start;
    let scale = tup.ratio();
    let total = tup.written_length();
    let to_local = |p: Fraction| (p - tstart) / scale;
    let items: Vec<Slot> = members
        .iter()
        .map(|s| Slot {
            start: to_local(s.start),
            end: to_local(s.end),
            id: s.id,
        })
        .collect();
    let ls = to_local(at.offset);
    let le = ls + event.value.length();
    let mi = at.measure_index;
    if le > total {
        let left = total - ls;
        return Err(CommandError::new(
            ErrorCode::CrossesTuplet,
            format!(
                "a {} does not fit: the {}:{} tuplet has only {left} (written) left from here",
                event.value.describe(),
                tup.actual,
                tup.normal
            ),
        )
        .at(t)
        .position(describe_position(score, mi, at.offset))
        .hint(match NoteValue::from_length(left) {
            Some(v) => format!("use a {} or shorter inside the tuplet", v.describe()),
            None => "use a shorter value inside the tuplet".to_string(),
        }));
    }
    let c = clear_span(
        score,
        &items,
        (ls, le),
        overwrite,
        event.id,
        Some(t),
        &|p| describe_position(score, mi, tstart + p * scale),
    )?;
    let voice = score
        .voice(at.staff, at.measure, at.voice)
        .cloned()
        .unwrap_or_default();
    let first_index = voice
        .index_of(&tup.events[0])
        .expect("tuplet is in its voice");
    apply_clearing(score, &c);

    let loc = EventLoc {
        staff: at.staff,
        measure: at.measure,
        voice: at.voice,
    };
    event.tuplet = Some(t);
    let mut kept = c.kept;
    kept.push((ls, event.id));
    score.put_event(event, loc);
    kept.sort_by_key(|(start, _)| *start);

    // Rebuild the members, filling gaps with rests that belong to the tuplet.
    let mut order = Vector::new();
    let mut pos = Fraction::ZERO;
    let mut fill =
        |score: &mut Score, order: &mut Vector<EventId>, from: Fraction, to: Fraction| {
            for v in rest_values(from, to - from, total)? {
                let mut r = rest(ids, v);
                r.tuplet = Some(t);
                order.push_back(r.id);
                score.put_event(r, loc);
            }
            Ok::<(), CommandError>(())
        };
    for (start, id) in kept {
        if start < pos {
            return Err(CommandError::new(
                ErrorCode::Internal,
                format!("events overlap in tuplet {t}"),
            ));
        }
        if start > pos {
            fill(score, &mut order, pos, start)?;
        }
        order.push_back(id);
        pos = start + score.events[&id].value.length();
    }
    if pos < total {
        fill(score, &mut order, pos, total)?;
    }

    // Splice the new members over the old ones.
    let mut new_voice = voice.clone();
    let tail = new_voice.split_off(first_index + tup.events.len());
    new_voice.truncate(first_index);
    new_voice.append(order.clone());
    new_voice.append(tail);
    score
        .staff_measure_mut(at.staff, at.measure)
        .voices
        .insert(at.voice, new_voice);
    score.tuplets.insert(
        t,
        Tuplet {
            events: order,
            ..tup
        },
    );
    Ok(())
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
