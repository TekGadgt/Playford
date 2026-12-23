//! Moving through a score without seeing it (DESIGN §8), and the caret for fast
//! entry (§4.5).
//!
//! Navigation moves from event to event by ID. Filler rests are events like any
//! other, so every moment of every voice can be reached: that is where the next note
//! is written. A [`Caret`] is a point in time in one voice, which need not be the
//! start of an event; it belongs to the editing session, not the score.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::fraction::Fraction;
use crate::ids::{EventId, MeasureId, StaffId};
use crate::model::Score;

/// A move from one event to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Move {
    /// The next event in the same staff and voice, crossing bar lines and skipping
    /// bars where the voice is not used.
    Next,
    /// The previous event in the same staff and voice.
    Previous,
    /// The first event of the next bar on the same staff: in the same voice if the
    /// bar uses it, otherwise voice 1.
    NextBar,
    /// The first event of the previous bar on the same staff.
    PreviousBar,
    /// The first event of this bar in the same voice.
    BarStart,
    /// The last event of this bar in the same voice.
    BarEnd,
    /// The event sounding at the same moment on the staff below, crossing into the
    /// next part: in the same voice if that bar uses it, otherwise voice 1.
    StaffDown,
    /// The event sounding at the same moment on the staff above.
    StaffUp,
    /// The event sounding at the same moment on the first staff of the next part.
    PartDown,
    /// The event sounding at the same moment on the first staff of the previous part.
    PartUp,
    /// The event sounding at the same moment in the next voice used in this bar of
    /// this staff (voice 2 after voice 1).
    NextVoice,
    /// The event sounding at the same moment in the previous voice used in this bar.
    PreviousVoice,
    /// The first event of the score on this staff and voice.
    ScoreStart,
    /// The last event of the score on this staff and voice.
    ScoreEnd,
}

impl Move {
    pub const ALL: [Move; 14] = [
        Move::Next,
        Move::Previous,
        Move::NextBar,
        Move::PreviousBar,
        Move::BarStart,
        Move::BarEnd,
        Move::StaffDown,
        Move::StaffUp,
        Move::PartDown,
        Move::PartUp,
        Move::NextVoice,
        Move::PreviousVoice,
        Move::ScoreStart,
        Move::ScoreEnd,
    ];
}

/// Where a move from `from` lands, or `None` at an edge of the score (no next event,
/// no staff below, no other voice) or if `from` does not exist. Moves to the start or
/// end of a bar or the score return `from` itself when it is already there.
pub fn navigate(score: &Score, from: EventId, m: Move) -> Option<EventId> {
    let loc = score.event_loc(from)?;
    let index = score.measure_index(loc.measure)?;
    let offset = score.event_offset(from)?;
    match m {
        Move::Next => {
            if let Some(n) = score.next_in_voice(from) {
                return Some(n);
            }
            let v = score.voice(loc.staff, loc.measure, loc.voice)?;
            if v.back() != Some(&from) {
                return None;
            }
            (index + 1..score.measure_count())
                .find_map(|i| first_in(score, loc.staff, i, loc.voice))
        }
        Move::Previous => {
            if let Some(p) = score.prev_in_voice(from) {
                return Some(p);
            }
            let v = score.voice(loc.staff, loc.measure, loc.voice)?;
            if v.front() != Some(&from) {
                return None;
            }
            (0..index)
                .rev()
                .find_map(|i| last_in(score, loc.staff, i, loc.voice))
        }
        Move::NextBar => {
            let i = index + 1;
            (i < score.measure_count()).then_some(())?;
            first_in(score, loc.staff, i, loc.voice).or_else(|| first_in(score, loc.staff, i, 1))
        }
        Move::PreviousBar => {
            let i = index.checked_sub(1)?;
            first_in(score, loc.staff, i, loc.voice).or_else(|| first_in(score, loc.staff, i, 1))
        }
        Move::BarStart => first_in(score, loc.staff, index, loc.voice),
        Move::BarEnd => last_in(score, loc.staff, index, loc.voice),
        Move::StaffDown | Move::StaffUp => {
            let staves: Vec<StaffId> = score.staves().map(|s| s.id).collect();
            let at = staves.iter().position(|s| *s == loc.staff)?;
            let to = if m == Move::StaffDown {
                staves.get(at + 1)?
            } else {
                staves.get(at.checked_sub(1)?)?
            };
            sounding_on(score, *to, index, offset, loc.voice)
        }
        Move::PartDown | Move::PartUp => {
            let part = score.staff(loc.staff)?.part;
            let parts: Vec<_> = score.parts().collect();
            let at = parts.iter().position(|p| p.id == part)?;
            let to = if m == Move::PartDown {
                parts.get(at + 1)?
            } else {
                parts.get(at.checked_sub(1)?)?
            };
            sounding_on(score, *to.staves.front()?, index, offset, loc.voice)
        }
        Move::NextVoice | Move::PreviousVoice => {
            let sm = score.staff_measure(loc.staff, loc.measure)?;
            let voice = if m == Move::NextVoice {
                sm.voices.range(loc.voice + 1..).next()?.0
            } else {
                sm.voices.range(..loc.voice).next_back()?.0
            };
            covering(score, loc.staff, index, *voice, offset).map(|(e, _)| e)
        }
        Move::ScoreStart => {
            (0..score.measure_count()).find_map(|i| first_in(score, loc.staff, i, loc.voice))
        }
        Move::ScoreEnd => (0..score.measure_count())
            .rev()
            .find_map(|i| last_in(score, loc.staff, i, loc.voice)),
    }
}

/// The first event of a voice in a bar, if the bar uses the voice.
fn first_in(score: &Score, staff: StaffId, index: usize, voice: u8) -> Option<EventId> {
    let m = score.measure_id_at(index)?;
    score.voice(staff, m, voice)?.front().copied()
}

fn last_in(score: &Score, staff: StaffId, index: usize, voice: u8) -> Option<EventId> {
    let m = score.measure_id_at(index)?;
    score.voice(staff, m, voice)?.back().copied()
}

/// The event sounding at `offset` on another staff: in `voice` if that bar uses it,
/// otherwise in voice 1.
fn sounding_on(
    score: &Score,
    staff: StaffId,
    index: usize,
    offset: Fraction,
    voice: u8,
) -> Option<EventId> {
    covering(score, staff, index, voice, offset)
        .or_else(|| covering(score, staff, index, 1, offset))
        .map(|(e, _)| e)
}

/// The event of a voice that sounds at `offset` (starts at or before it and ends
/// after it), and its start.
pub(crate) fn covering(
    score: &Score,
    staff: StaffId,
    index: usize,
    voice: u8,
    offset: Fraction,
) -> Option<(EventId, Fraction)> {
    let m = score.measure_id_at(index)?;
    let mut pos = Fraction::ZERO;
    for e in score.voice(staff, m, voice)? {
        let d = score.event_duration(score.event(*e)?);
        if offset < pos + d {
            return Some((*e, pos));
        }
        pos += d;
    }
    None
}

/// A point in time in one voice of one staff: where fast entry writes next (DESIGN
/// §4.5). It may sit inside an event, and at the very end of the score (after the
/// last bar), where nothing can be written until bars are added. Carets are not part
/// of the score; after an edit, [`Caret::is_valid`] says whether one still fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Caret {
    pub staff: StaffId,
    /// Voice 1 to 4. The bar need not use it yet: writing there starts it.
    pub voice: u8,
    pub measure: MeasureId,
    /// From the start of the bar, in whole notes.
    pub offset: Fraction,
}

impl Caret {
    /// At the start of an event.
    pub fn at_event(score: &Score, id: EventId) -> Option<Caret> {
        let loc = score.event_loc(id)?;
        Some(Caret {
            staff: loc.staff,
            voice: loc.voice,
            measure: loc.measure,
            offset: score.event_offset(id)?,
        })
    }

    /// Just after an event: the position after it, which is the start of the next bar
    /// when the event ends its bar (or the end of the score after the last bar).
    pub fn after_event(score: &Score, id: EventId) -> Option<Caret> {
        let start = Caret::at_event(score, id)?;
        start.advance(score, score.event_duration(score.event(id)?))
    }

    /// At the start of a bar.
    pub fn at_bar(score: &Score, staff: StaffId, voice: u8, index: usize) -> Option<Caret> {
        score.staff(staff)?;
        Some(Caret {
            staff,
            voice,
            measure: score.measure_id_at(index)?,
            offset: Fraction::ZERO,
        })
    }

    /// Whether the caret fits the score: its staff and bar exist, the voice is 1 to
    /// 4, and it is inside the bar (or at the end of the last bar).
    pub fn is_valid(&self, score: &Score) -> bool {
        let Some(index) = score.measure_index(self.measure) else {
            return false;
        };
        let len = score.measure_length(index);
        score.staff(self.staff).is_some()
            && (1..=crate::model::MAX_VOICES).contains(&self.voice)
            && !self.offset.is_negative()
            && (self.offset < len || (self.offset == len && index + 1 == score.measure_count()))
    }

    /// The bar's index in the score.
    pub fn measure_index(&self, score: &Score) -> Option<usize> {
        score.measure_index(self.measure)
    }

    /// Whether the caret is at the end of the score, after the last bar.
    pub fn is_at_end(&self, score: &Score) -> bool {
        self.measure_index(score).is_some_and(|i| {
            i + 1 == score.measure_count() && self.offset == score.measure_length(i)
        })
    }

    /// The event of the caret's voice that sounds at the caret, and that event's
    /// start. `None` if the bar does not use the voice, or at the end of the score.
    pub fn event(&self, score: &Score) -> Option<(EventId, Fraction)> {
        covering(
            score,
            self.staff,
            self.measure_index(score)?,
            self.voice,
            self.offset,
        )
    }

    /// Moves forward by `length` (whole notes), crossing bar lines. `None` if that
    /// would go past the end of the score.
    pub fn advance(&self, score: &Score, length: Fraction) -> Option<Caret> {
        if length.is_negative() {
            return self.retreat(score, -length);
        }
        let mut index = self.measure_index(score)?;
        let mut offset = self.offset + length;
        loop {
            let len = score.measure_length(index);
            if offset < len || (offset == len && index + 1 == score.measure_count()) {
                break;
            }
            if index + 1 >= score.measure_count() {
                return None;
            }
            offset -= len;
            index += 1;
        }
        Some(Caret {
            measure: score.measure_id_at(index)?,
            offset,
            ..*self
        })
    }

    /// Moves back by `length`, crossing bar lines. `None` if that would go before the
    /// start of the score.
    pub fn retreat(&self, score: &Score, length: Fraction) -> Option<Caret> {
        if length.is_negative() {
            return self.advance(score, -length);
        }
        let mut index = self.measure_index(score)?;
        let mut offset = self.offset - length;
        while offset.is_negative() {
            index = index.checked_sub(1)?;
            offset += score.measure_length(index);
        }
        Some(Caret {
            measure: score.measure_id_at(index)?,
            offset,
            ..*self
        })
    }
}
