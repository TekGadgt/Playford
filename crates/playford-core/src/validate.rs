//! The score validator (DESIGN §3.5). Checks every invariant of the model.
//!
//! Commands check their own preconditions and report user errors. The validator is
//! the safety net that runs after every transaction: if it finds a problem, that is
//! a bug in a command, and the transaction is rolled back with an internal error.

use std::collections::{HashMap, HashSet};

use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::*;
use crate::values::MeasureKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    pub message: String,
    pub location: Vec<AnyId>,
}

struct Checker<'a> {
    score: &'a Score,
    out: Vec<Violation>,
}

impl Checker<'_> {
    fn fail(&mut self, message: impl Into<String>, location: impl IntoIterator<Item = AnyId>) {
        self.out.push(Violation {
            message: message.into(),
            location: location.into_iter().collect(),
        });
    }
}

/// Checks every invariant and returns the violations found (empty when valid).
pub fn validate(score: &Score) -> Vec<Violation> {
    let mut c = Checker {
        score,
        out: Vec::new(),
    };
    check_parts(&mut c);
    check_measures(&mut c);
    check_content(&mut c);
    check_events(&mut c);
    check_ties(&mut c);
    check_tuplets(&mut c);
    check_clefs(&mut c);
    check_slurs(&mut c);
    check_annotations(&mut c);
    c.out
}

fn check_parts(c: &mut Checker) {
    let s = c.score;
    for (what, v) in [
        ("title", &s.metadata.title),
        ("composer", &s.metadata.composer),
    ] {
        if let Some(problem) = v.as_deref().and_then(|v| text_problem(what, v)) {
            c.fail(problem, []);
        }
    }
    let mut grouped: Vec<PartId> = Vec::new();
    for g in &s.check_groups {
        if g.is_empty() {
            c.fail("a check group is empty".to_string(), []);
        }
        for p in g {
            if !s.part_data.contains_key(p) {
                c.fail(format!("check group names missing part {p}"), []);
            } else if grouped.contains(p) {
                c.fail(format!("part {p} is in two check groups"), []);
            }
            grouped.push(*p);
        }
    }
    for p in s.part_data.values() {
        for (what, v) in [
            ("part name", Some(p.name.as_str())),
            ("instrument name", p.instrument.as_deref()),
        ] {
            if let Some(problem) = v.and_then(|v| text_problem(what, v)) {
                c.fail(problem, [AnyId::Part(p.id)]);
            }
        }
    }
    let mut seen = HashSet::new();
    let mut names = HashSet::new();
    let mut staff_seen = HashSet::new();
    for pid in &s.parts {
        if !seen.insert(*pid) {
            c.fail(
                format!("part {pid} appears twice in the part order"),
                [AnyId::Part(*pid)],
            );
        }
        let Some(p) = s.part_data.get(pid) else {
            c.fail(
                format!("part {pid} is in the part order but has no data"),
                [AnyId::Part(*pid)],
            );
            continue;
        };
        if p.id != *pid {
            c.fail(
                format!("part {pid} is stored under the wrong ID"),
                [AnyId::Part(*pid)],
            );
        }
        if p.name.trim().is_empty() {
            c.fail(format!("part {pid} has an empty name"), [AnyId::Part(*pid)]);
        }
        if !names.insert(p.name.to_lowercase()) {
            c.fail(
                format!("part name {:?} is used twice", p.name),
                [AnyId::Part(*pid)],
            );
        }
        if p.staves.is_empty() {
            c.fail(format!("part {pid} has no staves"), [AnyId::Part(*pid)]);
        }
        for sid in &p.staves {
            if !staff_seen.insert(*sid) {
                c.fail(format!("staff {sid} is listed twice"), [AnyId::Staff(*sid)]);
            }
            match s.staves.get(sid) {
                None => c.fail(
                    format!("staff {sid} of part {pid} does not exist"),
                    [AnyId::Staff(*sid)],
                ),
                Some(st) => {
                    if st.part != *pid || st.id != *sid {
                        c.fail(
                            format!("staff {sid} points at the wrong part"),
                            [AnyId::Staff(*sid)],
                        );
                    }
                }
            }
        }
    }
    if s.part_data.len() != s.parts.len() {
        c.fail("there are parts missing from the part order", []);
    }
    if s.staves.len() != staff_seen.len() {
        c.fail("there are staves that belong to no part", []);
    }
}

fn check_measures(c: &mut Checker) {
    let s = c.score;
    let mut seen = HashSet::new();
    for (i, mid) in s.measures.iter().enumerate() {
        if !seen.insert(*mid) {
            c.fail(
                format!("measure {mid} appears twice"),
                [AnyId::Measure(*mid)],
            );
        }
        let Some(m) = s.measure_data.get(mid) else {
            c.fail(format!("measure {mid} has no data"), [AnyId::Measure(*mid)]);
            continue;
        };
        if m.id != *mid {
            c.fail(
                format!("measure {mid} is stored under the wrong ID"),
                [AnyId::Measure(*mid)],
            );
        }
        if i == 0 && (m.time.is_none() || m.key.is_none()) {
            c.fail(
                "the first measure must set both a time and a key signature",
                [AnyId::Measure(*mid)],
            );
        }
        if let Some(t) = m.time
            && let Err(e) = t.check()
        {
            c.fail(e, [AnyId::Measure(*mid)]);
        }
        if let Some(k) = m.key
            && let Err(e) = k.check()
        {
            c.fail(e, [AnyId::Measure(*mid)]);
        }
        if let Some(t) = &m.tempo
            && let Err(e) = t.check()
        {
            c.fail(e, [AnyId::Measure(*mid)]);
        }
        match m.kind {
            MeasureKind::Regular => {}
            MeasureKind::Pickup { length } => {
                if i != 0 {
                    c.fail(
                        "a pickup bar can only be the first measure",
                        [AnyId::Measure(*mid)],
                    );
                }
                if !length.is_positive() || length >= s.time_signature_at(i).bar_length() {
                    c.fail(
                        format!(
                            "pickup length {length} must be positive and shorter than a full bar"
                        ),
                        [AnyId::Measure(*mid)],
                    );
                }
            }
            MeasureKind::Irregular { length } | MeasureKind::Free { length } => {
                if !length.is_positive() {
                    c.fail(
                        format!("measure length {length} must be positive"),
                        [AnyId::Measure(*mid)],
                    );
                }
            }
        }
    }
    if s.measure_data.len() != s.measures.len() {
        c.fail("there are measures missing from the measure order", []);
    }
}

fn check_content(c: &mut Checker) {
    let s = c.score;
    let mut placed: HashMap<EventId, EventLoc> = HashMap::new();
    let staff_ids: Vec<StaffId> = s.staves().map(|st| st.id).collect();
    let shapes = s.measure_shapes();
    for sid in &staff_ids {
        for (i, mid) in s.measures.iter().enumerate() {
            let Some(sm) = s.staff_measure(*sid, *mid) else {
                c.fail(
                    format!("staff {sid} has no content in measure {mid}"),
                    [AnyId::Staff(*sid), AnyId::Measure(*mid)],
                );
                continue;
            };
            if !sm.voices.contains_key(&1) {
                c.fail(
                    format!("staff {sid} has no voice 1 in measure {mid}"),
                    [AnyId::Staff(*sid), AnyId::Measure(*mid)],
                );
            }
            let expected = shapes[i].1;
            for (v, events) in &sm.voices {
                if !(1..=MAX_VOICES).contains(v) {
                    c.fail(
                        format!("voice {v} is out of range 1 to {MAX_VOICES}"),
                        [AnyId::Staff(*sid)],
                    );
                }
                let mut total = Fraction::ZERO;
                for e in events {
                    let loc = EventLoc {
                        staff: *sid,
                        measure: *mid,
                        voice: *v,
                    };
                    if placed.insert(*e, loc).is_some() {
                        c.fail(format!("event {e} is placed twice"), [AnyId::Event(*e)]);
                    }
                    match s.events.get(e) {
                        None => c.fail(
                            format!("event {e} is placed but does not exist"),
                            [AnyId::Event(*e)],
                        ),
                        Some(ev) => total += s.event_duration(ev),
                    }
                    if s.event_loc.get(e) != Some(&loc) {
                        c.fail(
                            format!("location index for event {e} is wrong"),
                            [AnyId::Event(*e)],
                        );
                    }
                }
                if total != expected {
                    c.fail(
                        format!(
                            "staff {sid}, measure {mid}, voice {v} adds up to {total} but the bar is {expected}"
                        ),
                        [AnyId::Staff(*sid), AnyId::Measure(*mid)],
                    );
                }
            }
        }
    }
    // No content for staves or measures that do not exist.
    for (sid, per_measure) in &s.content {
        if !s.staves.contains_key(sid) {
            c.fail(
                format!("content exists for missing staff {sid}"),
                [AnyId::Staff(*sid)],
            );
        }
        for mid in per_measure.keys() {
            if !s.measure_data.contains_key(mid) {
                c.fail(
                    format!("content exists for missing measure {mid}"),
                    [AnyId::Measure(*mid)],
                );
            }
        }
    }
    if placed.len() != s.events.len() {
        c.fail(
            format!(
                "{} events exist but {} are placed in voices",
                s.events.len(),
                placed.len()
            ),
            [],
        );
    }
    if s.event_loc.len() != s.events.len() {
        c.fail("the event location index has stale entries", []);
    }
}

fn check_events(c: &mut Checker) {
    let s = c.score;
    let mut note_count = 0;
    for (eid, ev) in &s.events {
        if ev.id != *eid {
            c.fail(
                format!("event {eid} is stored under the wrong ID"),
                [AnyId::Event(*eid)],
            );
        }
        if let Err(e) = ev.value.check() {
            c.fail(e, [AnyId::Event(*eid)]);
        }
        if let EventKind::Pitched { notes } = &ev.kind {
            if notes.is_empty() {
                c.fail(
                    format!("pitched event {eid} has no notes"),
                    [AnyId::Event(*eid)],
                );
            }
            let mut pitches = HashSet::new();
            for n in notes {
                note_count += 1;
                if let Err(e) = n.pitch.check() {
                    c.fail(e, [AnyId::Note(n.id)]);
                }
                if !pitches.insert(n.pitch) {
                    c.fail(
                        format!("event {eid} has {} twice", n.pitch),
                        [AnyId::Event(*eid)],
                    );
                }
                if s.note_owner.get(&n.id) != Some(eid) {
                    c.fail(
                        format!("note index for {} is wrong", n.id),
                        [AnyId::Note(n.id)],
                    );
                }
            }
        }
    }
    if s.note_owner.len() != note_count {
        c.fail("the note index has stale or duplicate entries", []);
    }
}

fn check_ties(c: &mut Checker) {
    let s = c.score;
    let mut targets = HashSet::new();
    for ev in s.events.values() {
        for n in ev.notes() {
            let Some(target) = n.tie_to else { continue };
            if !targets.insert(target) {
                c.fail(
                    format!("note {target} is the end of more than one tie"),
                    [AnyId::Note(target)],
                );
            }
            let next = s.next_in_voice(ev.id);
            let target_event = s.note_event(target);
            if next.is_none() || target_event != next {
                c.fail(
                    format!(
                        "note {} is tied to {target}, which is not in the next event",
                        n.id
                    ),
                    [AnyId::Note(n.id)],
                );
                continue;
            }
            if let Some(t) = s.note(target)
                && t.pitch.midi() != n.pitch.midi()
            {
                c.fail(
                    format!(
                        "note {} ({}) is tied to a different pitch ({})",
                        n.id, n.pitch, t.pitch
                    ),
                    [AnyId::Note(n.id)],
                );
            }
        }
    }
}

fn check_tuplets(c: &mut Checker) {
    let s = c.score;
    for (tid, t) in &s.tuplets {
        if t.actual == 0 || t.normal == 0 {
            c.fail(
                format!("tuplet {tid} has a zero ratio"),
                [AnyId::Tuplet(*tid)],
            );
        }
        if t.events.is_empty() {
            c.fail(format!("tuplet {tid} has no events"), [AnyId::Tuplet(*tid)]);
            continue;
        }
        let written: Fraction = t
            .events
            .iter()
            .filter_map(|e| s.events.get(e))
            .map(|ev| ev.value.length())
            .sum();
        if written != t.written_length() {
            c.fail(
                format!(
                    "tuplet {tid} members add up to {written} written, not {}",
                    t.written_length()
                ),
                [AnyId::Tuplet(*tid)],
            );
        }
        let first = t.events[0];
        let Some(loc) = s.event_loc(first) else {
            c.fail(
                format!("tuplet {tid} contains missing event {first}"),
                [AnyId::Tuplet(*tid)],
            );
            continue;
        };
        let voice = s
            .voice(loc.staff, loc.measure, loc.voice)
            .cloned()
            .unwrap_or_default();
        let start = voice.index_of(&first).unwrap_or(0);
        for (k, e) in t.events.iter().enumerate() {
            if voice.get(start + k) != Some(e) {
                c.fail(
                    format!("tuplet {tid} members are not contiguous in one voice"),
                    [AnyId::Tuplet(*tid)],
                );
                break;
            }
            if s.events.get(e).and_then(|ev| ev.tuplet) != Some(*tid) {
                c.fail(
                    format!("event {e} does not point back at tuplet {tid}"),
                    [AnyId::Event(*e)],
                );
            }
        }
    }
    for ev in s.events.values() {
        if let Some(tid) = ev.tuplet
            && !s
                .tuplets
                .get(&tid)
                .is_some_and(|t| t.events.contains(&ev.id))
        {
            c.fail(
                format!(
                    "event {} points at tuplet {tid}, which does not contain it",
                    ev.id
                ),
                [AnyId::Event(ev.id)],
            );
        }
    }
}

fn check_clefs(c: &mut Checker) {
    let s = c.score;
    for (sid, per) in &s.clef_changes {
        if !s.staves.contains_key(sid) {
            c.fail(
                format!("staff {sid} has clef changes but does not exist"),
                [AnyId::Staff(*sid)],
            );
            continue;
        }
        let mut changes = Vec::new();
        for (mid, m) in per {
            let Some(index) = s.measure_index(*mid) else {
                c.fail(
                    format!("staff {sid} has clef changes in measure {mid}, which does not exist"),
                    [AnyId::Staff(*sid), AnyId::Measure(*mid)],
                );
                continue;
            };
            if m.is_empty() {
                c.fail(
                    format!("staff {sid} has an empty clef-change entry in measure {mid}"),
                    [AnyId::Staff(*sid), AnyId::Measure(*mid)],
                );
            }
            let starts = crate::clef::event_starts(s, *sid, *mid);
            for (o, clef) in m {
                if !starts.contains(o) {
                    c.fail(
                        format!("staff {sid} has a clef change in measure {mid} at {o}, where no event starts"),
                        [AnyId::Staff(*sid), AnyId::Measure(*mid)],
                    );
                }
                if index == 0 && o.is_zero() {
                    c.fail(
                        format!("staff {sid} has a clef change at the very start of the score"),
                        [AnyId::Staff(*sid)],
                    );
                }
                changes.push((index, *o, *clef, *mid));
            }
        }
        changes.sort_by_key(|(i, o, _, _)| (*i, *o));
        let mut current = s.staves[sid].clef;
        for (_, _, clef, mid) in changes {
            if clef == current {
                c.fail(
                    format!("staff {sid} has a clef change in measure {mid} to the clef already in force"),
                    [AnyId::Staff(*sid), AnyId::Measure(mid)],
                );
            }
            current = clef;
        }
    }
}

fn check_slurs(c: &mut Checker) {
    let s = c.score;
    let mut ends: HashMap<(SlurEnd, SlurEnd), SlurId> = HashMap::new();
    let mut sorted: Vec<&Slur> = s.slurs.values().collect();
    sorted.sort_by_key(|sl| sl.id);
    for slur in sorted {
        if let Some(other) = ends.insert((slur.start, slur.end), slur.id) {
            c.fail(
                format!("slur {} joins the same notes as slur {other}", slur.id),
                [AnyId::Slur(slur.id)],
            );
        }
    }
    for (id, slur) in &s.slurs {
        let at = [AnyId::Slur(*id)];
        if slur.id != *id {
            c.fail(format!("slur {id} is stored under the wrong ID"), at);
        }
        let mut parts = Vec::new();
        for (which, e) in [("start", slur.start), ("end", slur.end)] {
            let Some(ev) = s.events.get(&e.event) else {
                c.fail(
                    format!("slur {id}'s {which} is {}, which does not exist", e.event),
                    at,
                );
                continue;
            };
            if ev.is_rest() {
                c.fail(format!("slur {id}'s {which} is a rest"), at);
            }
            if let Some(n) = e.note {
                if !ev.notes().any(|m| m.id == n) {
                    c.fail(
                        format!("slur {id}'s {which} names {n}, which is not in {}", e.event),
                        at,
                    );
                }
                if ev.note_count() < 2 {
                    c.fail(
                        format!("slur {id}'s {which} names a note of a single-note event"),
                        at,
                    );
                }
            }
            parts.push(
                s.event_loc(e.event)
                    .and_then(|l| s.staff(l.staff))
                    .map(|st| st.part),
            );
        }
        if parts.len() == 2 && parts[0] != parts[1] {
            c.fail(format!("slur {id} joins two parts"), at);
        }
        if s.event_time(slur.start.event) >= s.event_time(slur.end.event) {
            c.fail(format!("slur {id} does not start before it ends"), at);
        }
    }
}

fn check_annotations(c: &mut Checker) {
    let s = c.score;
    if s.annotations.is_empty() {
        return;
    }
    let tl = crate::annotation::Timeline::of(s);
    let mut spans = Vec::new();
    for (id, a) in &s.annotations {
        let at = [AnyId::Annotation(*id)];
        if a.id != *id {
            c.fail(format!("annotation {id} is stored under the wrong ID"), at);
        }
        let Some(h) = a.harmony() else { continue };
        if let Some(p) = h.harmony.problem() {
            c.fail(format!("harmony span {id}: {p}"), at);
        }
        for n in &h.harmony.notes {
            if s.note(*n).is_none() {
                c.fail(
                    format!("harmony span {id} names note {n}, which does not exist"),
                    at,
                );
            }
        }
        let (Some(si), Some(ei)) = (tl.index(h.start.measure), tl.index(h.end.measure)) else {
            c.fail(
                format!("harmony span {id} is in a measure that does not exist"),
                at,
            );
            continue;
        };
        if h.start.offset < Fraction::ZERO || h.start.offset >= tl.lens[si] {
            c.fail(format!("harmony span {id} starts outside its bar"), at);
        }
        if h.end.offset <= Fraction::ZERO || h.end.offset > tl.lens[ei] {
            c.fail(format!("harmony span {id} ends outside its bar"), at);
        }
        if !crate::annotation::on_harmony_grid(h.start.offset)
            || !crate::annotation::on_harmony_grid(h.end.offset)
        {
            c.fail(format!("harmony span {id} is off the harmony grid"), at);
        }
        let (st, et) = (tl.starts[si] + h.start.offset, tl.starts[ei] + h.end.offset);
        if st >= et {
            c.fail(
                format!("harmony span {id} does not end after it starts"),
                at,
            );
        }
        spans.push((st, et, *id));
    }
    spans.sort();
    for w in spans.windows(2) {
        if w[1].0 < w[0].1 {
            c.fail(
                format!("harmony spans {} and {} overlap", w[0].2, w[1].2),
                [AnyId::Annotation(w[0].2), AnyId::Annotation(w[1].2)],
            );
        }
    }
}
