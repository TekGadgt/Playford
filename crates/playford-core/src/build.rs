//! Building a score from records that already carry IDs, for loading files.
//!
//! Commands are the only way to *change* a score, and they issue fresh IDs. A file
//! being loaded already has its IDs, so it is assembled here instead, record by record,
//! and then checked as a whole: every staff gets voice 1 in every measure, filler rests
//! are regrouped the way commands group them, and the validator must find nothing wrong.

use std::collections::HashSet;

use crate::document::Document;
use crate::edit::{BarShape, rebuild_voice_in, slots};
use crate::ids::{AnyId, IdAllocator};
use crate::model::{
    Event, EventLoc, MAX_EVENTS, MAX_MEASURES, MAX_PARTS, MAX_STAFF_MEASURES, MAX_VOICES, Measure,
    Metadata, Part, Score, Staff, Tuplet,
};
use crate::validate::{Violation, validate};

/// Most staves a part may have.
const MAX_STAVES: usize = 4;

/// Assembles a [`Score`] from records with known IDs. See the module docs.
#[derive(Debug, Default)]
pub struct ScoreBuilder {
    score: Score,
    used: HashSet<u64>,
    errors: Vec<Violation>,
    over_event_cap: bool,
}

impl ScoreBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    fn fail(&mut self, message: String, location: Vec<AnyId>) {
        self.errors.push(Violation { message, location });
    }

    /// Records an ID as used. Returns false (and records an error) if it was used before.
    fn claim(&mut self, id: AnyId, raw: u64) -> bool {
        if raw == 0 {
            self.fail(format!("{id:?} uses ID 0, which is never issued"), vec![id]);
            return false;
        }
        if !self.used.insert(raw) {
            self.fail(format!("ID {raw} is used more than once"), vec![id]);
            return false;
        }
        true
    }

    pub fn set_metadata(&mut self, metadata: Metadata) {
        self.score.metadata = metadata;
    }

    /// Groups for the voice-leading checks, of parts added already (checked when the
    /// score is validated).
    pub fn set_check_groups(&mut self, groups: Vec<Vec<crate::PartId>>) {
        self.score.check_groups = groups;
    }

    /// Adds a part and its staves, after the parts added so far. `part.staves` is set
    /// from `staves`.
    pub fn add_part(&mut self, mut part: Part, staves: Vec<Staff>) {
        if self.score.parts.len() >= MAX_PARTS {
            self.fail(
                format!("a score may have at most {MAX_PARTS} parts"),
                vec![],
            );
            return;
        }
        if staves.is_empty() || staves.len() > MAX_STAVES {
            self.fail(
                format!("part {:?} must have 1 to {MAX_STAVES} staves", part.name),
                vec![AnyId::Part(part.id)],
            );
            return;
        }
        if !self.claim(AnyId::Part(part.id), part.id.0) {
            return;
        }
        part.staves = staves.iter().map(|s| s.id).collect();
        for mut staff in staves {
            if self.claim(AnyId::Staff(staff.id), staff.id.0) {
                staff.part = part.id;
                self.score.staves.insert(staff.id, staff);
            }
        }
        self.score.parts.push_back(part.id);
        self.score.part_data.insert(part.id, part);
    }

    /// Adds a measure after the measures added so far.
    pub fn add_measure(&mut self, measure: Measure) {
        if self.score.measures.len() >= MAX_MEASURES {
            self.fail(
                format!("a score may have at most {MAX_MEASURES} measures"),
                vec![],
            );
            return;
        }
        if self.claim(AnyId::Measure(measure.id), measure.id.0) {
            self.score.measures.push_back(measure.id);
            self.score.measure_data.insert(measure.id, measure);
        }
    }

    fn check_loc(&mut self, loc: EventLoc) -> bool {
        if !self.score.staves.contains_key(&loc.staff) {
            self.fail(
                format!("staff {} does not exist", loc.staff),
                vec![AnyId::Staff(loc.staff)],
            );
            return false;
        }
        if !self.score.measure_data.contains_key(&loc.measure) {
            self.fail(
                format!("measure {} does not exist", loc.measure),
                vec![AnyId::Measure(loc.measure)],
            );
            return false;
        }
        if !(1..=MAX_VOICES).contains(&loc.voice) {
            self.fail(
                format!("voice {} is out of range 1 to {MAX_VOICES}", loc.voice),
                vec![AnyId::Staff(loc.staff)],
            );
            return false;
        }
        true
    }

    /// Makes sure a voice exists in a staff and measure, even if it gets no events
    /// (it is then filled with rests).
    pub fn add_voice(&mut self, loc: EventLoc) {
        if self.check_loc(loc) {
            self.score
                .staff_measure_mut(loc.staff, loc.measure)
                .voices
                .entry(loc.voice)
                .or_default();
        }
    }

    /// Appends an event to a voice. If the event is in a tuplet, add the tuplet too
    /// (before or after).
    pub fn add_event(&mut self, loc: EventLoc, event: Event) {
        if self.score.events.len() >= MAX_EVENTS {
            if !self.over_event_cap {
                self.over_event_cap = true;
                self.fail(
                    format!("a score may hold at most {MAX_EVENTS} events"),
                    vec![],
                );
            }
            return;
        }
        if !self.check_loc(loc) || !self.claim(AnyId::Event(event.id), event.id.0) {
            return;
        }
        for n in event.notes() {
            self.claim(AnyId::Note(n.id), n.id.0);
        }
        self.score
            .staff_measure_mut(loc.staff, loc.measure)
            .voices
            .entry(loc.voice)
            .or_default()
            .push_back(event.id);
        self.score.put_event(event, loc);
    }

    pub fn add_tuplet(&mut self, tuplet: Tuplet) {
        if self.claim(AnyId::Tuplet(tuplet.id), tuplet.id.0) {
            self.score.tuplets.insert(tuplet.id, tuplet);
        }
    }

    /// Adds a slur. The validator checks its ends.
    pub fn add_slur(&mut self, slur: crate::model::Slur) {
        if self.claim(AnyId::Slur(slur.id), slur.id.0) {
            self.score.slurs.insert(slur.id, slur);
        }
    }

    /// Adds an annotation. The validator checks its place and content.
    pub fn add_annotation(&mut self, annotation: crate::annotation::Annotation) {
        if self.claim(AnyId::Annotation(annotation.id), annotation.id.0) {
            self.score.annotations.insert(annotation.id, annotation);
        }
    }

    /// Adds a clef change on a staff (after its opening clef). The validator checks
    /// that an event starts there and that it changes the clef.
    pub fn add_clef_change(
        &mut self,
        staff: crate::ids::StaffId,
        measure: crate::ids::MeasureId,
        offset: crate::fraction::Fraction,
        clef: crate::values::Clef,
    ) {
        self.score
            .put_clef_change(staff, measure, offset, Some(clef));
    }

    /// The largest ID claimed so far, or 0.
    pub fn max_id(&self) -> u64 {
        self.used.iter().copied().max().unwrap_or(0)
    }

    /// Finishes the score and wraps it in a [`Document`] with no undo history.
    /// `next_id` is the saved counter; it is raised past every ID in the score if needed.
    pub fn finish(mut self, next_id: u64) -> Result<Document, Vec<Violation>> {
        if !self.errors.is_empty() {
            return Err(self.errors);
        }
        let floor = self.max_id().saturating_add(1);
        if floor == u64::MAX || next_id == u64::MAX {
            return Err(vec![Violation {
                message: "IDs are too large; no IDs would be left to issue".into(),
                location: vec![],
            }]);
        }
        let mut ids = IdAllocator::starting_at(next_id.max(floor));
        let score = &mut self.score;

        let staves: Vec<_> = score
            .parts
            .iter()
            .flat_map(|p| score.part_data[p].staves.iter().copied())
            .collect();
        let measures: Vec<_> = score.measures.iter().copied().collect();
        if staves.len().saturating_mul(measures.len()) > MAX_STAFF_MEASURES {
            return Err(vec![Violation {
                message: format!(
                    "{} staves of {} measures is more than {MAX_STAFF_MEASURES} staff-measures",
                    staves.len(),
                    measures.len()
                ),
                location: vec![],
            }]);
        }
        // One pass over the measures for their shapes, so filling is linear.
        let shapes: Vec<BarShape> = score
            .measure_shapes()
            .into_iter()
            .enumerate()
            .map(|(index, (time, len))| BarShape::with_time(score, index, time, len))
            .collect();
        for &staff in &staves {
            for (&measure, &shape) in measures.iter().zip(&shapes) {
                let voices: Vec<u8> = {
                    let sm = score.staff_measure_mut(staff, measure);
                    sm.voices.entry(1).or_default();
                    sm.voices.keys().copied().collect()
                };
                for voice in voices {
                    let kept = slots(score, staff, measure, voice)
                        .into_iter()
                        .map(|s| (s.start, s.id))
                        .collect();
                    let loc = EventLoc {
                        staff,
                        measure,
                        voice,
                    };
                    if let Err(e) = rebuild_voice_in(score, &mut ids, loc, kept, shape) {
                        return Err(vec![Violation {
                            message: e.message,
                            location: vec![AnyId::Staff(staff), AnyId::Measure(measure)],
                        }]);
                    }
                }
            }
        }
        let problems = validate(score);
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Document::from_score(self.score, ids))
    }
}
