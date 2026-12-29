//! A score as timed MIDI messages, and the sequencer that hands them out as time
//! passes. Neither needs sound hardware, so both are tested as plain code.

use std::collections::HashSet;

use playford_core::{EventId, Fraction, PartId, Score, StaffId, instrument};

/// The MIDI channels parts are given, in order, as MIDI export gives them: every
/// channel but 10 (index 9), which General MIDI keeps for percussion.
pub const CHANNELS: [u8; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15];

/// Velocity of every note, as in MIDI export, until the model has dynamics.
pub const VELOCITY: u8 = 80;

/// A MIDI channel message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    Program {
        channel: u8,
        program: u8,
    },
    NoteOn {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        key: u8,
    },
    /// Silence a channel at once (controller 123).
    AllNotesOff {
        channel: u8,
    },
}

impl Msg {
    /// The message as MIDI bytes.
    pub fn bytes(self) -> [u8; 3] {
        match self {
            Msg::Program { channel, program } => [0xC0 | channel, program & 0x7F, 0],
            Msg::NoteOn {
                channel,
                key,
                velocity,
            } => [0x90 | channel, key, velocity],
            Msg::NoteOff { channel, key } => [0x80 | channel, key, 0],
            Msg::AllNotesOff { channel } => [0xB0 | channel, 123, 0],
        }
    }

    /// How many of [`Msg::bytes`] are the message (a program change has two).
    pub fn len(self) -> usize {
        match self {
            Msg::Program { .. } => 2,
            _ => 3,
        }
    }

    /// Never true: every message has bytes. (For clippy's `len` rule.)
    pub fn is_empty(self) -> bool {
        false
    }
}

/// A message and when to send it, in seconds from the start of playback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timed {
    pub at: f64,
    pub msg: Msg,
}

/// Which parts are heard: none muted and none soloed hears them all; with any
/// soloed, only those.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mix {
    pub muted: HashSet<PartId>,
    pub solo: HashSet<PartId>,
}

impl Mix {
    pub fn audible(&self, part: PartId) -> bool {
        if self.solo.is_empty() {
            !self.muted.contains(&part)
        } else {
            self.solo.contains(&part)
        }
    }
}

/// What to play: a stretch of the score and the voice whose events playback
/// follows (the caret's, so the caret moves with the music).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// In whole notes from the start of the score.
    pub from: Fraction,
    /// The end, or `None` for the end of the score.
    pub to: Option<Fraction>,
    pub follow: Option<(StaffId, u8)>,
}

/// A score ready to play: its messages in time order, from the start of the span.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schedule {
    pub messages: Vec<Timed>,
    /// When the last note ends, in seconds from the start.
    pub end: f64,
    /// The followed voice's events and when each starts, in time order.
    pub follow: Vec<(f64, EventId)>,
    /// Every time something starts in a part that is heard, whatever its voice,
    /// with the first note (in score order) starting then, or the first rest if
    /// none: where the music is, moving with whichever part has the quickest
    /// notes. A note is chosen over a rest because a bar's rest is drawn in the
    /// middle of its bar, away from the beat it starts on.
    pub onsets: Vec<(f64, EventId)>,
    /// The channel each part plays on, in score order.
    pub channels: Vec<(PartId, u8)>,
}

impl Schedule {
    /// The messages that play `span` of `score` with `mix`. Notes that start
    /// before the span are not played; notes that run past its end are cut there.
    pub fn new(score: &Score, span: &Span, mix: &Mix) -> Schedule {
        let timeline = score.timeline();
        let zero = timeline.seconds(span.from);
        let secs = |at: Fraction| timeline.seconds(at) - zero;
        let to = span.to.map(secs);
        let mut s = Schedule::default();
        for (i, part) in score.parts().enumerate() {
            let channel = CHANNELS[i % CHANNELS.len()];
            s.channels.push((part.id, channel));
            let program = instrument::for_part(part).map_or(0, |i| i.program);
            s.messages.push(Timed {
                at: 0.0,
                msg: Msg::Program { channel, program },
            });
        }
        let channel_of = |part: PartId| {
            s.channels
                .iter()
                .find(|(p, _)| *p == part)
                .map(|(_, c)| *c)
                .expect("every part has a channel")
        };
        let mut notes = Vec::new();
        for n in score.sounding() {
            if n.start < span.from || span.to.is_some_and(|t| n.start >= t) {
                continue;
            }
            if !mix.audible(n.part) {
                continue;
            }
            let (on, mut off) = (secs(n.start), secs(n.end));
            if let Some(to) = to {
                off = off.min(to);
            }
            let channel = channel_of(n.part);
            notes.push(Timed {
                at: on,
                msg: Msg::NoteOn {
                    channel,
                    key: n.key,
                    velocity: VELOCITY,
                },
            });
            notes.push(Timed {
                at: off,
                msg: Msg::NoteOff {
                    channel,
                    key: n.key,
                },
            });
            s.end = s.end.max(off);
        }
        // In time order; at the same time, offs before ons, so a repeated note is
        // sounded again rather than cut short.
        notes.sort_by(|a, b| {
            a.at.total_cmp(&b.at).then_with(|| {
                matches!(a.msg, Msg::NoteOn { .. }).cmp(&matches!(b.msg, Msg::NoteOn { .. }))
            })
        });
        s.messages.extend(notes);
        // Play to the end of the span, or of the score, even past the last note
        // (a final rest is heard as silence).
        let score_end = score
            .measure_shapes()
            .iter()
            .fold(Fraction::ZERO, |end, (_, len)| end + *len);
        s.end = s.end.max(to.unwrap_or_else(|| secs(score_end)));
        let within = |at: Fraction| at >= span.from && span.to.is_none_or(|t| at < t);
        if let Some((staff, voice)) = span.follow {
            s.follow = followed(score, staff, voice)
                .into_iter()
                .filter(|(at, _)| within(*at))
                .map(|(at, e)| (secs(at), e))
                .collect();
        }
        let mut onsets: Vec<(Fraction, bool, usize, EventId)> = Vec::new();
        let rest = |e: EventId| score.event(e).is_none_or(|ev| ev.notes().next().is_none());
        let mut order = 0;
        for part in score.parts().filter(|p| mix.audible(p.id)) {
            for &staff in &part.staves {
                let voices: std::collections::BTreeSet<u8> = score
                    .measures()
                    .filter_map(|m| score.staff_measure(staff, m.id))
                    .flat_map(|sm| sm.voices.keys().copied())
                    .collect();
                for voice in voices {
                    for (at, e) in followed(score, staff, voice) {
                        if within(at) {
                            onsets.push((at, rest(e), order, e));
                        }
                    }
                    order += 1;
                }
            }
        }
        onsets.sort_by_key(|(at, rest, order, _)| (*at, *rest, *order));
        onsets.dedup_by_key(|(at, ..)| *at);
        s.onsets = onsets
            .into_iter()
            .map(|(at, .., e)| (secs(at), e))
            .collect();
        s
    }
}

/// Every event of one voice of a staff and where it starts, in time order.
fn followed(score: &Score, staff: StaffId, voice: u8) -> Vec<(Fraction, EventId)> {
    let starts = score.bar_starts();
    let mut out = Vec::new();
    for (i, m) in score.measures().enumerate() {
        let Some(events) = score
            .staff_measure(staff, m.id)
            .and_then(|sm| sm.voices.get(&voice))
        else {
            continue;
        };
        let mut pos = starts[i].0;
        for id in events {
            out.push((pos, *id));
            if let Some(ev) = score.event(*id) {
                pos += score.event_duration(ev);
            }
        }
    }
    out
}

/// Hands out a schedule's messages as time passes.
#[derive(Clone, Debug)]
pub struct Sequencer {
    schedule: Schedule,
    next: usize,
}

impl Sequencer {
    pub fn new(schedule: Schedule) -> Sequencer {
        Sequencer { schedule, next: 0 }
    }

    /// Sends every message due before `until` (seconds from the start) to `out`.
    pub fn due(&mut self, until: f64, mut out: impl FnMut(Msg)) {
        while let Some(t) = self.schedule.messages.get(self.next) {
            if t.at >= until {
                break;
            }
            out(t.msg);
            self.next += 1;
        }
    }

    /// Whether everything has been sent and the music has ended by `now`.
    pub fn finished(&self, now: f64) -> bool {
        self.next >= self.schedule.messages.len() && now >= self.schedule.end
    }

    /// Silences every channel the schedule uses: for stopping part-way.
    pub fn silence(&self, mut out: impl FnMut(Msg)) {
        for (_, channel) in &self.schedule.channels {
            out(Msg::AllNotesOff { channel: *channel });
        }
    }

    pub fn schedule(&self) -> &Schedule {
        &self.schedule
    }
}
