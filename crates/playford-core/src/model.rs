//! The semantic score model (DESIGN §3).
//!
//! The model is stored as normalized tables keyed by stable ID, with ordered ID
//! vectors for musical order. Every collection is a persistent `imbl` structure, so
//! cloning a [`Score`] is cheap and shares memory: that clone is an undo snapshot.
//!
//! Outside this crate the score is read-only. The only way to change it is through
//! commands (see [`crate::Document`]).

use imbl::{HashMap, OrdMap, Vector};

use crate::fraction::Fraction;
use crate::ids::*;
use crate::pitch::SpelledPitch;
use crate::values::*;

/// Time signature used when a score has no measures yet and measures are added.
pub const DEFAULT_TIME: TimeSignature = TimeSignature::new(4, 4);
/// Key signature used when a score has no measures yet and measures are added.
pub const DEFAULT_KEY: KeySignature = KeySignature::new(0, Some(Mode::Major));

/// Most measures a score may have. Commands that would exceed it fail, so no input,
/// however hostile, can make a score grow without bound.
pub const MAX_MEASURES: usize = 10_000;

/// Most staves times measures a score may have: the number of staff-bars that must
/// each hold at least a rest. Generous for any real score (100 staves of 10,000 bars).
pub const MAX_STAFF_MEASURES: usize = 1_000_000;

/// Most events (notes, chords and rests) a score may hold. Far above any real score,
/// but it bounds memory: every path that fills bars with rests checks it.
pub const MAX_EVENTS: usize = 2_000_000;

/// Longest title, composer, part name or instrument name, in characters.
pub const MAX_TEXT_LEN: usize = 1024;

/// Why a title, composer, part name or instrument name is not allowed, if it is not:
/// control characters (which could rewrite a terminal or break a file) and very long
/// text are refused.
pub fn text_problem(what: &str, s: &str) -> Option<String> {
    if s.chars().any(char::is_control) {
        return Some(format!(
            "the {what} contains a control character (such as a newline or tab)"
        ));
    }
    if s.chars().any(is_bidi_control) {
        return Some(format!(
            "the {what} contains a character that reorders text as it is shown (a bidirectional override or isolate)"
        ));
    }
    if s.chars().count() > MAX_TEXT_LEN {
        return Some(format!(
            "the {what} is longer than {MAX_TEXT_LEN} characters"
        ));
    }
    None
}

/// The bidirectional embeddings, overrides and isolates, which change the order text
/// is shown in, so a name can be made to look like another (U+202A to U+202E and
/// U+2066 to U+2069). The marks (U+200E, U+200F, U+061C) only nudge neutral
/// characters and are left alone.
pub fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Characters that show as nothing and join nothing: zero-width space, word joiner
/// and byte-order mark. (The zero-width joiner and non-joiner are left alone: some
/// scripts and emoji need them.)
pub fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}' | '\u{2060}' | '\u{FEFF}')
}

/// Most parts a score may have.
pub const MAX_PARTS: usize = 256;

/// Voices are numbered 1 to this per staff.
pub const MAX_VOICES: u8 = 4;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    pub title: Option<String>,
    pub composer: Option<String>,
    /// The paper the score is laid out on.
    pub paper: Paper,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub id: PartId,
    /// Unique within the score (compared without regard to case).
    pub name: String,
    pub instrument: Option<String>,
    pub transposition: Transposition,
    pub staves: Vector<StaffId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staff {
    pub id: StaffId,
    pub part: PartId,
    pub clef: Clef,
}

/// One column of the shared measure grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measure {
    pub id: MeasureId,
    pub kind: MeasureKind,
    /// A time signature change starting at this measure. The first measure always has one.
    pub time: Option<TimeSignature>,
    /// A key signature change starting at this measure. The first measure always has one.
    pub key: Option<KeySignature>,
    /// A tempo mark at the start of this measure. A score may have none.
    pub tempo: Option<Tempo>,
}

/// The content of one staff in one measure: voices 1 to [`MAX_VOICES`], each an
/// ordered list of events that fills the measure exactly. Voice 1 always exists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaffMeasure {
    pub voices: OrdMap<u8, Vector<EventId>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: NoteId,
    pub pitch: SpelledPitch,
    /// Tied to this note, which is in the next event of the same staff and voice.
    pub tie_to: Option<NoteId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    Rest,
    /// One note or a chord: never empty.
    Pitched {
        notes: Vector<Note>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: EventId,
    pub value: NoteValue,
    pub tuplet: Option<TupletId>,
    pub kind: EventKind,
    /// For rests: written on purpose, so kept exactly as written. Other rests are
    /// filler that Playford regroups by the meter after every edit. Always false for
    /// notes and chords.
    pub explicit: bool,
}

impl Event {
    pub fn is_rest(&self) -> bool {
        matches!(self.kind, EventKind::Rest)
    }

    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        let notes = match &self.kind {
            EventKind::Rest => None,
            EventKind::Pitched { notes } => Some(notes.iter()),
        };
        notes.into_iter().flatten()
    }

    pub fn note_count(&self) -> usize {
        match &self.kind {
            EventKind::Rest => 0,
            EventKind::Pitched { notes } => notes.len(),
        }
    }
}

/// A tuplet group: `actual` events in the time of `normal` (a triplet is 3:2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tuplet {
    pub id: TupletId,
    pub actual: u8,
    pub normal: u8,
    /// The value the ratio counts in: a triplet of eighths is 3:2 in eighths.
    pub unit: NoteValue,
    /// Member events, contiguous and in order in one voice. Their written values add
    /// up to `actual` units.
    pub events: Vector<EventId>,
}

impl Tuplet {
    /// Factor applied to written lengths of member events.
    pub fn ratio(&self) -> Fraction {
        Fraction::new(self.normal as i64, self.actual as i64)
    }

    /// Total written length of the members: `actual` units.
    pub fn written_length(&self) -> Fraction {
        self.unit.length() * Fraction::from_int(self.actual as i64)
    }

    /// Time the tuplet takes in the bar: `normal` units.
    pub fn sounding_length(&self) -> Fraction {
        self.unit.length() * Fraction::from_int(self.normal as i64)
    }
}

/// One end of a slur: an event, optionally narrowed to one of its notes (a slur over
/// the top notes of a run of chords). Never narrowed on an event with one note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlurEnd {
    pub event: EventId,
    pub note: Option<NoteId>,
}

/// A slur (DESIGN §3.7). It covers everything on its staves from the start to the end;
/// what lies between is derived, not stored. Both ends are notes or chords of the same
/// part, the start strictly before the end; they may be in different voices or staves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slur {
    pub id: SlurId,
    pub start: SlurEnd,
    pub end: SlurEnd,
}

/// Where an event lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventLoc {
    pub staff: StaffId,
    pub measure: MeasureId,
    pub voice: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Score {
    pub(crate) metadata: Metadata,
    pub(crate) parts: Vector<PartId>,
    pub(crate) part_data: HashMap<PartId, Part>,
    pub(crate) staves: HashMap<StaffId, Staff>,
    pub(crate) measures: Vector<MeasureId>,
    pub(crate) measure_data: HashMap<MeasureId, Measure>,
    pub(crate) content: HashMap<StaffId, HashMap<MeasureId, StaffMeasure>>,
    pub(crate) events: HashMap<EventId, Event>,
    pub(crate) tuplets: HashMap<TupletId, Tuplet>,
    /// Clef changes after a staff's opening clef: by staff, measure and offset. Each
    /// sits where an event starts in some voice of the staff, differs from the clef in
    /// force just before it, and is never at the very start of the score (that is the
    /// staff's own clef). See `crate::clef`.
    pub(crate) clef_changes: HashMap<StaffId, HashMap<MeasureId, OrdMap<Fraction, Clef>>>,
    pub(crate) slurs: HashMap<SlurId, Slur>,
    /// Annotations (DESIGN §3.9). See `crate::annotation`.
    pub(crate) annotations: HashMap<AnnotationId, crate::annotation::Annotation>,
    /// Parts whose lines the voice-leading checks compare as one group, in place of
    /// the default (one texture up to an octet, families beyond). Each part is in at
    /// most one group; none is empty.
    pub(crate) check_groups: Vec<Vec<PartId>>,
    // Indexes. Derived from the tables above; the validator checks they agree.
    pub(crate) event_loc: HashMap<EventId, EventLoc>,
    pub(crate) note_owner: HashMap<NoteId, EventId>,
}

// ---------------------------------------------------------------------------
// Read access
// ---------------------------------------------------------------------------

impl Score {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// The groups of parts the voice-leading checks compare together; parts in none
    /// follow the default.
    pub fn check_groups(&self) -> &[Vec<PartId>] {
        &self.check_groups
    }

    /// Parts in score order.
    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        self.parts.iter().filter_map(|id| self.part_data.get(id))
    }

    pub fn part(&self, id: PartId) -> Option<&Part> {
        self.part_data.get(&id)
    }

    pub fn part_count(&self) -> usize {
        self.parts.len()
    }

    pub fn staff(&self, id: StaffId) -> Option<&Staff> {
        self.staves.get(&id)
    }

    /// All staves, top to bottom.
    pub fn staves(&self) -> impl Iterator<Item = &Staff> {
        self.parts()
            .flat_map(|p| p.staves.iter())
            .filter_map(|s| self.staves.get(s))
    }

    /// Measures in order.
    pub fn measures(&self) -> impl Iterator<Item = &Measure> {
        self.measures
            .iter()
            .filter_map(|id| self.measure_data.get(id))
    }

    pub fn measure_count(&self) -> usize {
        self.measures.len()
    }

    pub fn measure(&self, id: MeasureId) -> Option<&Measure> {
        self.measure_data.get(&id)
    }

    pub fn measure_id_at(&self, index: usize) -> Option<MeasureId> {
        self.measures.get(index).copied()
    }

    pub fn measure_index(&self, id: MeasureId) -> Option<usize> {
        self.measures.index_of(&id)
    }

    /// The bar number shown to people: a pickup is bar 0, otherwise bars count from 1.
    pub fn measure_number(&self, index: usize) -> i64 {
        if self.has_pickup() {
            index as i64
        } else {
            index as i64 + 1
        }
    }

    /// Inverse of [`Score::measure_number`].
    pub fn measure_index_for_number(&self, number: i64) -> Option<usize> {
        let index = if self.has_pickup() {
            number
        } else {
            number - 1
        };
        (0..self.measures.len() as i64)
            .contains(&index)
            .then_some(index as usize)
    }

    pub fn has_pickup(&self) -> bool {
        self.measures()
            .next()
            .is_some_and(|m| matches!(m.kind, MeasureKind::Pickup { .. }))
    }

    /// The time signature in force at a measure.
    pub fn time_signature_at(&self, index: usize) -> TimeSignature {
        (0..=index.min(self.measures.len().saturating_sub(1)))
            .rev()
            .find_map(|i| {
                self.measure_data
                    .get(&self.measures[i])
                    .and_then(|m| m.time)
            })
            .unwrap_or(DEFAULT_TIME)
    }

    /// The key signature in force at a measure.
    pub fn key_signature_at(&self, index: usize) -> KeySignature {
        (0..=index.min(self.measures.len().saturating_sub(1)))
            .rev()
            .find_map(|i| self.measure_data.get(&self.measures[i]).and_then(|m| m.key))
            .unwrap_or(DEFAULT_KEY)
    }

    /// The tempo in force at a measure: its own mark or the last one before it.
    pub fn tempo_at(&self, index: usize) -> Option<&Tempo> {
        (0..=index.min(self.measures.len().saturating_sub(1)))
            .rev()
            .find_map(|i| {
                self.measure_data
                    .get(&self.measures[i])
                    .and_then(|m| m.tempo.as_ref())
            })
    }

    /// Where each bar starts: in whole notes from the start of the score, and in
    /// seconds of playback at its tempo marks (quarter = 120 before the first). One
    /// pass over the bars.
    pub fn bar_starts(&self) -> Vec<(Fraction, f64)> {
        let mut tempo = Tempo::DEFAULT;
        let (mut whole, mut secs) = (Fraction::ZERO, 0.0);
        let mut out = Vec::with_capacity(self.measures.len());
        for (mid, (_, len)) in self.measures.iter().zip(self.measure_shapes()) {
            if let Some(t) = self.measure_data.get(mid).and_then(|m| m.tempo.as_ref()) {
                tempo = t.clone();
            }
            out.push((whole, secs));
            whole += len;
            let per_minute = tempo.whole_notes_per_minute();
            secs += 60.0 * (len.numer() as f64 / len.denom() as f64)
                / (per_minute.numer() as f64 / per_minute.denom() as f64);
        }
        out
    }

    /// The length every voice of this measure must have.
    /// The time signature in force and the length of every measure, in one pass.
    /// Prefer this to calling [`Score::measure_length`] for many measures, which walks
    /// back to the last time signature each time.
    pub fn measure_shapes(&self) -> Vec<(TimeSignature, Fraction)> {
        let mut time = DEFAULT_TIME;
        self.measures
            .iter()
            .map(|mid| {
                let m = self.measure_data.get(mid);
                if let Some(t) = m.and_then(|m| m.time) {
                    time = t;
                }
                let len = match m.map_or(MeasureKind::Regular, |m| m.kind) {
                    MeasureKind::Regular => time.bar_length(),
                    MeasureKind::Pickup { length }
                    | MeasureKind::Irregular { length }
                    | MeasureKind::Free { length } => length,
                };
                (time, len)
            })
            .collect()
    }

    pub fn measure_length(&self, index: usize) -> Fraction {
        match self.measure_data.get(&self.measures[index]).map(|m| m.kind) {
            Some(MeasureKind::Pickup { length })
            | Some(MeasureKind::Irregular { length })
            | Some(MeasureKind::Free { length }) => length,
            Some(MeasureKind::Regular) | None => self.time_signature_at(index).bar_length(),
        }
    }

    pub fn staff_measure(&self, staff: StaffId, measure: MeasureId) -> Option<&StaffMeasure> {
        self.content.get(&staff)?.get(&measure)
    }

    /// The events of one voice in one measure, in order.
    pub fn voice(&self, staff: StaffId, measure: MeasureId, voice: u8) -> Option<&Vector<EventId>> {
        self.staff_measure(staff, measure)?.voices.get(&voice)
    }

    pub fn event(&self, id: EventId) -> Option<&Event> {
        self.events.get(&id)
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn event_loc(&self, id: EventId) -> Option<EventLoc> {
        self.event_loc.get(&id).copied()
    }

    /// The event a note belongs to.
    pub fn note_event(&self, id: NoteId) -> Option<EventId> {
        self.note_owner.get(&id).copied()
    }

    pub fn note(&self, id: NoteId) -> Option<&Note> {
        let ev = self.events.get(self.note_owner.get(&id)?)?;
        ev.notes().find(|n| n.id == id)
    }

    pub fn tuplet(&self, id: TupletId) -> Option<&Tuplet> {
        self.tuplets.get(&id)
    }

    /// Sounding length of an event: its written value scaled by its tuplet, if any.
    pub fn event_duration(&self, ev: &Event) -> Fraction {
        let written = ev.value.length();
        match ev.tuplet.and_then(|t| self.tuplets.get(&t)) {
            Some(t) => written * t.ratio(),
            None => written,
        }
    }

    /// Offset of an event from the start of its measure.
    pub fn event_offset(&self, id: EventId) -> Option<Fraction> {
        let loc = self.event_loc(id)?;
        let mut pos = Fraction::ZERO;
        for e in self.voice(loc.staff, loc.measure, loc.voice)? {
            if *e == id {
                return Some(pos);
            }
            pos += self.event_duration(self.events.get(e)?);
        }
        None
    }

    /// The event after this one in the same staff and voice, crossing into the next
    /// measure if needed.
    pub fn next_in_voice(&self, id: EventId) -> Option<EventId> {
        let loc = self.event_loc(id)?;
        let v = self.voice(loc.staff, loc.measure, loc.voice)?;
        let i = v.index_of(&id)?;
        if let Some(n) = v.get(i + 1) {
            return Some(*n);
        }
        let mi = self.measure_index(loc.measure)?;
        let next_m = self.measure_id_at(mi + 1)?;
        self.voice(loc.staff, next_m, loc.voice)?.front().copied()
    }

    /// The event before this one in the same staff and voice, crossing into the
    /// previous measure if needed.
    pub fn prev_in_voice(&self, id: EventId) -> Option<EventId> {
        let loc = self.event_loc(id)?;
        let v = self.voice(loc.staff, loc.measure, loc.voice)?;
        let i = v.index_of(&id)?;
        if i > 0 {
            return v.get(i - 1).copied();
        }
        let mi = self.measure_index(loc.measure)?.checked_sub(1)?;
        let prev_m = self.measure_id_at(mi)?;
        self.voice(loc.staff, prev_m, loc.voice)?.back().copied()
    }

    /// Clef changes in one staff and measure, by offset.
    pub fn clef_changes(
        &self,
        staff: StaffId,
        measure: MeasureId,
    ) -> impl Iterator<Item = (Fraction, Clef)> + '_ {
        self.clef_changes
            .get(&staff)
            .and_then(|per| per.get(&measure))
            .into_iter()
            .flat_map(|m| m.iter().map(|(o, c)| (*o, *c)))
    }

    /// Whether a staff has any clef changes.
    pub fn has_clef_changes(&self, staff: StaffId) -> bool {
        self.clef_changes.contains_key(&staff)
    }

    /// The clef in force on a staff at a point: the last change at or before it, or the
    /// staff's own clef.
    pub fn clef_at(&self, staff: StaffId, measure_index: usize, offset: Fraction) -> Clef {
        let opening = self.staves.get(&staff).map_or(Clef::Treble, |s| s.clef);
        let Some(per) = self.clef_changes.get(&staff) else {
            return opening;
        };
        for i in (0..=measure_index.min(self.measures.len().saturating_sub(1))).rev() {
            if let Some(changes) = per.get(&self.measures[i]) {
                let found = if i == measure_index {
                    changes.range(..=offset).next_back()
                } else {
                    changes.iter().next_back()
                };
                if let Some((_, c)) = found {
                    return *c;
                }
            }
        }
        opening
    }

    /// Every slur, in no particular order.
    pub fn slurs(&self) -> impl Iterator<Item = &Slur> {
        self.slurs.values()
    }

    pub fn slur(&self, id: SlurId) -> Option<&Slur> {
        self.slurs.get(&id)
    }

    /// Where an event starts in the score: its measure index and offset. Used to order
    /// slur ends across voices and staves.
    pub fn event_time(&self, id: EventId) -> Option<(usize, Fraction)> {
        let loc = self.event_loc(id)?;
        Some((self.measure_index(loc.measure)?, self.event_offset(id)?))
    }

    /// The largest raw ID used anywhere in the score, or 0 if it is empty.
    pub fn max_id(&self) -> u64 {
        let parts = self.part_data.keys().map(|i| i.0);
        let staves = self.staves.keys().map(|i| i.0);
        let measures = self.measure_data.keys().map(|i| i.0);
        let events = self.events.keys().map(|i| i.0);
        let notes = self.note_owner.keys().map(|i| i.0);
        let tuplets = self.tuplets.keys().map(|i| i.0);
        let slurs = self.slurs.keys().map(|i| i.0);
        let annotations = self.annotations.keys().map(|i| i.0);
        parts
            .chain(staves)
            .chain(measures)
            .chain(events)
            .chain(notes)
            .chain(tuplets)
            .chain(slurs)
            .chain(annotations)
            .max()
            .unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------
// Crate-internal record keeping. These keep the indexes in step with the tables;
// they do not keep the score valid on their own. Commands do that.
// ---------------------------------------------------------------------------

impl Score {
    /// Adds or replaces an event record and indexes its notes. Does not touch voice order.
    pub(crate) fn put_event(&mut self, ev: Event, loc: EventLoc) {
        if let Some(old) = self.events.get(&ev.id) {
            let old_notes: Vec<NoteId> = old.notes().map(|n| n.id).collect();
            for n in old_notes {
                self.note_owner.remove(&n);
            }
        }
        for n in ev.notes() {
            self.note_owner.insert(n.id, ev.id);
        }
        self.event_loc.insert(ev.id, loc);
        self.events.insert(ev.id, ev);
    }

    /// Replaces an event's record in place, keeping its location.
    pub(crate) fn update_event(&mut self, ev: Event) {
        let loc = self.event_loc[&ev.id];
        self.put_event(ev, loc);
    }

    /// Removes an event record, its note index entries and any tuplet membership.
    /// Does not touch voice order.
    pub(crate) fn drop_event(&mut self, id: EventId) -> Option<Event> {
        let ev = self.events.remove(&id)?;
        self.event_loc.remove(&id);
        for n in ev.notes() {
            self.note_owner.remove(&n.id);
        }
        if let Some(tid) = ev.tuplet
            && let Some(mut t) = self.tuplets.get(&tid).cloned()
        {
            t.events.retain(|e| *e != id);
            if t.events.is_empty() {
                self.tuplets.remove(&tid);
            } else {
                self.tuplets.insert(tid, t);
            }
        }
        Some(ev)
    }

    pub(crate) fn staff_measure_mut(
        &mut self,
        staff: StaffId,
        measure: MeasureId,
    ) -> &mut StaffMeasure {
        self.content
            .entry(staff)
            .or_default()
            .entry(measure)
            .or_default()
    }

    /// Removes a staff's content in one measure, dropping every event in it.
    pub(crate) fn clear_staff_measure(&mut self, staff: StaffId, measure: MeasureId) {
        let Some(per) = self.content.get_mut(&staff) else {
            return;
        };
        let removed = per.remove(&measure);
        // A staff with no measures has no entry, so equal scores compare equal.
        if per.is_empty() {
            self.content.remove(&staff);
        }
        let Some(sm) = removed else {
            return;
        };
        for (_, events) in sm.voices {
            for e in events {
                self.drop_event(e);
            }
        }
    }

    /// Sets (or with `None`, removes) a clef change, keeping empty maps out so equal
    /// scores compare equal. Does not check that the change is allowed there.
    pub(crate) fn put_clef_change(
        &mut self,
        staff: StaffId,
        measure: MeasureId,
        offset: Fraction,
        clef: Option<Clef>,
    ) {
        let per = self.clef_changes.entry(staff).or_default();
        let changes = per.entry(measure).or_default();
        match clef {
            Some(c) => {
                changes.insert(offset, c);
            }
            None => {
                changes.remove(&offset);
            }
        }
        if changes.is_empty() {
            per.remove(&measure);
        }
        if per.is_empty() {
            self.clef_changes.remove(&staff);
        }
    }

    pub(crate) fn measure_mut(&mut self, id: MeasureId) -> &mut Measure {
        self.measure_data.get_mut(&id).expect("measure exists")
    }
}
