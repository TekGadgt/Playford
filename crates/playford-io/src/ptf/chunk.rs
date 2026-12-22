//! Applying a PTF chunk to an existing score (docs/PTF.md, "How documents are used").
//!
//! A chunk holds some bars of some staves and voices. It is checked against the score
//! (bar numbers, measure IDs, global cells and echoes must agree with it) and turned
//! into one transaction: a `replace_bars` command per music line, plus `set_metadata`
//! if the title or composer changed. A chunk states every clef change in the bars its
//! voice-1 lines cover: those bars' clef changes are cleared before the music is
//! replaced and set from the chunk after (two `replace_clefs` commands per run). The transaction runs like any other edit, usually
//! as a preview, so it is validated, undoable and diffable.

use std::collections::{BTreeSet, HashMap};

use playford_core::{
    BarItem, Clef, ClefChangeSpec, Command, CommandError, Document, EventId, EventSpec, Fraction,
    KeySignature, MeasureKind, MeasureRef, NoteId, NoteSpec, NoteValue, PartId, PreviewId, Score,
    StaffId, StaffRef, Transaction, TupletId, TupletSpec,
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
    let mut c = Checker {
        score,
        errors: Vec::new(),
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

struct Checker<'a> {
    score: &'a Score,
    errors: Vec<PtfError>,
}

fn same_key(a: KeySignature, b: KeySignature) -> bool {
    a.fifths == b.fifths && (a.mode.is_none() || b.mode.is_none() || a.mode == b.mode)
}

const FIXED: &str =
    "chunks replace music only; change time signatures, keys and bar kinds with their commands";

impl Checker<'_> {
    fn err(&mut self, e: PtfError) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(e);
        }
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
                .hint("insert measures first; a chunk cannot add bars")
                .bar(bar),
            );
        }
        i
    }

    fn build(&mut self, ast: &Ast) -> Chunk {
        let score = self.score;
        let mut commands = Vec::new();
        let mut lines = Vec::new();

        if ast.next_id.is_some() {
            self.err(PtfError::general(
                "next-id belongs to whole files, not chunks",
            ));
        }
        let meta = score.metadata();
        let title = ast.title.clone().filter(|t| meta.title.as_ref() != Some(t));
        let composer = ast
            .composer
            .clone()
            .filter(|c| meta.composer.as_ref() != Some(c));
        if title.is_some() || composer.is_some() {
            commands.push(Command::SetMetadata { title, composer });
            lines.push(1);
        }

        // Parts: by ID if given, else by name.
        let mut parts: HashMap<&str, PartId> = HashMap::new();
        for decl in &ast.parts {
            let by_id = decl.id.map(PartId);
            let found = match by_id {
                Some(id) => score.part(id).map(|p| p.id),
                None => score
                    .parts()
                    .find(|p| p.name.to_lowercase() == decl.name.to_lowercase())
                    .map(|p| p.id),
            };
            match found {
                Some(id) => {
                    parts.insert(&decl.alias, id);
                }
                None => self.err(
                    PtfError::at(
                        decl.span.line,
                        decl.span.col,
                        match by_id {
                            Some(id) => format!("the score has no part {id}"),
                            None => format!("the score has no part named {:?}", decl.name),
                        },
                    )
                    .hint("chunks edit existing parts; add parts with add_part"),
                ),
            }
        }

        // Global lines must agree with the score.
        for g in &ast.globals {
            for (k, cell) in g.cells.iter().enumerate() {
                let bar = g.first + k as i64;
                let Some(i) = self.index(bar, cell.span) else {
                    continue;
                };
                let m = score
                    .measure(score.measure_id_at(i).expect("index"))
                    .expect("measure");
                let at = |msg: String| {
                    PtfError::at(cell.span.line, cell.span.col, msg)
                        .hint(FIXED)
                        .bar(bar)
                };
                if let Some(id) = cell.id
                    && id != m.id.raw()
                {
                    self.err(
                        PtfError::at(
                            cell.span.line,
                            cell.span.col,
                            format!("bar {bar} is m{}, not m{id}", m.id.raw()),
                        )
                        .hint("the chunk may be out of date; ask for the bars again")
                        .bar(bar),
                    );
                }
                if let Some(t) = cell.time
                    && t != score.time_signature_at(i)
                {
                    let now = score.time_signature_at(i);
                    self.err(at(format!(
                        "bar {bar} is in {}/{}, not {}/{}",
                        now.numerator, now.denominator, t.numerator, t.denominator
                    )));
                }
                if let Some(k) = cell.key
                    && !same_key(k, score.key_signature_at(i))
                {
                    self.err(at(format!(
                        "bar {bar} is in {}, not {}",
                        key_text(score.key_signature_at(i)),
                        key_text(k)
                    )));
                }
                if let Some(kind) = cell.kind {
                    let want = match kind {
                        KindDecl::Regular => MeasureKind::Regular,
                        KindDecl::Pickup(length) => MeasureKind::Pickup { length },
                        KindDecl::Irregular(length) => MeasureKind::Irregular { length },
                        KindDecl::Free(length) => MeasureKind::Free { length },
                    };
                    if want != m.kind {
                        self.err(at(format!(
                            "bar {bar} is a different kind of bar ({:?})",
                            m.kind
                        )));
                    }
                }
            }
        }

        // Music lines.
        let mut covered: HashMap<(u64, u8, usize), usize> = HashMap::new();
        let mut marks: Vec<Mark> = Vec::new();
        // Bars of each staff whose voice-1 line the chunk has, and the first such line.
        let mut voice_one: HashMap<StaffId, (BTreeSet<usize>, usize)> = HashMap::new();
        let clear_at = commands.len();
        for line in &ast.lines {
            let Some(&pid) = parts.get(line.alias.as_str()) else {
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
                commands.push(Command::ReplaceBars {
                    staff: StaffRef::Id { id: staff },
                    voice: Some(line.voice),
                    from: MeasureRef::Id {
                        id: score.measure_id_at(i).expect("index"),
                    },
                    bars: bars.into_iter().map(|b| b.unwrap_or(None)).collect(),
                });
                lines.push(line.span.line);
            }
        }
        self.clefs(marks, voice_one, clear_at, &mut commands, &mut lines);
        let bars: Vec<i64> = ast
            .lines
            .iter()
            .flat_map(|l| [l.first, l.first + l.bars.len() as i64 - 1])
            .collect();
        let label = match (bars.iter().min(), bars.iter().max()) {
            (Some(a), Some(b)) if a == b => format!("replace bar {a}"),
            (Some(a), Some(b)) => format!("replace bars {a}-{b}"),
            _ => "apply chunk".into(),
        };
        Chunk {
            transaction: Transaction::new(label, commands),
            lines,
        }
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
                let run = |changes| Command::ReplaceClefs {
                    staff: StaffRef::Id { id: *staff },
                    from: MeasureRef::Id {
                        id: score.measure_id_at(a).expect("index"),
                    },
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
                            measure: MeasureRef::Id {
                                id: score.measure_id_at(m.index).expect("index"),
                            },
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
                            total += e.value.length();
                            out.push(BarItem::Event(event_spec(e)));
                        }
                        Item::Tuplet(t) => {
                            let ratio =
                                Fraction::new(i64::from(t.normal), i64::from(t.actual.max(1)));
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
                                    id: t.id.map(TupletId),
                                    actual: t.actual,
                                    normal: t.normal,
                                    unit: t.unit,
                                    events: t.events.iter().map(event_spec).collect(),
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
