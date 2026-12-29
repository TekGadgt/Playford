//! Score to PTF text.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use playford_core::{
    Clef, Document, Event, EventId, EventKind, Fraction, MeasureKind, Note, NoteId, Part, PartId,
    Score, SlurEnd, SlurId, StaffId, Tempo, TimeSignature,
};

use super::parse::{RESERVED, clef_name, key_text, value_text};

/// Which IDs to write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdMode {
    /// No IDs: new music, examples, fixtures.
    #[default]
    None,
    /// The IDs needed to edit the score: parts, measures, tuplets, events, and the notes
    /// of chords (DESIGN §5). Filler rests are written without IDs.
    Edit,
    /// Every ID, plus the next-ID counter: lossless, for saving files.
    Full,
}

#[derive(Clone, Debug)]
pub struct WriteOptions {
    pub ids: IdMode,
    /// Bars per line. Each group of bars gets its own global line and music lines.
    pub bars_per_line: usize,
    /// Only these parts (all if `None`).
    pub parts: Option<Vec<PartId>>,
    /// Only these measures, as 0-based indexes (all if `None`). When the range starts
    /// after the first measure, its first bar states the time and key in force.
    pub measures: Option<std::ops::Range<usize>>,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions {
            ids: IdMode::None,
            bars_per_line: 8,
            parts: None,
            measures: None,
        }
    }
}

/// Writes a whole document losslessly (every ID and the ID counter): the native file
/// format.
pub fn save(doc: &Document) -> String {
    let opts = WriteOptions {
        ids: IdMode::Full,
        ..WriteOptions::default()
    };
    write_with_next(doc.score(), &opts, Some(doc.next_id()))
}

/// Writes a score, or part of one, as PTF.
pub fn write(score: &Score, opts: &WriteOptions) -> String {
    write_with_next(score, opts, None)
}

pub(crate) fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A short alias from the part's name: "Violin I" → "violin_i".
fn aliases(parts: &[&Part]) -> Vec<String> {
    let mut used = HashSet::new();
    parts
        .iter()
        .map(|p| {
            let mut base: String = p
                .name
                .split_whitespace()
                .map(|w| {
                    w.chars()
                        .filter(char::is_ascii_alphanumeric)
                        .collect::<String>()
                        .to_ascii_lowercase()
                })
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join("_");
            base.truncate(16);
            let base = base.trim_end_matches('_').to_string();
            let base = if base.starts_with(|c: char| c.is_ascii_alphabetic())
                && !RESERVED.contains(&base.as_str())
                && base != "r"
            {
                base
            } else {
                format!("p_{base}").trim_end_matches('_').to_string()
            };
            let mut alias = base.clone();
            let mut n = 2;
            while !used.insert(alias.clone()) {
                alias = format!("{base}{n}");
                n += 1;
            }
            alias
        })
        .collect()
}

struct W<'a> {
    score: &'a Score,
    ids: IdMode,
    out: String,
    /// Slur marks to write after each event (`None`) or chord note, in order.
    slurs: HashMap<(EventId, Option<NoteId>), String>,
}

/// One slur end as it will be written.
#[derive(Clone, Copy)]
struct Mark {
    slur: SlurId,
    open: bool,
    /// Where the slur's other end is written (time, note slot, then staff and voice):
    /// closes go inner-first, opens outer-first. No two slurs share both ends, so this
    /// orders an event's marks without looking at IDs, which change on reloading.
    other: ((usize, Fraction), usize, usize, u8),
}

/// The slur marks to write. A slur is written when both its ends are in the written
/// range, or, when IDs are written, when one is (a chunk names the other by ID).
/// With IDs, every mark carries its slur's ID. Without, a mark carries one only when
/// bracket pairing within a staff and voice would not join the right ends.
fn slur_marks(score: &Score, opts: &WriteOptions) -> HashMap<(EventId, Option<NoteId>), String> {
    let shown = |e: EventId| -> bool {
        let (Some(loc), Some((index, _))) = (score.event_loc(e), score.event_time(e)) else {
            return false;
        };
        let part = score.staff(loc.staff).map(|s| s.part);
        opts.measures.as_ref().is_none_or(|r| r.contains(&index))
            && opts
                .parts
                .as_ref()
                .is_none_or(|only| part.is_some_and(|p| only.contains(&p)))
    };
    // Marks on an event come in note order, then the event's own.
    let slot_index = |e: EventId, n: Option<NoteId>| -> usize {
        n.and_then(|n| {
            score
                .event(e)
                .and_then(|ev| ev.notes().position(|m| m.id == n))
        })
        .unwrap_or(usize::MAX)
    };
    let staff_order: HashMap<StaffId, usize> =
        score.staves().enumerate().map(|(i, s)| (s.id, i)).collect();
    let place = |e: SlurEnd, t: (usize, Fraction)| {
        let loc = score.event_loc(e.event).expect("event exists");
        (
            t,
            slot_index(e.event, e.note),
            staff_order[&loc.staff],
            loc.voice,
        )
    };
    let mut slots: HashMap<(EventId, Option<NoteId>), Vec<Mark>> = HashMap::new();
    let mut order = HashMap::new();
    let mut named: HashSet<SlurId> = HashSet::new();
    let mut bare: Vec<SlurId> = Vec::new();
    for slur in score.slurs() {
        let ends = [(slur.start, true), (slur.end, false)];
        let (Some(t0), Some(t1)) = (
            score.event_time(slur.start.event),
            score.event_time(slur.end.event),
        ) else {
            continue;
        };
        let both = shown(slur.start.event) && shown(slur.end.event);
        if !both && opts.ids == IdMode::None {
            continue;
        }
        let (l0, l1) = (
            score.event_loc(slur.start.event),
            score.event_loc(slur.end.event),
        );
        if opts.ids == IdMode::None
            && l0.map(|l| (l.staff, l.voice)) == l1.map(|l| (l.staff, l.voice))
        {
            bare.push(slur.id);
        } else {
            named.insert(slur.id);
        }
        order.insert(slur.id, (place(slur.start, t0), place(slur.end, t1)));
        for (end, open) in ends {
            if shown(end.event) {
                slots.entry((end.event, end.note)).or_default().push(Mark {
                    slur: slur.id,
                    open,
                    other: if open {
                        place(slur.end, t1)
                    } else {
                        place(slur.start, t0)
                    },
                });
            }
        }
    }
    for marks in slots.values_mut() {
        marks.sort_by(|a, b| {
            // Closes before opens; closes inner-first (latest start first); opens
            // outer-first (latest end first).
            b.open
                .cmp(&a.open)
                .reverse()
                .then(b.other.cmp(&a.other))
                .then(a.slur.cmp(&b.slur))
        });
    }
    // Find the bare slurs that bracket pairing would join wrongly, and name them,
    // until pairing joins every bare slur right.
    let mut bare: HashSet<SlurId> = bare.into_iter().collect();
    loop {
        let mut stacks: HashMap<(StaffId, u8), Vec<SlurId>> = HashMap::new();
        let mut wrong: HashSet<SlurId> = HashSet::new();
        let mut order: Vec<(EventId, Option<NoteId>)> = slots.keys().copied().collect();
        order.sort_by_key(|(e, n)| (score.event_time(*e), slot_index(*e, *n)));
        for slot in &order {
            let loc = score.event_loc(slot.0).expect("event exists");
            let stack = stacks.entry((loc.staff, loc.voice)).or_default();
            for m in &slots[slot] {
                if !bare.contains(&m.slur) {
                    continue;
                }
                if m.open {
                    stack.push(m.slur);
                } else {
                    match stack.pop() {
                        Some(top) if top == m.slur => {}
                        Some(top) => {
                            wrong.insert(top);
                            wrong.insert(m.slur);
                        }
                        None => {
                            wrong.insert(m.slur);
                        }
                    }
                }
            }
        }
        for stack in stacks.values() {
            wrong.extend(stack.iter().copied());
        }
        if wrong.is_empty() {
            break;
        }
        for id in wrong {
            bare.remove(&id);
            named.insert(id);
        }
    }
    // Without IDs, a named slur's label only pairs its marks: number them in score
    // order, so the text does not depend on IDs.
    let mut labels: HashMap<SlurId, u64> = HashMap::new();
    if opts.ids == IdMode::None {
        let mut ordered: Vec<SlurId> = named.iter().copied().collect();
        ordered.sort_by_key(|id| order[id]);
        for (k, id) in ordered.into_iter().enumerate() {
            labels.insert(id, k as u64 + 1);
        }
    }
    slots
        .into_iter()
        .map(|(slot, marks)| {
            let mut text = String::new();
            for m in marks {
                text.push(if m.open { '(' } else { ')' });
                if named.contains(&m.slur) {
                    let label = labels.get(&m.slur).copied().unwrap_or(m.slur.raw());
                    let _ = write!(text, "sp{label}");
                }
            }
            (slot, text)
        })
        .collect()
}

impl W<'_> {
    fn id(&mut self, prefix: &str, raw: u64, min: IdMode) {
        let wanted = match min {
            IdMode::None => true,
            IdMode::Edit => self.ids != IdMode::None,
            IdMode::Full => self.ids == IdMode::Full,
        };
        if wanted {
            let _ = write!(self.out, "@{prefix}{raw}");
        }
    }

    /// For each note: no tie, a plain `~`, or `~` with an explicit target. A target is
    /// written only when it differs from the one the loader would pick (same spelling
    /// first, then the same sounding pitch, skipping notes already tied to), and only
    /// when IDs are written.
    fn ties(&self, ev: &Event) -> Vec<Option<Option<NoteId>>> {
        let next = self
            .score
            .next_in_voice(ev.id)
            .and_then(|e| self.score.event(e));
        let mut taken: Vec<NoteId> = Vec::new();
        ev.notes()
            .map(|n| {
                let actual = n.tie_to?;
                let free = |m: &&Note| !taken.contains(&m.id);
                let derived = next.and_then(|nx| {
                    nx.notes()
                        .filter(free)
                        .find(|m| m.pitch == n.pitch)
                        .or_else(|| {
                            nx.notes()
                                .filter(free)
                                .find(|m| m.pitch.midi() == n.pitch.midi())
                        })
                        .map(|m| m.id)
                });
                taken.push(actual);
                let explicit = derived != Some(actual) && self.ids != IdMode::None;
                Some(explicit.then_some(actual))
            })
            .collect()
    }

    fn tie_mark(&mut self, mark: Option<Option<NoteId>>) {
        match mark {
            None => {}
            Some(None) => self.out.push('~'),
            Some(Some(target)) => {
                let _ = write!(self.out, "~n{}", target.raw());
            }
        }
    }

    fn event(&mut self, ev: &Event) {
        let marks = self.ties(ev);
        let mut event_mark = None;
        let mut single = None;
        match &ev.kind {
            EventKind::Rest => self.out.push_str(if ev.explicit { "r!" } else { "r" }),
            EventKind::Pitched { notes } if notes.len() == 1 => {
                self.out.push_str(&notes[0].pitch.to_string());
                event_mark = marks[0];
                single = Some(notes[0].id.raw());
            }
            EventKind::Pitched { notes } => {
                // One ~ after the value covers every note when all are plainly tied.
                let all_plain = marks.iter().all(|m| *m == Some(None));
                if all_plain {
                    event_mark = Some(None);
                }
                self.out.push('<');
                for (i, n) in notes.iter().enumerate() {
                    if i > 0 {
                        self.out.push(' ');
                    }
                    self.out.push_str(&n.pitch.to_string());
                    if !all_plain {
                        self.tie_mark(marks[i]);
                    }
                    if let Some(m) = self.slurs.get(&(ev.id, Some(n.id))) {
                        self.out.push_str(m);
                    }
                    self.id("n", n.id.raw(), IdMode::Edit);
                }
                self.out.push('>');
            }
        }
        self.out.push(':');
        self.out.push_str(&value_text(ev.value));
        self.tie_mark(event_mark);
        if let Some(m) = self.slurs.get(&(ev.id, None)) {
            self.out.push_str(m);
        }
        // Rests inside tuplets are never regrouped, so they keep their IDs like notes.
        let filler = ev.is_rest() && !ev.explicit && ev.tuplet.is_none();
        let min = if filler { IdMode::Full } else { IdMode::Edit };
        match single {
            Some(n) if self.ids == IdMode::Full => {
                let _ = write!(self.out, "@e{}n{n}", ev.id.raw());
            }
            _ => self.id("e", ev.id.raw(), min),
        }
    }

    /// The clefs to write in one voice of one bar, by offset. Each clef change is
    /// written once, in the lowest voice that has an event starting where it is. With
    /// `restate`, the bar also opens with the clef in force (a chunk's first bar).
    fn clefs(
        &self,
        staff: StaffId,
        index: usize,
        voice: u8,
        restate: bool,
    ) -> Vec<(Fraction, Clef)> {
        let score = self.score;
        let mid = score.measure_id_at(index).expect("index in range");
        let Some(sm) = score.staff_measure(staff, mid) else {
            return Vec::new();
        };
        let starts = |v: u8| -> Vec<Fraction> {
            let mut pos = Fraction::ZERO;
            let mut out = Vec::new();
            for e in sm.voices.get(&v).into_iter().flatten() {
                out.push(pos);
                pos += score.event_duration(score.event(*e).expect("event exists"));
            }
            out
        };
        let mut out: Vec<(Fraction, Clef)> = score
            .clef_changes(staff, mid)
            .filter(|(o, _)| {
                sm.voices
                    .keys()
                    .find(|v| starts(**v).contains(o))
                    .is_some_and(|v| *v == voice)
            })
            .collect();
        if restate && voice == 1 && !out.iter().any(|(o, _)| o.is_zero()) {
            let in_force = score.clef_at(staff, index, Fraction::ZERO);
            if Some(in_force) != score.staff(staff).map(|s| s.clef) {
                out.insert(0, (Fraction::ZERO, in_force));
            }
        }
        out
    }

    /// The contents of one bar of one voice, without the bar lines.
    fn bar(&mut self, staff: StaffId, index: usize, voice: u8, restate: bool) {
        let score = self.score;
        let mid = score.measure_id_at(index).expect("index in range");
        let Some(events) = score.voice(staff, mid, voice) else {
            return; // voice not used in this bar
        };
        let clefs = self.clefs(staff, index, voice, restate);
        let evs: Vec<&Event> = events.iter().filter_map(|e| score.event(*e)).collect();
        let only_fillers = evs
            .iter()
            .all(|e| e.is_rest() && !e.explicit && e.tuplet.is_none());
        let clefs_mid_bar = clefs.iter().any(|(o, _)| !o.is_zero());
        if only_fillers && !clefs_mid_bar && (self.ids != IdMode::Full || evs.len() == 1) {
            if let Some((_, c)) = clefs.first() {
                let _ = write!(self.out, "{{clef {}}} ", clef_name(*c));
            }
            self.out.push('R');
            if let [e] = evs.as_slice() {
                self.id("e", e.id.raw(), IdMode::Full);
            }
            return;
        }
        let mut first = true;
        let mut pos = Fraction::ZERO;
        for ev in evs {
            if !first {
                self.out.push(' ');
            }
            first = false;
            if let Some((_, c)) = clefs.iter().find(|(o, _)| *o == pos) {
                let _ = write!(self.out, "{{clef {}}} ", clef_name(*c));
            }
            pos += score.event_duration(ev);
            let tuplet = ev.tuplet.and_then(|t| score.tuplet(t));
            if let Some(t) = tuplet
                && t.events.front() == Some(&ev.id)
            {
                let _ = write!(
                    self.out,
                    "[{}:{}/{}",
                    t.actual,
                    t.normal,
                    value_text(t.unit)
                );
                self.id("t", t.id.raw(), IdMode::Edit);
                self.out.push(' ');
            }
            self.event(ev);
            if let Some(t) = tuplet
                && t.events.back() == Some(&ev.id)
            {
                self.out.push(']');
            }
        }
    }
}

fn tempo_text(t: &Tempo) -> String {
    let mark = format!("tempo {}={}", value_text(t.beat), t.per_minute);
    match &t.text {
        Some(text) => format!("{mark} {}", quote(text)),
        None => mark,
    }
}

fn time_text(t: TimeSignature) -> String {
    format!("{}/{}", t.numerator, t.denominator)
}

fn write_with_next(score: &Score, opts: &WriteOptions, next_id: Option<u64>) -> String {
    let mut w = W {
        score,
        ids: opts.ids,
        out: String::new(),
        slurs: slur_marks(score, opts),
    };
    w.out.push_str("ptf 1\n");
    let meta = score.metadata();
    if let Some(t) = &meta.title {
        let _ = writeln!(w.out, "title {}", quote(t));
    }
    if let Some(c) = &meta.composer {
        let _ = writeln!(w.out, "composer {}", quote(c));
    }
    // Letter, the default, goes unsaid.
    if meta.paper != playford_core::Paper::Letter {
        let _ = writeln!(w.out, "paper {}", meta.paper.as_str());
    }
    if let (Some(n), IdMode::Full) = (next_id, opts.ids) {
        let _ = writeln!(w.out, "next-id {n}");
    }

    let parts: Vec<&Part> = score
        .parts()
        .filter(|p| opts.parts.as_ref().is_none_or(|only| only.contains(&p.id)))
        .collect();
    let names = aliases(&parts);
    if !parts.is_empty() {
        w.out.push('\n');
    }
    for (p, alias) in parts.iter().zip(&names) {
        let _ = write!(w.out, "part {alias} {}", quote(&p.name));
        if let Some(i) = &p.instrument {
            let _ = write!(w.out, " instrument {}", quote(i));
        }
        w.out.push_str(" clefs");
        for sid in &p.staves {
            let staff = score.staff(*sid).expect("staff exists");
            let _ = write!(w.out, " {}", clef_name(staff.clef));
            w.id("s", sid.raw(), IdMode::Full);
        }
        let t = p.transposition;
        if t.diatonic != 0 || t.chromatic != 0 {
            let _ = write!(w.out, " transpose {}/{}", t.diatonic, t.chromatic);
        }
        if opts.ids != IdMode::None {
            w.out.push(' ');
            w.id("p", p.id.raw(), IdMode::Edit);
        }
        w.out.push('\n');
    }
    // The groups for the checks, when every part is written: a chunk of some parts
    // leaves them alone rather than setting them to its own.
    let all_parts = opts.parts.is_none();
    let groups: Vec<Vec<&str>> = score
        .check_groups()
        .iter()
        .filter(|_| all_parts)
        .map(|g| {
            g.iter()
                .filter_map(|id| {
                    parts
                        .iter()
                        .position(|p| p.id == *id)
                        .map(|k| names[k].as_str())
                })
                .collect::<Vec<_>>()
        })
        .filter(|g| !g.is_empty())
        .collect();
    if !groups.is_empty() {
        let text: Vec<String> = groups.iter().map(|g| g.join(" ")).collect();
        let _ = writeln!(w.out, "groups {}", text.join(" | "));
    }

    // From here on `w.out` is scratch space for one bar at a time.
    let mut doc = std::mem::take(&mut w.out);
    let all = 0..score.measure_count();
    let range = opts
        .measures
        .clone()
        .map_or(all.clone(), |r| r.start.min(all.end)..r.end.min(all.end));
    let per_line = opts.bars_per_line.max(1);
    let mut start = range.start;
    while start < range.end {
        let end = (start + per_line).min(range.end);
        let span = |i: usize| score.measure_number(i);
        let range_text = if end - start == 1 {
            span(start).to_string()
        } else {
            format!("{}-{}", span(start), span(end - 1))
        };

        // Global line.
        let mut cells = Vec::new();
        for i in start..end {
            let m = score
                .measure(score.measure_id_at(i).expect("in range"))
                .expect("exists");
            let mut c = Vec::new();
            if opts.ids != IdMode::None {
                c.push(format!("@m{}", m.id.raw()));
            }
            match m.kind {
                MeasureKind::Regular => {}
                MeasureKind::Pickup { length } => c.push(format!("pickup {length}")),
                MeasureKind::Irregular { length } => c.push(format!("irregular {length}")),
                MeasureKind::Free { length } => c.push(format!("free {length}")),
            }
            let context = i == range.start && i > 0;
            let time = m.time.or(context.then(|| score.time_signature_at(i)));
            let key = m.key.or(context.then(|| score.key_signature_at(i)));
            if let Some(t) = time {
                c.push(format!("time {}", time_text(t)));
            }
            if let Some(k) = key {
                c.push(format!("key {}", key_text(k)));
            }
            if let Some(t) = &m.tempo {
                c.push(tempo_text(t));
            }
            cells.push(c.join(" "));
        }
        let mut lines: Vec<(String, String)> = Vec::new();
        // With no music lines, the last global line is what says how many bars there are.
        let last_without_music = parts.is_empty() && end == range.end;
        if opts.ids != IdMode::None || last_without_music || cells.iter().any(|c| !c.is_empty()) {
            lines.push((format!("global {range_text}:"), render_cells(&cells)));
        }

        // Harmony line.
        if let Some(cells) = super::harmony::cells(score, start, end, range.start, opts.ids) {
            lines.push((format!("harmony {range_text}:"), render_cells(&cells)));
        }

        // Music lines.
        for (p, alias) in parts.iter().zip(&names) {
            let multi = p.staves.len() > 1;
            for (si, sid) in p.staves.iter().enumerate() {
                let mut voices: Vec<u8> = (start..end)
                    .filter_map(|i| score.staff_measure(*sid, score.measure_id_at(i)?))
                    .flat_map(|sm| sm.voices.keys().copied().collect::<Vec<_>>())
                    .collect();
                voices.push(1);
                voices.sort_unstable();
                voices.dedup();
                for v in voices {
                    let mut head = alias.clone();
                    if multi {
                        let _ = write!(head, ".{}", si + 1);
                    }
                    if v != 1 {
                        let _ = write!(head, "/v{v}");
                    }
                    let _ = write!(head, " {range_text}:");
                    let mut bars = Vec::new();
                    for i in start..end {
                        w.out.clear();
                        w.bar(*sid, i, v, opts.measures.is_some() && i == range.start);
                        bars.push(std::mem::take(&mut w.out));
                    }
                    lines.push((head, render_cells(&bars)));
                }
            }
        }
        let width = lines
            .iter()
            .map(|(h, _)| h.chars().count())
            .max()
            .unwrap_or(0);
        let mut block = String::from("\n");
        for (h, body) in lines {
            let pad = width - h.chars().count();
            let _ = writeln!(block, "{h}{} {body}", " ".repeat(pad));
        }
        doc.push_str(&block);
        start = end;
    }
    doc
}

fn render_cells(cells: &[String]) -> String {
    let mut s = String::from("|");
    for c in cells {
        if c.is_empty() {
            s.push_str(" |");
        } else {
            let _ = write!(s, " {c} |");
        }
    }
    s
}
