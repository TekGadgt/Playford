//! Spoken diffs (DESIGN §8): what a pending change (an AI preview, a chunk, a dry run)
//! would do, in words, so it can be read out before it is accepted.
//!
//! Brief says what kinds of things change, how many, and where; full adds a sentence
//! for each change, as [`describe`](crate::describe) would put it.

use std::collections::{BTreeSet, HashMap};

use crate::describe::{
    DescribeOptions, MAX_LISTED_EVENTS, PitchSpelling, Verbosity, capitalize, clef_words,
    key_words, pitch_words, tempo_words, time_words, tuplet_name,
};
use crate::diff::{Change, EventInfo, MeasureInfo, PartInfo, ScoreDiff};
use crate::ids::{PartId, StaffId, TupletId};
use crate::model::Score;
use crate::values::{MeasureKind, Transposition};

/// Describes in words what a diff from `before` to `after` changes.
pub fn describe_diff(
    before: &Score,
    after: &Score,
    diff: &ScoreDiff,
    opts: DescribeOptions,
) -> String {
    if diff.is_empty() {
        return "No changes.".into();
    }
    let mut out = vec![summary(before, after, diff)];
    if opts.verbosity == Verbosity::Full {
        let speaker = Speaker {
            before,
            after,
            opts,
            tuplet_at: tuplet_starts(before, after, diff),
        };
        let shown = diff.changes.len().min(MAX_LISTED_EVENTS);
        for c in &diff.changes[..shown] {
            out.push(speaker.change(c));
        }
        if diff.changes.len() > shown {
            out.push(format!("And {} more changes.", diff.changes.len() - shown));
        }
    }
    out.join(" ")
}

/// "a slur", "3 slurs".
fn count_a(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("a {one}")
    } else {
        format!("{n} {many}")
    }
}

/// "1 note", "3 notes".
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// "a, b and c".
fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "bar 4", "bars 4 to 7", "bars 2, 5 and 9 to 11".
fn bars_words(numbers: &BTreeSet<i64>) -> String {
    let mut runs: Vec<(i64, i64)> = Vec::new();
    for &n in numbers {
        match runs.last_mut() {
            Some((_, end)) if *end + 1 == n => *end = n,
            _ => runs.push((n, n)),
        }
    }
    let words: Vec<String> = runs
        .iter()
        .map(|&(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a} to {b}")
            }
        })
        .collect();
    let plural = numbers.len() > 1;
    format!("bar{} {}", if plural { "s" } else { "" }, list(&words))
}

/// What kind of thing an event is, for counting: "note", "chord" or "rest".
fn kind(e: &EventInfo) -> usize {
    match e.notes.len() {
        0 => 2,
        1 => 0,
        _ => 1,
    }
}

const KINDS: [(&str, &str); 3] = [("note", "notes"), ("chord", "chords"), ("rest", "rests")];

/// The bar number an event snapshot is in, from whichever score has its measure.
fn bar_of(before: &Score, after: &Score, e: &EventInfo) -> Option<i64> {
    [after, before]
        .into_iter()
        .find_map(|s| s.measure_index(e.measure).map(|i| s.measure_number(i)))
}

fn part_name(before: &Score, after: &Score, id: PartId) -> String {
    after
        .part(id)
        .or_else(|| before.part(id))
        .map_or_else(|| "a removed part".into(), |p| p.name.clone())
}

/// One sentence saying what changes, how many, and where.
fn summary(before: &Score, after: &Score, diff: &ScoreDiff) -> String {
    // Events: added, changed, moved and removed, by kind.
    let mut events = [[0usize; 3]; 4];
    let mut bars = BTreeSet::new();
    let mut parts: Vec<PartId> = Vec::new();
    let mut note_part = |e: &EventInfo, parts: &mut Vec<PartId>| {
        if !parts.contains(&e.part) {
            parts.push(e.part);
        }
        if let Some(b) = bar_of(before, after, e) {
            bars.insert(b);
        }
    };
    let mut other = Vec::new();
    // Added, changed and removed (tuplets: added and removed).
    let (mut slurs, mut clefs, mut tuplets) = ([0usize; 3], [0usize; 3], [0usize; 2]);
    let mut harmony = [0usize; 3];
    let (mut bars_added, mut bars_removed) = (BTreeSet::new(), BTreeSet::new());
    // Bars whose time signature, key, tempo or kind changes.
    let mut bars_changed: [BTreeSet<i64>; 4] = Default::default();
    for c in &diff.changes {
        match c {
            Change::EventAdded { after: e, .. } => {
                events[0][kind(e)] += 1;
                note_part(e, &mut parts);
            }
            Change::EventChanged {
                before: b,
                after: a,
                ..
            } => {
                events[if a.moved_from(b) { 2 } else { 1 }][kind(a)] += 1;
                note_part(b, &mut parts);
                note_part(a, &mut parts);
            }
            Change::EventRemoved { before: e, .. } => {
                events[3][kind(e)] += 1;
                note_part(e, &mut parts);
            }
            Change::Metadata { field, .. } => other.push(format!("changes the {field}")),
            Change::PartAdded { after: p, .. } => other.push(format!("adds the part {}", p.name)),
            Change::PartRemoved { before: p, .. } => {
                other.push(format!("removes the part {}", p.name))
            }
            Change::PartChanged { after: p, .. } => {
                other.push(format!("changes the part {}", p.name))
            }
            Change::MeasureAdded { after: m, .. } => {
                bars_added.insert(m.number);
            }
            Change::MeasureRemoved { before: m, .. } => {
                bars_removed.insert(m.number);
            }
            Change::MeasureChanged {
                before: b,
                after: a,
                ..
            } => {
                let differs = [
                    b.time != a.time,
                    b.key != a.key,
                    b.tempo != a.tempo,
                    b.kind != a.kind,
                ];
                for (k, d) in differs.into_iter().enumerate() {
                    if d {
                        bars_changed[k].insert(a.number);
                    }
                }
            }
            Change::TupletAdded { .. } => tuplets[0] += 1,
            Change::TupletRemoved { .. } => tuplets[1] += 1,
            Change::ClefAdded { .. } => clefs[0] += 1,
            Change::ClefChanged { .. } => clefs[1] += 1,
            Change::ClefRemoved { .. } => clefs[2] += 1,
            Change::SlurAdded { .. } => slurs[0] += 1,
            Change::SlurChanged { .. } => slurs[1] += 1,
            Change::SlurRemoved { .. } => slurs[2] += 1,
            Change::HarmonyAdded { .. } => harmony[0] += 1,
            Change::HarmonyChanged { .. } => harmony[1] += 1,
            Change::HarmonyRemoved { .. } => harmony[2] += 1,
        }
    }

    let mut phrases = Vec::new();
    for (verb, counts) in ["adds", "changes", "moves", "removes"].iter().zip(events) {
        let what: Vec<String> = counts
            .iter()
            .zip(KINDS)
            .filter(|(n, _)| **n > 0)
            .map(|(n, (one, many))| count(*n, one, many))
            .collect();
        if !what.is_empty() {
            phrases.push(format!("{verb} {}", list(&what)));
        }
    }
    let mut sentence = String::new();
    if !phrases.is_empty() {
        sentence = list(&phrases);
        let names: Vec<String> = parts.iter().map(|p| part_name(before, after, *p)).collect();
        let parts_words = if names.len() <= 4 {
            list(&names)
        } else {
            format!("{} parts", names.len())
        };
        sentence += &format!(" in {} of {parts_words}", bars_words(&bars));
    }
    if !bars_added.is_empty() {
        other.push(format!("adds {}", bars_words(&bars_added)));
    }
    if !bars_removed.is_empty() {
        other.push(format!("removes {}", bars_words(&bars_removed)));
    }
    let aspects = ["time signature", "key", "tempo", "kind of bar"];
    for (what, at) in aspects.iter().zip(&bars_changed) {
        if !at.is_empty() {
            other.push(format!("changes the {what} at {}", bars_words(at)));
        }
    }
    let counted: [(&[&str], &[usize], &str, &str); 4] = [
        (&["adds", "removes"], &tuplets, "tuplet", "tuplets"),
        (
            &["adds", "changes", "removes"],
            &clefs,
            "clef change",
            "clef changes",
        ),
        (&["adds", "changes", "removes"], &slurs, "slur", "slurs"),
        (
            &["adds", "changes", "removes"],
            &harmony,
            "harmony span",
            "harmony spans",
        ),
    ];
    for (verbs, counts, one, many) in counted {
        for (verb, n) in verbs.iter().zip(counts) {
            if *n > 0 {
                other.push(format!("{verb} {}", count_a(*n, one, many)));
            }
        }
    }
    let all: Vec<String> = std::iter::once(sentence)
        .filter(|s| !s.is_empty())
        .chain(other)
        .collect();
    format!("This {}.", list(&all))
}

/// Where each tuplet in a diff starts: its first event among the diff's events.
fn tuplet_starts<'a>(
    before: &Score,
    after: &Score,
    diff: &'a ScoreDiff,
) -> HashMap<TupletId, &'a EventInfo> {
    let mut out: HashMap<TupletId, &EventInfo> = HashMap::new();
    for c in &diff.changes {
        let events: Vec<&EventInfo> = match c {
            Change::EventAdded { after: e, .. } | Change::EventRemoved { before: e, .. } => {
                vec![e]
            }
            Change::EventChanged {
                before: b,
                after: a,
                ..
            } => vec![b, a],
            _ => Vec::new(),
        };
        for e in events {
            let Some(t) = e.tuplet else { continue };
            let first = out.entry(t).or_insert(e);
            let key = |x: &EventInfo| (bar_of(before, after, x), x.offset);
            if key(e) < key(first) {
                *first = e;
            }
        }
    }
    out
}

struct Speaker<'a> {
    before: &'a Score,
    after: &'a Score,
    opts: DescribeOptions,
    tuplet_at: HashMap<TupletId, &'a EventInfo>,
}

impl Speaker<'_> {
    /// The transposition pitches are given in for a part, as the options ask.
    fn transposition(&self, part: PartId) -> Transposition {
        match self.opts.pitch {
            PitchSpelling::Concert => Transposition::default(),
            PitchSpelling::Written => self
                .after
                .part(part)
                .or_else(|| self.before.part(part))
                .map(|p| p.transposition)
                .unwrap_or_default(),
        }
    }

    /// "Violin", "Piano staff 2", "Piano staff 2 voice 2".
    fn staff_words(&self, part: PartId, staff: StaffId, voice: Option<u8>) -> String {
        let mut out = part_name(self.before, self.after, part);
        let staves = self
            .after
            .part(part)
            .or_else(|| self.before.part(part))
            .map(|p| p.staves.clone())
            .unwrap_or_default();
        if staves.len() > 1
            && let Some(i) = staves.index_of(&staff)
        {
            out += &format!(" staff {}", i + 1);
        }
        if let Some(v) = voice.filter(|v| *v > 1) {
            out += &format!(" voice {v}");
        }
        out
    }

    /// "D 5, quarter", "chord G 4, B 4, D 5, half", "triplet eighth rest".
    fn event_words(&self, score: &Score, e: &EventInfo) -> String {
        let t = self.transposition(e.part);
        let tuplet = e
            .tuplet
            .and_then(|id| score.tuplet(id))
            .map(|tu| format!("{} ", tuplet_name(tu.actual, tu.normal)))
            .unwrap_or_default();
        let value = format!("{tuplet}{}", e.value.describe());
        // Ties as the event's own description says them: "tied" after the value
        // when every note is tied, else after each tied note.
        let all_tied = !e.notes.is_empty() && e.notes.iter().all(|n| n.tie_to.is_some());
        let pitches: Vec<String> = e
            .notes
            .iter()
            .map(|n| {
                let w = pitch_words(t.written(n.pitch));
                if n.tie_to.is_some() && !all_tied {
                    format!("{w} tied")
                } else {
                    w
                }
            })
            .collect();
        let tied = if all_tied { ", tied" } else { "" };
        match pitches.as_slice() {
            [] => format!("{value} rest"),
            [one] => format!("{one}, {value}{tied}"),
            many => format!("chord {}, {value}{tied}", many.join(", ")),
        }
    }

    /// "Bar 4, beat 2, Violin: adds a triplet of quarters.", or without the place if the
    /// diff has none of the tuplet's events.
    fn tuplet_sentence(
        &self,
        t: TupletId,
        verb: &str,
        actual: u8,
        normal: u8,
        unit: crate::values::NoteValue,
    ) -> String {
        let what = format!(
            "{verb} a {} of {}",
            tuplet_name(actual, normal),
            unit.describe_plural()
        );
        match self.tuplet_at.get(&t) {
            Some(e) => format!("{}: {what}.", self.place(e)),
            None => format!("{}.", capitalize(&what)),
        }
    }

    /// "Bar 4, beat 2, Violin".
    fn place(&self, e: &EventInfo) -> String {
        format!(
            "{}, {}",
            capitalize(&e.position),
            self.staff_words(e.part, e.staff, Some(e.voice))
        )
    }

    fn measure_words(&self, b: &MeasureInfo, a: &MeasureInfo) -> Vec<String> {
        let mut out = Vec::new();
        if b.time != a.time {
            out.push(match a.time {
                Some(t) => format!("now in {}", time_words(t)),
                None => "its time signature change is removed".into(),
            });
        }
        if b.key != a.key {
            out.push(match a.key {
                Some(k) => format!("now in the key of {}", key_words(k)),
                None => "its key change is removed".into(),
            });
        }
        if b.tempo != a.tempo {
            out.push(match &a.tempo {
                Some(t) => format!("tempo {}", tempo_words(t)),
                None => "its tempo mark is removed".into(),
            });
        }
        if b.kind != a.kind {
            out.push(match a.kind {
                MeasureKind::Regular => "now a regular bar".into(),
                MeasureKind::Pickup { length } => format!("now a pickup of {length}"),
                MeasureKind::Irregular { length } => format!("now an irregular bar of {length}"),
                MeasureKind::Free { length } => format!("now a free-time bar of {length}"),
            });
        }
        out
    }

    fn part_words(p: &PartInfo) -> String {
        let clefs: Vec<String> = p.clefs.iter().map(|c| clef_words(*c).to_string()).collect();
        format!("{}, {}", p.name, list(&clefs))
    }

    fn change(&self, c: &Change) -> String {
        let (before, after) = (self.before, self.after);
        match c {
            Change::Metadata {
                field,
                before: b,
                after: a,
            } => match (b, a) {
                (_, Some(a)) => format!("The {field} becomes {a}."),
                (_, None) => format!("The {field} is removed."),
            },
            Change::PartAdded { after: p, .. } => format!("Adds the part {}.", Self::part_words(p)),
            Change::PartRemoved { before: p, .. } => format!("Removes the part {}.", p.name),
            Change::PartChanged {
                before: b,
                after: a,
                ..
            } => {
                let mut what = Vec::new();
                if b.name != a.name {
                    what.push(format!("renamed {}", a.name));
                }
                if b.clefs != a.clefs {
                    let clefs: Vec<String> =
                        a.clefs.iter().map(|c| clef_words(*c).to_string()).collect();
                    what.push(format!("now on {}", list(&clefs)));
                }
                if b.instrument != a.instrument {
                    what.push(match &a.instrument {
                        Some(i) => format!("now for {i}"),
                        None => "its instrument is removed".into(),
                    });
                }
                if b.transposition != a.transposition {
                    what.push(format!("now {}", a.transposition.words()));
                }
                if b.index != a.index {
                    what.push(format!("moves to place {}", a.index + 1));
                }
                if what.is_empty() {
                    what.push("changes".into());
                }
                format!("The part {}: {}.", b.name, list(&what))
            }
            Change::MeasureAdded { after: m, .. } => format!("Adds bar {}.", m.number),
            Change::MeasureRemoved { before: m, .. } => format!("Removes bar {}.", m.number),
            Change::MeasureChanged {
                before: b,
                after: a,
                ..
            } => format!("Bar {}: {}.", a.number, list(&self.measure_words(b, a))),
            Change::TupletAdded {
                tuplet,
                actual,
                normal,
                unit,
            } => self.tuplet_sentence(*tuplet, "adds", *actual, *normal, *unit),
            Change::TupletRemoved {
                tuplet,
                actual,
                normal,
                unit,
            } => self.tuplet_sentence(*tuplet, "removes", *actual, *normal, *unit),
            Change::EventAdded { after: e, .. } => {
                format!("{}: adds {}.", self.place(e), self.event_words(after, e))
            }
            Change::EventRemoved { before: e, .. } => {
                format!(
                    "{}: removes {}.",
                    self.place(e),
                    self.event_words(before, e)
                )
            }
            Change::EventChanged {
                before: b,
                after: a,
                ..
            } => {
                let (was, now) = (self.event_words(before, b), self.event_words(after, a));
                if a.moved_from(b) {
                    let moved = format!(
                        "{}: {was} moves to {}",
                        self.place(b),
                        self.place(a).to_lowercase_first()
                    );
                    if was == now {
                        format!("{moved}.")
                    } else {
                        format!("{moved}, now {now}.")
                    }
                } else {
                    format!("{}: {was} becomes {now}.", self.place(a))
                }
            }
            Change::ClefAdded { at, clef } => format!(
                "{}, {}: adds {}.",
                capitalize(&at.position),
                self.staff_words(at.part, at.staff, None),
                clef_words(*clef)
            ),
            Change::ClefRemoved { at, clef } => format!(
                "{}, {}: removes {}.",
                capitalize(&at.position),
                self.staff_words(at.part, at.staff, None),
                clef_words(*clef)
            ),
            Change::ClefChanged {
                at,
                before: b,
                after: a,
            } => format!(
                "{}, {}: {} becomes {}.",
                capitalize(&at.position),
                self.staff_words(at.part, at.staff, None),
                clef_words(*b),
                clef_words(*a)
            ),
            Change::SlurAdded { after: s, .. } => format!(
                "{}: adds a slur from {} to {}.",
                part_name(before, after, s.part),
                s.start.position,
                s.end.position
            ),
            Change::SlurRemoved { before: s, .. } => format!(
                "{}: removes the slur from {} to {}.",
                part_name(before, after, s.part),
                s.start.position,
                s.end.position
            ),
            Change::SlurChanged {
                before: b,
                after: a,
                ..
            } => format!(
                "{}: the slur from {} to {} now goes from {} to {}.",
                part_name(before, after, a.part),
                b.start.position,
                b.end.position,
                a.start.position,
                a.end.position
            ),
            Change::HarmonyAdded { after: h, .. } => format!(
                "From {} to {}: adds the harmony {}.",
                h.from,
                h.to,
                h.harmony.words()
            ),
            Change::HarmonyRemoved { before: h, .. } => format!(
                "From {} to {}: removes the harmony {}.",
                h.from,
                h.to,
                h.harmony.words()
            ),
            Change::HarmonyChanged {
                before: b,
                after: a,
                ..
            } => {
                if (&b.from, &b.to) == (&a.from, &a.to) {
                    format!(
                        "From {} to {}: the harmony {} becomes {}.",
                        a.from,
                        a.to,
                        b.harmony.words(),
                        a.harmony.words()
                    )
                } else {
                    format!(
                        "The harmony {} from {} to {} now goes from {} to {}{}.",
                        b.harmony.words(),
                        b.from,
                        b.to,
                        a.from,
                        a.to,
                        if a.harmony == b.harmony {
                            String::new()
                        } else {
                            format!(" and becomes {}", a.harmony.words())
                        }
                    )
                }
            }
        }
    }
}

trait LowerFirst {
    fn to_lowercase_first(&self) -> String;
}

impl LowerFirst for String {
    /// "Bar 4, beat 2, Violin" as it reads inside a sentence: "bar 4, beat 2, Violin".
    fn to_lowercase_first(&self) -> String {
        let mut c = self.chars();
        match c.next() {
            Some(f) => f.to_lowercase().chain(c).collect(),
            None => String::new(),
        }
    }
}
