//! Voice-leading and range checks.
//!
//! The voice-leading rules are those of common-practice part-writing, and each can
//! be turned off. They compare the lines of the texture (see [`Line`]) within groups
//! of parts: the groups the score names, and otherwise one texture for chamber music
//! (up to [`CHAMBER`] parts) or the parts of one instrument family in a larger score,
//! since doublings across families are orchestration, not part-writing. Parts with no
//! known instrument count as one family.
//!
//! - A line's notes follow each other only when one starts as the last ends; a rest
//!   breaks the line.
//! - Lines drawn from chords (a staff writing two parts as chords) are compared only
//!   between chords of the same size.
//! - Two lines move together only when both change pitch at the same moment.

use std::collections::{HashMap, HashSet};

use playford_core::{EventId, Family, Fraction, NoteId, PartId, Score, SpelledPitch, instrument};
use serde::Serialize;

use crate::chord::Reading;
use crate::key::Key;
use crate::name::{Distance, PitchName};
use crate::slice::{Line, Slice, Sounding};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    ParallelFifths,
    ParallelOctaves,
    DirectFifthsOctaves,
    VoiceCrossing,
    Spacing,
    UnresolvedLeadingTone,
    UnresolvedSeventh,
    AugmentedInterval,
    LargeLeap,
    AwkwardLeap,
    OutOfRange,
    OutsideComfortableRange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Cannot be played as written.
    Error,
    /// Against the rules of the style.
    Warning,
    /// Worth knowing, but often fine.
    Info,
}

impl Rule {
    pub const ALL: [Rule; 12] = [
        Rule::ParallelFifths,
        Rule::ParallelOctaves,
        Rule::DirectFifthsOctaves,
        Rule::VoiceCrossing,
        Rule::Spacing,
        Rule::UnresolvedLeadingTone,
        Rule::UnresolvedSeventh,
        Rule::AugmentedInterval,
        Rule::LargeLeap,
        Rule::AwkwardLeap,
        Rule::OutOfRange,
        Rule::OutsideComfortableRange,
    ];

    /// The name used on the command line and in JSON: "parallel_fifths".
    pub fn id(self) -> &'static str {
        match self {
            Rule::ParallelFifths => "parallel_fifths",
            Rule::ParallelOctaves => "parallel_octaves",
            Rule::DirectFifthsOctaves => "direct_fifths_octaves",
            Rule::VoiceCrossing => "voice_crossing",
            Rule::Spacing => "spacing",
            Rule::UnresolvedLeadingTone => "unresolved_leading_tone",
            Rule::UnresolvedSeventh => "unresolved_seventh",
            Rule::AugmentedInterval => "augmented_interval",
            Rule::LargeLeap => "large_leap",
            Rule::AwkwardLeap => "awkward_leap",
            Rule::OutOfRange => "out_of_range",
            Rule::OutsideComfortableRange => "outside_comfortable_range",
        }
    }

    pub fn from_id(id: &str) -> Option<Rule> {
        Rule::ALL.into_iter().find(|r| r.id() == id)
    }

    /// Whether the rule runs unless turned off. A hint about style that is not a
    /// rule of it runs only when asked for.
    pub fn on_by_default(self) -> bool {
        self != Rule::AwkwardLeap
    }

    pub fn severity(self) -> Severity {
        match self {
            Rule::OutOfRange => Severity::Error,
            Rule::OutsideComfortableRange | Rule::AwkwardLeap => Severity::Info,
            _ => Severity::Warning,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Rule::ParallelFifths => {
                "Two lines a perfect fifth (or twelfth) apart both move to another perfect fifth."
            }
            Rule::ParallelOctaves => {
                "Two lines an octave or unison apart both move to another octave or unison."
            }
            Rule::DirectFifthsOctaves => {
                "The outer lines move the same way into a perfect fifth or octave, the top one by leap."
            }
            Rule::VoiceCrossing => "A line goes below the line written under it.",
            Rule::Spacing => {
                "Neighbouring upper lines are more than an octave apart (the lowest pair may be wider)."
            }
            Rule::UnresolvedLeadingTone => {
                "In an outer line, the leading tone of a dominant chord does not rise to the tonic."
            }
            Rule::UnresolvedSeventh => {
                "The seventh of a chord does not fall by step when the chord changes."
            }
            Rule::AugmentedInterval => {
                "A line moves by an augmented interval (a second, fourth or more; a chromatic half step is fine)."
            }
            Rule::LargeLeap => "A line leaps by more than an octave.",
            Rule::AwkwardLeap => {
                "A line leaps a seventh or a diminished octave: awkward to sing or play, not wrong. Off unless turned on."
            }
            Rule::OutOfRange => "A note is outside the instrument's range.",
            Rule::OutsideComfortableRange => {
                "A note is outside the instrument's comfortable range."
            }
        }
    }
}

/// Which rules run. By default, those [on by default](Rule::on_by_default).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    on: HashSet<Rule>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            on: Rule::ALL
                .into_iter()
                .filter(|r| r.on_by_default())
                .collect(),
        }
    }
}

impl Rules {
    /// Every rule, the hints too.
    pub fn all() -> Self {
        Rules {
            on: Rule::ALL.into_iter().collect(),
        }
    }

    pub fn turn_off(&mut self, rule: Rule) {
        self.on.remove(&rule);
    }

    pub fn turn_on(&mut self, rule: Rule) {
        self.on.insert(rule);
    }

    pub fn is_on(&self, rule: Rule) -> bool {
        self.on.contains(&rule)
    }
}

/// Something a check found.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    pub rule: Rule,
    pub severity: Severity,
    /// Bar index and offset in the bar where it happens.
    pub measure: usize,
    pub offset: Fraction,
    pub message: String,
    /// The events and notes involved.
    pub events: Vec<EventId>,
    pub notes: Vec<NoteId>,
}

/// What the checks need to know about each slice: its best chord reading and the key
/// in force.
pub struct Context<'a> {
    pub readings: &'a [Option<Reading>],
    pub keys: &'a [Option<Key>],
}

/// Runs the rules over some slices, which must be in time order.
/// Most parts checked as one texture (an octet); more are checked by family.
pub const CHAMBER: usize = 8;

/// Which lines the voice-leading checks compare with each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    /// One the score names (`Score::check_groups`).
    Named(usize),
    /// Every part not in a named group, in chamber music.
    Texture,
    /// The parts of one instrument family, in a larger score.
    Family(Option<Family>),
}

pub fn check(score: &Score, slices: &[Slice], cx: &Context, rules: &Rules) -> Vec<Issue> {
    let mut c = Checker {
        score,
        slices,
        cx,
        rules,
        out: Vec::new(),
        order: score.staves().map(|s| s.id).collect(),
        families: score
            .parts()
            .map(|p| (p.id, instrument::for_part(p)))
            .collect(),
    };
    c.range();
    c.melodic();
    c.harmonic();
    c.resolutions();
    let mut out = c.out;
    out.sort_by(|a, b| {
        (a.measure, a.offset, a.rule, &a.notes).cmp(&(b.measure, b.offset, b.rule, &b.notes))
    });
    out
}

struct Checker<'a> {
    score: &'a Score,
    slices: &'a [Slice],
    cx: &'a Context<'a>,
    rules: &'a Rules,
    out: Vec<Issue>,
    order: Vec<playford_core::StaffId>,
    families: HashMap<PartId, Option<&'static instrument::Instrument>>,
}

/// Lines top to bottom: by staff, then voice, then place in the chord.
fn line_order(order: &[playford_core::StaffId], l: Line) -> (usize, u8, u8) {
    (
        order
            .iter()
            .position(|s| *s == l.staff)
            .unwrap_or(usize::MAX),
        l.voice,
        l.rank,
    )
}

fn pitch_text(p: SpelledPitch) -> String {
    p.to_unicode()
}

fn midi_text(midi: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B",
    ];
    format!("{}{}", NAMES[midi as usize % 12], midi as i32 / 12 - 1)
}

impl Checker<'_> {
    fn push(&mut self, rule: Rule, slice: &Slice, message: String, notes: &[&Sounding]) {
        if !self.rules.is_on(rule) {
            return;
        }
        let mut events: Vec<EventId> = Vec::new();
        for n in notes {
            if !events.contains(&n.event) {
                events.push(n.event);
            }
        }
        self.out.push(Issue {
            rule,
            severity: rule.severity(),
            measure: slice.measure,
            offset: slice.offset,
            message,
            events,
            notes: notes.iter().map(|n| n.note).collect(),
        });
    }

    /// "Soprano", or "Piano, staff 2, voice 2, top note" when the part has more.
    fn line_name(&self, n: &Sounding) -> String {
        let Some(part) = self.score.part(n.part) else {
            return "?".into();
        };
        let mut s = part.name.clone();
        if part.staves.len() > 1
            && let Some(i) = part.staves.iter().position(|x| *x == n.staff)
        {
            s.push_str(&format!(", staff {}", i + 1));
        }
        if n.voice > 1 {
            s.push_str(&format!(", voice {}", n.voice));
        }
        if n.chord_size > 1 {
            if n.rank == 0 {
                s.push_str(", top note");
            } else if n.rank + 1 == n.chord_size {
                s.push_str(", bottom note");
            } else {
                s.push_str(&format!(", note {} from the top", n.rank + 1));
            }
        }
        s
    }

    fn instrument(&self, part: PartId) -> Option<&'static instrument::Instrument> {
        self.families.get(&part).copied().flatten()
    }

    /// The group a part's lines are checked in: one the score names for it, or by
    /// default the whole texture for chamber music, up to an octet (every part is
    /// checked against every other, and the outer lines are the highest and lowest
    /// sounding: a soloist over a piano is the top line, the piano's right hand an
    /// inner one), and for a larger score its section of one instrument family,
    /// since doublings across families are orchestration.
    fn group(&self, part: PartId) -> Group {
        if let Some(i) = self
            .score
            .check_groups()
            .iter()
            .position(|g| g.contains(&part))
        {
            return Group::Named(i);
        }
        if self.score.parts().count() <= CHAMBER {
            return Group::Texture;
        }
        Group::Family(self.instrument(part).map(|i| i.family))
    }

    fn range(&mut self) {
        for s in self.slices {
            for n in &s.notes {
                if !n.attacked {
                    continue;
                }
                let Some(inst) = self.instrument(n.part) else {
                    continue;
                };
                let midi = n.pitch.midi();
                let name = self.line_name(n);
                let (lo, hi) = inst.range;
                if !inst.in_range(midi) {
                    let side = if midi < lo as i32 { "below" } else { "above" };
                    self.push(
                        Rule::OutOfRange,
                        s,
                        format!(
                            "{} in {name} is {side} the {} range ({} to {}).",
                            pitch_text(n.pitch),
                            inst.name.to_lowercase(),
                            midi_text(lo),
                            midi_text(hi)
                        ),
                        &[n],
                    );
                } else if !inst.is_comfortable(midi) {
                    let (lo, hi) = inst.comfortable;
                    let side = if midi < lo as i32 { "below" } else { "above" };
                    self.push(
                        Rule::OutsideComfortableRange,
                        s,
                        format!(
                            "{} in {name} is {side} the {} comfortable range ({} to {}).",
                            pitch_text(n.pitch),
                            inst.name.to_lowercase(),
                            midi_text(lo),
                            midi_text(hi)
                        ),
                        &[n],
                    );
                }
            }
        }
    }

    /// Melodic intervals within each line.
    fn melodic(&mut self) {
        let mut last: HashMap<Line, (Sounding, Fraction)> = HashMap::new();
        for s in self.slices {
            for n in &s.notes {
                let line = n.line();
                if let Some((prev, end)) = last.get(&line).copied()
                    && end == s.start
                    && prev.pitch != n.pitch
                    && prev.chord_size == n.chord_size
                {
                    let d = Distance::between(prev.pitch, n.pitch);
                    let name = self.line_name(n);
                    // A chromatic half step (C to C sharp) is how a line takes a
                    // chromatic note without a cross-relation: not an augmented leap.
                    if d.is_augmented() && d.steps != 0 {
                        self.push(
                            Rule::AugmentedInterval,
                            s,
                            format!(
                                "{name} moves by an {} from {} to {}.",
                                d.name(),
                                pitch_text(prev.pitch),
                                pitch_text(n.pitch)
                            ),
                            &[&prev, n],
                        );
                    }
                    // Sevenths, and the diminished octave that sounds like one; an
                    // augmented seventh is already an augmented interval.
                    let simple =
                        d.steps.abs() == 6 || (d.steps.abs() == 7 && d.semitones.abs() == 11);
                    if simple && !d.is_augmented() {
                        self.push(
                            Rule::AwkwardLeap,
                            s,
                            format!(
                                "{name} leaps a {} from {} to {}.",
                                d.name(),
                                pitch_text(prev.pitch),
                                pitch_text(n.pitch)
                            ),
                            &[&prev, n],
                        );
                    }
                    if d.semitones.abs() > 12 {
                        self.push(
                            Rule::LargeLeap,
                            s,
                            format!(
                                "{name} leaps a {} from {} to {}.",
                                d.name(),
                                pitch_text(prev.pitch),
                                pitch_text(n.pitch)
                            ),
                            &[&prev, n],
                        );
                    }
                }
                last.insert(line, (*n, s.end));
            }
        }
    }

    /// The notes of a slice by group, each group's lines top to bottom.
    fn groups<'s>(&self, s: &'s Slice) -> Vec<Vec<&'s Sounding>> {
        let mut by: Vec<(Group, Vec<&Sounding>)> = Vec::new();
        for n in &s.notes {
            let g = self.group(n.part);
            match by.iter_mut().find(|(f, _)| *f == g) {
                Some((_, v)) => v.push(n),
                None => by.push((g, vec![n])),
            }
        }
        by.into_iter()
            .map(|(_, mut v)| {
                v.sort_by_key(|n| line_order(&self.order, n.line()));
                v
            })
            .collect()
    }

    /// Crossing, spacing, parallels and direct fifths and octaves.
    fn harmonic(&mut self) {
        for (i, s) in self.slices.iter().enumerate() {
            let groups = self.groups(s);
            let prev = i
                .checked_sub(1)
                .map(|j| &self.slices[j])
                .filter(|p| p.end == s.start);
            for g in &groups {
                self.crossing_and_spacing(s, g);
                if let Some(p) = prev {
                    self.motion(p, s, g);
                }
            }
        }
    }

    fn crossing_and_spacing(&mut self, s: &Slice, g: &[&Sounding]) {
        for (a, upper) in g.iter().enumerate() {
            for lower in &g[a + 1..] {
                let separate = upper.staff != lower.staff || upper.voice != lower.voice;
                if separate
                    && upper.pitch.midi() < lower.pitch.midi()
                    && (upper.attacked || lower.attacked)
                {
                    let message = format!(
                        "{} ({}) is below {} ({}).",
                        self.line_name(upper),
                        pitch_text(upper.pitch),
                        self.line_name(lower),
                        pitch_text(lower.pitch)
                    );
                    self.push(Rule::VoiceCrossing, s, message, &[*upper, *lower]);
                }
            }
        }
        if g.len() >= 3 {
            for w in g[..g.len() - 1].windows(2) {
                let (upper, lower) = (w[0], w[1]);
                if upper.pitch.midi() - lower.pitch.midi() > 12
                    && (upper.attacked || lower.attacked)
                {
                    let message = format!(
                        "{} ({}) and {} ({}) are a {} apart.",
                        self.line_name(upper),
                        pitch_text(upper.pitch),
                        self.line_name(lower),
                        pitch_text(lower.pitch),
                        Distance::between(lower.pitch, upper.pitch).name()
                    );
                    self.push(Rule::Spacing, s, message, &[upper, lower]);
                }
            }
        }
    }

    fn motion(&mut self, p: &Slice, s: &Slice, g: &[&Sounding]) {
        let before: HashMap<Line, &Sounding> = p.notes.iter().map(|n| (n.line(), n)).collect();
        let same_line = |n: &Sounding| {
            before
                .get(&n.line())
                .copied()
                .filter(|b| b.chord_size == n.chord_size)
        };
        for (a, upper) in g.iter().enumerate() {
            for lower in &g[a + 1..] {
                let (Some(u0), Some(l0)) = (same_line(upper), same_line(lower)) else {
                    continue;
                };
                if u0.pitch == upper.pitch || l0.pitch == lower.pitch {
                    continue;
                }
                let i0 = (u0.pitch.midi() - l0.pitch.midi()).abs();
                let i1 = (upper.pitch.midi() - lower.pitch.midi()).abs();
                let class = |i: i32| match i % 12 {
                    7 => Some(Rule::ParallelFifths),
                    0 => Some(Rule::ParallelOctaves),
                    _ => None,
                };
                let up = |a: &Sounding, b: &Sounding| (b.pitch.midi() - a.pitch.midi()).signum();
                let similar = up(u0, upper) == up(l0, lower);
                if let (Some(r0), Some(r1)) = (class(i0), class(i1))
                    && r0 == r1
                {
                    let what = if r1 == Rule::ParallelFifths {
                        "fifths"
                    } else if i0 == 0 && i1 == 0 {
                        "unisons"
                    } else {
                        "octaves"
                    };
                    let how = if similar {
                        format!("Parallel {what}")
                    } else {
                        format!("Consecutive {what} in contrary motion")
                    };
                    let message = format!(
                        "{how} between {} ({} to {}) and {} ({} to {}).",
                        self.line_name(upper),
                        pitch_text(u0.pitch),
                        pitch_text(upper.pitch),
                        self.line_name(lower),
                        pitch_text(l0.pitch),
                        pitch_text(lower.pitch)
                    );
                    self.push(r1, s, message, &[u0, *upper, l0, *lower]);
                    continue;
                }
                let outer = a == 0 && std::ptr::eq(*lower, *g.last().expect("not empty"));
                let leap = (upper.pitch.midi() - u0.pitch.midi()).abs() > 2;
                if outer
                    && similar
                    && leap
                    && class(i1).is_some()
                    && class(i0) != class(i1)
                    && i1 > 0
                {
                    let what = if i1 % 12 == 7 { "a fifth" } else { "an octave" };
                    let message = format!(
                        "{} leaps from {} to {} into {what} with {} ({} to {}), both moving the same way.",
                        self.line_name(upper),
                        pitch_text(u0.pitch),
                        pitch_text(upper.pitch),
                        self.line_name(lower),
                        pitch_text(l0.pitch),
                        pitch_text(lower.pitch)
                    );
                    self.push(
                        Rule::DirectFifthsOctaves,
                        s,
                        message,
                        &[u0, *upper, l0, *lower],
                    );
                }
            }
        }
    }

    /// The next different pitch in a note's line after slice `i`, with the slice it
    /// sounds in, if the line goes on without a break. A repeat of the same pitch
    /// stops the search: the repeat is the note that has to resolve.
    fn next_in_line(&self, i: usize, n: &Sounding) -> Option<(usize, Sounding)> {
        let line = n.line();
        let mut end = self.slices[i].end;
        for (j, s) in self.slices.iter().enumerate().skip(i + 1) {
            if s.start != end {
                return None;
            }
            let m = s
                .notes
                .iter()
                .find(|m| m.line() == line && m.chord_size == n.chord_size)?;
            if m.pitch != n.pitch {
                return Some((j, *m));
            }
            if m.attacked {
                return None;
            }
            end = s.end;
        }
        None
    }

    /// Leading tones and chordal sevenths. A note only has to resolve once the
    /// harmony moves to another root: passing notes over a held chord change its
    /// reading (D to Dsus2) but not its root.
    fn resolutions(&mut self) {
        for (i, s) in self.slices.iter().enumerate() {
            let Some(reading) = self.cx.readings.get(i).and_then(|r| r.as_ref()) else {
                continue;
            };
            let key = self.cx.keys.get(i).copied().flatten();
            let changed = |j: usize| {
                self.cx
                    .readings
                    .get(j)
                    .and_then(|r| r.as_ref())
                    .is_none_or(|r| r.root.pitch_class() != reading.root.pitch_class())
            };
            let groups = self.groups(s);
            for g in &groups {
                for (place, n) in g.iter().enumerate() {
                    if !n.attacked {
                        continue;
                    }
                    let name = PitchName::of(n.pitch);
                    let outer = place == 0 || place + 1 == g.len();
                    let leading = key.filter(|key| {
                        self.rules.is_on(Rule::UnresolvedLeadingTone)
                            && outer
                            && g.len() > 1
                            && name.pitch_class() == key.leading_tone()
                            && (reading.root.pitch_class() == key.dominant()
                                || reading.root.pitch_class() == key.leading_tone())
                    });
                    let seventh = reading.seventh().is_some_and(|seventh| {
                        self.rules.is_on(Rule::UnresolvedSeventh)
                            && seventh.pitch_class() == name.pitch_class()
                    });
                    if leading.is_none() && !seventh {
                        continue;
                    }
                    let Some((j, next)) = self.next_in_line(i, n) else {
                        continue;
                    };
                    if !changed(j) {
                        continue;
                    }
                    if let Some(key) = leading
                        && PitchName::of(next.pitch).pitch_class() != key.tonic.pitch_class()
                    {
                        let message = format!(
                            "{} has the leading tone {} of {key} and moves to {} instead of {}.",
                            self.line_name(n),
                            pitch_text(n.pitch),
                            pitch_text(next.pitch),
                            key.tonic.to_unicode()
                        );
                        self.push(Rule::UnresolvedLeadingTone, s, message, &[*n, &next]);
                    }
                    if seventh {
                        let fall = n.pitch.midi() - next.pitch.midi();
                        if !(1..=2).contains(&fall) {
                            let message = format!(
                                "{} has {}, the seventh of {}, and moves to {} instead of falling by step.",
                                self.line_name(n),
                                pitch_text(n.pitch),
                                reading.symbol,
                                pitch_text(next.pitch)
                            );
                            self.push(Rule::UnresolvedSeventh, s, message, &[*n, &next]);
                        }
                    }
                }
            }
        }
    }
}
