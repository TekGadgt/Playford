//! Applying a PTF chunk to an existing score (crates/playford-cli/docs/PTF.md, "How documents are used").
//!
//! A chunk holds some bars of some staves and voices. It is checked against the score
//! (bar numbers, measure IDs, global cells and echoes must agree with it) and turned
//! into one transaction: a `replace_bars` command per music line, plus `set_metadata`
//! if the title or composer changed. A chunk states every clef change in the bars its
//! voice-1 lines cover: those bars' clef changes are cleared before the music is
//! replaced and set from the chunk after (two `replace_clefs` commands per run). It
//! also states every slur with an end in its music lines (one `replace_slurs` after
//! the music). The transaction runs like any other edit, usually as a preview, so it
//! is validated, undoable and diffable.

use std::collections::{BTreeSet, HashMap, HashSet};

use playford_core::{
    AnnotationId, BarItem, Clef, ClefChangeSpec, Command, CommandError, Document, EventId,
    EventRef, EventSpec, Fraction, HarmonySpanSpec, KeySignature, MeasureRef, NoteId, NoteSpec,
    NoteValue, PartId, PartRef, Position, PreviewId, Score, SlurId, SlurRegion, SlurSpec,
    SpelledPitch, StaffId, StaffRef, TimeRef, Transaction, TupletId, TupletSpec, beat_text,
};

use super::ast::*;
use super::parse::{clef_name, key_text, parse};

/// A clef written in a chunk.
struct Mark {
    staff: StaffId,
    index: usize,
    offset: Fraction,
    clef: Clef,
    span: Span,
    bar: i64,
}
use super::{MAX_ERRORS, PtfError};

/// The music line being read: its part, staff (and its number in the part) and voice.
#[derive(Clone, Copy)]
struct LineAt {
    part: PartId,
    staff: StaffId,
    staff_no: u8,
    voice: u8,
}

/// A slur mark written in a chunk.
struct SlurAt {
    line: LineAt,
    index: usize,
    offset: Fraction,
    order: usize,
    /// The chord note it is on, if it narrows the end.
    pitch: Option<SpelledPitch>,
    open: bool,
    id: Option<u64>,
    span: Span,
    bar: i64,
}

/// A chunk as a transaction, with the line each command came from.
#[derive(Clone, Debug)]
pub struct Chunk {
    pub transaction: Transaction,
    /// For each command, the line of the chunk it came from.
    pub lines: Vec<usize>,
}

impl Chunk {
    /// Turns an error from running the transaction into one that points at the line.
    pub fn locate(&self, e: &CommandError) -> PtfError {
        let mut message = e.message.clone();
        if let Some(p) = &e.position {
            message = format!("{message} ({p})");
        }
        PtfError {
            line: e.command_index.and_then(|i| self.lines.get(i)).copied(),
            column: None,
            bar: None,
            message,
            hint: e.hint.clone(),
        }
    }
}

/// Parses a chunk and checks it against `score`, producing the transaction that applies it.
pub fn chunk(score: &Score, text: &str) -> Result<Chunk, Vec<PtfError>> {
    let ast = parse(text)?;
    if ast.next_id.is_some() {
        return Err(vec![PtfError::general(
            "next-id belongs to whole files, not chunks",
        )]);
    }
    let plan = super::structure::plan(score, &ast)?;
    let mut c = Checker {
        score: &plan.score,
        orig: score,
        plan: &plan,
        errors: Vec::new(),
        line: None,
        slurs: Vec::new(),
    };
    let out = c.build(&ast);
    if c.errors.is_empty() {
        Ok(out)
    } else {
        Err(c.errors)
    }
}

/// Parses a chunk, checks it, and opens it as a preview of the document.
pub fn preview_chunk(doc: &mut Document, text: &str) -> Result<PreviewId, Vec<PtfError>> {
    let ch = chunk(doc.score(), text)?;
    doc.preview(&ch.transaction)
        .map_err(|e| vec![ch.locate(&e)])
}

/// Which staff and voice a music line replaces, and its first and last bar.
type Reach = (StaffId, u8, usize, usize);
/// A music line's command, its line number and its span.
type MusicLine = (Command, usize, Reach);

struct Checker<'a> {
    /// The score as the chunk's structural commands leave it: the music is checked
    /// against this.
    score: &'a Score,
    /// The score the chunk is applied to: commands refer to its bars and staves by ID
    /// and to new ones by number and name.
    orig: &'a Score,
    plan: &'a super::structure::Plan,
    errors: Vec<PtfError>,
    line: Option<LineAt>,
    slurs: Vec<SlurAt>,
}

pub(super) fn same_key(a: KeySignature, b: KeySignature) -> bool {
    a.fifths == b.fifths && (a.mode.is_none() || b.mode.is_none() || a.mode == b.mode)
}

impl Checker<'_> {
    fn err(&mut self, e: PtfError) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(e);
        }
    }

    fn mref(&self, i: usize) -> MeasureRef {
        measure_ref(self.orig, self.score, i)
    }

    fn sref(&self, staff: StaffId) -> StaffRef {
        staff_ref(self.orig, self.score, staff)
    }

    /// The measure index of a bar number, or an error.
    fn index(&mut self, bar: i64, span: Span) -> Option<usize> {
        let i = self.score.measure_index_for_number(bar);
        if i.is_none() {
            let count = self.score.measure_count();
            let last = if count == 0 {
                0
            } else {
                self.score.measure_number(count - 1)
            };
            self.err(
                PtfError::at(
                    span.line,
                    span.col,
                    format!("bar {bar} does not exist; the score ends at bar {last}"),
                )
                .hint("bars past the end must follow on from the last bar; mark bars inserted elsewhere with new")
                .bar(bar),
            );
        }
        i
    }

    fn build(&mut self, ast: &Ast) -> Chunk {
        let score = self.score;
        let mut commands = Vec::new();
        let mut lines = Vec::new();

        let meta = score.metadata();
        let title = ast.title.clone().filter(|t| meta.title.as_ref() != Some(t));
        let composer = ast
            .composer
            .clone()
            .filter(|c| meta.composer.as_ref() != Some(c));
        let paper = ast.paper.filter(|p| *p != meta.paper);
        if title.is_some() || composer.is_some() || paper.is_some() {
            commands.push(Command::SetMetadata {
                title,
                composer,
                paper,
            });
            lines.push(1);
        }

        // Bars, parts, time, key and bar kinds first.
        commands.extend(self.plan.commands.iter().cloned());
        lines.extend(self.plan.lines.iter().copied());

        // Groups for the checks: a chunk that has the line sets them, by part name
        // (its parts may be new).
        if let Some((groups, span)) = &ast.groups {
            let mut refs = Vec::new();
            for g in groups {
                let mut group = Vec::new();
                for (alias, s) in g {
                    match ast.parts.iter().find(|p| p.alias == *alias) {
                        Some(decl) => group.push(PartRef::Name {
                            name: decl.name.clone(),
                        }),
                        None => self.err(
                            PtfError::at(s.line, s.col, format!("no part has the alias {alias:?}"))
                                .hint(
                                    "declare it with a part line, such as: part vln \"Violin\" @p1",
                                ),
                        ),
                    }
                }
                refs.push(group);
            }
            commands.push(Command::SetCheckGroups { groups: refs });
            lines.push(span.line);
        }
        let parts = &self.plan.parts;

        // Music lines.
        let mut covered: HashMap<(u64, u8, usize), usize> = HashMap::new();
        let mut marks: Vec<Mark> = Vec::new();
        // Bars of each staff whose voice-1 line the chunk has, and the first such line.
        let mut voice_one: HashMap<StaffId, (BTreeSet<usize>, usize)> = HashMap::new();
        let clear_at = commands.len();
        let mut regions: Vec<(LineAt, usize, usize, usize)> = Vec::new();
        let mut music: Vec<MusicLine> = Vec::new();
        for line in &ast.lines {
            let Some(&pid) = parts.get(&line.alias) else {
                if !ast.parts.iter().any(|p| p.alias == line.alias) {
                    self.err(
                        PtfError::at(
                            line.span.line,
                            line.span.col,
                            format!("no part has the alias {:?}", line.alias),
                        )
                        .hint("declare it with a part line, such as: part vln \"Violin\" @p1"),
                    );
                }
                continue;
            };
            let part = score.part(pid).expect("found above");
            let Some(&staff) = part.staves.get(line.staff - 1) else {
                self.err(PtfError::at(
                    line.span.line,
                    line.span.col,
                    format!(
                        "{} has {} staff(s), so there is no staff {}",
                        part.name,
                        part.staves.len(),
                        line.staff
                    ),
                ));
                continue;
            };
            let before = self.errors.len();
            let at = LineAt {
                part: pid,
                staff,
                staff_no: line.staff as u8,
                voice: line.voice,
            };
            self.line = Some(at);
            let mut bars = Vec::new();
            let mut first_index = None;
            for (k, bar) in line.bars.iter().enumerate() {
                let number = line.first + k as i64;
                let Some(i) = self.index(number, bar.span) else {
                    continue;
                };
                first_index.get_or_insert(i);
                if let Some(other) = covered.insert((staff.raw(), line.voice, i), line.span.line) {
                    self.err(
                        PtfError::at(bar.span.line, bar.span.col, format!("bar {number} of this staff and voice is also written on line {other}"))
                            .bar(number),
                    );
                }
                self.echoes(bar, number, i);
                if line.voice == 1 {
                    voice_one
                        .entry(staff)
                        .or_insert_with(|| (BTreeSet::new(), line.span.line))
                        .0
                        .insert(i);
                }
                let mut mark = |offset: Fraction, clef: Clef, span: Span| {
                    marks.push(Mark {
                        staff,
                        index: i,
                        offset,
                        clef,
                        span,
                        bar: number,
                    })
                };
                for echo in &bar.echoes {
                    if let Echo::Clef(c, s) = echo {
                        mark(Fraction::ZERO, *c, *s);
                    }
                }
                bars.push(self.bar(bar, number, i, line.voice, &mut mark));
            }
            if self.errors.len() == before
                && let Some(i) = first_index
            {
                regions.push((at, i, bars.len(), line.span.line));
                music.push((
                    Command::ReplaceBars {
                        staff: self.sref(staff),
                        voice: Some(line.voice),
                        from: self.mref(i),
                        bars: bars.into_iter().map(|b| b.unwrap_or(None)).collect(),
                    },
                    line.span.line,
                    (staff, line.voice, i, regions.last().expect("just pushed").2),
                ));
            }
        }
        self.order_music(music, &mut commands, &mut lines);
        self.clefs(marks, voice_one, clear_at, &mut commands, &mut lines);
        if self.errors.is_empty() {
            self.slurs(&regions, &mut commands, &mut lines);
        }
        self.harmony(&ast.harmony, &mut commands, &mut lines);
        let bars: Vec<i64> = ast
            .lines
            .iter()
            .flat_map(|l| [l.first, l.first + l.bars.len() as i64 - 1])
            .collect();
        let verb = if self.plan.changes {
            "rewrite"
        } else {
            "replace"
        };
        let label = match (bars.iter().min(), bars.iter().max()) {
            (Some(a), Some(b)) if a == b => format!("{verb} bar {a}"),
            (Some(a), Some(b)) => format!("{verb} bars {a}-{b}"),
            _ => "apply chunk".into(),
        };
        Chunk {
            transaction: Transaction::new(label, commands),
            lines,
        }
    }

    /// Adds the music lines' `replace_bars` commands in an order that lets an event
    /// move from one line to another: a line taking an event from another line's bars
    /// goes before that line, which would otherwise remove it. Where lines take events
    /// from each other in a ring, the events taken from a line already replaced are
    /// written as new.
    fn order_music(
        &mut self,
        music: Vec<MusicLine>,
        commands: &mut Vec<Command>,
        lines: &mut Vec<usize>,
    ) {
        let score = self.score;
        let spans: Vec<Reach> = music.iter().map(|m| m.2).collect();
        // Which line's bars each event of the planned score is in.
        let owner = |e: EventId| -> Option<usize> {
            let loc = score.event_loc(e)?;
            let i = score.measure_index(loc.measure)?;
            spans.iter().position(|(st, v, first, count)| {
                *st == loc.staff && *v == loc.voice && (*first..first + count).contains(&i)
            })
        };
        let given: Vec<Vec<EventId>> = music
            .iter()
            .map(|(c, _, _)| match c {
                Command::ReplaceBars { bars, .. } => bars
                    .iter()
                    .flatten()
                    .flatten()
                    .flat_map(|item| match item {
                        BarItem::Event(e) => vec![e.id],
                        BarItem::Tuplet { tuplet } => tuplet.events.iter().map(|e| e.id).collect(),
                    })
                    .flatten()
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        // takes[k]: the other lines line k takes events from.
        let takes: Vec<BTreeSet<usize>> = given
            .iter()
            .enumerate()
            .map(|(k, ids)| {
                ids.iter()
                    .filter_map(|e| owner(*e))
                    .filter(|o| *o != k)
                    .collect()
            })
            .collect();
        let mut done = vec![false; music.len()];
        let mut order = Vec::new();
        while order.len() < music.len() {
            // A line no waiting line takes from can go; else the first waiting line.
            let ready = (0..music.len()).find(|&k| {
                !done[k] && (0..music.len()).all(|o| done[o] || o == k || !takes[o].contains(&k))
            });
            let k =
                ready.unwrap_or_else(|| (0..music.len()).find(|&k| !done[k]).expect("one waits"));
            done[k] = true;
            order.push(k);
        }
        let mut replaced: HashSet<usize> = HashSet::new();
        let mut music: Vec<Option<MusicLine>> = music.into_iter().map(Some).collect();
        for k in order {
            let (mut c, line, _) = music[k].take().expect("each once");
            let gone: HashSet<EventId> = given[k]
                .iter()
                .copied()
                .filter(|e| owner(*e).is_some_and(|o| o != k && replaced.contains(&o)))
                .collect();
            if !gone.is_empty()
                && let Command::ReplaceBars { bars, .. } = &mut c
            {
                for item in bars.iter_mut().flatten().flatten() {
                    match item {
                        BarItem::Event(e) => forget(e, &gone),
                        BarItem::Tuplet { tuplet } => {
                            for e in &mut tuplet.events {
                                forget(e, &gone);
                            }
                        }
                    }
                }
            }
            replaced.insert(k);
            commands.push(c);
            lines.push(line);
        }
    }

    /// The event as replace_bars takes it, without IDs the structural commands cleared.
    fn spec(&self, e: &EventAst) -> EventSpec {
        let mut spec = event_spec(e);
        if spec
            .id
            .is_some_and(|id| self.plan.cleared_events.contains(&id))
        {
            spec.id = None;
            for n in &mut spec.notes {
                n.id = None;
            }
        }
        let cleared = |n: NoteId| {
            self.orig
                .note_event(n)
                .is_some_and(|e| self.plan.cleared_events.contains(&e))
        };
        for n in &mut spec.notes {
            if n.tie_to.is_some_and(cleared) {
                n.tie_to = None;
            }
        }
        spec
    }

    /// Checks the chunk's clefs and adds the commands that set them: for each run of
    /// bars of a staff whose voice-1 line is in the chunk, one `replace_clefs` that
    /// clears the run (inserted at `clear_at`, before the music is replaced) and one
    /// at the end that sets the chunk's clefs.
    fn clefs(
        &mut self,
        mut marks: Vec<Mark>,
        voice_one: HashMap<StaffId, (BTreeSet<usize>, usize)>,
        clear_at: usize,
        commands: &mut Vec<Command>,
        lines: &mut Vec<usize>,
    ) {
        let score = self.score;
        marks.sort_by_key(|m| (m.staff, m.index, m.offset));
        let mut kept: Vec<&Mark> = Vec::new();
        for m in &marks {
            if m.offset >= score.measure_length(m.index) {
                self.err(
                    PtfError::at(m.span.line, m.span.col, "a clef change cannot end a bar")
                        .hint("put it at the start of the next bar")
                        .bar(m.bar),
                );
                continue;
            }
            if !voice_one
                .get(&m.staff)
                .is_some_and(|(bars, _)| bars.contains(&m.index))
            {
                self.err(
                    PtfError::at(
                        m.span.line,
                        m.span.col,
                        format!("a chunk can change clefs only in bars where it has the staff's voice 1 (bar {})", m.bar),
                    )
                    .bar(m.bar),
                );
                continue;
            }
            if let Some(p) = kept.last()
                && (p.staff, p.index, p.offset) == (m.staff, m.index, m.offset)
            {
                if p.clef != m.clef {
                    self.err(
                        PtfError::at(
                            m.span.line,
                            m.span.col,
                            format!(
                                "this clef ({}) disagrees with the {} clef written for the same place on line {}",
                                clef_name(m.clef),
                                clef_name(p.clef),
                                p.span.line
                            ),
                        )
                        .bar(m.bar),
                    );
                }
                continue;
            }
            kept.push(m);
        }
        let mut staves: Vec<&StaffId> = voice_one.keys().collect();
        staves.sort();
        let mut clears: Vec<(Command, usize)> = Vec::new();
        for staff in staves {
            let (bars, line) = &voice_one[staff];
            // Runs of consecutive bars.
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for &i in bars {
                match runs.last_mut() {
                    Some((_, end)) if *end == i => *end = i + 1,
                    _ => runs.push((i, i + 1)),
                }
            }
            for (a, b) in runs {
                let (staff_ref, from) = (self.sref(*staff), self.mref(a));
                let run = |changes| Command::ReplaceClefs {
                    staff: staff_ref.clone(),
                    from: from.clone(),
                    count: (b - a) as u32,
                    changes,
                };
                let has_changes = (a..b).any(|i| {
                    score
                        .clef_changes(*staff, score.measure_id_at(i).expect("index"))
                        .next()
                        .is_some()
                });
                if has_changes {
                    clears.push((run(Vec::new()), *line));
                }
                let here: Vec<&&Mark> = kept
                    .iter()
                    .filter(|m| m.staff == *staff && (a..b).contains(&m.index))
                    .collect();
                if let Some(first) = here.first() {
                    let specs = here
                        .iter()
                        .map(|m| ClefChangeSpec {
                            measure: self.mref(m.index),
                            beat: Some(playford_core::beat_text(
                                score.time_signature_at(m.index),
                                m.offset,
                            )),
                            clef: m.clef,
                        })
                        .collect();
                    commands.push(run(specs));
                    lines.push(first.span.line);
                }
            }
        }
        // The clears go before the music is replaced.
        for (k, (c, l)) in clears.into_iter().enumerate() {
            commands.insert(clear_at + k, c);
            lines.insert(clear_at + k, l);
        }
    }

    /// Records the slur marks on one event of the current line.
    fn slur_marks(&mut self, e: &EventAst, index: usize, offset: Fraction, bar: i64) {
        let line = self.line.expect("set for each music line");
        let push = |pitch: Option<SpelledPitch>, m: &SlurMark, slurs: &mut Vec<SlurAt>| {
            slurs.push(SlurAt {
                line,
                index,
                offset,
                order: slurs.len(),
                pitch,
                open: m.open,
                id: m.id,
                span: m.span,
                bar,
            })
        };
        if let EventBody::Chord(ns) = &e.body {
            for n in ns {
                for m in &n.slurs {
                    // A one-note chord is a single note: no narrowing.
                    push((ns.len() > 1).then_some(n.pitch), m, &mut self.slurs);
                }
            }
        }
        for m in &e.slurs {
            push(None, m, &mut self.slurs);
        }
    }

    /// Pairs the chunk's slur marks (by ID, else like brackets within a staff and
    /// voice) and adds one `replace_slurs` for the chunk's music lines. A slur ID the
    /// score has names that slur, whose other end may be outside the chunk; an ID it
    /// does not have only pairs the two ends of a new slur.
    fn slurs(
        &mut self,
        regions: &[(LineAt, usize, usize, usize)],
        commands: &mut Vec<Command>,
        lines: &mut Vec<usize>,
    ) {
        let score = self.score;
        let orig = self.orig;
        let mut marks = std::mem::take(&mut self.slurs);
        let touches = score.slurs().any(|sl| {
            [sl.start.event, sl.end.event].iter().any(|e| {
                let (Some(loc), Some((index, _))) = (score.event_loc(*e), score.event_time(*e))
                else {
                    return false;
                };
                regions.iter().any(|(at, first, count, _)| {
                    at.staff == loc.staff
                        && at.voice == loc.voice
                        && (*first..first + count).contains(&index)
                })
            })
        });
        if marks.is_empty() && !touches {
            return;
        }
        marks.sort_by_key(|m| (m.line.staff, m.line.voice, m.index, m.offset, m.order));
        let end = |m: &SlurAt| {
            let time = score.time_signature_at(m.index);
            (
                Some(EventRef::Position {
                    position: Position {
                        part: part_ref(orig, score, m.line.part),
                        staff: Some(m.line.staff_no),
                        voice: Some(m.line.voice),
                        measure: score.measure_number(m.index),
                        beat: Some(playford_core::beat_text(time, m.offset)),
                    },
                }),
                m.pitch,
            )
        };
        let mut specs = Vec::new();
        let mut stacks: HashMap<(StaffId, u8), Vec<&SlurAt>> = HashMap::new();
        let mut by_id: HashMap<u64, (Vec<&SlurAt>, Vec<&SlurAt>)> = HashMap::new();
        for m in &marks {
            if let Some(id) = m.id {
                let e = by_id.entry(id).or_default();
                if m.open {
                    e.0.push(m)
                } else {
                    e.1.push(m)
                }
                continue;
            }
            let stack = stacks.entry((m.line.staff, m.line.voice)).or_default();
            if m.open {
                stack.push(m);
            } else if let Some(open) = stack.pop() {
                let (from, from_pitch) = end(open);
                let (to, to_pitch) = end(m);
                specs.push(SlurSpec {
                    id: None,
                    from,
                    from_pitch,
                    to,
                    to_pitch,
                });
            } else {
                self.err(
                    PtfError::at(
                        m.span.line,
                        m.span.col,
                        "this \")\" ends a slur that was never started",
                    )
                    .hint("a slur that starts outside the chunk is named by its ID, as in )sp12")
                    .bar(m.bar),
                );
            }
        }
        for stack in stacks.values() {
            for m in stack {
                self.err(
                    PtfError::at(m.span.line, m.span.col, "this slur is never ended")
                        .hint("a slur that ends outside the chunk is named by its ID, as in (sp12")
                        .bar(m.bar),
                );
            }
        }
        let mut ids: Vec<u64> = by_id.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let (opens, closes) = &by_id[&id];
            let known = score.slur(SlurId(id)).is_some();
            match (opens.as_slice(), closes.as_slice()) {
                ([a], [b]) => {
                    let (from, from_pitch) = end(a);
                    let (to, to_pitch) = end(b);
                    let id = known.then_some(SlurId(id));
                    specs.push(SlurSpec {
                        id,
                        from,
                        from_pitch,
                        to,
                        to_pitch,
                    });
                }
                ([a], []) | ([], [a]) if known => {
                    let (r, pitch) = end(a);
                    let (from, from_pitch, to, to_pitch) = if a.open {
                        (r, pitch, None, None)
                    } else {
                        (None, None, r, pitch)
                    };
                    specs.push(SlurSpec {
                        id: Some(SlurId(id)),
                        from,
                        from_pitch,
                        to,
                        to_pitch,
                    });
                }
                ([a], []) | ([], [a]) => self.err(
                    PtfError::at(
                        a.span.line,
                        a.span.col,
                        format!(
                            "the score has no slur sp{id}, and this chunk has only one end of it"
                        ),
                    )
                    .hint("mark both ends of a new slur; the chunk may be out of date")
                    .bar(a.bar),
                ),
                _ => {
                    let a = opens.first().or(closes.first()).expect("one mark at least");
                    self.err(
                        PtfError::at(
                            a.span.line,
                            a.span.col,
                            format!(
                                "slur sp{id} needs one ( and one ), but has {} and {}",
                                opens.len(),
                                closes.len()
                            ),
                        )
                        .bar(a.bar),
                    );
                }
            }
        }
        let line = marks
            .first()
            .map(|m| m.span.line)
            .or(regions.first().map(|r| r.3))
            .unwrap_or(1);
        commands.push(Command::ReplaceSlurs {
            regions: regions
                .iter()
                .map(|(at, first, count, _)| SlurRegion {
                    staff: self.sref(at.staff),
                    voice: Some(at.voice),
                    from: self.mref(*first),
                    count: *count as u32,
                })
                .collect(),
            slurs: specs,
        });
        lines.push(line);
    }

    /// Harmony lines: one `replace_harmony` per run of bars they cover. A span written
    /// with its ID from the bar where the chunk starts (or to where it ends) keeps its
    /// part outside the chunk.
    fn harmony(
        &mut self,
        harmony: &[HarmonyLine],
        commands: &mut Vec<Command>,
        lines: &mut Vec<usize>,
    ) {
        if harmony.is_empty() {
            return;
        }
        let score = self.score;
        let spans = match super::harmony::read(harmony, |bar| {
            let i = score.measure_index_for_number(bar)?;
            Some((score.measure_id_at(i)?, score.measure_length(i)))
        }) {
            Ok(s) => s,
            Err(es) => {
                for e in es {
                    self.err(e);
                }
                return;
            }
        };
        // Runs of covered bars, as measure indexes, with the first line of each.
        let mut covered: Vec<(usize, usize, usize)> = Vec::new();
        let mut order: Vec<&HarmonyLine> = harmony.iter().collect();
        order.sort_by_key(|l| l.first);
        for l in order {
            let Some(a) = score.measure_index_for_number(l.first) else {
                continue;
            };
            let b = a + l.bars.len();
            match covered.last_mut() {
                Some(last) if last.1 == a => last.1 = b,
                _ => covered.push((a, b, l.span.line)),
            }
        }
        let (orig, planned) = (self.orig, self.score);
        let point = |i: usize, offset: Fraction| TimeRef {
            measure: measure_ref(orig, planned, i),
            beat: Some(beat_text(score.time_signature_at(i), offset)),
        };
        for (a, b, line) in covered {
            let mut specs = Vec::new();
            for h in &spans {
                let Some(si) = score.measure_index(h.start.measure) else {
                    continue;
                };
                if !(a..b).contains(&si) {
                    continue;
                }
                let ei = score
                    .measure_index(h.end.measure)
                    .expect("read from these bars");
                let to = if h.end.offset < score.measure_length(ei) {
                    point(ei, h.end.offset)
                } else if ei + 1 < score.measure_count() {
                    point(ei + 1, Fraction::ZERO)
                } else {
                    TimeRef {
                        measure: MeasureRef::Number {
                            number: score.measure_number(ei) + 1,
                        },
                        beat: None,
                    }
                };
                let mut harmony = h.harmony.clone();
                // Notes named by their one-note events.
                for e in &h.note_events {
                    match self
                        .orig
                        .event(EventId(*e))
                        .filter(|ev| ev.note_count() == 1)
                    {
                        Some(ev) => harmony.notes.extend(ev.notes().map(|n| n.id)),
                        None => self.err(
                            PtfError::at(
                                h.span.line,
                                h.span.col,
                                format!("e{e} is not an event with one note"),
                            )
                            .hint("name the notes of chords by their note IDs")
                            .bar(h.bar),
                        ),
                    }
                }
                specs.push(HarmonySpanSpec {
                    id: h.id.map(AnnotationId),
                    from: point(si, h.start.offset),
                    to,
                    harmony,
                });
            }
            commands.push(Command::ReplaceHarmony {
                from: self.mref(a),
                count: (b - a) as u32,
                spans: specs,
            });
            lines.push(line);
        }
    }

    fn echoes(&mut self, bar: &Bar, number: i64, i: usize) {
        let score = self.score;
        for echo in &bar.echoes {
            match *echo {
                Echo::Time(t, s) if t != score.time_signature_at(i) => {
                    let now = score.time_signature_at(i);
                    self.err(
                        PtfError::at(
                            s.line,
                            s.col,
                            format!(
                                "this line says bar {number} is in {}/{}, but it is in {}/{}",
                                t.numerator, t.denominator, now.numerator, now.denominator
                            ),
                        )
                        .hint("echoes only check the bar against the score")
                        .bar(number),
                    );
                }
                Echo::Key(k, s) if !same_key(k, score.key_signature_at(i)) => self.err(
                    PtfError::at(
                        s.line,
                        s.col,
                        format!(
                            "this line says bar {number} is in {}, but it is in {}",
                            key_text(k),
                            key_text(score.key_signature_at(i))
                        ),
                    )
                    .hint("echoes only check the bar against the score")
                    .bar(number),
                ),
                _ => {}
            }
        }
    }

    /// One bar as replace_bars items; `None` inside means the voice is left out.
    /// Returns `None` (outer) after reporting an error.
    fn bar(
        &mut self,
        bar: &Bar,
        number: i64,
        i: usize,
        voice: u8,
        mark: &mut dyn FnMut(Fraction, Clef, Span),
    ) -> Option<Option<Vec<BarItem>>> {
        let len = self.score.measure_length(i);
        match &bar.content {
            BarContent::Empty if voice == 1 => {
                self.err(
                    PtfError::at(
                        bar.span.line,
                        bar.span.col,
                        format!("bar {number} is empty"),
                    )
                    .hint("voice 1 is always present; write R for a bar of rests")
                    .bar(number),
                );
                None
            }
            BarContent::Empty => Some(None),
            BarContent::Rest(None, _) => Some(Some(Vec::new())),
            BarContent::Rest(Some(id), span) => match NoteValue::from_length(len) {
                Some(value) => Some(Some(vec![BarItem::Event(EventSpec {
                    id: Some(EventId(*id)),
                    value,
                    notes: Vec::new(),
                    explicit: false,
                })])),
                None => {
                    self.err(
                        PtfError::at(span.line, span.col, format!("no single rest fills a bar of {len}, so R cannot carry one rest's ID"))
                            .bar(number),
                    );
                    None
                }
            },
            BarContent::Items(items) => {
                let mut out = Vec::new();
                let mut total = playford_core::Fraction::ZERO;
                for item in items {
                    match item {
                        Item::Event(e) => {
                            self.slur_marks(e, i, total, number);
                            total += e.value.length();
                            out.push(BarItem::Event(self.spec(e)));
                        }
                        Item::Tuplet(t) => {
                            let ratio =
                                Fraction::new(i64::from(t.normal), i64::from(t.actual.max(1)));
                            let mut at = total;
                            for e in &t.events {
                                self.slur_marks(e, i, at, number);
                                at += e.value.length() * ratio;
                            }
                            for (k, c, s) in &t.clefs {
                                let written = t.events[..*k]
                                    .iter()
                                    .map(|e| e.value.length())
                                    .fold(Fraction::ZERO, |a, b| a + b);
                                mark(total + written * ratio, *c, *s);
                            }
                            total += t.unit.length()
                                * playford_core::Fraction::from_int(i64::from(t.normal));
                            out.push(BarItem::Tuplet {
                                tuplet: TupletSpec {
                                    id: t
                                        .id
                                        .map(TupletId)
                                        .filter(|t| !self.plan.cleared_tuplets.contains(t)),
                                    actual: t.actual,
                                    normal: t.normal,
                                    unit: t.unit,
                                    events: t.events.iter().map(|e| self.spec(e)).collect(),
                                },
                            });
                        }
                        Item::Clef(c, s) => mark(total, *c, *s),
                    }
                }
                if total != len {
                    let (dir, diff) = if total < len {
                        ("short", len - total)
                    } else {
                        ("long", total - len)
                    };
                    let by = NoteValue::from_length(diff).map_or_else(
                        || format!("{diff} of a whole note"),
                        |v| format!("a {}", v.describe()),
                    );
                    self.err(
                        PtfError::at(
                            bar.span.line,
                            bar.span.col,
                            format!("bar {number} adds up to {total}, but the bar is {len} long"),
                        )
                        .hint(format!("the bar is {dir} by {by}"))
                        .bar(number),
                    );
                    return None;
                }
                Some(Some(out))
            }
        }
    }
}

/// Writes an event as new: without its ID or its notes' IDs.
fn forget(e: &mut EventSpec, gone: &HashSet<EventId>) {
    if e.id.is_some_and(|id| gone.contains(&id)) {
        e.id = None;
        for n in &mut e.notes {
            n.id = None;
        }
    }
}

/// A measure of the planned score as a command names it: by ID if `orig` has it,
/// else by number (bars the chunk inserts).
fn measure_ref(orig: &Score, score: &Score, i: usize) -> MeasureRef {
    let id = score.measure_id_at(i).expect("index");
    if orig.measure(id).is_some() {
        MeasureRef::Id { id }
    } else {
        MeasureRef::Number {
            number: score.measure_number(i),
        }
    }
}

/// A staff by ID if `orig` has it, else by part name and staff number (a new part).
fn staff_ref(orig: &Score, score: &Score, staff: StaffId) -> StaffRef {
    if orig.staff(staff).is_some() {
        return StaffRef::Id { id: staff };
    }
    let part = score
        .part(score.staff(staff).expect("staff").part)
        .expect("part");
    StaffRef::InPart {
        part: PartRef::Name {
            name: part.name.clone(),
        },
        staff: part.staves.index_of(&staff).map(|n| n as u8 + 1),
    }
}

fn part_ref(orig: &Score, score: &Score, part: PartId) -> PartRef {
    if orig.part(part).is_some() {
        PartRef::Id { id: part }
    } else {
        PartRef::Name {
            name: score.part(part).expect("part").name.clone(),
        }
    }
}

fn event_spec(e: &EventAst) -> EventSpec {
    let (notes, explicit) = match &e.body {
        EventBody::Rest { explicit } => (Vec::new(), *explicit),
        EventBody::Note(n) => (
            vec![NoteSpec {
                pitch: n.pitch,
                id: n.id.map(NoteId),
                tie: e.tie,
                tie_to: e.tie_to.map(NoteId),
            }],
            false,
        ),
        EventBody::Chord(ns) => (
            ns.iter()
                .map(|n| NoteSpec {
                    pitch: n.pitch,
                    id: n.id.map(NoteId),
                    tie: e.tie || n.tie,
                    tie_to: n.tie_to.map(NoteId),
                })
                .collect(),
            false,
        ),
    };
    EventSpec {
        id: e.id.map(EventId),
        value: e.value,
        notes,
        explicit,
    }
}
