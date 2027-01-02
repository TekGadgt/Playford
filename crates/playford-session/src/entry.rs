//! Fast note entry (DESIGN §4.5): a caret at a place in the score, a value chosen
//! by key, letter names written at the nearest octave, and single keys for
//! accidentals, octaves, dots, ties, rests, tuplets, chords and voices. Every key is
//! ordinary commands, and every note is one undo step. The input state (value,
//! voice, chord mode, insert mode) belongs to the session, not the score.
//!
//! The app maps its keys to [`Key`]s; the command line types them as text with
//! `type` (see [`TYPE_HELP`]), so entry can be scripted and tested.

use playford_core::{
    BaseValue, Caret, Clef, Command, EventId, EventRef, Fraction, InsertPoint, Move, NoteId,
    NoteRef, NoteValue, PartRef, Position, SpelledPitch, Step, TimeScope, Transaction,
    Transposition, beat_text, navigate, notation, pitch_words,
};

use crate::session::Session;
use crate::{Failure, report};

/// One key of note entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Write this letter at the caret (or add it to the chord, in chord mode).
    Letter(Step),
    Rest,
    /// Choose the value for what is written next.
    Value(BaseValue),
    /// Turn the dot on or off for what is written next.
    Dot,
    /// Make the last note entered sharp, flat or natural.
    Sharp,
    Flat,
    Natural,
    /// Move the last note entered up or down an octave.
    OctaveUp,
    OctaveDown,
    /// Write the last notes again at the caret, tied from them.
    Tie,
    /// Start a tuplet of this many of the current value (3 is a triplet).
    Tuplet(u8),
    /// Add the note this diatonic interval above the last one (3 is a third).
    Interval(u8),
    /// Chord mode on or off: letters add to the last event instead of moving on.
    Chord,
    /// Insert mode on or off: entry pushes later music along instead of writing
    /// over it.
    Insert,
    /// Move the caret to the next voice (1 to 4, then 1 again).
    Voice,
    /// Remove what was written just before the caret.
    Back,
    /// Move the caret on by the current value without writing.
    Skip,
}

pub const TYPE_HELP: &str = "\
Note entry, typed (`type 5 c d e . f r`):
  a-g     write that note at the nearest octave (in chord mode, add it)
  r       a rest
  1-8     the value: 1 64th, 2 32nd, 3 16th, 4 eighth, 5 quarter, 6 half,
          7 whole, 8 breve
  .       dot on or off
  = - 0   sharp, flat or natural on the last note
  ' ,     the last note an octave up or down
  t       the last notes again, tied
  *N      a tuplet of N (*3 is a triplet of the current value)
  ^N      add the note N steps above the last one (^3 a third)
  q       chord mode on or off
  i       insert mode on or off
  v       the next voice
  <       remove what is before the caret
  _       move on by the current value";

/// Parses `type`'s words into keys.
pub fn parse_keys(text: &str) -> Result<Vec<Key>, Failure> {
    let mut keys = Vec::new();
    for word in text.split_whitespace() {
        let key = match word {
            "r" | "R" => Key::Rest,
            "." => Key::Dot,
            "=" => Key::Sharp,
            "-" => Key::Flat,
            "0" => Key::Natural,
            "'" => Key::OctaveUp,
            "," => Key::OctaveDown,
            "t" | "T" => Key::Tie,
            "q" | "Q" => Key::Chord,
            "i" | "I" => Key::Insert,
            "v" | "V" => Key::Voice,
            "<" => Key::Back,
            "_" => Key::Skip,
            w if w.len() == 1 && w.chars().all(|c| c.is_ascii_alphabetic()) => {
                match letter(w.chars().next().expect("one char")) {
                    Some(s) => Key::Letter(s),
                    None => return Err(Failure(format!("{w:?} is not a note name or entry key"))),
                }
            }
            w if w.len() == 1 && w.chars().all(|c| c.is_ascii_digit()) => {
                match value_key(w.parse().expect("a digit")) {
                    Some(v) => Key::Value(v),
                    None => return Err(Failure(format!("{w:?} is not a value; use 1 to 8"))),
                }
            }
            w if w.starts_with('*') || w.starts_with('^') => {
                let n: u8 = w[1..].parse().map_err(|_| {
                    Failure(format!(
                        "{w:?}: write a number after it, such as {}3",
                        &w[..1]
                    ))
                })?;
                if w.starts_with('*') {
                    Key::Tuplet(n)
                } else {
                    Key::Interval(n)
                }
            }
            w => {
                return Err(Failure(format!(
                    "{w:?} is not an entry key; `help type` lists them"
                )));
            }
        };
        keys.push(key);
    }
    Ok(keys)
}

/// A letter as a step.
pub fn letter(c: char) -> Option<Step> {
    Some(match c.to_ascii_lowercase() {
        'c' => Step::C,
        'd' => Step::D,
        'e' => Step::E,
        'f' => Step::F,
        'g' => Step::G,
        'a' => Step::A,
        'b' => Step::B,
        _ => return None,
    })
}

/// The value a digit chooses: 5 is a quarter, each step down halves it.
pub fn value_key(n: u8) -> Option<BaseValue> {
    Some(match n {
        1 => BaseValue::SixtyFourth,
        2 => BaseValue::ThirtySecond,
        3 => BaseValue::Sixteenth,
        4 => BaseValue::Eighth,
        5 => BaseValue::Quarter,
        6 => BaseValue::Half,
        7 => BaseValue::Whole,
        8 => BaseValue::Breve,
        _ => return None,
    })
}

/// The input state of note entry.
#[derive(Clone, Debug)]
pub struct Entry {
    pub value: BaseValue,
    pub dots: u8,
    pub chord: bool,
    pub insert: bool,
    /// Where the next note goes; `None` until entry starts, then at the event being
    /// read.
    caret: Option<Caret>,
    /// The last note entered or changed, for accidentals, octaves, chords and ties.
    last: Option<(EventId, NoteId)>,
}

impl Entry {
    /// The last note entered or changed, and its event.
    pub fn last(&self) -> Option<(EventId, NoteId)> {
        self.last
    }
}

impl Default for Entry {
    fn default() -> Self {
        Entry {
            value: BaseValue::Quarter,
            dots: 0,
            chord: false,
            insert: false,
            caret: None,
            last: None,
        }
    }
}

impl Entry {
    pub fn value(&self) -> NoteValue {
        NoteValue::new(self.value, self.dots)
    }

    /// The caret, if entry has a place yet.
    pub fn caret(&self) -> Option<Caret> {
        self.caret
    }
}

/// The written value said in words: "dotted quarter".
fn value_words(v: NoteValue) -> String {
    let dots = match v.dots {
        0 => "",
        1 => "dotted ",
        2 => "double dotted ",
        _ => "triple dotted ",
    };
    format!("{dots}{}", v.base.name())
}

impl Session {
    /// The note entry state.
    pub fn entry(&self) -> &Entry {
        &self.entry
    }

    /// Puts the entry caret at the start of the event being read, as moving does.
    pub fn entry_at_focus(&mut self) {
        let focus = self.focus_event();
        let score = self.doc().score();
        let caret = focus.and_then(|e| Caret::at_event(score, e)).or_else(|| {
            let staff = score.staves().next()?.id;
            Caret::at_bar(score, staff, 1, 0)
        });
        self.entry.caret = caret;
        self.entry.last = None;
    }

    /// Where the entry caret is, in words: "bar 3, beat 2, voice 1, Flute".
    pub fn entry_place(&self) -> String {
        let score = self.doc().score();
        let Some(c) = self.entry.caret else {
            return "nowhere".into();
        };
        let Some(index) = c.measure_index(score) else {
            return "nowhere".into();
        };
        let len = score.measure_length(index);
        let (bar, beat) = if c.offset >= len {
            (score.measure_number(index) + 1, "1".to_string())
        } else {
            (
                score.measure_number(index),
                beat_text(score.time_signature_at(index), c.offset),
            )
        };
        let staff = score.staff(c.staff).expect("caret's staff");
        let part = score.part(staff.part).expect("staff's part");
        let staff_words = if part.staves.len() > 1 {
            let n = part.staves.iter().position(|s| *s == c.staff).unwrap_or(0) + 1;
            format!(" staff {n}")
        } else {
            String::new()
        };
        let end = if c.is_at_end(score) { " (the end)" } else { "" };
        format!(
            "bar {bar}, beat {beat}{end}, {}{staff_words}, voice {}",
            report::safe(&part.name),
            c.voice
        )
    }

    /// Types entry keys, as `type` does: says what each did, a line each. Stops at
    /// the first that fails.
    pub fn type_keys(&mut self, keys: &[Key]) -> Result<String, Failure> {
        let mut said = Vec::new();
        for k in keys {
            said.push(self.enter(*k)?);
        }
        Ok(said.join("\n"))
    }

    /// One key of note entry. Returns what to say.
    pub fn enter(&mut self, key: Key) -> Result<String, Failure> {
        self.entry_ready();
        match key {
            Key::Value(v) => {
                self.entry.value = v;
                Ok(value_words(self.entry.value()))
            }
            Key::Dot => {
                self.entry.dots = if self.entry.dots == 0 { 1 } else { 0 };
                Ok(value_words(self.entry.value()))
            }
            Key::Chord => {
                self.entry.chord = !self.entry.chord;
                Ok(format!("chord mode {}", on_off(self.entry.chord)))
            }
            Key::Insert => {
                self.entry.insert = !self.entry.insert;
                Ok(if self.entry.insert {
                    "insert: entry pushes later music along".into()
                } else {
                    "overwrite: entry writes over what is there".into()
                })
            }
            Key::Voice => {
                let c = self.entry.caret.as_mut().expect("placed");
                c.voice = c.voice % 4 + 1;
                self.entry.last = None;
                Ok(format!("voice {}", c.voice))
            }
            Key::Skip => {
                let c = self.entry.caret.expect("placed");
                let to = c
                    .advance(self.doc().score(), self.entry.value().length())
                    .ok_or_else(|| Failure("that is past the end of the score".into()))?;
                self.entry.caret = Some(to);
                self.entry.last = None;
                Ok(self.entry_place())
            }
            Key::Letter(step) => {
                if self.entry.chord && self.entry.last.is_some() {
                    let near = self.last_written().expect("checked");
                    let p = self.nearest(step, Some(near));
                    self.add_to_chord(p)
                } else {
                    let near = self.last_written().or_else(|| self.before_caret());
                    let p = self.nearest(step, near);
                    self.write(Some(vec![p]), false)
                }
            }
            Key::Rest => self.write(None, false),
            Key::Tie => {
                let (e, _) = self
                    .entry
                    .last
                    .ok_or_else(|| Failure("write a note to tie from first".into()))?;
                let pitches = self.written_pitches(e);
                self.write(Some(pitches), true)
            }
            Key::Interval(n) => {
                if !(2..=15).contains(&n) {
                    return Err(Failure(
                        "an interval from a second (2) to two octaves (15)".into(),
                    ));
                }
                let near = self
                    .last_written()
                    .ok_or_else(|| Failure("write a note to add to first".into()))?;
                let index = near.diatonic_index() + n as i32 - 1;
                let step = Step::ALL[index.rem_euclid(7) as usize];
                let alter = self.key_alter(step);
                let p = SpelledPitch::new(step, alter, index.div_euclid(7) as i8);
                self.add_to_chord(p)
            }
            Key::Sharp | Key::Flat | Key::Natural => {
                let alter = match key {
                    Key::Sharp => 1,
                    Key::Flat => -1,
                    _ => 0,
                };
                let p = self.last_written().ok_or_else(|| {
                    Failure("write a note first; the accidental goes on it".into())
                })?;
                self.respell(SpelledPitch { alter, ..p })
            }
            Key::OctaveUp | Key::OctaveDown => {
                let p = self
                    .last_written()
                    .ok_or_else(|| Failure("write a note first".into()))?;
                let up = if key == Key::OctaveUp { 1 } else { -1 };
                self.respell(SpelledPitch {
                    octave: p.octave + up,
                    ..p
                })
            }
            Key::Tuplet(n) => self.tuplet(n),
            Key::Back => self.back(),
        }
    }

    fn transposition(&self) -> Transposition {
        let score = self.doc().score();
        let c = self.entry.caret.expect("placed");
        let staff = score.staff(c.staff).expect("caret's staff");
        score.part(staff.part).expect("staff's part").transposition
    }

    fn concert(&self, written: SpelledPitch) -> SpelledPitch {
        let t = self.transposition();
        Transposition {
            diatonic: -t.diatonic,
            chromatic: -t.chromatic,
        }
        .written(written)
    }

    fn written(&self, concert: SpelledPitch) -> SpelledPitch {
        self.transposition().written(concert)
    }

    /// The alteration the key in force at the caret gives a written step.
    fn key_alter(&self, step: Step) -> i8 {
        let score = self.doc().score();
        let c = self.entry.caret.expect("placed");
        let index = c.measure_index(score).unwrap_or(0);
        let key = self
            .transposition()
            .written_key(score.key_signature_at(index));
        notation::key_alter(key, step)
    }

    /// Puts the entry caret at the focus if it is not placed or no longer valid,
    /// and forgets the last note if it has gone (undone, say).
    fn entry_ready(&mut self) {
        if self
            .entry
            .caret
            .is_none_or(|c| !c.is_valid(self.doc().score()))
        {
            self.entry_at_focus();
        }
        if let Some((e, n)) = self.entry.last
            && self
                .doc()
                .score()
                .note(n)
                .is_none_or(|_| self.doc().score().note_event(n) != Some(e))
        {
            self.entry.last = None;
        }
    }

    /// Writes the pitch of a MIDI key at the caret, or adds it to the last chord when
    /// `held` (another key is still down) or chord mode is on. The key is spelled
    /// in the concert key at the caret, by the chord in force there if there is one
    /// ([`playford_theory::spell`]).
    pub fn enter_midi(&mut self, key: u8, held: bool) -> Result<String, Failure> {
        self.entry_ready();
        let score = self.doc().score();
        let c = self.entry.caret.expect("placed");
        let index = c.measure_index(score).unwrap_or(0);
        let concert =
            playford_theory::spell(key, score.key_signature_at(index), &self.chord_at_caret());
        let written = self.written(concert);
        if (held || self.entry.chord) && self.entry.last.is_some() {
            self.add_to_chord(written)
        } else {
            self.write(Some(vec![written]), false)
        }
    }

    /// The tones of the harmony span the caret is in, if any.
    fn chord_at_caret(&self) -> Vec<playford_theory::PitchName> {
        let score = self.doc().score();
        let Some(c) = self.entry.caret else {
            return Vec::new();
        };
        let starts = score.bar_starts();
        let at = |m, offset| -> Option<Fraction> {
            Some(starts.get(score.measure_index(m)?)?.0 + offset)
        };
        let Some(now) = at(c.measure, c.offset) else {
            return Vec::new();
        };
        score
            .harmony_spans()
            .into_iter()
            .find(|(_, h)| {
                at(h.start.measure, h.start.offset).is_some_and(|s| s <= now)
                    && at(h.end.measure, h.end.offset).is_some_and(|e| now < e)
            })
            .and_then(|(_, h)| playford_theory::ChordSymbol::parse(&h.harmony.symbol))
            .map(|chord| chord.tones().into_iter().map(|(n, _)| n).collect())
            .unwrap_or_default()
    }

    /// The written pitch of the last note entered.
    fn last_written(&self) -> Option<SpelledPitch> {
        let (_, n) = self.entry.last?;
        Some(self.written(self.doc().score().note(n)?.pitch))
    }

    fn written_pitches(&self, e: EventId) -> Vec<SpelledPitch> {
        let score = self.doc().score();
        score
            .event(e)
            .map(|ev| ev.notes().map(|n| self.written(n.pitch)).collect())
            .unwrap_or_default()
    }

    /// The written pitch of the last note before the caret in its voice, for the
    /// first note's octave.
    fn before_caret(&self) -> Option<SpelledPitch> {
        let score = self.doc().score();
        let c = self.entry.caret?;
        let mut at = c.event(score).map(|(e, _)| e).or_else(|| {
            // At the end of the score: the voice's last event.
            let index = c.measure_index(score)?;
            score
                .voice(c.staff, score.measure_id_at(index)?, c.voice)?
                .last()
                .copied()
        })?;
        for _ in 0..10_000 {
            let ev = score.event(at)?;
            if let Some(n) = ev.notes().last()
                && Caret::at_event(score, at).is_some_and(|s| s != c)
            {
                return Some(self.written(n.pitch));
            }
            at = navigate(score, at, Move::Previous)?;
        }
        None
    }

    /// `step` at the octave nearest `near` (or the middle of the staff), with the
    /// key's alteration.
    fn nearest(&self, step: Step, near: Option<SpelledPitch>) -> SpelledPitch {
        let from = near.map(|p| p.diatonic_index()).unwrap_or_else(|| {
            let score = self.doc().score();
            let c = self.entry.caret.expect("placed");
            let clef = score.clef_at(c.staff, c.measure_index(score).unwrap_or(0), c.offset);
            middle_line(clef)
        });
        let s = step.index();
        // The octave putting the step within three steps of `from`.
        let octave = (from - s + 3).div_euclid(7);
        SpelledPitch::new(step, self.key_alter(step), octave as i8)
    }

    /// Where the caret is, as a command takes it.
    fn insert_point(&self, c: Caret) -> InsertPoint {
        let score = self.doc().score();
        let staff = score.staff(c.staff).expect("caret's staff");
        let part = score.part(staff.part).expect("staff's part");
        let staff_no = part.staves.iter().position(|s| *s == c.staff).unwrap_or(0) + 1;
        let index = c.measure_index(score).expect("valid caret");
        let len = score.measure_length(index);
        let (measure, beat) = if c.offset >= len {
            (score.measure_number(index) + 1, "1".to_string())
        } else {
            (
                score.measure_number(index),
                beat_text(score.time_signature_at(index), c.offset),
            )
        };
        InsertPoint::Position {
            position: Position {
                part: PartRef::Id { id: part.id },
                staff: Some(staff_no as u8),
                voice: Some(c.voice),
                measure,
                beat: Some(beat),
            },
        }
    }

    /// Bars to add at the end so `length` fits from the caret.
    fn bars_needed(&self, c: Caret, length: Fraction) -> u32 {
        let score = self.doc().score();
        let Some(index) = c.measure_index(score) else {
            return 0;
        };
        let mut room = score.measure_length(index) - c.offset;
        for i in index + 1..score.measure_count() {
            room += score.measure_length(i);
        }
        let last = score.measure_length(score.measure_count() - 1);
        let mut bars = 0;
        while room < length && last > Fraction::ZERO {
            room += last;
            bars += 1;
        }
        bars
    }

    /// Writes a note, chord (written pitches) or rest at the caret and moves on.
    /// With `tie`, ties the last event's notes to it.
    fn write(&mut self, pitches: Option<Vec<SpelledPitch>>, tie: bool) -> Result<String, Failure> {
        let c = self.entry.caret.expect("placed");
        let value = self.entry.value();
        let mut commands = Vec::new();
        let bars = self.bars_needed(c, value.length());
        if bars > 0 {
            commands.push(Command::InsertMeasures {
                before: None,
                count: bars,
            });
        }
        let at = self.insert_point(c);
        if self.entry.insert && !c.is_at_end(self.doc().score()) {
            commands.push(Command::InsertTime {
                at: at.clone(),
                value,
                count: None,
                scope: TimeScope::Voice,
            });
        }
        // Undo labels are said and shown as the musician wrote: written pitch, in
        // words.
        let concert: Vec<SpelledPitch> =
            pitches.iter().flatten().map(|p| self.concert(*p)).collect();
        let written: Vec<String> = pitches.iter().flatten().map(|p| pitch_words(*p)).collect();
        let label = if written.is_empty() {
            format!("Write a {} rest", value_words(value))
        } else {
            format!("Write {}, {}", written.join(", "), value_words(value))
        };
        commands.push(Command::WriteEvent {
            at,
            value,
            pitches: concert,
            overwrite: true,
            split_at_barlines: true,
        });
        if tie {
            let (from, _) = self.entry.last.expect("checked");
            for n in self
                .doc()
                .score()
                .event(from)
                .map(|e| e.notes().map(|n| n.id).collect::<Vec<_>>())
                .unwrap_or_default()
            {
                commands.push(Command::Tie {
                    note: NoteRef::Note { note: n },
                });
            }
        }
        let at_end = c.is_at_end(self.doc().score());
        let index = c.measure_index(self.doc().score()).expect("valid caret");
        self.apply_quiet(&Transaction::new(label, commands))?;
        let score = self.doc().score();
        // At the end of the score the event starts the first added bar.
        let start = if at_end {
            Caret {
                measure: score.measure_id_at(index + 1).expect("bars were added"),
                offset: Fraction::ZERO,
                ..c
            }
        } else {
            c
        };
        let (event, _) = start
            .event(score)
            .ok_or_else(|| Failure("the note was written, but cannot be found".into()))?;
        let ev = score.event(event).expect("found");
        // On past it: the value's length, or (in a tuplet) the event's own.
        let length = if ev.tuplet.is_some() {
            score.event_duration(ev)
        } else {
            value.length()
        };
        let next = start.advance(score, length);
        self.entry.last = ev.notes().last().map(|n| (event, n.id));
        let said = self.focus_on(event).unwrap_or_default();
        self.entry.caret = next.or(Some(start));
        Ok(if tie { format!("tied, {said}") } else { said })
    }

    fn add_to_chord(&mut self, written: SpelledPitch) -> Result<String, Failure> {
        let (e, _) = self
            .entry
            .last
            .ok_or_else(|| Failure("write a note to add to first".into()))?;
        let pitch = self.concert(written);
        let tx = Transaction::new(
            format!("Add {}", pitch_words(written)),
            vec![Command::AddNote {
                event: EventRef::Event { event: e },
                pitch,
            }],
        );
        self.apply_quiet(&tx)?;
        let score = self.doc().score();
        let n = score
            .event(e)
            .and_then(|ev| ev.notes().find(|n| n.pitch == pitch).map(|n| n.id))
            .ok_or_else(|| Failure("the note was added, but cannot be found".into()))?;
        self.entry.last = Some((e, n));
        Ok(format!("added {}", pitch_words(written)))
    }

    /// Changes the last note entered to this written pitch.
    fn respell(&mut self, written: SpelledPitch) -> Result<String, Failure> {
        let (e, n) = self.entry.last.expect("checked by the caller");
        let pitch = self.concert(written);
        written
            .check()
            .map_err(|e| Failure(format!("{}: {e}", pitch_words(written))))?;
        // The note and every note tied on from it, kept tied.
        let score = self.doc().score();
        let mut chain = vec![n];
        while let Some(next) = score
            .note(*chain.last().expect("one"))
            .and_then(|x| x.tie_to)
        {
            if chain.contains(&next) {
                break;
            }
            chain.push(next);
        }
        let mut commands: Vec<Command> = chain
            .iter()
            .map(|&note| Command::SetPitch {
                note: NoteRef::Note { note },
                pitch,
            })
            .collect();
        commands.extend(chain[..chain.len() - 1].iter().map(|&note| Command::Tie {
            note: NoteRef::Note { note },
        }));
        let tx = Transaction::new(format!("Change to {}", pitch_words(written)), commands);
        self.apply_quiet(&tx)?;
        self.entry.last = Some((e, n));
        Ok(pitch_words(written))
    }

    fn tuplet(&mut self, actual: u8) -> Result<String, Failure> {
        let normal = match actual {
            2 => 3,
            3 => 2,
            4 => 3,
            5..=7 => 4,
            9 => 8,
            _ => return Err(Failure("tuplets of 2, 3, 4, 5, 6, 7 or 9".into())),
        };
        let c = self.entry.caret.expect("placed");
        let unit = NoteValue::new(self.entry.value, 0);
        let mut commands = Vec::new();
        let length = unit.length() * Fraction::from_int(normal as i64);
        let bars = self.bars_needed(c, length);
        if bars > 0 {
            commands.push(Command::InsertMeasures {
                before: None,
                count: bars,
            });
        }
        let at = self.insert_point(c);
        if self.entry.insert && !c.is_at_end(self.doc().score()) {
            commands.push(Command::InsertTime {
                at: at.clone(),
                value: unit,
                count: Some(normal as u32),
                scope: TimeScope::Voice,
            });
        }
        commands.push(Command::CreateTuplet {
            at,
            actual,
            normal,
            unit,
            overwrite: true,
        });
        let at_end = c.is_at_end(self.doc().score());
        let index = c.measure_index(self.doc().score()).expect("valid caret");
        self.apply_quiet(&Transaction::new(
            format!("Start a {}", playford_core::tuplet_name(actual, normal)),
            commands,
        ))?;
        if at_end {
            let score = self.doc().score();
            self.entry.caret = Some(Caret {
                measure: score.measure_id_at(index + 1).expect("bars were added"),
                offset: Fraction::ZERO,
                ..c
            });
        }
        self.entry.dots = 0;
        Ok(format!(
            "{} {} in the time of {normal}",
            actual,
            playford_core::plural(unit.base.name())
        ))
    }

    /// Removes the event that ends at the caret and moves the caret to its start.
    fn back(&mut self) -> Result<String, Failure> {
        let score = self.doc().score();
        let c = self.entry.caret.expect("placed");
        let index = c.measure_index(score).expect("valid");
        let mut found = None;
        for i in [index, index.wrapping_sub(1)] {
            let Some(m) = score.measure_id_at(i) else {
                continue;
            };
            for &e in score.voice(c.staff, m, c.voice).into_iter().flatten() {
                if Caret::after_event(score, e) == Some(c) {
                    found = Some(e);
                }
            }
        }
        let e = found.ok_or_else(|| Failure("nothing ends at the caret to remove".into()))?;
        let start = Caret::at_event(score, e).expect("event exists");
        let ev = score.event(e).expect("event exists");
        if ev.is_rest() && !self.entry.insert {
            self.entry.caret = Some(start);
            self.entry.last = None;
            return Ok(format!("back to {}", self.entry_place()));
        }
        let command = if self.entry.insert && ev.tuplet.is_none() {
            Command::DeleteTime {
                at: self.insert_point(start),
                value: ev.value,
                count: None,
                scope: TimeScope::Voice,
            }
        } else {
            Command::DeleteEvent {
                event: EventRef::Event { event: e },
            }
        };
        self.apply_quiet(&Transaction::new("Remove", vec![command]))?;
        self.entry.caret = Some(start);
        self.entry.last = None;
        Ok(format!("removed, {}", self.entry_place()))
    }

    /// Applies a transaction for entry, which says its own words.
    fn apply_quiet(&mut self, tx: &Transaction) -> Result<(), Failure> {
        self.doc_mut()
            .apply(tx)
            .map(|_| ())
            .map_err(|e| Failure(report::command_error(&e)))
    }
}

fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// The pitch of a clef's middle line, as a diatonic index (octave × 7 + step).
fn middle_line(clef: Clef) -> i32 {
    match clef {
        Clef::Treble | Clef::Percussion => 4 * 7 + 6,
        Clef::Treble8vb => 3 * 7 + 6,
        Clef::Bass => 3 * 7 + 1,
        Clef::Alto => 4 * 7,
        Clef::Tenor => 3 * 7 + 5,
    }
}
