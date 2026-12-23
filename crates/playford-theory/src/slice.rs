//! Slices: the notes sounding across every staff, from one change to the next.
//!
//! A new slice starts wherever any note starts or stops, and at every bar line, so
//! the notes sounding never change inside one. Each sounding note keeps its IDs, so
//! everything worked out from a slice can point back at the notes it came from.

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;

use playford_core::{
    DEFAULT_KEY, EventId, Fraction, KeySignature, NoteId, PartId, Score, SpelledPitch, StaffId,
    TimeSignature,
};
use serde::Serialize;

use crate::name::PitchName;

/// A note sounding in a slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Sounding {
    pub note: NoteId,
    pub event: EventId,
    pub part: PartId,
    pub staff: StaffId,
    pub voice: u8,
    /// Concert pitch.
    pub pitch: SpelledPitch,
    /// Struck at the start of this slice, not held from an earlier one or tied in.
    pub attacked: bool,
    /// Place in its chord counting from the top note (0), and how many notes the chord
    /// has (1 for a single note).
    pub rank: u8,
    pub chord_size: u8,
}

impl Sounding {
    /// The line the note belongs to: its staff, voice and place in a chord.
    pub fn line(&self) -> Line {
        Line {
            staff: self.staff,
            voice: self.voice,
            rank: self.rank,
        }
    }
}

/// A strand of the texture: one voice of one staff, or one place in that voice's
/// chords counting from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Line {
    pub staff: StaffId,
    pub voice: u8,
    pub rank: u8,
}

/// The notes sounding over one stretch of time.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Slice {
    /// In whole notes from the start of the score.
    pub start: Fraction,
    pub end: Fraction,
    /// Index of the bar it is in, and where in the bar it starts.
    pub measure: usize,
    pub offset: Fraction,
    /// Lowest first; never empty.
    pub notes: Vec<Sounding>,
}

impl Slice {
    pub fn duration(&self) -> Fraction {
        self.end - self.start
    }

    /// The distinct pitch names sounding, lowest first.
    pub fn names(&self) -> Vec<PitchName> {
        let mut seen = HashSet::new();
        self.notes
            .iter()
            .map(|n| PitchName::of(n.pitch))
            .filter(|n| seen.insert(*n))
            .collect()
    }

    /// The lowest note.
    pub fn bass(&self) -> &Sounding {
        &self.notes[0]
    }

    /// Whether any note is struck at the start of the slice.
    pub fn has_attack(&self) -> bool {
        self.notes.iter().any(|n| n.attacked)
    }
}

/// What every bar's analysis needs, worked out once for the whole score: asking the
/// score bar by bar walks back to the last change each time.
#[derive(Clone, Debug)]
pub struct Bars {
    /// Where every bar starts, in whole notes, with the end of the score last.
    pub starts: Vec<Fraction>,
    /// The time and key signatures in force in each bar.
    pub times: Vec<TimeSignature>,
    pub keys: Vec<KeySignature>,
}

impl Bars {
    pub fn of(score: &Score) -> Bars {
        let mut starts = vec![Fraction::ZERO];
        let mut times = Vec::new();
        for (time, len) in score.measure_shapes() {
            let last = *starts.last().expect("never empty");
            starts.push(last + len);
            times.push(time);
        }
        let mut key = DEFAULT_KEY;
        let keys = score
            .measures()
            .map(|m| {
                if let Some(k) = m.key {
                    key = k;
                }
                key
            })
            .collect();
        Bars {
            starts,
            times,
            keys,
        }
    }
}

/// The slices of some bars (by index), in time order. Silent stretches have no slice.
pub fn slices(score: &Score, bars: Range<usize>) -> Vec<Slice> {
    slices_in(score, &Bars::of(score), bars)
}

/// [`slices`], with the bars already worked out.
pub fn slices_in(score: &Score, info: &Bars, bars: Range<usize>) -> Vec<Slice> {
    let starts = &info.starts;
    let bars = bars.start.min(score.measure_count())..bars.end.min(score.measure_count());
    let tied_in: HashSet<NoteId> = score
        .staves()
        .flat_map(|s| {
            score
                .measures()
                .filter_map(move |m| score.staff_measure(s.id, m.id))
        })
        .flat_map(|sm| sm.voices.values().flat_map(|v| v.iter()))
        .filter_map(|e| score.event(*e))
        .flat_map(|e| e.notes().filter_map(|n| n.tie_to))
        .collect();

    // Every note in the bars, with where it starts and ends.
    let mut spans: Vec<(Fraction, Fraction, Sounding)> = Vec::new();
    let mut cuts: BTreeSet<Fraction> = bars.clone().map(|i| starts[i]).collect();
    cuts.insert(starts[bars.end]);
    for staff in score.staves() {
        for index in bars.clone() {
            let Some(mid) = score.measure_id_at(index) else {
                continue;
            };
            let Some(sm) = score.staff_measure(staff.id, mid) else {
                continue;
            };
            for (&voice, events) in &sm.voices {
                let mut at = starts[index];
                for id in events {
                    let Some(ev) = score.event(*id) else { continue };
                    let len = score.event_duration(ev);
                    let mut notes: Vec<_> = ev.notes().collect();
                    notes.sort_by_key(|n| std::cmp::Reverse(n.pitch.midi()));
                    let size = notes.len().min(u8::MAX as usize) as u8;
                    for (rank, n) in notes.iter().enumerate() {
                        spans.push((
                            at,
                            at + len,
                            Sounding {
                                note: n.id,
                                event: ev.id,
                                part: staff.part,
                                staff: staff.id,
                                voice,
                                pitch: n.pitch,
                                attacked: !tied_in.contains(&n.id),
                                rank: rank.min(u8::MAX as usize) as u8,
                                chord_size: size,
                            },
                        ));
                    }
                    if !notes.is_empty() {
                        cuts.insert(at);
                        cuts.insert(at + len);
                    }
                    at += len;
                }
            }
        }
    }
    spans.sort_by_key(|s| s.0);

    let order: Vec<StaffId> = score.staves().map(|s| s.id).collect();
    let staff_order = |s: StaffId| order.iter().position(|x| *x == s).unwrap_or(usize::MAX);
    let cuts: Vec<Fraction> = cuts.into_iter().collect();
    let mut out = Vec::new();
    let mut active: Vec<(Fraction, Fraction, Sounding)> = Vec::new();
    let mut next = 0;
    let mut measure = bars.start;
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        active.retain(|s| s.1 > a);
        while next < spans.len() && spans[next].0 <= a {
            if spans[next].1 > a {
                active.push(spans[next]);
            }
            next += 1;
        }
        if active.is_empty() {
            continue;
        }
        while measure + 1 < bars.end && starts[measure + 1] <= a {
            measure += 1;
        }
        let mut notes: Vec<Sounding> = active
            .iter()
            .map(|(start, _, s)| Sounding {
                attacked: s.attacked && *start == a,
                ..*s
            })
            .collect();
        notes.sort_by_key(|n| {
            (
                n.pitch.midi(),
                std::cmp::Reverse(staff_order(n.staff)),
                std::cmp::Reverse(n.voice),
            )
        });
        out.push(Slice {
            start: a,
            end: b,
            measure,
            offset: a - starts[measure],
            notes,
        });
    }
    out
}
