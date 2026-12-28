//! Standard MIDI File export (format 1), for hearing a score in other programs before
//! Playford can play it (DESIGN §10, M2 phase A).
//!
//! - Track 1 is the conductor track: the title, time and key signatures, and tempo marks
//!   (quarter = 120 when the score has none).
//! - Each part gets its own track and channel, in score order, skipping channel 10
//!   (General MIDI percussion); past 15 parts, channels are shared. Its program is the
//!   instrument's General MIDI program from the instrument table, or piano.
//! - Notes sound at concert pitch, which is how Playford stores them, so transposing
//!   parts need no adjustment. Tied notes become one note ([`Score::sounding`], which
//!   playback reads too). Every note has the same
//!   velocity, since the model has no dynamics yet.
//! - Times are in ticks of [`TICKS_PER_QUARTER`] per quarter note; tuplet notes that
//!   fall between ticks are rounded to the nearest one.

use playford_core::{Fraction, Mode, Part, Score, Sounding, Tempo, instrument};

pub const TICKS_PER_QUARTER: u16 = 480;

/// Velocity of every note.
const VELOCITY: u8 = 80;

/// The MIDI channels parts are given, in order: every channel but 10 (index 9).
pub(crate) const CHANNELS: [u8; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15];

/// Writes the score as a Standard MIDI File.
pub fn export(score: &Score) -> Vec<u8> {
    let starts = measure_starts(score);
    let sounding = score.sounding();
    let mut tracks = vec![conductor(score, &starts)];
    for (i, part) in score.parts().enumerate() {
        tracks.push(part_track(part, CHANNELS[i % CHANNELS.len()], &sounding));
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(tracks.len().min(u16::MAX as usize) as u16).to_be_bytes());
    out.extend_from_slice(&TICKS_PER_QUARTER.to_be_bytes());
    for t in tracks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(t.len() as u32).to_be_bytes());
        out.extend_from_slice(&t);
    }
    out
}

/// Where each measure starts, in whole notes from the start of the score, with the
/// end of the score last.
fn measure_starts(score: &Score) -> Vec<Fraction> {
    let mut starts = vec![Fraction::ZERO];
    for (_, len) in score.measure_shapes() {
        let last = *starts.last().expect("never empty");
        starts.push(last + len);
    }
    starts
}

/// A position in whole notes as ticks, rounded to the nearest tick.
fn ticks(pos: Fraction) -> u64 {
    let whole = i128::from(TICKS_PER_QUARTER) * 4;
    let (n, d) = (i128::from(pos.numer()), i128::from(pos.denom()));
    let t = (2 * n * whole + d) / (2 * d);
    t.clamp(0, i128::from(u32::MAX)) as u64
}

/// Timed events of one track, written in time order; at the same time, lower `order`
/// first (note-offs before note-ons, so a repeated note is not cut short).
#[derive(Default)]
struct Track {
    events: Vec<(u64, u8, Vec<u8>)>,
}

impl Track {
    fn push(&mut self, at: u64, order: u8, bytes: Vec<u8>) {
        self.events.push((at, order, bytes));
    }

    fn meta(&mut self, at: u64, kind: u8, data: &[u8]) {
        let mut bytes = vec![0xFF, kind];
        vlq(&mut bytes, data.len() as u64);
        bytes.extend_from_slice(data);
        self.push(at, 0, bytes);
    }

    fn finish(mut self) -> Vec<u8> {
        self.events.sort_by_key(|(at, order, _)| (*at, *order));
        let end = self.events.last().map_or(0, |e| e.0);
        let mut out = Vec::new();
        let mut now = 0;
        for (at, _, bytes) in self.events {
            vlq(&mut out, at - now);
            out.extend_from_slice(&bytes);
            now = at;
        }
        vlq(&mut out, end - now);
        out.extend_from_slice(&[0xFF, 0x2F, 0x00]);
        out
    }
}

/// A variable-length quantity: seven bits a byte, high bit set on all but the last.
fn vlq(out: &mut Vec<u8>, mut n: u64) {
    let mut bytes = vec![(n & 0x7F) as u8];
    n >>= 7;
    while n > 0 {
        bytes.push((n & 0x7F) as u8 | 0x80);
        n >>= 7;
    }
    bytes.reverse();
    out.extend_from_slice(&bytes);
}

/// Microseconds per quarter note at a tempo, as MIDI's tempo meta event holds it.
fn micros_per_quarter(tempo: &Tempo) -> u32 {
    let quarters = tempo.whole_notes_per_minute() * Fraction::from_int(4);
    let (n, d) = (i128::from(quarters.numer()), i128::from(quarters.denom()));
    let us = (60_000_000 * d + n / 2) / n;
    us.clamp(1, 0xFF_FFFF) as u32
}

fn text_bytes(s: &str) -> Vec<u8> {
    s.as_bytes().iter().take(0xFFFF).copied().collect()
}

fn conductor(score: &Score, starts: &[Fraction]) -> Vec<u8> {
    let mut t = Track::default();
    if let Some(title) = &score.metadata().title {
        t.meta(0, 0x03, &text_bytes(title));
    }
    for (i, m) in score.measures().enumerate() {
        let at = ticks(starts[i]);
        if let Some(time) = m.time {
            let power = time.denominator.trailing_zeros() as u8;
            t.meta(at, 0x58, &[time.numerator, power, 24, 8]);
        }
        if let Some(key) = m.key {
            let minor = u8::from(key.mode == Some(Mode::Minor));
            t.meta(at, 0x59, &[key.fifths as u8, minor]);
        }
        let tempo = match (&m.tempo, i) {
            (Some(tempo), _) => Some(tempo.clone()),
            (None, 0) => Some(Tempo::DEFAULT),
            (None, _) => None,
        };
        if let Some(tempo) = tempo {
            let us = micros_per_quarter(&tempo).to_be_bytes();
            t.meta(at, 0x51, &us[1..]);
        }
    }
    t.finish()
}

fn part_track(part: &Part, channel: u8, sounding: &[Sounding]) -> Vec<u8> {
    let mut t = Track::default();
    t.meta(0, 0x03, &text_bytes(&part.name));
    let program = instrument::for_part(part).map_or(0, |i| i.program);
    t.push(0, 0, vec![0xC0 | channel, program & 0x7F]);
    for n in sounding.iter().filter(|n| n.part == part.id) {
        t.push(ticks(n.start), 1, vec![0x90 | channel, n.key, VELOCITY]);
        t.push(ticks(n.end), 0, vec![0x80 | channel, n.key, 0]);
    }
    t.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantities_and_tempos_are_encoded_as_midi_does() {
        let enc = |n| {
            let mut v = Vec::new();
            vlq(&mut v, n);
            v
        };
        assert_eq!(enc(0), [0x00]);
        assert_eq!(enc(0x7F), [0x7F]);
        assert_eq!(enc(0x80), [0x81, 0x00]);
        assert_eq!(enc(0x0FFF_FFFF), [0xFF, 0xFF, 0xFF, 0x7F]);
        assert_eq!(micros_per_quarter(&Tempo::DEFAULT), 500_000);
        let dotted = Tempo::new(
            playford_core::NoteValue::new(playford_core::BaseValue::Quarter, 1),
            60,
        );
        assert_eq!(micros_per_quarter(&dotted), 666_667);
        assert_eq!(ticks(Fraction::new(1, 12)), 160);
        assert_eq!(ticks(Fraction::new(1, 7)), 274);
    }
}
