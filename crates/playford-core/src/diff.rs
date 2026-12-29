//! Semantic diff between two scores, by stable ID (DESIGN §4.4).
//!
//! The diff describes musical changes: parts, measures, tuplets and events added,
//! removed or changed. Filler rests (rests Playford fills in and regroups) are not
//! musical content, so they are invisible here: deleting a note shows as that event
//! being removed, and regrouping rests shows nothing. Explicit rests are included.
//!
//! Event positions are compared by measure ID and offset, so inserting a measure
//! earlier in the score does not make later events look moved. Each event snapshot
//! also carries a readable position ("bar 3, beat 2") from its own score.

use std::collections::{BTreeMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::pitch::SpelledPitch;
use crate::resolve::describe_position;
use crate::values::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PartInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument: Option<String>,
    pub transposition: Transposition,
    /// Clefs of the part's staves, top to bottom.
    pub clefs: Vec<Clef>,
    /// Position in the score, from 0 at the top.
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MeasureInfo {
    /// Bar number as shown (a pickup is bar 0).
    pub number: i64,
    pub kind: MeasureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<TimeSignature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeySignature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<Tempo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteInfo {
    pub id: NoteId,
    pub pitch: SpelledPitch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tie_to: Option<NoteId>,
}

/// An event as it is in one score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventInfo {
    pub part: PartId,
    pub staff: StaffId,
    pub measure: MeasureId,
    pub voice: u8,
    /// Offset from the start of the measure, in whole notes.
    pub offset: Fraction,
    /// Readable position in its score, e.g. "bar 3, beat 2". Not compared.
    pub position: String,
    pub value: NoteValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuplet: Option<TupletId>,
    /// Notes, low to high. Empty for a rest.
    pub notes: Vec<NoteInfo>,
}

impl EventInfo {
    pub fn is_rest(&self) -> bool {
        self.notes.is_empty()
    }

    /// Equal apart from the readable position text.
    fn same_as(&self, other: &EventInfo) -> bool {
        EventInfo {
            position: String::new(),
            ..self.clone()
        } == EventInfo {
            position: String::new(),
            ..other.clone()
        }
    }

    /// Whether the event's place (staff, measure, voice or offset) differs from `before`.
    pub fn moved_from(&self, before: &EventInfo) -> bool {
        (self.staff, self.measure, self.voice, self.offset)
            != (before.staff, before.measure, before.voice, before.offset)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    Metadata {
        field: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    PartAdded {
        part: PartId,
        after: PartInfo,
    },
    PartRemoved {
        part: PartId,
        before: PartInfo,
    },
    PartChanged {
        part: PartId,
        before: PartInfo,
        after: PartInfo,
    },
    MeasureAdded {
        measure: MeasureId,
        after: MeasureInfo,
    },
    MeasureRemoved {
        measure: MeasureId,
        before: MeasureInfo,
    },
    /// The kind, or an explicit time or key signature change, differs.
    MeasureChanged {
        measure: MeasureId,
        before: MeasureInfo,
        after: MeasureInfo,
    },
    TupletAdded {
        tuplet: TupletId,
        actual: u8,
        normal: u8,
        unit: NoteValue,
    },
    TupletRemoved {
        tuplet: TupletId,
        actual: u8,
        normal: u8,
        unit: NoteValue,
    },
    EventAdded {
        event: EventId,
        after: EventInfo,
    },
    EventRemoved {
        event: EventId,
        before: EventInfo,
    },
    /// Anything about the event differs: place, value, tuplet, notes, pitches or ties.
    EventChanged {
        event: EventId,
        before: EventInfo,
        after: EventInfo,
    },
    /// A clef change after a staff's opening clef. (A change to the opening clef is a
    /// `part_changed`.)
    ClefAdded {
        at: ClefInfo,
        clef: Clef,
    },
    ClefRemoved {
        at: ClefInfo,
        clef: Clef,
    },
    ClefChanged {
        at: ClefInfo,
        before: Clef,
        after: Clef,
    },
    SlurAdded {
        slur: SlurId,
        after: SlurInfo,
    },
    SlurRemoved {
        slur: SlurId,
        before: SlurInfo,
    },
    /// One or both ends are now on other events or notes.
    SlurChanged {
        slur: SlurId,
        before: SlurInfo,
        after: SlurInfo,
    },
    HarmonyAdded {
        annotation: AnnotationId,
        after: HarmonyInfo,
    },
    HarmonyRemoved {
        annotation: AnnotationId,
        before: HarmonyInfo,
    },
    /// The span moved, or what it says changed.
    HarmonyChanged {
        annotation: AnnotationId,
        before: HarmonyInfo,
        after: HarmonyInfo,
    },
}

/// A harmony span as it is in one score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HarmonyInfo {
    /// Readable start, e.g. "bar 3, beat 2".
    pub from: String,
    /// Readable end: "bar 4, beat 1", or "the end of bar 8".
    pub to: String,
    #[serde(flatten)]
    pub harmony: crate::annotation::Harmony,
}

/// A slur as it is in one score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SlurInfo {
    pub part: PartId,
    pub start: SlurEndInfo,
    pub end: SlurEndInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SlurEndInfo {
    pub event: EventId,
    /// The note the end is narrowed to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<NoteId>,
    /// Readable position, e.g. "bar 3, beat 2". Not compared.
    pub position: String,
}

/// Where a clef change is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClefInfo {
    pub part: PartId,
    pub staff: StaffId,
    pub measure: MeasureId,
    /// Offset from the start of the measure, in whole notes.
    pub offset: Fraction,
    /// Readable position, e.g. "bar 3, beat 2", in the score that has the change.
    pub position: String,
}

/// The musical differences between two scores, in score order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScoreDiff {
    pub changes: Vec<Change>,
}

impl ScoreDiff {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn len(&self) -> usize {
        self.changes.len()
    }
}

fn part_info(score: &Score, p: &Part) -> PartInfo {
    PartInfo {
        name: p.name.clone(),
        instrument: p.instrument.clone(),
        transposition: p.transposition,
        clefs: p
            .staves
            .iter()
            .filter_map(|s| score.staff(*s))
            .map(|s| s.clef)
            .collect(),
        index: score.parts.index_of(&p.id).unwrap_or(0),
    }
}

fn measure_info(score: &Score, m: &Measure) -> MeasureInfo {
    let index = score.measure_index(m.id).unwrap_or(0);
    MeasureInfo {
        number: score.measure_number(index),
        kind: m.kind,
        time: m.time,
        key: m.key,
        tempo: m.tempo.clone(),
    }
}

fn is_filler(ev: &Event) -> bool {
    ev.is_rest() && !ev.explicit && ev.tuplet.is_none()
}

/// Snapshot of an event, or `None` if it is absent or a filler rest.
fn event_info(score: &Score, id: EventId) -> Option<EventInfo> {
    let ev = score.event(id)?;
    if is_filler(ev) {
        return None;
    }
    let loc = score.event_loc(id)?;
    let offset = score.event_offset(id)?;
    let index = score.measure_index(loc.measure)?;
    Some(EventInfo {
        part: score.staff(loc.staff)?.part,
        staff: loc.staff,
        measure: loc.measure,
        voice: loc.voice,
        offset,
        position: describe_position(score, index, offset),
        value: ev.value,
        tuplet: ev.tuplet,
        notes: ev
            .notes()
            .map(|n| NoteInfo {
                id: n.id,
                pitch: n.pitch,
                tie_to: n.tie_to,
            })
            .collect(),
    })
}

/// Sort key putting changes in score order: metadata, parts, measures, then music by
/// bar, offset, staff and voice.
fn order_key(
    change: &Change,
    before: &Score,
    after: &Score,
) -> (u8, usize, Fraction, usize, u8, u64) {
    let staff_index =
        |s: &Score, staff: StaffId| s.staves().position(|x| x.id == staff).unwrap_or(usize::MAX);
    let at = |s: &Score, info: &EventInfo, id: u64| {
        let bar = s.measure_index(info.measure).unwrap_or(usize::MAX);
        (
            3,
            bar,
            info.offset,
            staff_index(s, info.staff),
            info.voice,
            id,
        )
    };
    match change {
        Change::Metadata { .. } => (0, 0, Fraction::ZERO, 0, 0, 0),
        Change::PartAdded { part, after: info }
        | Change::PartChanged {
            part, after: info, ..
        } => (1, info.index, Fraction::ZERO, 0, 0, part.raw()),
        Change::PartRemoved { part, before: info } => {
            (1, info.index, Fraction::ZERO, 0, 0, part.raw())
        }
        Change::MeasureAdded {
            measure,
            after: info,
        }
        | Change::MeasureChanged {
            measure,
            after: info,
            ..
        } => (
            2,
            info.number.max(0) as usize,
            Fraction::ZERO,
            0,
            0,
            measure.raw(),
        ),
        Change::MeasureRemoved {
            measure,
            before: info,
        } => (
            2,
            info.number.max(0) as usize,
            Fraction::ZERO,
            0,
            0,
            measure.raw(),
        ),
        Change::TupletAdded { tuplet, .. } => {
            let first = after
                .tuplet(*tuplet)
                .and_then(|t| t.events.front().copied());
            match first.and_then(|e| event_info(after, e)) {
                Some(info) => at(after, &info, tuplet.raw()),
                None => (3, usize::MAX, Fraction::ZERO, 0, 0, tuplet.raw()),
            }
        }
        Change::TupletRemoved { tuplet, .. } => {
            let first = before
                .tuplet(*tuplet)
                .and_then(|t| t.events.front().copied());
            match first.and_then(|e| event_info(before, e)) {
                Some(info) => at(before, &info, tuplet.raw()),
                None => (3, usize::MAX, Fraction::ZERO, 0, 0, tuplet.raw()),
            }
        }
        Change::EventAdded { event, after: info }
        | Change::EventChanged {
            event, after: info, ..
        } => at(after, info, event.raw()),
        Change::EventRemoved {
            event,
            before: info,
        } => at(before, info, event.raw()),
        Change::ClefAdded { at: info, .. } | Change::ClefChanged { at: info, .. } => {
            clef_at(after, info)
        }
        Change::ClefRemoved { at: info, .. } => clef_at(before, info),
        Change::SlurAdded { slur, .. } | Change::SlurChanged { slur, .. } => slur_at(after, *slur),
        Change::SlurRemoved { slur, .. } => slur_at(before, *slur),
        Change::HarmonyAdded { annotation, .. } | Change::HarmonyChanged { annotation, .. } => {
            harmony_at(after, *annotation)
        }
        Change::HarmonyRemoved { annotation, .. } => harmony_at(before, *annotation),
    }
}

fn harmony_at(s: &Score, id: AnnotationId) -> (u8, usize, Fraction, usize, u8, u64) {
    let start = s.annotation(id).and_then(|a| a.harmony()).map(|h| h.start);
    let (bar, offset) = start
        .map(|p| (s.measure_index(p.measure).unwrap_or(usize::MAX), p.offset))
        .unwrap_or((usize::MAX, Fraction::ZERO));
    (3, bar, offset, usize::MAX, 0, id.raw())
}

fn harmony_info(s: &Score, h: &crate::annotation::HarmonySpan) -> HarmonyInfo {
    let (from, to) = crate::annotation::describe_span(s, h);
    HarmonyInfo {
        from,
        to,
        harmony: h.harmony.clone(),
    }
}

fn clef_at(s: &Score, info: &ClefInfo) -> (u8, usize, Fraction, usize, u8, u64) {
    (
        3,
        s.measure_index(info.measure).unwrap_or(usize::MAX),
        info.offset,
        s.staves()
            .position(|x| x.id == info.staff)
            .unwrap_or(usize::MAX),
        0,
        info.staff.raw(),
    )
}

fn slur_at(s: &Score, id: SlurId) -> (u8, usize, Fraction, usize, u8, u64) {
    let start = s.slur(id).map(|x| x.start.event);
    let (bar, offset) = start
        .and_then(|e| s.event_time(e))
        .unwrap_or((usize::MAX, Fraction::ZERO));
    let staff = start
        .and_then(|e| s.event_loc(e))
        .and_then(|l| s.staves().position(|x| x.id == l.staff))
        .unwrap_or(usize::MAX);
    (3, bar, offset, staff, 0, id.raw())
}

fn slur_info(s: &Score, slur: &Slur) -> SlurInfo {
    let end = |e: SlurEnd| {
        let position = s
            .event_time(e.event)
            .map(|(i, o)| describe_position(s, i, o))
            .unwrap_or_default();
        SlurEndInfo {
            event: e.event,
            note: e.note,
            position,
        }
    };
    SlurInfo {
        part: s
            .event_loc(slur.start.event)
            .and_then(|l| s.staff(l.staff))
            .map_or(PartId(0), |st| st.part),
        start: end(slur.start),
        end: end(slur.end),
    }
}

fn clef_info(s: &Score, staff: StaffId, measure: MeasureId, offset: Fraction) -> ClefInfo {
    let index = s.measure_index(measure).unwrap_or(0);
    ClefInfo {
        part: s.staff(staff).map_or(PartId(0), |st| st.part),
        staff,
        measure,
        offset,
        position: describe_position(s, index, offset),
    }
}

/// Every clef change, by place.
fn clef_map(s: &Score) -> BTreeMap<(StaffId, MeasureId, Fraction), Clef> {
    s.clef_changes
        .iter()
        .flat_map(|(sid, per)| {
            per.iter()
                .flat_map(move |(mid, m)| m.iter().map(move |(o, c)| ((*sid, *mid, *o), *c)))
        })
        .collect()
}

/// JSON Schema for [`ScoreDiff`], for models that receive diffs.
pub fn diff_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(ScoreDiff)).expect("schema serializes")
}

/// The musical differences from `before` to `after`.
pub fn diff(before: &Score, after: &Score) -> ScoreDiff {
    let mut changes = Vec::new();

    for (field, b, a) in [
        ("title", &before.metadata.title, &after.metadata.title),
        (
            "composer",
            &before.metadata.composer,
            &after.metadata.composer,
        ),
    ] {
        if b != a {
            changes.push(Change::Metadata {
                field: field.to_string(),
                before: b.clone(),
                after: a.clone(),
            });
        }
    }
    if before.metadata.paper != after.metadata.paper {
        changes.push(Change::Metadata {
            field: "paper".into(),
            before: Some(before.metadata.paper.as_str().into()),
            after: Some(after.metadata.paper.as_str().into()),
        });
    }

    // The groups for the checks, by part name.
    let groups = |s: &Score| {
        (!s.check_groups.is_empty()).then(|| {
            s.check_groups
                .iter()
                .map(|g| {
                    g.iter()
                        .filter_map(|p| s.part(*p).map(|p| p.name.as_str()))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .collect::<Vec<_>>()
                .join(" | ")
        })
    };
    if before.check_groups != after.check_groups {
        let (b, a) = (groups(before), groups(after));
        if b != a {
            changes.push(Change::Metadata {
                field: "grouping for the checks".into(),
                before: b,
                after: a,
            });
        }
    }

    // Parts.
    for p in before.parts() {
        match after.part(p.id) {
            None => changes.push(Change::PartRemoved {
                part: p.id,
                before: part_info(before, p),
            }),
            Some(q) => {
                let (b, a) = (part_info(before, p), part_info(after, q));
                if b != a {
                    changes.push(Change::PartChanged {
                        part: p.id,
                        before: b,
                        after: a,
                    });
                }
            }
        }
    }
    for q in after.parts() {
        if before.part(q.id).is_none() {
            changes.push(Change::PartAdded {
                part: q.id,
                after: part_info(after, q),
            });
        }
    }

    // Measures. Bar numbers shift when measures are added; only the kind and explicit
    // signature changes count as a change to a measure.
    for m in before.measures() {
        match after.measure(m.id) {
            None => changes.push(Change::MeasureRemoved {
                measure: m.id,
                before: measure_info(before, m),
            }),
            Some(n) => {
                if (m.kind, m.time, m.key, &m.tempo) != (n.kind, n.time, n.key, &n.tempo) {
                    changes.push(Change::MeasureChanged {
                        measure: m.id,
                        before: measure_info(before, m),
                        after: measure_info(after, n),
                    });
                }
            }
        }
    }
    for n in after.measures() {
        if before.measure(n.id).is_none() {
            changes.push(Change::MeasureAdded {
                measure: n.id,
                after: measure_info(after, n),
            });
        }
    }

    // Tuplets.
    for (id, t) in &before.tuplets {
        if !after.tuplets.contains_key(id) {
            changes.push(Change::TupletRemoved {
                tuplet: *id,
                actual: t.actual,
                normal: t.normal,
                unit: t.unit,
            });
        }
    }
    for (id, t) in &after.tuplets {
        if !before.tuplets.contains_key(id) {
            changes.push(Change::TupletAdded {
                tuplet: *id,
                actual: t.actual,
                normal: t.normal,
                unit: t.unit,
            });
        }
    }

    // Events. Unchanged event records shared between the two scores are skipped
    // quickly by comparing records first.
    let ids: HashSet<EventId> = before
        .events
        .keys()
        .chain(after.events.keys())
        .copied()
        .collect();
    for id in ids {
        let (b_ev, a_ev) = (before.events.get(&id), after.events.get(&id));
        if let (Some(b), Some(a)) = (b_ev, a_ev)
            && b == a
            && before.event_loc(id) == after.event_loc(id)
            && before.event_offset(id) == after.event_offset(id)
        {
            continue;
        }
        match (event_info(before, id), event_info(after, id)) {
            (None, None) => {}
            (Some(b), None) => changes.push(Change::EventRemoved {
                event: id,
                before: b,
            }),
            (None, Some(a)) => changes.push(Change::EventAdded {
                event: id,
                after: a,
            }),
            (Some(b), Some(a)) => {
                if !b.same_as(&a) {
                    changes.push(Change::EventChanged {
                        event: id,
                        before: b,
                        after: a,
                    });
                }
            }
        }
    }

    // Clef changes.
    if before.clef_changes != after.clef_changes {
        let (b, a) = (clef_map(before), clef_map(after));
        for (&(staff, measure, offset), &clef) in &b {
            match a.get(&(staff, measure, offset)) {
                None => changes.push(Change::ClefRemoved {
                    at: clef_info(before, staff, measure, offset),
                    clef,
                }),
                Some(&new) if new != clef => changes.push(Change::ClefChanged {
                    at: clef_info(after, staff, measure, offset),
                    before: clef,
                    after: new,
                }),
                Some(_) => {}
            }
        }
        for (&(staff, measure, offset), &clef) in &a {
            if !b.contains_key(&(staff, measure, offset)) {
                changes.push(Change::ClefAdded {
                    at: clef_info(after, staff, measure, offset),
                    clef,
                });
            }
        }
    }

    // Slurs: compared by their ends.
    for (id, b) in &before.slurs {
        match after.slurs.get(id) {
            None => changes.push(Change::SlurRemoved {
                slur: *id,
                before: slur_info(before, b),
            }),
            Some(a) => {
                // Ends moving with their events show as event changes, not here.
                if a != b {
                    changes.push(Change::SlurChanged {
                        slur: *id,
                        before: slur_info(before, b),
                        after: slur_info(after, a),
                    });
                }
            }
        }
    }
    for (id, a) in &after.slurs {
        if !before.slurs.contains_key(id) {
            changes.push(Change::SlurAdded {
                slur: *id,
                after: slur_info(after, a),
            });
        }
    }

    // Harmony spans: compared by place and content.
    for (id, b) in &before.annotations {
        let Some(bh) = b.harmony() else { continue };
        match after.annotations.get(id).and_then(|a| a.harmony()) {
            None => changes.push(Change::HarmonyRemoved {
                annotation: *id,
                before: harmony_info(before, bh),
            }),
            Some(ah) => {
                if ah != bh {
                    changes.push(Change::HarmonyChanged {
                        annotation: *id,
                        before: harmony_info(before, bh),
                        after: harmony_info(after, ah),
                    });
                }
            }
        }
    }
    for (id, a) in &after.annotations {
        if let Some(ah) = a.harmony()
            && !before.annotations.contains_key(id)
        {
            changes.push(Change::HarmonyAdded {
                annotation: *id,
                after: harmony_info(after, ah),
            });
        }
    }

    let mut keyed: Vec<_> = changes
        .into_iter()
        .map(|c| (order_key(&c, before, after), c))
        .collect();
    keyed.sort_by_key(|x| x.0);
    ScoreDiff {
        changes: keyed.into_iter().map(|(_, c)| c).collect(),
    }
}

impl ScoreDiff {
    /// Counts of changes by kind, for short summaries.
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        let mut m = BTreeMap::new();
        for c in &self.changes {
            let k = match c {
                Change::Metadata { .. } => "metadata",
                Change::PartAdded { .. } => "parts_added",
                Change::PartRemoved { .. } => "parts_removed",
                Change::PartChanged { .. } => "parts_changed",
                Change::MeasureAdded { .. } => "measures_added",
                Change::MeasureRemoved { .. } => "measures_removed",
                Change::MeasureChanged { .. } => "measures_changed",
                Change::TupletAdded { .. } => "tuplets_added",
                Change::TupletRemoved { .. } => "tuplets_removed",
                Change::EventAdded { .. } => "events_added",
                Change::EventRemoved { .. } => "events_removed",
                Change::EventChanged { .. } => "events_changed",
                Change::ClefAdded { .. } => "clefs_added",
                Change::ClefRemoved { .. } => "clefs_removed",
                Change::ClefChanged { .. } => "clefs_changed",
                Change::SlurAdded { .. } => "slurs_added",
                Change::SlurRemoved { .. } => "slurs_removed",
                Change::SlurChanged { .. } => "slurs_changed",
                Change::HarmonyAdded { .. } => "harmony_added",
                Change::HarmonyRemoved { .. } => "harmony_removed",
                Change::HarmonyChanged { .. } => "harmony_changed",
            };
            *m.entry(k).or_insert(0) += 1;
        }
        m
    }
}
