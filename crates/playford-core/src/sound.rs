//! What a score sounds like, in time: the notes that sound, with tied notes joined,
//! and a timeline from positions in whole notes to seconds at the score's tempo
//! marks. MIDI export and playback both read these, so a file and the app agree.

use std::collections::{HashMap, HashSet};

use crate::{EventId, Fraction, PartId, Score, Tempo};

/// A note that sounds: from the start of its event to the end of the last note
/// tied from it, at concert pitch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sounding {
    pub part: PartId,
    /// The event the note starts in.
    pub event: EventId,
    /// In whole notes from the start of the score.
    pub start: Fraction,
    pub end: Fraction,
    /// The MIDI key, 0 to 127.
    pub key: u8,
}

impl Score {
    /// Every note that sounds, part by part in score order; within a part, staff by
    /// staff, bar by bar, voice by voice, event by event, and a chord's notes in
    /// order. Notes tied into are not listed: the note they are tied from lasts
    /// through them.
    pub fn sounding(&self) -> Vec<Sounding> {
        let starts = self.bar_starts();
        let mut out = Vec::new();
        for part in self.parts() {
            let mut times: HashMap<EventId, (Fraction, Fraction)> = HashMap::new();
            let mut order: Vec<EventId> = Vec::new();
            for staff in part.staves.iter() {
                for (i, mid) in self.measures().map(|m| m.id).enumerate() {
                    let Some(sm) = self.staff_measure(*staff, mid) else {
                        continue;
                    };
                    for events in sm.voices.values() {
                        let mut pos = starts[i].0;
                        for id in events {
                            let Some(ev) = self.event(*id) else {
                                continue;
                            };
                            let len = self.event_duration(ev);
                            times.insert(*id, (pos, pos + len));
                            order.push(*id);
                            pos += len;
                        }
                    }
                }
            }
            let tied_into: HashSet<_> = order
                .iter()
                .filter_map(|id| self.event(*id))
                .flat_map(|ev| ev.notes().filter_map(|n| n.tie_to).collect::<Vec<_>>())
                .collect();
            for id in &order {
                let ev = self.event(*id).expect("listed");
                let (start, own_end) = times[id];
                for note in ev.notes() {
                    if tied_into.contains(&note.id) {
                        continue;
                    }
                    let mut end = own_end;
                    // Follow the tie chain to the last note.
                    let mut next = note.tie_to;
                    let mut seen = HashSet::new();
                    while let Some(n) = next {
                        if !seen.insert(n) {
                            break;
                        }
                        let Some(e) = self.note_event(n) else {
                            break;
                        };
                        if let Some(&(_, e_end)) = times.get(&e) {
                            end = e_end;
                        }
                        next = self.note(n).and_then(|x| x.tie_to);
                    }
                    out.push(Sounding {
                        part: part.id,
                        event: *id,
                        start,
                        end,
                        key: note.pitch.midi().clamp(0, 127) as u8,
                    });
                }
            }
        }
        out
    }

    /// The score's timeline: where each bar starts and how fast it goes.
    pub fn timeline(&self) -> Timeline {
        let mut tempo = Tempo::DEFAULT;
        let bars = self
            .bar_starts()
            .into_iter()
            .zip(self.measures())
            .map(|((whole, secs), m)| {
                if let Some(t) = &m.tempo {
                    tempo = t.clone();
                }
                let per_minute = tempo.whole_notes_per_minute();
                let per_whole = 60.0 * per_minute.denom() as f64 / per_minute.numer() as f64;
                (whole, secs, per_whole)
            })
            .collect();
        Timeline { bars }
    }
}

/// Positions in whole notes to seconds and back, bar by bar: a tempo mark holds
/// from the start of its bar, and quarter = 120 before the first.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    /// Each bar's start in whole notes and in seconds, and its seconds per whole note.
    bars: Vec<(Fraction, f64, f64)>,
}

impl Timeline {
    /// The bar a position falls in (the last bar for positions past the end).
    fn bar_at(&self, at: Fraction) -> Option<&(Fraction, f64, f64)> {
        let i = self.bars.partition_point(|b| b.0 <= at);
        self.bars.get(i.checked_sub(1)?)
    }

    /// Seconds from the start of the score to a position.
    pub fn seconds(&self, at: Fraction) -> f64 {
        match self.bar_at(at) {
            Some(&(whole, secs, per_whole)) => secs + to_f64(at - whole) * per_whole,
            None => 0.0,
        }
    }

    /// The bar index sounding at a time in seconds, and how far into it in whole
    /// notes (in floating point: for following playback, not for editing).
    pub fn at_seconds(&self, secs: f64) -> Option<(usize, f64)> {
        let i = self.bars.partition_point(|b| b.1 <= secs).checked_sub(1)?;
        let (_, start, per_whole) = self.bars[i];
        Some((i, (secs - start) / per_whole))
    }
}

fn to_f64(f: Fraction) -> f64 {
    f.numer() as f64 / f.denom() as f64
}
