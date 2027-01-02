//! Describing a score in words (DESIGN §8), for screen readers, for reading a score
//! from the command line, and for models.
//!
//! Pitches and values are spelled out in words ("C sharp 5, dotted quarter") because
//! screen readers do not all read ♯ and ♭ well. Transposing parts are described at
//! written pitch, as the player reads them, unless [`PitchSpelling::Concert`] is asked
//! for. Filler and explicit rests are both just rests.
//!
//! An event can be described on its own or relative to the one described before it:
//! then what the event is comes first, followed only by what changed (part, staff,
//! voice, bar, and the beat unless the step was to the very next event). That is
//! what a person stepping through the music needs to hear.

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::CommandError;
use crate::fraction::Fraction;
use crate::ids::{EventId, MeasureId, NoteId, PartId, SlurId, StaffId, TupletId};
use crate::model::{Event, Score};
use crate::navigate::Caret;
use crate::pitch::SpelledPitch;
use crate::resolve::format_beat_in;
use crate::values::{Clef, KeySignature, MeasureKind, Mode, TimeSignature, Transposition};

/// How much to say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verbosity {
    /// What is needed to follow along: counts instead of lists for ranges of bars,
    /// and only what changed when stepping from one event to the next.
    #[default]
    Brief,
    /// Everything, every time.
    Full,
}

/// Which pitch to give for transposing parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PitchSpelling {
    /// The pitch the player reads.
    #[default]
    Written,
    /// The pitch that sounds, as the score stores it and commands take it.
    Concert,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct DescribeOptions {
    #[serde(default)]
    pub verbosity: Verbosity,
    #[serde(default)]
    pub pitch: PitchSpelling,
}

/// What to describe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Target {
    /// The score as a whole: title, parts, length, meter and key.
    Score,
    Event {
        event: EventId,
    },
    /// One note, and the chord it belongs to.
    Note {
        note: NoteId,
    },
    /// A range of bars, `first` to `last` inclusive, on the given staves (all staves
    /// if none are given).
    Bars {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        staves: Vec<StaffId>,
        first: MeasureId,
        last: MeasureId,
    },
    /// Where a caret is, and what it is at.
    Caret {
        caret: Caret,
    },
}

/// Describes a target in words.
pub fn describe(
    score: &Score,
    target: &Target,
    opts: DescribeOptions,
) -> Result<String, CommandError> {
    match target {
        Target::Score => Ok(describe_score(score, opts)),
        Target::Event { event } => describe_event(score, *event, opts)
            .map(|d| d.text(opts.verbosity, None))
            .ok_or_else(|| CommandError::not_found(format!("event {event}"))),
        Target::Note { note } => describe_note(score, *note, opts),
        Target::Bars {
            staves,
            first,
            last,
        } => describe_bars(score, staves, *first, *last, opts),
        Target::Caret { caret } => describe_caret(score, caret, opts),
    }
}

/// An event, taken apart: each piece of what a description says, for code that
/// wants the pieces rather than the sentence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EventDescription {
    pub event: EventId,
    pub part: PartId,
    pub part_name: String,
    pub staff: StaffId,
    /// Staff number within the part, from 1 at the top.
    pub staff_number: u8,
    pub staves_in_part: u8,
    pub voice: u8,
    /// The voices this bar of the staff uses.
    pub voices_in_bar: Vec<u8>,
    pub measure: MeasureId,
    /// The bar number people use (a pickup is bar 0).
    pub bar: i64,
    /// Where the event starts, as a beat: "3", "2 1/2".
    pub beat: String,
    /// What the event is, in words: "C sharp 5, dotted quarter, tied".
    pub what: String,
    pub rest: bool,
    /// The written value in words, with any tuplet: "triplet eighth".
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tuplet: Option<TupletDescription>,
    /// Bottom to top.
    pub notes: Vec<NoteDescription>,
    pub slurs_starting: Vec<SlurId>,
    pub slurs_ending: Vec<SlurId>,
    /// A clef change where this event starts, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clef: Option<String>,
    /// Time signature, key and bar kind that start with this bar, in words. Only on
    /// events at the start of a bar.
    pub bar_changes: Vec<String>,
    #[serde(skip)]
    index: usize,
    #[serde(skip)]
    offset: Fraction,
    #[serde(skip)]
    end: Fraction,
    #[serde(skip)]
    bar_length: Fraction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NoteDescription {
    pub note: NoteId,
    /// The pitch described: written or concert, as asked.
    pub pitch: SpelledPitch,
    pub concert: SpelledPitch,
    /// The pitch in words: "B flat 3".
    pub words: String,
    /// Tied to the next event.
    pub tied: bool,
    /// A tie from the previous event ends here.
    pub tie_ends: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TupletDescription {
    pub tuplet: TupletId,
    /// "triplet", "quintuplet", "5 in the time of 3".
    pub name: String,
    /// This event's place in the tuplet, from 1.
    pub number: usize,
    pub of: usize,
}

/// An event taken apart, or `None` if it does not exist.
pub fn describe_event(
    score: &Score,
    id: EventId,
    opts: DescribeOptions,
) -> Option<EventDescription> {
    let slurs = SlurIndex::for_event(score, id);
    details(score, id, opts, &slurs)
}

impl EventDescription {
    /// The description as a sentence. With `previous` (the event described before
    /// this one, when stepping through the music) and brief verbosity, it says what
    /// the event is first and then only what changed.
    pub fn text(&self, verbosity: Verbosity, previous: Option<&EventDescription>) -> String {
        let mut what = self.what.clone();
        if verbosity == Verbosity::Full
            && let Some(t) = &self.tuplet
        {
            what += &format!(", {} of {}", t.number, t.of);
        }
        match (verbosity, previous) {
            (Verbosity::Brief, Some(prev)) => {
                let mut parts = vec![what];
                let same_moment = prev.staff == self.staff
                    && prev.measure == self.measure
                    && prev.offset == self.offset;
                if !same_moment && let Some(c) = &self.clef {
                    parts.push(c.clone());
                }
                if prev.part != self.part {
                    parts.push(self.staff_label());
                } else if prev.staff != self.staff {
                    parts.push(format!("staff {}", self.staff_number));
                }
                if prev.voice != self.voice {
                    parts.push(format!("voice {}", self.voice));
                }
                let bar_changed = prev.measure != self.measure;
                if bar_changed {
                    parts.push(format!("bar {}", self.bar));
                }
                let next_to = prev.staff == self.staff
                    && prev.voice == self.voice
                    && (follows(prev, self) || follows(self, prev));
                let same_start = !bar_changed && prev.offset == self.offset;
                let bar_start = bar_changed && self.offset.is_zero();
                if !(next_to || same_start || bar_start) {
                    parts.push(format!("beat {}", self.beat));
                }
                if bar_changed {
                    parts.extend(self.bar_changes.iter().cloned());
                }
                parts.join(", ")
            }
            (Verbosity::Brief, None) => {
                let mut parts = vec![what];
                parts.extend(self.clef.iter().cloned());
                parts.push(format!("bar {}, beat {}", self.bar, self.beat));
                parts.push(self.place_label());
                parts.extend(self.bar_changes.iter().cloned());
                parts.join(", ")
            }
            (Verbosity::Full, _) => {
                let mut pre: Vec<&str> = Vec::new();
                pre.extend(self.bar_changes.iter().map(String::as_str));
                pre.extend(self.clef.as_deref());
                let mut body = pre.iter().map(|s| s.to_string()).collect::<Vec<_>>();
                body.push(what);
                format!(
                    "Bar {}, beat {}, {}: {}",
                    self.bar,
                    self.beat,
                    self.place_label(),
                    body.join(", ")
                )
            }
        }
    }

    /// "Piano, staff 2", or just "Violin" for a part with one staff.
    fn staff_label(&self) -> String {
        if self.staves_in_part > 1 {
            format!("{}, staff {}", self.part_name, self.staff_number)
        } else {
            self.part_name.clone()
        }
    }

    /// The staff, and the voice when it matters (the bar uses more than one, or the
    /// event is not in voice 1).
    fn place_label(&self) -> String {
        let mut s = self.staff_label();
        if self.voice != 1 || self.voices_in_bar.len() > 1 {
            s += &format!(", voice {}", self.voice);
        }
        s
    }
}

/// Whether `b` starts just as `a` ends, in the same voice.
fn follows(a: &EventDescription, b: &EventDescription) -> bool {
    (a.index == b.index && a.end == b.offset)
        || (a.index + 1 == b.index && a.end == a.bar_length && b.offset.is_zero())
}

/// Slur ends by event, built once per description.
#[derive(Default)]
struct SlurIndex {
    starts: HashMap<EventId, Vec<(SlurId, Option<NoteId>)>>,
    ends: HashMap<EventId, Vec<(SlurId, Option<NoteId>)>>,
}

impl SlurIndex {
    fn all(score: &Score) -> SlurIndex {
        let mut ix = SlurIndex::default();
        for s in score.slurs() {
            ix.starts
                .entry(s.start.event)
                .or_default()
                .push((s.id, s.start.note));
            ix.ends
                .entry(s.end.event)
                .or_default()
                .push((s.id, s.end.note));
        }
        for v in ix.starts.values_mut().chain(ix.ends.values_mut()) {
            v.sort();
        }
        ix
    }

    fn for_event(score: &Score, id: EventId) -> SlurIndex {
        let mut ix = SlurIndex::default();
        for s in score.slurs() {
            if s.start.event == id {
                ix.starts.entry(id).or_default().push((s.id, s.start.note));
            }
            if s.end.event == id {
                ix.ends.entry(id).or_default().push((s.id, s.end.note));
            }
        }
        for v in ix.starts.values_mut().chain(ix.ends.values_mut()) {
            v.sort();
        }
        ix
    }
}

fn details(
    score: &Score,
    id: EventId,
    opts: DescribeOptions,
    slurs: &SlurIndex,
) -> Option<EventDescription> {
    let ev = score.event(id)?;
    let loc = score.event_loc(id)?;
    let staff = score.staff(loc.staff)?;
    let part = score.part(staff.part)?;
    let index = score.measure_index(loc.measure)?;
    let offset = score.event_offset(id)?;
    let time = score.time_signature_at(index);
    let transposition = match opts.pitch {
        PitchSpelling::Written => part.transposition,
        PitchSpelling::Concert => Transposition::default(),
    };

    // Ties that end here come from the previous event of the voice.
    let incoming: Vec<NoteId> = score
        .prev_in_voice(id)
        .and_then(|p| score.event(p))
        .map(|p| p.notes().filter_map(|n| n.tie_to).collect())
        .unwrap_or_default();
    let mut notes: Vec<NoteDescription> = ev
        .notes()
        .map(|n| {
            let pitch = transposition.written(n.pitch);
            NoteDescription {
                note: n.id,
                pitch,
                concert: n.pitch,
                words: pitch_words(pitch),
                tied: n.tie_to.is_some(),
                tie_ends: incoming.contains(&n.id),
            }
        })
        .collect();
    notes.sort_by_key(|n| (n.concert.midi(), n.concert.diatonic_index()));

    let tuplet = ev
        .tuplet
        .and_then(|t| score.tuplet(t))
        .map(|t| TupletDescription {
            tuplet: t.id,
            name: tuplet_name(t.actual, t.normal),
            number: t.events.index_of(&id).map_or(0, |i| i + 1),
            of: t.events.len(),
        });
    let value = match &tuplet {
        Some(t) => format!("{} {}", t.name, ev.value.describe()),
        None => ev.value.describe(),
    };

    let starting = slurs.starts.get(&id).cloned().unwrap_or_default();
    let ending = slurs.ends.get(&id).cloned().unwrap_or_default();
    let what = what_words(ev, &value, &notes, &starting, &ending);

    let clef = score
        .clef_changes(loc.staff, loc.measure)
        .find(|(o, _)| *o == offset)
        .map(|(_, c)| clef_words(c).to_string());
    let bar_changes = if offset.is_zero() {
        bar_changes(score, index, transposition)
    } else {
        Vec::new()
    };
    let sm = score.staff_measure(loc.staff, loc.measure)?;

    Some(EventDescription {
        event: id,
        part: part.id,
        part_name: part.name.clone(),
        staff: loc.staff,
        staff_number: part.staves.index_of(&loc.staff).map_or(1, |i| i as u8 + 1),
        staves_in_part: part.staves.len() as u8,
        voice: loc.voice,
        voices_in_bar: sm.voices.keys().copied().collect(),
        measure: loc.measure,
        bar: score.measure_number(index),
        beat: format_beat_in(time, offset),
        what,
        rest: ev.is_rest(),
        value,
        tuplet,
        notes,
        slurs_starting: starting.iter().map(|s| s.0).collect(),
        slurs_ending: ending.iter().map(|s| s.0).collect(),
        clef,
        bar_changes,
        index,
        offset,
        end: offset + score.event_duration(ev),
        bar_length: score.measure_length(index),
    })
}

/// "C sharp 5, dotted quarter, tied", "chord C 4, E 4 tied, G 4, quarter",
/// "triplet eighth rest".
fn what_words(
    ev: &Event,
    value: &str,
    notes: &[NoteDescription],
    starting: &[(SlurId, Option<NoteId>)],
    ending: &[(SlurId, Option<NoteId>)],
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if ev.is_rest() {
        parts.push(format!("{value} rest"));
    } else if notes.len() == 1 {
        parts.push(notes[0].words.clone());
        parts.push(value.to_string());
        if notes[0].tie_ends {
            parts.push("tie ends".into());
        }
        if notes[0].tied {
            parts.push("tied".into());
        }
    } else {
        let all_tied = notes.iter().all(|n| n.tied);
        let all_end = notes.iter().all(|n| n.tie_ends);
        let pitches: Vec<String> = notes
            .iter()
            .map(|n| {
                let mut w = n.words.clone();
                if n.tie_ends && !all_end {
                    w += " tie ends";
                }
                if n.tied && !all_tied {
                    w += " tied";
                }
                w
            })
            .collect();
        parts.push(format!("chord {}", pitches.join(", ")));
        parts.push(value.to_string());
        if all_end {
            parts.push("tie ends".into());
        }
        if all_tied {
            parts.push("tied".into());
        }
    }
    let on = |note: Option<NoteId>| {
        note.and_then(|n| notes.iter().find(|d| d.note == n))
            .map(|d| format!(" on {}", d.words))
            .unwrap_or_default()
    };
    for (list, verb) in [(ending, "ends"), (starting, "starts")] {
        match list {
            [] => {}
            [(_, note)] => parts.push(format!("slur {verb}{}", on(*note))),
            many => parts.push(format!(
                "{} slurs {}",
                many.len(),
                if verb == "ends" { "end" } else { "start" }
            )),
        }
    }
    parts.join(", ")
}

/// "C sharp 5", "B flat 3", "F double sharp 4".
pub fn pitch_words(p: SpelledPitch) -> String {
    let acc = match p.alter {
        0 => "",
        1 => " sharp",
        -1 => " flat",
        2 => " double sharp",
        -2 => " double flat",
        a if a > 0 => " many sharps",
        _ => " many flats",
    };
    format!("{}{acc} {}", p.step.letter(), p.octave)
}

/// A tuplet's name in words: "triplet", or "5 in the time of 3".
pub fn tuplet_name(actual: u8, normal: u8) -> String {
    let name = match (actual, normal) {
        (2, 3) => "duplet",
        (3, 2) => "triplet",
        (4, 3) => "quadruplet",
        (5, 4) => "quintuplet",
        (6, 4) => "sextuplet",
        (7, 4) | (7, 8) => "septuplet",
        _ => return format!("{actual} in the time of {normal}"),
    };
    name.to_string()
}

pub fn clef_words(c: Clef) -> &'static str {
    match c {
        Clef::Treble => "treble clef",
        Clef::Bass => "bass clef",
        Clef::Alto => "alto clef",
        Clef::Tenor => "tenor clef",
        Clef::Treble8vb => "treble clef an octave lower",
        Clef::Percussion => "percussion clef",
    }
}

/// "3 4 time".
pub fn time_words(t: TimeSignature) -> String {
    format!("{} {} time", t.numerator, t.denominator)
}

/// "D major", "B flat minor", or for a key without a mode "2 sharps".
/// "Allegro, quarter = 120", "dotted quarter = 60".
pub fn tempo_words(t: &crate::values::Tempo) -> String {
    let mark = format!("{} = {}", t.beat.describe(), t.per_minute);
    match &t.text {
        Some(text) => format!("{text}, {mark}"),
        None => mark,
    }
}

pub fn key_words(k: KeySignature) -> String {
    const MAJOR: [&str; 15] = [
        "C flat", "G flat", "D flat", "A flat", "E flat", "B flat", "F", "C", "G", "D", "A", "E",
        "B", "F sharp", "C sharp",
    ];
    const MINOR: [&str; 15] = [
        "A flat", "E flat", "B flat", "F", "C", "G", "D", "A", "E", "B", "F sharp", "C sharp",
        "G sharp", "D sharp", "A sharp",
    ];
    let i = k.fifths as i32 + 7;
    match k.mode {
        Some(mode) if (0..15).contains(&i) => {
            let (names, word) = match mode {
                Mode::Major => (MAJOR, "major"),
                Mode::Minor => (MINOR, "minor"),
            };
            format!("{} {word}", names[i as usize])
        }
        _ => accidentals_words(k.fifths),
    }
}

/// "2 sharps", "1 flat", "no sharps or flats".
pub fn accidentals_words(fifths: i8) -> String {
    match fifths {
        0 => "no sharps or flats".into(),
        1 => "1 sharp".into(),
        -1 => "1 flat".into(),
        n if n > 0 => format!("{n} sharps"),
        n => format!("{} flats", -n),
    }
}

/// "2 1/2 beats", "1 beat".
fn beats_words(time: TimeSignature, len: Fraction) -> String {
    let beats = len / time.beat_length();
    let whole = beats.floor();
    let rest = beats - Fraction::from_int(whole);
    let n = match (whole, rest.is_zero()) {
        (w, true) => w.to_string(),
        (0, false) => rest.to_string(),
        (w, false) => format!("{w} {rest}"),
    };
    if beats <= Fraction::ONE {
        format!("{n} beat")
    } else {
        format!("{n} beats")
    }
}

/// What starts with a bar: a new time signature or key, and an unusual bar kind.
fn bar_changes(score: &Score, index: usize, t: Transposition) -> Vec<String> {
    let mut out = Vec::new();
    let Some(m) = score.measure_id_at(index).and_then(|m| score.measure(m)) else {
        return out;
    };
    let time = score.time_signature_at(index);
    if let MeasureKind::Pickup { length } = m.kind {
        out.push(format!("pickup bar of {}", beats_words(time, length)));
    }
    if m.time.is_some() && (index == 0 || score.time_signature_at(index - 1) != time) {
        out.push(time_words(time));
    }
    let key = score.key_signature_at(index);
    if m.key.is_some() && (index == 0 || score.key_signature_at(index - 1) != key) {
        out.push(format!("key {}", key_words(t.written_key(key))));
    }
    if let Some(tempo) = &m.tempo {
        out.push(format!("tempo {}", tempo_words(tempo)));
    }
    match m.kind {
        MeasureKind::Irregular { length } => {
            out.push(format!("irregular bar of {}", beats_words(time, length)))
        }
        MeasureKind::Free { length } => {
            out.push(format!("free-time bar of {}", beats_words(time, length)))
        }
        MeasureKind::Regular | MeasureKind::Pickup { .. } => {}
    }
    out
}

fn describe_note(score: &Score, id: NoteId, opts: DescribeOptions) -> Result<String, CommandError> {
    let ev = score
        .note_event(id)
        .ok_or_else(|| CommandError::not_found(format!("note {id}")))?;
    let d = describe_event(score, ev, opts)
        .ok_or_else(|| CommandError::not_found(format!("note {id}")))?;
    if d.notes.len() < 2 {
        return Ok(d.text(opts.verbosity, None));
    }
    let n = d
        .notes
        .iter()
        .find(|n| n.note == id)
        .expect("note of its event");
    let mut words = n.words.clone();
    if n.tie_ends {
        words += ", tie ends";
    }
    if n.tied {
        words += ", tied";
    }
    let mut d = d.clone();
    d.what = format!("{words}, in {}", d.what);
    Ok(d.text(opts.verbosity, None))
}

/// Most events a full description of bars lists before it stops.
pub const MAX_LISTED_EVENTS: usize = 1000;

fn describe_bars(
    score: &Score,
    staves: &[StaffId],
    first: MeasureId,
    last: MeasureId,
    opts: DescribeOptions,
) -> Result<String, CommandError> {
    Ok(describe_bar_chunks(score, staves, first, last, opts)?.join(" "))
}

/// One bar of a description of bars, tagged with where it is in the music, so a
/// reader can follow playback, or a view scroll with it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BarPiece {
    /// The bar, as numbered in the score.
    pub bar: i64,
    pub measure: MeasureId,
    /// Where it starts, in whole notes from the start of the score ("3/2").
    pub start: Fraction,
    /// Where it starts in seconds of playback, at the score's tempo marks.
    pub seconds: f64,
    pub text: String,
}

/// A description of bars a bar at a time, each tagged with its bar and start time,
/// for reading along with playback. Full verbosity says each bar as
/// [`describe_bar_chunks`] does; brief says each bar briefly (only the time or key
/// where they change, no numerals), rather than one summary of the range.
pub fn describe_bar_pieces(
    score: &Score,
    staves: &[StaffId],
    first: MeasureId,
    last: MeasureId,
    opts: DescribeOptions,
) -> Result<Vec<BarPiece>, CommandError> {
    let index = |m: MeasureId| {
        score
            .measure_index(m)
            .ok_or_else(|| CommandError::not_found(format!("measure {m}")))
    };
    let (i0, i1) = (index(first)?, index(last)?);
    let texts = if opts.verbosity == Verbosity::Full || i1 <= i0 {
        // Bar by bar already (and a range given backwards refused as it is there).
        describe_bar_chunks(score, staves, first, last, opts)?
    } else {
        let mut out = Vec::with_capacity(i1 + 1 - i0);
        for i in i0..=i1 {
            let m = score.measure_id_at(i).expect("in range");
            out.extend(describe_bar_chunks(score, staves, m, m, opts)?);
        }
        out
    };
    let starts = score.bar_starts();
    Ok(texts
        .into_iter()
        .enumerate()
        .map(|(k, text)| {
            let i = i0 + k;
            let (start, seconds) = starts[i];
            BarPiece {
                bar: score.measure_number(i),
                measure: score.measure_id_at(i).expect("in range"),
                start,
                seconds: (seconds * 1000.0).round() / 1000.0,
                text,
            }
        })
        .collect())
}

/// A description of bars in pieces: with full verbosity (or one bar) a piece for each
/// bar, in order, for a reader to say one at a time and stop between; otherwise one
/// summary. The pieces joined with spaces are [`describe`]'s text for
/// [`Target::Bars`]. Each piece says the time or key where they change, and in full
/// the first piece always says both.
pub fn describe_bar_chunks(
    score: &Score,
    staves: &[StaffId],
    first: MeasureId,
    last: MeasureId,
    opts: DescribeOptions,
) -> Result<Vec<String>, CommandError> {
    let i0 = score
        .measure_index(first)
        .ok_or_else(|| CommandError::not_found(format!("measure {first}")))?;
    let i1 = score
        .measure_index(last)
        .ok_or_else(|| CommandError::not_found(format!("measure {last}")))?;
    if i1 < i0 {
        return Err(CommandError::invalid(format!(
            "bar {} comes before bar {}",
            score.measure_number(i1),
            score.measure_number(i0)
        )));
    }
    let staves: Vec<StaffId> = if staves.is_empty() {
        score.staves().map(|s| s.id).collect()
    } else {
        for s in staves {
            score
                .staff(*s)
                .ok_or_else(|| CommandError::not_found(format!("staff {s}")))?;
        }
        score
            .staves()
            .map(|s| s.id)
            .filter(|s| staves.contains(s))
            .collect()
    };
    let slurs = SlurIndex::all(score);
    let label = |s: StaffId| {
        let staff = score.staff(s).expect("staff exists");
        let part = score.part(staff.part).expect("part exists");
        if part.staves.len() > 1 {
            let n = part.staves.index_of(&s).map_or(1, |i| i + 1);
            format!("{} staff {n}", part.name)
        } else {
            part.name.clone()
        }
    };
    let n0 = score.measure_number(i0);
    let n1 = score.measure_number(i1);
    let mut out = Vec::new();
    // Bars of one part read at written pitch give its written key, as a player of
    // that part reads it; with several parts the key is the concert key.
    let key_t = {
        let mut parts = staves
            .iter()
            .filter_map(|s| score.staff(*s))
            .map(|st| st.part);
        match parts.next() {
            Some(first) if opts.pitch == PitchSpelling::Written && parts.all(|p| p == first) => {
                score
                    .part(first)
                    .map_or_else(Transposition::default, |p| p.transposition)
            }
            _ => Transposition::default(),
        }
    };

    if i0 == i1 || opts.verbosity == Verbosity::Full {
        let mut listed = 0usize;
        for i in i0..=i1 {
            let mid = score.measure_id_at(i).expect("index in range");
            let mut bar = Vec::new();
            let mut head = format!("Bar {}", score.measure_number(i));
            let mut changes = bar_changes(score, i, key_t);
            if opts.verbosity == Verbosity::Full && i == i0 {
                let time = time_words(score.time_signature_at(i));
                let key = format!(
                    "key {}",
                    key_words(key_t.written_key(score.key_signature_at(i)))
                );
                for c in [key, time] {
                    if !changes.contains(&c) {
                        changes.insert(0, c);
                    }
                }
            }
            if !changes.is_empty() {
                head += &format!(", {}", changes.join(", "));
            }
            bar.push(format!("{head}."));
            if let Some(h) =
                crate::annotation::bar_harmony_words(score, i, opts.verbosity == Verbosity::Full)
            {
                bar.push(h);
            }
            for &s in &staves {
                let Some(sm) = score.staff_measure(s, mid) else {
                    continue;
                };
                let several = sm.voices.len() > 1;
                // A clef change is said once, in the first voice that starts there.
                let mut clefs_said: Vec<Fraction> = Vec::new();
                for (voice, events) in &sm.voices {
                    let mut name = label(s);
                    if several {
                        name += &format!(" voice {voice}");
                    }
                    let all_rests = events
                        .iter()
                        .all(|e| score.event(*e).is_some_and(Event::is_rest))
                        && score.clef_changes(s, mid).next().is_none();
                    let items: Vec<String> = if all_rests {
                        vec!["bar rest".into()]
                    } else {
                        events
                            .iter()
                            .filter_map(|e| {
                                let d = details(score, *e, opts, &slurs)?;
                                Some(match &d.clef {
                                    Some(c) if !clefs_said.contains(&d.offset) => {
                                        clefs_said.push(d.offset);
                                        format!("{c}, {}", d.what)
                                    }
                                    _ => d.what,
                                })
                            })
                            .collect()
                    };
                    listed += items.len();
                    bar.push(format!("{name}: {}.", items.join("; ")));
                    if listed > MAX_LISTED_EVENTS {
                        bar.push(format!(
                            "Stopped after {MAX_LISTED_EVENTS} events; describe fewer bars to hear the rest."
                        ));
                        out.push(bar.join(" "));
                        return Ok(out);
                    }
                }
            }
            out.push(bar.join(" "));
        }
        return Ok(out);
    }

    out.push(format!("Bars {n0} to {n1}."));
    // Starts lie inside their bar and ends after their bar's start, so bar indices
    // tell exactly which spans sound in the range.
    let spans = score
        .harmony_spans()
        .into_iter()
        .filter(|(_, h)| {
            let s = score.measure_index(h.start.measure);
            let e = score.measure_index(h.end.measure);
            s.is_some_and(|s| s <= i1) && e.is_some_and(|e| e >= i0)
        })
        .count();
    match spans {
        0 => {}
        1 => out.push("1 harmony span.".to_string()),
        n => out.push(format!("{n} harmony spans.")),
    }
    for &s in &staves {
        let (mut notes, mut chords, mut rests) = (0, 0, 0);
        for i in i0..=i1 {
            let mid = score.measure_id_at(i).expect("index in range");
            for events in score
                .staff_measure(s, mid)
                .into_iter()
                .flat_map(|sm| sm.voices.values())
            {
                for e in events.iter().filter_map(|e| score.event(*e)) {
                    match e.note_count() {
                        0 => rests += 1,
                        1 => notes += 1,
                        _ => chords += 1,
                    }
                }
            }
        }
        let count = |n: usize, one: &str, many: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {many}")),
        };
        let mut what: Vec<String> = [
            count(notes, "note", "notes"),
            count(chords, "chord", "chords"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if what.is_empty() {
            what.push("rests only".into());
        } else if let Some(r) = count(rests, "rest", "rests") {
            what.push(r);
        }
        out.push(format!("{}: {}.", label(s), what.join(", ")));
    }
    Ok(vec![out.join(" ")])
}

fn describe_score(score: &Score, opts: DescribeOptions) -> String {
    let meta = score.metadata();
    let mut out = Vec::new();
    let mut head = meta
        .title
        .clone()
        .unwrap_or_else(|| "Untitled score".into());
    if let Some(c) = &meta.composer {
        head += &format!(", by {c}");
    }
    if !head.ends_with('.') {
        head.push('.');
    }
    out.push(head);
    let parts: Vec<String> = score
        .parts()
        .map(|p| {
            let mut s = p.name.clone();
            if p.staves.len() > 1 {
                s += &format!(", {} staves", p.staves.len());
            }
            if opts.verbosity == Verbosity::Full && p.transposition != Transposition::default() {
                s += ", transposing";
            }
            s
        })
        .collect();
    match parts.len() {
        0 => out.push("No parts.".into()),
        1 => out.push(format!("1 part: {}.", parts[0])),
        n => out.push(format!("{n} parts: {}.", parts.join("; "))),
    }
    let count = score.measure_count();
    if count == 0 {
        out.push("No bars.".into());
        return out.join(" ");
    }
    let bars = if count == 1 {
        "1 bar".to_string()
    } else {
        format!("{count} bars")
    };
    if score.has_pickup() {
        out.push(format!("{bars}, starting with a pickup."));
    } else {
        out.push(format!("{bars}."));
    }
    let transposing = score
        .parts()
        .any(|p| p.transposition != Transposition::default());
    let concert = if transposing { " at concert pitch" } else { "" };
    out.push(format!(
        "{}, key {}{concert}.",
        capitalize(&time_words(score.time_signature_at(0))),
        key_words(score.key_signature_at(0))
    ));
    if let Some(tempo) = score.measures().next().and_then(|m| m.tempo.as_ref()) {
        out.push(format!("Tempo {}.", tempo_words(tempo)));
    }
    let changes = |pick: fn(&crate::model::Measure) -> bool| -> Vec<String> {
        score
            .measures()
            .enumerate()
            .skip(1)
            .filter(|(_, m)| pick(m))
            .map(|(i, _)| score.measure_number(i).to_string())
            .collect()
    };
    let times = changes(|m| m.time.is_some());
    let keys = changes(|m| m.key.is_some());
    let tempos = changes(|m| m.tempo.is_some());
    for (list, what) in [
        (times, "Time changes"),
        (keys, "Key changes"),
        (tempos, "Tempo changes"),
    ] {
        match list.len() {
            0 => {}
            1 => out.push(format!("{what} at bar {}.", list[0])),
            n if n <= 20 || opts.verbosity == Verbosity::Full => {
                out.push(format!("{what} at bars {}.", list.join(", ")))
            }
            n => out.push(format!("{what} {n} times.")),
        }
    }
    let spans = score.harmony_spans();
    if let (Some((_, first)), Some((_, last))) = (spans.first(), spans.last()) {
        let bar = |m| {
            score
                .measure_index(m)
                .map_or(0, |i| score.measure_number(i))
        };
        let (a, b) = (bar(first.start.measure), bar(last.end.measure));
        let n = spans.len();
        let count = if n == 1 {
            "1 harmony span".to_string()
        } else {
            format!("{n} harmony spans")
        };
        out.push(if a == b {
            format!("{} in bar {a}.", capitalize(&count))
        } else {
            format!("{} from bar {a} to bar {b}.", capitalize(&count))
        });
    }
    out.join(" ")
}

fn describe_caret(
    score: &Score,
    caret: &Caret,
    opts: DescribeOptions,
) -> Result<String, CommandError> {
    if !caret.is_valid(score) {
        return Err(CommandError::invalid("the caret is not inside the score"));
    }
    let index = caret.measure_index(score).expect("valid caret");
    let staff = score.staff(caret.staff).expect("valid caret");
    let part = score.part(staff.part).expect("staff has a part");
    let mut place = part.name.clone();
    if part.staves.len() > 1 {
        let n = part.staves.index_of(&caret.staff).map_or(1, |i| i + 1);
        place += &format!(", staff {n}");
    }
    place += &format!(", voice {}", caret.voice);
    let bar = score.measure_number(index);
    if caret.is_at_end(score) {
        return Ok(format!("End of the score, after bar {bar}, {place}"));
    }
    let beat = format_beat_in(score.time_signature_at(index), caret.offset);
    let head = format!("Bar {bar}, beat {beat}, {place}");
    let Some((ev, start)) = caret.event(score) else {
        return Ok(format!("{head}: the voice is not used in this bar"));
    };
    let d = describe_event(score, ev, opts).expect("event exists");
    if start == caret.offset {
        Ok(format!("{head}: at {}", d.what))
    } else {
        Ok(format!("{head}: inside {}, from beat {}", d.what, d.beat))
    }
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_pitches_keys_and_tuplets() {
        let p = |s: &str| pitch_words(s.parse().unwrap());
        assert_eq!(p("C#5"), "C sharp 5");
        assert_eq!(p("Bb3"), "B flat 3");
        assert_eq!(p("F##4"), "F double sharp 4");
        assert_eq!(p("Ebb2"), "E double flat 2");
        assert_eq!(p("C-1"), "C -1");
        let k = |f, m| key_words(KeySignature::new(f, m));
        assert_eq!(k(2, Some(Mode::Major)), "D major");
        assert_eq!(k(-5, Some(Mode::Minor)), "B flat minor");
        assert_eq!(k(7, Some(Mode::Major)), "C sharp major");
        assert_eq!(k(-1, None), "1 flat");
        assert_eq!(k(0, None), "no sharps or flats");
        // A written key past seven sharps has no name.
        assert_eq!(k(9, Some(Mode::Major)), "9 sharps");
        assert_eq!(tuplet_name(3, 2), "triplet");
        assert_eq!(tuplet_name(5, 3), "5 in the time of 3");
        let six_eight = TimeSignature::new(6, 8);
        assert_eq!(beats_words(six_eight, Fraction::new(3, 8)), "1 beat");
        assert_eq!(beats_words(six_eight, Fraction::new(9, 16)), "1 1/2 beats");
        assert_eq!(
            beats_words(TimeSignature::new(4, 4), Fraction::new(1, 8)),
            "1/2 beat"
        );
    }
}
