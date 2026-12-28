//! How music is written out for a reader: which notes show an accidental, how notes
//! are beamed, where a note sits on the staff and which way its stem goes.
//!
//! These are shared by everything that writes notation (MusicXML export now, the
//! renderer in M4), so they always agree. The score itself holds none of this: it
//! is worked out from the music each time.

use std::collections::HashMap;

use crate::{
    BaseValue, Clef, EventId, Fraction, KeySignature, MeasureKind, NoteId, NoteValue, Score,
    SpelledPitch, StaffId, Step, TimeSignature, Transposition,
};

/// Number of flags (and so beams) on a note of this value.
pub fn flags(value: NoteValue) -> u8 {
    match value.base {
        BaseValue::Breve | BaseValue::Whole | BaseValue::Half | BaseValue::Quarter => 0,
        BaseValue::Eighth => 1,
        BaseValue::Sixteenth => 2,
        BaseValue::ThirtySecond => 3,
        BaseValue::SixtyFourth => 4,
        BaseValue::OneHundredTwentyEighth => 5,
    }
}

/// The alteration a key gives a step: sharps are added in the order F C G D A E B,
/// flats in the reverse order; past seven, the cycle starts again with doubles.
pub fn key_alter(key: KeySignature, step: Step) -> i8 {
    const SHARPS: [Step; 7] = [
        Step::F,
        Step::C,
        Step::G,
        Step::D,
        Step::A,
        Step::E,
        Step::B,
    ];
    let order = SHARPS.iter().position(|s| *s == step).expect("all steps") as i32;
    let f = key.fifths as i32;
    if f >= 0 {
        ((f - order + 6) / 7) as i8
    } else {
        -(((-f) - (6 - order) + 6) / 7) as i8
    }
}

/// Whether a note continues a tie from the event before it in its voice.
fn is_tie_target(score: &Score, event: EventId, note: NoteId) -> bool {
    score
        .prev_in_voice(event)
        .and_then(|p| score.event(p))
        .is_some_and(|p| p.notes().any(|n| n.tie_to == Some(note)))
}

/// Which notes of one staff in one bar show an accidental, and which: the
/// alteration of the written pitch (`-1` flat, `0` natural, `1` sharp, ...).
///
/// The usual rule: an alteration holds for the rest of the bar at that staff
/// position (step and octave), in every voice, starting from the key signature; a
/// note continuing a tie shows none. Pitches are written pitches, so `t` is the
/// part's transposition.
pub fn accidentals(
    score: &Score,
    staff: StaffId,
    measure_index: usize,
    t: Transposition,
) -> HashMap<NoteId, i8> {
    let mut out = HashMap::new();
    let Some(sm) = score
        .measure_id_at(measure_index)
        .and_then(|m| score.staff_measure(staff, m))
    else {
        return out;
    };
    let key = t.written_key(score.key_signature_at(measure_index));
    let mut timeline: Vec<(Fraction, u8, EventId)> = Vec::new();
    for (v, events) in sm.voices.iter() {
        let mut pos = Fraction::ZERO;
        for e in events {
            timeline.push((pos, *v, *e));
            if let Some(ev) = score.event(*e) {
                pos += score.event_duration(ev);
            }
        }
    }
    timeline.sort_by_key(|(pos, v, _)| (*pos, *v));
    let mut state: HashMap<(Step, i8), i8> = HashMap::new();
    for (_, _, e) in timeline {
        let Some(ev) = score.event(e) else {
            continue;
        };
        for n in ev.notes() {
            if is_tie_target(score, e, n.id) {
                continue;
            }
            let p = t.written(n.pitch);
            let current = *state
                .get(&(p.step, p.octave))
                .unwrap_or(&key_alter(key, p.step));
            if p.alter != current {
                out.insert(n.id, p.alter);
                state.insert((p.step, p.octave), p.alter);
            }
        }
    }
    out
}

/// One beam's part in a note, as MusicXML names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beam {
    Begin,
    Continue,
    End,
    /// A short beam pointing forward, on a note with more beams than its neighbours.
    ForwardHook,
    /// The same, pointing back.
    BackwardHook,
}

/// The beams on each event of one voice in one bar, as `(level, part)` pairs
/// (level 1 is the eighth beam); an empty list for an event with no beams.
///
/// Notes of an eighth or shorter are beamed in runs within a beat, or within a
/// tuplet; a rest or a longer note breaks a run, and a run of one note keeps its
/// flags. A pickup's beats are counted back from the end of a full bar. `time` is
/// the time signature in force and `kind` the bar's kind.
pub fn beams(
    score: &Score,
    events: &[EventId],
    time: TimeSignature,
    kind: MeasureKind,
) -> Vec<Vec<(u8, Beam)>> {
    let evs: Vec<_> = events
        .iter()
        .map(|e| score.event(*e).expect("event exists"))
        .collect();
    let mut out: Vec<Vec<(u8, Beam)>> = evs.iter().map(|_| Vec::new()).collect();
    let shift = match kind {
        MeasureKind::Pickup { length } if time.bar_length() > length => time.bar_length() - length,
        _ => Fraction::ZERO,
    };
    let beat = time.beat_length();
    #[derive(PartialEq, Clone, Copy)]
    enum Group {
        Beat(i64),
        Tuplet(crate::TupletId),
    }
    let mut pos = Fraction::ZERO;
    let mut runs: Vec<(Group, Vec<usize>)> = Vec::new();
    let mut last_beamable = false;
    for (i, ev) in evs.iter().enumerate() {
        let group = match ev.tuplet {
            Some(t) => Group::Tuplet(t),
            None => Group::Beat(((pos + shift) / beat).floor()),
        };
        pos += score.event_duration(ev);
        if ev.is_rest() || flags(ev.value) == 0 {
            last_beamable = false;
            continue;
        }
        match runs.last_mut() {
            Some((g, members)) if last_beamable && *g == group => members.push(i),
            _ => runs.push((group, vec![i])),
        }
        last_beamable = true;
    }
    for (_, members) in runs.into_iter().filter(|(_, m)| m.len() > 1) {
        let f: Vec<u8> = members.iter().map(|&i| flags(evs[i].value)).collect();
        let n = members.len();
        for level in 1..=*f.iter().max().expect("non-empty") {
            for (k, &i) in members.iter().enumerate() {
                if f[k] < level {
                    continue;
                }
                let prev = k > 0 && f[k - 1] >= level;
                let next = k + 1 < n && f[k + 1] >= level;
                let part = match (prev, next) {
                    (true, true) => Beam::Continue,
                    (false, true) => Beam::Begin,
                    (true, false) => Beam::End,
                    (false, false) if k + 1 < n => Beam::ForwardHook,
                    (false, false) => Beam::BackwardHook,
                };
                out[i].push((level, part));
            }
        }
    }
    out
}

/// Where a written pitch sits on a five-line staff in this clef: in steps (lines
/// and spaces) above the middle line, so the middle line is 0, the top line 4 and
/// the bottom line -4.
pub fn staff_position(written: SpelledPitch, clef: Clef) -> i32 {
    // The middle line's pitch, as octave * 7 + step.
    let middle = match clef {
        Clef::Treble | Clef::Percussion => 4 * 7 + 6, // B4
        Clef::Treble8vb => 3 * 7 + 6,                 // B3
        Clef::Bass => 3 * 7 + 1,                      // D3
        Clef::Alto => 4 * 7,                          // C4
        Clef::Tenor => 3 * 7 + 5,                     // A3
    };
    written.diatonic_index() - middle
}

/// Whether stems point up, for a note, chord or beamed group whose notes sit at
/// `positions` (from [`staff_position`]).
///
/// With several voices in the staff in this bar, voice 1 and other odd voices point
/// up and even voices down. Alone, the note farthest from the middle line decides:
/// stems go up when it is below the middle line, and down when it is above it or
/// when the farthest notes above and below are equally far (so a note on the middle
/// line points down).
pub fn stem_up(positions: &[i32], voice: u8, several_voices: bool) -> bool {
    if several_voices {
        return voice % 2 == 1;
    }
    let (Some(lo), Some(hi)) = (positions.iter().min(), positions.iter().max()) else {
        return false;
    };
    hi + lo < 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_alterations_follow_the_circle_of_fifths() {
        let k = |f| KeySignature::new(f, None);
        assert_eq!(key_alter(k(0), Step::F), 0);
        assert_eq!(key_alter(k(1), Step::F), 1);
        assert_eq!(key_alter(k(1), Step::C), 0);
        assert_eq!(key_alter(k(7), Step::B), 1);
        assert_eq!(key_alter(k(8), Step::F), 2);
        assert_eq!(key_alter(k(-1), Step::B), -1);
        assert_eq!(key_alter(k(-1), Step::E), 0);
        assert_eq!(key_alter(k(-7), Step::F), -1);
        assert_eq!(key_alter(k(-8), Step::B), -2);
    }

    #[test]
    fn flags_count_beams() {
        assert_eq!(flags(NoteValue::new(BaseValue::Quarter, 1)), 0);
        assert_eq!(flags(NoteValue::new(BaseValue::Eighth, 0)), 1);
        assert_eq!(flags(NoteValue::new(BaseValue::ThirtySecond, 0)), 3);
    }

    #[test]
    fn staff_positions_by_clef() {
        let p = |s: &str| s.parse::<SpelledPitch>().unwrap();
        assert_eq!(staff_position(p("B4"), Clef::Treble), 0);
        assert_eq!(staff_position(p("F5"), Clef::Treble), 4);
        assert_eq!(staff_position(p("E4"), Clef::Treble), -4);
        assert_eq!(staff_position(p("C4"), Clef::Treble), -6);
        assert_eq!(staff_position(p("D3"), Clef::Bass), 0);
        assert_eq!(staff_position(p("G2"), Clef::Bass), -4);
        assert_eq!(staff_position(p("C4"), Clef::Alto), 0);
        assert_eq!(staff_position(p("A3"), Clef::Tenor), 0);
        assert_eq!(staff_position(p("D4"), Clef::Tenor), 3);
        assert_eq!(staff_position(p("B3"), Clef::Treble8vb), 0);
        // Accidentals do not move a note on the staff.
        assert_eq!(staff_position(p("Bb4"), Clef::Treble), 0);
    }

    #[test]
    fn stems_by_the_farthest_note_or_by_voice() {
        assert!(stem_up(&[-3], 1, false));
        assert!(!stem_up(&[0], 1, false));
        assert!(!stem_up(&[2], 1, false));
        // A chord: the bottom note is farther from the middle than the top one.
        assert!(stem_up(&[-5, 1], 1, false));
        assert!(!stem_up(&[-2, 4], 1, false));
        // Equally far: down.
        assert!(!stem_up(&[-3, 3], 1, false));
        // Several voices: by voice, whatever the pitch.
        assert!(stem_up(&[6], 1, true));
        assert!(!stem_up(&[-6], 2, true));
        assert!(stem_up(&[0], 3, true));
    }
}
