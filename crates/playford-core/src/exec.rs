//! Command implementations. Each runs on a scratch copy of the score inside a
//! transaction (see [`crate::Document`]); on error the copy is discarded.

use std::collections::HashSet;

use imbl::Vector;

use crate::command::*;
use crate::edit::{
    self, BarShape, fill_with_rests, place, place_block, prune_ties, rebuild_voice_in,
    resize_measure,
};
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::pitch::SpelledPitch;
use crate::rebar;
use crate::resolve::{self, describe_position};
use crate::values::*;

/// Longest measure accepted for irregular and free bars, in whole notes.
const MAX_MEASURE_LENGTH: i64 = 16;
/// Most measures one command may insert.
const MAX_INSERT: u32 = 10_000;

pub(crate) fn execute(
    score: &mut Score,
    ids: &mut IdAllocator,
    cmd: &Command,
) -> Result<CommandOutput, CommandError> {
    let created = match cmd {
        Command::SetMetadata {
            title,
            composer,
            paper,
        } => {
            for (what, v) in [("title", title), ("composer", composer)] {
                if let Some(problem) = v.as_deref().and_then(|v| text_problem(what, v)) {
                    return Err(CommandError::invalid(problem));
                }
            }
            let clean = |s: &String| (!s.trim().is_empty()).then(|| s.trim().to_string());
            if let Some(t) = title {
                score.metadata.title = clean(t);
            }
            if let Some(c) = composer {
                score.metadata.composer = clean(c);
            }
            if let Some(p) = paper {
                score.metadata.paper = *p;
            }
            Vec::new()
        }
        Command::AddPart {
            name,
            instrument,
            staves,
            transposition,
            before,
        } => add_part(score, ids, name, instrument, staves, transposition, before)?,
        Command::SetCheckGroups { groups } => {
            let mut out: Vec<Vec<PartId>> = Vec::new();
            for g in groups {
                if g.is_empty() {
                    return Err(CommandError::invalid("a check group names no parts"));
                }
                let mut ids = Vec::new();
                for r in g {
                    let id = resolve::part(score, r)?;
                    if out.iter().chain([&ids]).any(|o| o.contains(&id)) {
                        let name = score.part(id).map_or("", |p| p.name.as_str());
                        return Err(CommandError::invalid(format!(
                            "{name} is in two check groups; a part can be in only one"
                        )));
                    }
                    ids.push(id);
                }
                out.push(ids);
            }
            score.check_groups = out;
            Vec::new()
        }
        Command::SetPart {
            part,
            name,
            transposition,
        } => {
            let pid = resolve::part(score, part)?;
            let name = match name {
                Some(n) => Some(part_name(score, n, Some(pid))?),
                None => None,
            };
            if let Some(t) = transposition {
                t.check().map_err(CommandError::invalid)?;
            }
            let p = score.part_data.get_mut(&pid).expect("resolved");
            if let Some(n) = name {
                p.name = n;
            }
            if let Some(t) = transposition {
                p.transposition = *t;
            }
            Vec::new()
        }
        Command::RemovePart { part } => {
            remove_part(score, resolve::part(score, part)?);
            Vec::new()
        }
        Command::InsertMeasures { before, count } => {
            insert_measures(score, ids, before.as_ref(), *count)?
        }
        Command::RemoveMeasures { from, count } => {
            remove_measures(score, from, *count)?;
            Vec::new()
        }
        Command::SetTimeSignature { measure, time } => {
            set_time_signature(score, ids, measure, *time)?;
            Vec::new()
        }
        Command::SetKeySignature { measure, key } => {
            key.check().map_err(CommandError::invalid)?;
            let (_, mid) = resolve::measure(score, measure)?;
            score.measure_mut(mid).key = Some(*key);
            Vec::new()
        }
        Command::SetTempo { measure, tempo } => {
            if let Some(t) = tempo {
                t.check().map_err(CommandError::invalid)?;
            }
            let (_, mid) = resolve::measure(score, measure)?;
            score.measure_mut(mid).tempo = tempo.clone();
            Vec::new()
        }
        Command::SetMeasureKind { measure, kind } => {
            set_measure_kind(score, ids, measure, *kind)?;
            Vec::new()
        }
        Command::WriteEvent {
            at,
            value,
            pitches,
            overwrite,
            split_at_barlines,
        } => write_event(
            score,
            ids,
            at,
            *value,
            pitches,
            *overwrite,
            *split_at_barlines,
        )?,
        Command::SetDuration {
            event,
            value,
            overwrite,
            split_at_barlines,
        } => set_duration(score, ids, event, *value, *overwrite, *split_at_barlines)?,
        Command::SetPitch { note, pitch } => {
            set_pitch(score, note, *pitch)?;
            Vec::new()
        }
        Command::AddNote { event, pitch } => add_note(score, ids, event, *pitch)?,
        Command::RemoveNote { note } => {
            remove_note(score, ids, note)?;
            Vec::new()
        }
        Command::DeleteEvent { event } => {
            let id = resolve::event(score, event)?;
            let mut ev = score.events[&id].clone();
            ev.kind = EventKind::Rest;
            ev.explicit = false;
            score.update_event(ev);
            edit::normalize_around(score, ids, id)?;
            Vec::new()
        }
        Command::Tie { note } => {
            tie(score, note)?;
            Vec::new()
        }
        Command::Untie { note } => {
            let id = resolve::note(score, note)?;
            modify_note(score, id, |n| n.tie_to = None);
            Vec::new()
        }
        Command::CreateTuplet {
            at,
            actual,
            normal,
            unit,
            overwrite,
        } => create_tuplet(score, ids, at, *actual, *normal, *unit, *overwrite)?,
        Command::RemoveTuplet { tuplet } => {
            let t = resolve::tuplet(score, tuplet)?;
            remove_tuplet(score, ids, t)?;
            Vec::new()
        }
        Command::RemoveVoice {
            staff,
            measure,
            voice,
        } => {
            remove_voice(score, staff, measure, *voice)?;
            Vec::new()
        }
        Command::InsertTime {
            at,
            value,
            count,
            scope,
        } => crate::time::shift(score, ids, at, *value, *count, *scope, false)?,
        Command::DeleteTime {
            at,
            value,
            count,
            scope,
        } => crate::time::shift(score, ids, at, *value, *count, *scope, true)?,
        Command::ReplaceBars {
            staff,
            voice,
            from,
            bars,
        } => crate::replace::replace_bars(score, ids, staff, *voice, from, bars)?,
        Command::SetClef { at, clef } => {
            crate::clef::set_clef(score, at, *clef)?;
            Vec::new()
        }
        Command::RemoveClef { at } => {
            crate::clef::remove_clef(score, at)?;
            Vec::new()
        }
        Command::AddSlur {
            from,
            from_pitch,
            to,
            to_pitch,
        } => crate::slur::add_slur(score, ids, from, *from_pitch, to, *to_pitch)?,
        Command::RemoveSlur { slur } => {
            crate::slur::remove_slur(score, *slur)?;
            Vec::new()
        }
        Command::AddHarmony { from, to, harmony } => {
            crate::annotation::add_harmony(score, ids, from, to, harmony)?
        }
        Command::SetHarmony {
            annotation,
            harmony,
        } => {
            crate::annotation::set_harmony(score, *annotation, harmony)?;
            Vec::new()
        }
        Command::RemoveAnnotation { annotation } => {
            crate::annotation::remove_annotation(score, *annotation)?;
            Vec::new()
        }
        Command::ReplaceHarmony { from, count, spans } => {
            crate::annotation::replace_harmony(score, ids, from, *count, spans)?
        }
        Command::ReplaceSlurs { regions, slurs } => {
            crate::slur::replace_slurs(score, ids, regions, slurs)?
        }
        Command::ReplaceClefs {
            staff,
            from,
            count,
            changes,
        } => {
            crate::clef::replace_clefs(score, staff, from, *count, changes)?;
            Vec::new()
        }
    };
    prune_ties(score);
    Ok(CommandOutput { created })
}

// ---------------------------------------------------------------------------
// Parts
// ---------------------------------------------------------------------------

/// A part's name, trimmed, checked and unique among the parts other than `this`.
fn part_name(score: &Score, name: &str, this: Option<PartId>) -> Result<String, CommandError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CommandError::invalid("a part needs a name"));
    }
    if let Some(problem) = text_problem("part name", name) {
        return Err(CommandError::invalid(problem));
    }
    if let Some(p) = score
        .parts()
        .find(|p| Some(p.id) != this && p.name.to_lowercase() == name.to_lowercase())
    {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            format!("there is already a part named {:?}", p.name),
        )
        .at(p.id)
        .hint("part names must be unique; try adding a number, e.g. \"Violin II\""));
    }
    Ok(name.to_string())
}

fn add_part(
    score: &mut Score,
    ids: &mut IdAllocator,
    name: &str,
    instrument: &Option<String>,
    staves: &Option<Vec<Clef>>,
    transposition: &Option<Transposition>,
    before: &Option<PartRef>,
) -> Result<Vec<AnyId>, CommandError> {
    if score.part_count() >= MAX_PARTS {
        return Err(CommandError::invalid(format!(
            "a score can have at most {MAX_PARTS} parts"
        )));
    }
    let new_staves = staves.as_ref().map_or(1, Vec::len);
    if (score.staves.len() + new_staves).saturating_mul(score.measure_count()) > MAX_STAFF_MEASURES
    {
        return Err(CommandError::invalid(format!(
            "a score can have at most {MAX_STAFF_MEASURES} staff-measures (staves times measures)"
        ))
        .hint("this score is already very large; remove measures or parts first"));
    }
    let name = part_name(score, name, None)?;
    let name = name.as_str();
    if let Some(problem) = instrument
        .as_deref()
        .and_then(|v| text_problem("instrument name", v))
    {
        return Err(CommandError::invalid(problem));
    }
    if let Some(t) = transposition {
        t.check().map_err(CommandError::invalid)?;
    }
    // A recognized instrument supplies the staves and transposition left out.
    let known = instrument.as_deref().and_then(crate::instrument::find);
    let clefs = staves
        .clone()
        .or_else(|| known.map(|i| i.clefs.to_vec()))
        .unwrap_or_else(|| vec![Clef::Treble]);
    let transposition = transposition.or_else(|| known.map(|i| i.transposition));
    if clefs.is_empty() || clefs.len() > 4 {
        return Err(CommandError::invalid("a part needs 1 to 4 staves"));
    }
    let index = match before {
        Some(r) => {
            let pid = resolve::part(score, r)?;
            score.parts.index_of(&pid).expect("part is ordered")
        }
        None => score.parts.len(),
    };

    let pid = ids.part();
    let mut created = vec![AnyId::Part(pid)];
    let mut staff_ids = Vector::new();
    for clef in clefs {
        let sid = ids.staff();
        score.staves.insert(
            sid,
            Staff {
                id: sid,
                part: pid,
                clef,
            },
        );
        staff_ids.push_back(sid);
        created.push(AnyId::Staff(sid));
    }
    score.part_data.insert(
        pid,
        Part {
            id: pid,
            name: name.to_string(),
            instrument: instrument.clone(),
            transposition: transposition.unwrap_or_default(),
            staves: staff_ids.clone(),
        },
    );
    score.parts.insert(index, pid);
    for sid in staff_ids {
        for i in 0..score.measure_count() {
            let mid = score.measures[i];
            let bar = score.measure_length(i);
            fill_with_rests(score, ids, sid, mid, bar)?;
        }
    }
    Ok(created)
}

fn remove_part(score: &mut Score, pid: PartId) {
    let part = score.part_data.remove(&pid).expect("resolved part exists");
    score.parts.retain(|p| *p != pid);
    for g in &mut score.check_groups {
        g.retain(|p| *p != pid);
    }
    score.check_groups.retain(|g| !g.is_empty());
    for sid in part.staves {
        let measures: Vec<MeasureId> = score.measures.iter().copied().collect();
        for mid in measures {
            score.clear_staff_measure(sid, mid);
        }
        score.content.remove(&sid);
        score.staves.remove(&sid);
    }
}

// ---------------------------------------------------------------------------
// Measures
// ---------------------------------------------------------------------------

fn insert_measures(
    score: &mut Score,
    ids: &mut IdAllocator,
    before: Option<&MeasureRef>,
    count: u32,
) -> Result<Vec<AnyId>, CommandError> {
    if score.measure_count() + count as usize > MAX_MEASURES {
        return Err(CommandError::invalid(format!(
            "a score can have at most {MAX_MEASURES} measures; it has {}",
            score.measure_count()
        )));
    }
    if count == 0 || count > MAX_INSERT {
        return Err(CommandError::invalid(format!(
            "count must be from 1 to {MAX_INSERT}"
        )));
    }
    if score
        .staves
        .len()
        .saturating_mul(score.measure_count() + count as usize)
        > MAX_STAFF_MEASURES
    {
        return Err(CommandError::invalid(format!(
            "a score can have at most {MAX_STAFF_MEASURES} staff-measures (staves times measures)"
        )));
    }
    let index = match before {
        Some(r) => resolve::measure(score, r)?.0,
        None => score.measure_count(),
    };
    if index == 0 && score.has_pickup() {
        return Err(CommandError::new(
            ErrorCode::InvalidArgument,
            "cannot insert measures before the pickup bar",
        )
        .at(score.measures[0])
        .hint("insert after the pickup, or make the pickup a regular bar first"));
    }
    // The new measures take the signatures in force where they are inserted.
    let (time, key) = if score.measure_count() == 0 {
        (DEFAULT_TIME, DEFAULT_KEY)
    } else {
        let from = index.saturating_sub(1);
        (score.time_signature_at(from), score.key_signature_at(from))
    };
    let mut created = Vec::new();
    for k in 0..count as usize {
        let mid = ids.measure();
        let first = index + k == 0;
        score.measure_data.insert(
            mid,
            Measure {
                id: mid,
                kind: MeasureKind::Regular,
                time: first.then_some(time),
                key: first.then_some(key),
                tempo: None,
            },
        );
        score.measures.insert(index + k, mid);
        created.push(AnyId::Measure(mid));
    }
    // Every new bar is a regular bar in the same meter: one shape for them all,
    // since working it out walks back through the measures.
    let shape = BarShape::with_time(score, index, time, time.bar_length());
    let staves: Vec<StaffId> = score.staves().map(|s| s.id).collect();
    for k in 0..count as usize {
        let measure = score.measures[index + k];
        for staff in &staves {
            score.clear_staff_measure(*staff, measure);
            let loc = EventLoc {
                staff: *staff,
                measure,
                voice: 1,
            };
            rebuild_voice_in(score, ids, loc, Vec::new(), shape)?;
        }
    }
    Ok(created)
}

fn remove_measures(score: &mut Score, from: &MeasureRef, count: u32) -> Result<(), CommandError> {
    let (start, _) = resolve::measure(score, from)?;
    let end = start + count as usize;
    if count == 0 || end > score.measure_count() {
        return Err(CommandError::invalid(format!(
            "cannot remove {count} measures from bar {}: the score has {} measures",
            score.measure_number(start),
            score.measure_count()
        )));
    }
    // Keep the signatures in force after the removed range.
    if let Some(next) = score.measure_id_at(end) {
        let range_has = |f: &dyn Fn(&Measure) -> bool| {
            (start..end).any(|i| f(&score.measure_data[&score.measures[i]]))
        };
        let carry_time = start == 0 || range_has(&|m| m.time.is_some());
        let carry_key = start == 0 || range_has(&|m| m.key.is_some());
        let carry_tempo = range_has(&|m| m.tempo.is_some());
        let time = score.time_signature_at(end);
        let key = score.key_signature_at(end);
        let tempo = score.tempo_at(end).cloned();
        let m = score.measure_mut(next);
        if carry_time && m.time.is_none() {
            m.time = Some(time);
        }
        if carry_key && m.key.is_none() {
            m.key = Some(key);
        }
        if carry_tempo && m.tempo.is_none() {
            m.tempo = tempo;
        }
    }
    crate::clef::carry_over_removed(score, start, end);
    crate::annotation::cut_removed(score, start, end);
    let removed: Vec<MeasureId> = (start..end).map(|i| score.measures[i]).collect();
    let staves: Vec<StaffId> = score.staves.keys().copied().collect();
    for mid in &removed {
        for sid in &staves {
            score.clear_staff_measure(*sid, *mid);
        }
        score.measure_data.remove(mid);
    }
    score.measures.retain(|m| !removed.contains(m));
    if start == 0
        && let Some(first) = score.measure_id_at(0)
        && matches!(score.measure_data[&first].kind, MeasureKind::Pickup { .. })
    {
        // Unreachable: only the first measure can be a pickup and it was removed.
        return Err(CommandError::new(
            ErrorCode::Internal,
            "pickup bar left in the middle",
        ));
    }
    Ok(())
}

fn set_time_signature(
    score: &mut Score,
    ids: &mut IdAllocator,
    measure: &MeasureRef,
    time: TimeSignature,
) -> Result<(), CommandError> {
    time.check().map_err(CommandError::invalid)?;
    let (start, mid) = resolve::measure(score, measure)?;
    let mut end = start + 1;
    while end < score.measure_count() && score.measure_data[&score.measures[end]].time.is_none() {
        end += 1;
    }
    // Check pickups, and gather runs of regular bars with their current lengths.
    let mut runs: Vec<(usize, Vec<Fraction>)> = Vec::new();
    let mut others = Vec::new();
    for i in start..end {
        let m = &score.measure_data[&score.measures[i]];
        match m.kind {
            MeasureKind::Regular => {
                let len = score.measure_length(i);
                match runs.last_mut() {
                    Some((first, lens)) if *first + lens.len() == i => lens.push(len),
                    _ => runs.push((i, vec![len])),
                }
            }
            MeasureKind::Pickup { length } => {
                if length >= time.bar_length() {
                    return Err(CommandError::invalid(format!(
                        "the pickup bar ({length}) would not be shorter than a {}/{} bar",
                        time.numerator, time.denominator
                    ))
                    .at(m.id));
                }
                others.push(i);
            }
            MeasureKind::Irregular { .. } | MeasureKind::Free { .. } => others.push(i),
        }
    }
    let old_time = score.time_signature_at(start);
    score.measure_mut(mid).time = Some(time);
    // Other bars keep their length, but their rests are grouped by the new meter.
    for i in others {
        let len = score.measure_length(i);
        resize_measure(score, ids, i, len)?;
    }
    // Re-flow each run of regular bars, last first so earlier indexes stay valid.
    for (first, lens) in runs.into_iter().rev() {
        rebar::rebar_run(score, ids, first, &lens, old_time, time.bar_length())?;
    }
    Ok(())
}

fn set_measure_kind(
    score: &mut Score,
    ids: &mut IdAllocator,
    measure: &MeasureRef,
    kind: MeasureKind,
) -> Result<(), CommandError> {
    let (index, mid) = resolve::measure(score, measure)?;
    let bar = score.time_signature_at(index).bar_length();
    if let MeasureKind::Pickup { length }
    | MeasureKind::Irregular { length }
    | MeasureKind::Free { length } = kind
        && !length.is_multiple_of(BaseValue::OneHundredTwentyEighth.length())
    {
        return Err(CommandError::invalid(format!(
            "measure length {length} is not a whole number of 128th notes"
        ))
        .at(mid)
        .hint("give the length as a fraction such as \"5/8\" or \"7/16\""));
    }
    match kind {
        MeasureKind::Regular => {}
        MeasureKind::Pickup { length } => {
            if index != 0 {
                return Err(
                    CommandError::invalid("only the first measure can be a pickup bar")
                        .at(mid)
                        .hint("insert a measure at the start and make that the pickup"),
                );
            }
            if !length.is_positive() || length >= bar {
                return Err(CommandError::invalid(format!(
                    "a pickup must be longer than 0 and shorter than the full bar ({bar})"
                ))
                .at(mid));
            }
        }
        MeasureKind::Irregular { length } | MeasureKind::Free { length } => {
            if !length.is_positive() || length > Fraction::from_int(MAX_MEASURE_LENGTH) {
                return Err(CommandError::invalid(format!(
                    "measure length must be longer than 0 and at most {MAX_MEASURE_LENGTH} whole notes"
                ))
                .at(mid));
            }
        }
    }
    score.measure_mut(mid).kind = kind;
    let new_len = score.measure_length(index);
    resize_measure(score, ids, index, new_len)
}

// ---------------------------------------------------------------------------
// Events and notes
// ---------------------------------------------------------------------------

fn check_pitches(pitches: &[SpelledPitch]) -> Result<(), CommandError> {
    let mut seen = HashSet::new();
    for p in pitches {
        p.check().map_err(CommandError::invalid)?;
        if !seen.insert(*p) {
            return Err(CommandError::invalid(format!("{p} is listed twice")));
        }
    }
    Ok(())
}

fn check_value(value: NoteValue) -> Result<(), CommandError> {
    value.check().map_err(CommandError::invalid)
}

fn write_event(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &InsertPoint,
    value: NoteValue,
    pitches: &[SpelledPitch],
    overwrite: bool,
    split: bool,
) -> Result<Vec<AnyId>, CommandError> {
    check_value(value)?;
    check_pitches(pitches)?;
    let at = resolve::insert_point(score, at)?;
    let id = ids.event();
    let mut created = vec![AnyId::Event(id)];
    let kind = if pitches.is_empty() {
        EventKind::Rest
    } else {
        let notes: Vector<Note> = pitches
            .iter()
            .map(|p| {
                let nid = ids.note();
                created.push(AnyId::Note(nid));
                Note {
                    id: nid,
                    pitch: *p,
                    tie_to: None,
                }
            })
            .collect();
        EventKind::Pitched { notes }
    };
    let explicit = pitches.is_empty();
    let ev = Event {
        id,
        value,
        tuplet: None,
        kind,
        explicit,
    };
    if split {
        created.extend(place_split(score, ids, &at, ev, overwrite)?);
    } else {
        place(score, ids, &at, ev, overwrite)?;
    }
    Ok(created)
}

/// Places an event, continuing it into following bars as tied pieces if it is too long
/// for its bar. Returns the IDs of the pieces added after the first.
fn place_split(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &resolve::Resolved,
    event: Event,
    overwrite: bool,
) -> Result<Vec<AnyId>, CommandError> {
    let len = event.value.length();
    let in_tuplet =
        resolve::event_covering(score, at).is_some_and(|(e, _)| score.events[&e].tuplet.is_some());
    if in_tuplet || at.offset + len <= score.measure_length(at.measure_index) {
        place(score, ids, at, event, overwrite)?;
        return Ok(Vec::new());
    }
    // Cut the length at each bar line, then into values each bar can hold.
    let mut segments: Vec<(usize, Fraction, Vec<NoteValue>)> = Vec::new();
    let (mut mi, mut offset, mut rem) = (at.measure_index, at.offset, len);
    while rem.is_positive() {
        if mi >= score.measure_count() {
            return Err(CommandError::new(
                ErrorCode::CrossesBarline,
                format!(
                    "a {} runs past the last bar of the score",
                    event.value.describe()
                ),
            )
            .position(describe_position(score, at.measure_index, at.offset))
            .hint("insert measures at the end first, or use a shorter value"));
        }
        let bar = score.measure_length(mi);
        let seg = rem.min(bar - offset);
        segments.push((mi, offset, rebar::note_pieces(offset, seg, bar)?));
        rem -= seg;
        mi += 1;
        offset = Fraction::ZERO;
    }
    let values: Vec<NoteValue> = segments.iter().flat_map(|s| s.2.iter().copied()).collect();
    let pieces = rebar::split_event(ids, &event, &values);
    if let Some(last) = pieces.last() {
        crate::slur::end_on_last_piece(score, &event, last);
    }
    let mut created = Vec::new();
    for p in pieces.iter().skip(1) {
        created.push(AnyId::Event(p.id));
        created.extend(p.notes().map(|n| AnyId::Note(n.id)));
    }
    let mut pieces = pieces.into_iter();
    for (mi, start, vals) in segments {
        let mut pos = start;
        for v in vals {
            let piece = pieces.next().expect("one piece per value");
            let here = resolve::Resolved {
                staff: at.staff,
                measure: score.measure_id_at(mi).expect("checked above"),
                measure_index: mi,
                voice: at.voice,
                offset: pos,
            };
            place(score, ids, &here, piece, overwrite)?;
            pos += v.length();
        }
    }
    Ok(created)
}

fn set_duration(
    score: &mut Score,
    ids: &mut IdAllocator,
    event: &EventRef,
    value: NoteValue,
    overwrite: bool,
    split: bool,
) -> Result<Vec<AnyId>, CommandError> {
    check_value(value)?;
    let id = resolve::event(score, event)?;
    let ev = score.events[&id].clone();
    let loc = score.event_loc(id).expect("event is placed");
    let at = resolve::Resolved {
        staff: loc.staff,
        measure: loc.measure,
        measure_index: score.measure_index(loc.measure).expect("measure exists"),
        voice: loc.voice,
        offset: score.event_offset(id).expect("event is placed"),
    };
    let ev = Event { value, ..ev };
    if split {
        place_split(score, ids, &at, ev, overwrite)
    } else {
        place(score, ids, &at, ev, overwrite)?;
        Ok(Vec::new())
    }
}

fn modify_note(score: &mut Score, id: NoteId, f: impl FnOnce(&mut Note)) {
    let eid = score.note_event(id).expect("resolved note exists");
    let mut ev = score.events[&eid].clone();
    if let EventKind::Pitched { notes } = &mut ev.kind
        && let Some(n) = notes.iter_mut().find(|n| n.id == id)
    {
        f(n);
    }
    score.update_event(ev);
}

fn set_pitch(score: &mut Score, note: &NoteRef, pitch: SpelledPitch) -> Result<(), CommandError> {
    pitch.check().map_err(CommandError::invalid)?;
    let id = resolve::note(score, note)?;
    let eid = score.note_event(id).expect("resolved note exists");
    if score.events[&eid]
        .notes()
        .any(|n| n.pitch == pitch && n.id != id)
    {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            format!("this chord already has {pitch}"),
        )
        .at(eid)
        .hint("remove the duplicate note instead"));
    }
    modify_note(score, id, |n| n.pitch = pitch);
    Ok(())
}

fn add_note(
    score: &mut Score,
    ids: &mut IdAllocator,
    event: &EventRef,
    pitch: SpelledPitch,
) -> Result<Vec<AnyId>, CommandError> {
    pitch.check().map_err(CommandError::invalid)?;
    let eid = resolve::event(score, event)?;
    let mut ev = score.events[&eid].clone();
    if ev.notes().any(|n| n.pitch == pitch) {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            format!("event {eid} already has {pitch}"),
        )
        .at(eid));
    }
    let nid = ids.note();
    let note = Note {
        id: nid,
        pitch,
        tie_to: None,
    };
    match &mut ev.kind {
        EventKind::Rest => {
            ev.kind = EventKind::Pitched {
                notes: Vector::unit(note),
            };
            ev.explicit = false;
        }
        EventKind::Pitched { notes } => {
            // Keep chords ordered from low to high.
            let at = notes
                .iter()
                .position(|n| {
                    (n.pitch.midi(), n.pitch.diatonic_index())
                        > (pitch.midi(), pitch.diatonic_index())
                })
                .unwrap_or(notes.len());
            notes.insert(at, note);
        }
    }
    score.update_event(ev);
    Ok(vec![AnyId::Note(nid)])
}

fn remove_note(
    score: &mut Score,
    ids: &mut IdAllocator,
    note: &NoteRef,
) -> Result<(), CommandError> {
    let id = resolve::note(score, note)?;
    let eid = score.note_event(id).expect("resolved note exists");
    let mut ev = score.events[&eid].clone();
    let mut now_rest = false;
    if let EventKind::Pitched { notes } = &mut ev.kind {
        notes.retain(|n| n.id != id);
        if notes.is_empty() {
            ev.kind = EventKind::Rest;
            ev.explicit = false;
            now_rest = true;
        }
    }
    score.update_event(ev);
    if now_rest {
        edit::normalize_around(score, ids, eid)?;
    }
    Ok(())
}

fn tie(score: &mut Score, note: &NoteRef) -> Result<(), CommandError> {
    let id = resolve::note(score, note)?;
    let eid = score.note_event(id).expect("resolved note exists");
    let pitch = score.note(id).expect("resolved note exists").pitch;
    let next = score.next_in_voice(eid).ok_or_else(|| {
        CommandError::new(
            ErrorCode::NotFound,
            "there is no next event in this voice to tie to",
        )
        .at(id)
    })?;
    let next_ev = &score.events[&next];
    // A note can end only one tie; skip notes other notes of this event already tie to.
    let taken: Vec<NoteId> = score.events[&eid]
        .notes()
        .filter(|n| n.id != id)
        .filter_map(|n| n.tie_to)
        .collect();
    let free = |n: &&Note| !taken.contains(&n.id);
    let target = next_ev
        .notes()
        .filter(free)
        .find(|n| n.pitch == pitch)
        .or_else(|| {
            next_ev
                .notes()
                .filter(free)
                .find(|n| n.pitch.midi() == pitch.midi())
        })
        .map(|n| n.id)
        .ok_or_else(|| {
            let loc = score.event_loc(next).expect("placed");
            let mi = score.measure_index(loc.measure).expect("measure exists");
            let off = score.event_offset(next).expect("placed");
            CommandError::new(
                ErrorCode::NotFound,
                format!("the next event has no {pitch} to tie to"),
            )
            .at(id)
            .at(next)
            .position(describe_position(score, mi, off))
            .hint(if next_ev.is_rest() {
                "the next event is a rest".to_string()
            } else if next_ev.notes().any(|n| n.pitch.midi() == pitch.midi()) {
                "another note of this chord already ties to it; a note can end only one tie"
                    .to_string()
            } else {
                "a tie joins two notes of the same pitch; write the same pitch next first"
                    .to_string()
            })
        })?;
    modify_note(score, id, |n| n.tie_to = Some(target));
    Ok(())
}

/// Largest number accepted on either side of a tuplet ratio.
const MAX_TUPLET_NUMBER: u8 = 32;

fn create_tuplet(
    score: &mut Score,
    ids: &mut IdAllocator,
    at: &InsertPoint,
    actual: u8,
    normal: u8,
    unit: NoteValue,
    overwrite: bool,
) -> Result<Vec<AnyId>, CommandError> {
    check_value(unit)?;
    if !(2..=MAX_TUPLET_NUMBER).contains(&actual)
        || !(1..=MAX_TUPLET_NUMBER).contains(&normal)
        || actual == normal
    {
        return Err(CommandError::invalid(format!(
            "a {actual}:{normal} tuplet is not allowed; actual must be 2 to {MAX_TUPLET_NUMBER}, normal 1 to {MAX_TUPLET_NUMBER}, and they must differ"
        ))
        .hint("a triplet of eighths is actual 3, normal 2, unit eighth"));
    }
    let at = resolve::insert_point(score, at)?;
    if let Some((e, _)) = resolve::event_covering(score, &at)
        && score.events[&e].tuplet.is_some()
    {
        return Err(CommandError::new(
            ErrorCode::Unsupported,
            "tuplets inside tuplets are not supported yet",
        )
        .at(e)
        .position(describe_position(score, at.measure_index, at.offset)));
    }
    let tid = ids.tuplet();
    let members: Vec<Event> = (0..actual)
        .map(|_| {
            let mut r = edit::rest(ids, unit);
            r.tuplet = Some(tid);
            r
        })
        .collect();
    let tuplet = Tuplet {
        id: tid,
        actual,
        normal,
        unit,
        events: members.iter().map(|e| e.id).collect(),
    };
    let len = tuplet.sounding_length();
    let mut created = vec![AnyId::Tuplet(tid)];
    created.extend(members.iter().map(|e| AnyId::Event(e.id)));
    score.tuplets.insert(tid, tuplet);
    let what = format!("a {actual}:{normal} tuplet of {}", unit.describe_plural());
    place_block(score, ids, &at, members, len, &what, overwrite)?;
    Ok(created)
}

fn remove_tuplet(
    score: &mut Score,
    ids: &mut IdAllocator,
    t: TupletId,
) -> Result<(), CommandError> {
    let tup = score.tuplets[&t].clone();
    let loc = score
        .event_loc(tup.events[0])
        .expect("tuplet members are placed");
    let kept: Vec<(Fraction, EventId)> = edit::slots(score, loc.staff, loc.measure, loc.voice)
        .into_iter()
        .filter(|s| !tup.events.contains(&s.id))
        .map(|s| (s.start, s.id))
        .collect();
    for e in &tup.events {
        score.drop_event(*e);
    }
    score.tuplets.remove(&t);
    let index = score.measure_index(loc.measure).expect("measure exists");
    let bar = score.measure_length(index);
    edit::rebuild_voice(score, ids, loc.staff, loc.measure, loc.voice, kept, bar)
}

fn remove_voice(
    score: &mut Score,
    staff: &StaffRef,
    measure: &MeasureRef,
    voice: u8,
) -> Result<(), CommandError> {
    let sid = resolve::staff(score, staff)?;
    let (_, mid) = resolve::measure(score, measure)?;
    resolve::check_voice(voice)?;
    if voice == 1 {
        return Err(
            CommandError::invalid("voice 1 cannot be removed").hint("delete its events instead")
        );
    }
    let events = score.voice(sid, mid, voice).cloned().ok_or_else(|| {
        CommandError::new(
            ErrorCode::NotFound,
            format!("voice {voice} is not in use there"),
        )
        .at(mid)
    })?;
    for e in events {
        score.drop_event(e);
    }
    score.staff_measure_mut(sid, mid).voices.remove(&voice);
    Ok(())
}
