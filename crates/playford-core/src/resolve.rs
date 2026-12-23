//! Resolving references (IDs or musical positions) to IDs (DESIGN §4.2).
//! Runs before a command does anything, so a bad reference leaves the score untouched.

use crate::command::*;
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::pitch::SpelledPitch;

/// A position resolved to IDs and an offset from the start of the measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Resolved {
    pub staff: StaffId,
    pub measure: MeasureId,
    pub measure_index: usize,
    pub voice: u8,
    pub offset: Fraction,
}

pub(crate) fn part(score: &Score, r: &PartRef) -> Result<PartId, CommandError> {
    match r {
        PartRef::Id { id } => score
            .part(*id)
            .map(|p| p.id)
            .ok_or_else(|| CommandError::not_found(format!("part {id}"))),
        PartRef::Name { name } => {
            let wanted = name.trim().to_lowercase();
            score
                .parts()
                .find(|p| p.name.to_lowercase() == wanted)
                .map(|p| p.id)
                .ok_or_else(|| {
                    let names: Vec<&str> = score.parts().map(|p| p.name.as_str()).collect();
                    CommandError::not_found(format!("a part named {name:?}")).hint(
                        if names.is_empty() {
                            "the score has no parts yet; add one with add_part".to_string()
                        } else {
                            format!("parts are: {}", names.join(", "))
                        },
                    )
                })
        }
    }
}

pub(crate) fn measure_number(score: &Score, number: i64) -> Result<usize, CommandError> {
    score.measure_index_for_number(number).ok_or_else(|| {
        let n = score.measure_count();
        let range = match n {
            0 => "the score has no measures yet".to_string(),
            _ => format!(
                "bars run from {} to {}",
                score.measure_number(0),
                score.measure_number(n - 1)
            ),
        };
        CommandError::new(ErrorCode::NotFound, format!("bar {number} does not exist")).hint(range)
    })
}

/// Returns the measure's index and ID.
pub(crate) fn measure(score: &Score, r: &MeasureRef) -> Result<(usize, MeasureId), CommandError> {
    match r {
        MeasureRef::Id { id } => score
            .measure_index(*id)
            .map(|i| (i, *id))
            .ok_or_else(|| CommandError::not_found(format!("measure {id}"))),
        MeasureRef::Number { number } => {
            let i = measure_number(score, *number)?;
            Ok((i, score.measure_id_at(i).expect("index in range")))
        }
    }
}

fn staff_in_part(
    score: &Score,
    part_id: PartId,
    staff: Option<u8>,
) -> Result<StaffId, CommandError> {
    let p = score.part(part_id).expect("resolved part exists");
    let n = staff.unwrap_or(1);
    if n == 0 || n as usize > p.staves.len() {
        return Err(
            CommandError::new(ErrorCode::NotFound, format!("{} has no staff {n}", p.name))
                .at(part_id)
                .hint(format!(
                    "{} has {} staff/staves, numbered from 1",
                    p.name,
                    p.staves.len()
                )),
        );
    }
    Ok(p.staves[n as usize - 1])
}

pub(crate) fn staff(score: &Score, r: &StaffRef) -> Result<StaffId, CommandError> {
    match r {
        StaffRef::Id { id } => score
            .staff(*id)
            .map(|s| s.id)
            .ok_or_else(|| CommandError::not_found(format!("staff {id}"))),
        StaffRef::InPart { part: p, staff: s } => staff_in_part(score, part(score, p)?, *s),
    }
}

pub(crate) fn check_voice(voice: u8) -> Result<u8, CommandError> {
    if (1..=MAX_VOICES).contains(&voice) {
        Ok(voice)
    } else {
        Err(CommandError::invalid(format!(
            "voice {voice} is out of range 1 to {MAX_VOICES}"
        )))
    }
}

/// Parses a beat such as "3", "2.5", "2 1/3" or "2+1/3" into a number of beats from 1.
pub(crate) fn parse_beat(s: &str) -> Option<Fraction> {
    let t = s.trim();
    let (whole, frac) = match t.split_once([' ', '+']) {
        Some((w, f)) => (w.trim(), Some(f.trim())),
        None => (t, None),
    };
    let whole_val = if let Some((int, dec)) = whole.split_once('.') {
        if frac.is_some()
            || dec.is_empty()
            || !dec.bytes().all(|b| b.is_ascii_digit())
            || dec.len() > 6
        {
            return None;
        }
        let int: i64 = int.parse().ok()?;
        let dec_num: i64 = dec.parse().ok()?;
        Fraction::from_int(int) + Fraction::new(dec_num, 10i64.pow(dec.len() as u32))
    } else {
        Fraction::from_int(whole.parse().ok()?)
    };
    let frac_val = match frac {
        Some(f) => f.parse::<Fraction>().ok()?,
        None => Fraction::ZERO,
    };
    if frac_val.is_negative() || frac_val >= Fraction::ONE {
        return None;
    }
    Some(whole_val + frac_val)
}

/// Formats an offset from the start of a measure as a beat, e.g. "3" or "2 1/2".
pub(crate) fn format_beat(score: &Score, measure_index: usize, offset: Fraction) -> String {
    format_beat_in(score.time_signature_at(measure_index), offset)
}

/// Formats an offset as a beat in the given meter.
pub(crate) fn format_beat_in(time: crate::values::TimeSignature, offset: Fraction) -> String {
    let beats = offset / time.beat_length() + Fraction::ONE;
    let whole = beats.floor();
    let rest = beats - Fraction::from_int(whole);
    if rest.is_zero() {
        whole.to_string()
    } else {
        format!("{whole} {rest}")
    }
}

/// "bar 12, beat 3" for messages.
pub(crate) fn describe_position(score: &Score, measure_index: usize, offset: Fraction) -> String {
    format!(
        "bar {}, beat {}",
        score.measure_number(measure_index),
        format_beat(score, measure_index, offset)
    )
}

pub(crate) fn position(score: &Score, p: &Position) -> Result<Resolved, CommandError> {
    let pid = part(score, &p.part)?;
    let staff = staff_in_part(score, pid, p.staff)?;
    let voice = check_voice(p.voice.unwrap_or(1))?;
    let measure_index = measure_number(score, p.measure)?;
    let measure = score.measure_id_at(measure_index).expect("index in range");
    let offset = beat_offset(score, measure_index, p.beat.as_deref())?;
    Ok(Resolved {
        staff,
        measure,
        measure_index,
        voice,
        offset,
    })
}

/// The offset of a beat ("1" if none) in a measure, which must be inside it.
pub(crate) fn beat_offset(
    score: &Score,
    measure_index: usize,
    beat: Option<&str>,
) -> Result<Fraction, CommandError> {
    let measure = score.measure_id_at(measure_index).expect("index in range");
    let number = score.measure_number(measure_index);
    let beat_text = beat.unwrap_or("1");
    let beats = parse_beat(beat_text).ok_or_else(|| {
        CommandError::invalid(format!("beat {beat_text:?} is not a beat number"))
            .hint("write beats like \"3\", \"2.5\" or \"2 1/3\", counting from 1")
    })?;
    if beats < Fraction::ONE {
        return Err(CommandError::invalid(format!(
            "beat {beat_text} is before beat 1"
        )));
    }
    let offset = (beats - Fraction::ONE) * score.time_signature_at(measure_index).beat_length();
    let len = score.measure_length(measure_index);
    if offset >= len {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!("beat {beat_text} is past the end of bar {number}"),
        )
        .at(measure)
        .hint(format!(
            "bar {number} ends after beat {}",
            format_beat(score, measure_index, len)
        )));
    }
    Ok(offset)
}

/// The event in a voice that covers `offset`, and that event's start.
pub(crate) fn event_covering(score: &Score, at: &Resolved) -> Option<(EventId, Fraction)> {
    let mut pos = Fraction::ZERO;
    for e in score.voice(at.staff, at.measure, at.voice)? {
        let d = score.event_duration(score.event(*e)?);
        if at.offset < pos + d {
            return Some((*e, pos));
        }
        pos += d;
    }
    None
}

pub(crate) fn event(score: &Score, r: &EventRef) -> Result<EventId, CommandError> {
    match r {
        EventRef::Event { event } => score
            .event(*event)
            .map(|e| e.id)
            .ok_or_else(|| CommandError::not_found(format!("event {event}"))),
        EventRef::Note { note } => score
            .note_event(*note)
            .ok_or_else(|| CommandError::not_found(format!("note {note}"))),
        EventRef::Position { position: p } => {
            let at = position(score, p)?;
            event_at(score, &at)
        }
    }
}

fn event_at(score: &Score, at: &Resolved) -> Result<EventId, CommandError> {
    let pos = describe_position(score, at.measure_index, at.offset);
    let Some((e, start)) = event_covering(score, at) else {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!("voice {} has nothing at {pos}", at.voice),
        )
        .position(pos));
    };
    if start != at.offset {
        return Err(CommandError::new(
            ErrorCode::PositionInsideEvent,
            format!("{pos} falls inside an event rather than at its start"),
        )
        .at(e)
        .position(pos)
        .hint(format!(
            "that event starts at beat {}",
            format_beat(score, at.measure_index, start)
        )));
    }
    Ok(e)
}

fn note_in_event(
    score: &Score,
    e: EventId,
    pitch: Option<SpelledPitch>,
) -> Result<NoteId, CommandError> {
    let ev = score
        .event(e)
        .ok_or_else(|| CommandError::not_found(format!("event {e}")))?;
    let listed = || {
        ev.notes()
            .map(|n| n.pitch.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if ev.is_rest() {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!("event {e} is a rest, not a note"),
        )
        .at(e));
    }
    match pitch {
        Some(p) => {
            if let Some(n) = ev.notes().find(|n| n.pitch == p) {
                return Ok(n.id);
            }
            let same_sound: Vec<_> = ev.notes().filter(|n| n.pitch.midi() == p.midi()).collect();
            match same_sound.as_slice() {
                [n] => Ok(n.id),
                _ => Err(CommandError::new(
                    ErrorCode::NotFound,
                    format!("event {e} has no note {p}"),
                )
                .at(e)
                .hint(format!("its notes are {}", listed()))),
            }
        }
        None => {
            let mut notes = ev.notes();
            match (notes.next(), notes.next()) {
                (Some(n), None) => Ok(n.id),
                _ => Err(CommandError::new(
                    ErrorCode::Ambiguous,
                    format!("event {e} is a chord, so a single note is ambiguous"),
                )
                .at(e)
                .hint(format!("give a note ID, or a pitch: one of {}", listed()))),
            }
        }
    }
}

pub(crate) fn note(score: &Score, r: &NoteRef) -> Result<NoteId, CommandError> {
    match r {
        NoteRef::Note { note } => score
            .note(*note)
            .map(|n| n.id)
            .ok_or_else(|| CommandError::not_found(format!("note {note}"))),
        NoteRef::Event { event, pitch } => note_in_event(score, *event, *pitch),
        NoteRef::Position { position: p, pitch } => {
            let at = position(score, p)?;
            note_in_event(score, event_at(score, &at)?, *pitch)
        }
    }
}

pub(crate) fn tuplet(score: &Score, r: &TupletRef) -> Result<TupletId, CommandError> {
    let member = match r {
        TupletRef::Tuplet { tuplet } => {
            return score
                .tuplet(*tuplet)
                .map(|t| t.id)
                .ok_or_else(|| CommandError::not_found(format!("tuplet {tuplet}")));
        }
        TupletRef::Event { event } => *event,
        TupletRef::Position { position: p } => {
            let at = position(score, p)?;
            event_covering(score, &at)
                .map(|(e, _)| e)
                .ok_or_else(|| CommandError::not_found("an event at that position"))?
        }
    };
    let ev = score
        .event(member)
        .ok_or_else(|| CommandError::not_found(format!("event {member}")))?;
    ev.tuplet.ok_or_else(|| {
        CommandError::new(
            ErrorCode::NotFound,
            format!("event {member} is not in a tuplet"),
        )
        .at(member)
    })
}

/// Resolves where to write a new event.
pub(crate) fn insert_point(score: &Score, r: &InsertPoint) -> Result<Resolved, CommandError> {
    match r {
        InsertPoint::Position { position: p } => position(score, p),
        InsertPoint::Event { event, voice } => {
            let loc = score
                .event_loc(*event)
                .ok_or_else(|| CommandError::not_found(format!("event {event}")))?;
            let offset = score
                .event_offset(*event)
                .expect("placed event has an offset");
            Ok(Resolved {
                staff: loc.staff,
                measure: loc.measure,
                measure_index: score.measure_index(loc.measure).expect("measure exists"),
                voice: check_voice(voice.unwrap_or(loc.voice))?,
                offset,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_parse() {
        assert_eq!(parse_beat("3"), Some(Fraction::from_int(3)));
        assert_eq!(parse_beat("2.5"), Some(Fraction::new(5, 2)));
        assert_eq!(parse_beat("2 1/3"), Some(Fraction::new(7, 3)));
        assert_eq!(parse_beat("2+1/3"), Some(Fraction::new(7, 3)));
        assert_eq!(parse_beat("2 4/3"), None);
        assert_eq!(parse_beat("two"), None);
        assert_eq!(parse_beat("2."), None);
    }
}
