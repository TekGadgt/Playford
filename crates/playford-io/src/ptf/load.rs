//! [`Ast`] to [`Document`]: checks the music (bar totals, echoes, ties, tuplets, IDs)
//! and assembles the score with [`ScoreBuilder`].

use std::collections::{BTreeMap, HashMap, HashSet};

use imbl::Vector;
use playford_core::{
    Annotation, AnnotationId, AnnotationKind, AnyId, BaseValue, Clef, DEFAULT_KEY, DEFAULT_TIME,
    Document, Event, EventId, EventKind, EventLoc, Fraction, Harmony, HarmonySpan, IdAllocator,
    KeySignature, Measure, MeasureId, MeasureKind, Metadata, Note, NoteId, NoteValue, Part, PartId,
    ScoreBuilder, Slur, SlurEnd, SlurId, Staff, StaffId, TimeSignature, Tuplet, TupletId,
};

use super::ast::*;
use super::parse::{clef_name, key_text, parse};
use super::{MAX_ERRORS, MAX_LOADED_ID, PtfError};

// Longest irregular or free bar, in whole notes (as for the set_measure_kind command).
use super::MAX_BAR_LENGTH;

/// Parses and loads a PTF document into a new [`Document`] with no history.
pub fn load(text: &str) -> Result<Document, Vec<PtfError>> {
    let ast = parse(text)?;
    load_ast(&ast)
}

struct PartInfo {
    id: PartId,
    staves: Vec<(StaffId, Clef)>,
}

/// What the document says about one staff, voice and bar.
enum Slot {
    /// `R`, optionally with the ID of its single filler rest.
    Rests(Option<u64>),
    Events(Vec<Event>),
}

/// A clef written in a music line: where it falls and what it says.
struct ClefMark {
    staff: StaffId,
    measure: usize,
    offset: Fraction,
    clef: Clef,
    span: Span,
    bar: i64,
}

struct TieRequest {
    key: (StaffId, u8),
    measure: usize,
    /// Position of the event in its bar.
    pos: usize,
    note: NoteId,
    /// The target written in the text (`~n22`), if any.
    explicit: Option<NoteId>,
    pitch: playford_core::SpelledPitch,
    span: Span,
    bar: i64,
}

/// Where a time or key signature in force at a bar was set.
#[derive(Clone, Copy)]
struct Source {
    bar: i64,
    line: Option<usize>,
}

impl Source {
    fn describe(self) -> String {
        match self.line {
            Some(l) => format!("the global line on line {l} sets it at bar {}", self.bar),
            None => "no global line sets it, so the default applies".into(),
        }
    }
}

/// A slur mark on an event or a chord's note.
struct SlurReq {
    staff: StaffId,
    voice: u8,
    measure: usize,
    /// Position of the event in its bar, then of the mark in the text.
    pos: usize,
    order: usize,
    end: SlurEnd,
    open: bool,
    id: Option<u64>,
    span: Span,
    bar: i64,
}

struct Loader {
    errors: Vec<PtfError>,
    slurs: Vec<SlurReq>,
    fresh: IdAllocator,
    /// Set when the document's IDs are so large that new IDs could pass the largest ID
    /// PTF reads: every ID is then renumbered from 1, consistently.
    renumber: Option<HashMap<u64, u64>>,
}

impl Loader {
    fn err(&mut self, e: PtfError) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(e);
        }
    }

    fn id<T>(
        &mut self,
        given: Option<u64>,
        make: fn(u64) -> T,
        new: fn(&mut IdAllocator) -> T,
    ) -> T {
        match given {
            Some(raw) => make(self.raw(raw)),
            None => new(&mut self.fresh),
        }
    }

    /// An ID as written in the text, renumbered if needed.
    fn raw(&mut self, raw: u64) -> u64 {
        match &mut self.renumber {
            None => raw,
            Some(map) => *map.entry(raw).or_insert_with(|| self.fresh.event().raw()),
        }
    }
}

/// Loads a parsed document. See [`load`].
pub fn load_ast(ast: &Ast) -> Result<Document, Vec<PtfError>> {
    let start = (ast.max_id + 1).max(ast.next_id.unwrap_or(1));
    // Ordinary documents never get near the limit; only a hand-made file does. Its IDs
    // are renumbered so the loaded document has room to grow and always saves as a
    // document that loads again.
    let renumber = start > MAX_LOADED_ID;
    let mut l = Loader {
        errors: Vec::new(),
        slurs: Vec::new(),
        fresh: IdAllocator::starting_at(if renumber { 1 } else { start }),
        renumber: renumber.then(HashMap::new),
    };
    let mut builder = ScoreBuilder::new();
    builder.set_metadata(Metadata {
        title: ast.title.clone(),
        composer: ast.composer.clone(),
        paper: ast.paper.unwrap_or_default(),
    });

    // Parts.
    let mut parts: HashMap<&str, PartInfo> = HashMap::new();
    let mut names = HashSet::new();
    for decl in &ast.parts {
        if parts.contains_key(decl.alias.as_str()) {
            l.err(PtfError::at(
                decl.span.line,
                decl.span.col,
                format!("the alias {:?} is used by two parts", decl.alias),
            ));
            continue;
        }
        if !names.insert(decl.name.to_lowercase()) {
            l.err(
                PtfError::at(
                    decl.span.line,
                    decl.span.col,
                    format!("two parts are named {:?}", decl.name),
                )
                .hint("part names must differ (ignoring case)"),
            );
            continue;
        }
        let id = l.id(decl.id, PartId, IdAllocator::part);
        let staves: Vec<(StaffId, Clef)> = decl
            .clefs
            .iter()
            .map(|(c, sid)| (l.id(*sid, StaffId, IdAllocator::staff), *c))
            .collect();
        builder.add_part(
            Part {
                id,
                name: decl.name.clone(),
                instrument: decl.instrument.clone(),
                transposition: decl.transposition,
                staves: Vector::new(),
            },
            staves
                .iter()
                .map(|(sid, clef)| Staff {
                    id: *sid,
                    part: id,
                    clef: *clef,
                })
                .collect(),
        );
        parts.insert(&decl.alias, PartInfo { id, staves });
    }

    // Groups for the checks.
    if let Some((groups, _)) = &ast.groups {
        let mut out: Vec<Vec<PartId>> = Vec::new();
        let mut seen = HashSet::new();
        for g in groups {
            let mut ids = Vec::new();
            for (alias, s) in g {
                match parts.get(alias.as_str()) {
                    None => l.err(PtfError::at(
                        s.line,
                        s.col,
                        format!("no part has the alias {alias:?}"),
                    )),
                    Some(_) if !seen.insert(alias.as_str()) => l.err(PtfError::at(
                        s.line,
                        s.col,
                        format!("{alias} is in two groups; a part can be in only one"),
                    )),
                    Some(info) => ids.push(info.id),
                }
            }
            if !ids.is_empty() {
                out.push(ids);
            }
        }
        builder.set_check_groups(out);
    }

    // Measures: which bars exist, and what the global lines say about them.
    let mut cells: BTreeMap<i64, (&Cell, usize)> = BTreeMap::new();
    for g in &ast.globals {
        for (k, cell) in g.cells.iter().enumerate() {
            let bar = g.first + k as i64;
            if let Some((_, other)) = cells.insert(bar, (cell, g.span.line)) {
                l.err(
                    PtfError::at(
                        g.span.line,
                        g.span.col,
                        format!("bar {bar} is also covered by the global line on line {other}"),
                    )
                    .hint("each bar may appear in only one global line")
                    .bar(bar),
                );
            }
        }
    }
    let pickup = cells
        .get(&0)
        .is_some_and(|(c, _)| matches!(c.kind, Some(KindDecl::Pickup(_))));
    for (&bar, (cell, _)) in &cells {
        if cell.new {
            l.err(
                PtfError::at(
                    cell.span.line,
                    cell.span.col,
                    "new marks a bar a chunk inserts; a whole file has no bars to insert among",
                )
                .hint("leave new out")
                .bar(bar),
            );
        }
        if bar != 0 && matches!(cell.kind, Some(KindDecl::Pickup(_))) {
            l.err(
                PtfError::at(cell.span.line, cell.span.col, "only bar 0 can be a pickup")
                    .hint("a pickup is numbered bar 0 and the first full bar is bar 1")
                    .bar(bar),
            );
        }
    }
    let starts = ast
        .globals
        .iter()
        .map(|g| (g.first, g.span))
        .chain(ast.lines.iter().map(|m| (m.first, m.span)))
        .chain(ast.harmony.iter().map(|h| (h.first, h.span)));
    for (first, span) in starts {
        if first == 0 && !pickup {
            l.err(
                PtfError::at(span.line, span.col, "bar 0 exists only when it is a pickup")
                    .hint("mark it in a global line: global 0: | pickup 1/4 |")
                    .bar(0),
            );
        }
    }
    let last_bar = ast
        .globals
        .iter()
        .map(|g| g.first + g.cells.len() as i64 - 1)
        .chain(ast.lines.iter().map(|m| m.first + m.bars.len() as i64 - 1))
        .max();
    let count = match last_bar {
        None => 0,
        Some(b) if pickup => b + 1,
        Some(b) => b,
    }
    .max(0) as usize;
    let first_number = if pickup { 0 } else { 1 };
    let index_of = |bar: i64| (bar - first_number) as usize;

    let mut measure_ids = Vec::with_capacity(count);
    let mut time_at: Vec<(TimeSignature, Source)> = Vec::with_capacity(count);
    let mut key_at: Vec<(KeySignature, Source)> = Vec::with_capacity(count);
    let mut lengths = Vec::with_capacity(count);
    let mut time = (
        DEFAULT_TIME,
        Source {
            bar: first_number,
            line: None,
        },
    );
    let mut key = (
        DEFAULT_KEY,
        Source {
            bar: first_number,
            line: None,
        },
    );
    for i in 0..count {
        let bar = i as i64 + first_number;
        let (cell, line) = match cells.get(&bar) {
            Some((c, line)) => (Some(*c), Some(*line)),
            None => (None, None),
        };
        let id = l.id(cell.and_then(|c| c.id), MeasureId, IdAllocator::measure);
        let source = Source { bar, line };
        let mut m = Measure {
            id,
            kind: MeasureKind::Regular,
            time: None,
            key: None,
            tempo: None,
        };
        if let Some(c) = cell {
            m.tempo = c.tempo.clone();
            if let Some(t) = c.time {
                m.time = Some(t);
                time = (t, source);
            }
            if let Some(k) = c.key {
                m.key = Some(k);
                key = (k, source);
            }
            m.kind = match c.kind {
                None | Some(KindDecl::Regular) => MeasureKind::Regular,
                Some(KindDecl::Pickup(length)) => MeasureKind::Pickup { length },
                Some(KindDecl::Irregular(length)) => MeasureKind::Irregular { length },
                Some(KindDecl::Free(length)) => MeasureKind::Free { length },
            };
        }
        if i == 0 {
            m.time.get_or_insert(DEFAULT_TIME);
            m.key.get_or_insert(DEFAULT_KEY);
        }
        let len = match m.kind {
            MeasureKind::Regular => time.0.bar_length(),
            MeasureKind::Pickup { length }
            | MeasureKind::Irregular { length }
            | MeasureKind::Free { length } => {
                let span = cell.map(|c| c.span).unwrap_or_default();
                if !length.is_multiple_of(BaseValue::OneHundredTwentyEighth.length())
                    || length > Fraction::from_int(MAX_BAR_LENGTH)
                {
                    l.err(PtfError::at(
                        span.line,
                        span.col,
                        format!("bar length {length} must be a whole number of 128th notes, at most {MAX_BAR_LENGTH} whole notes"),
                    )
                    .bar(bar));
                }
                if matches!(m.kind, MeasureKind::Pickup { .. }) && length >= time.0.bar_length() {
                    l.err(
                        PtfError::at(
                            span.line,
                            span.col,
                            format!(
                                "a pickup of {length} is not shorter than a full bar of {}",
                                time.0.bar_length()
                            ),
                        )
                        .bar(bar),
                    );
                }
                length
            }
        };
        measure_ids.push(id);
        time_at.push(time);
        key_at.push(key);
        lengths.push(len);
        builder.add_measure(m);
    }

    // Music.
    let mut slots: HashMap<(StaffId, u8, usize), Slot> = HashMap::new();
    let mut covered: HashMap<(StaffId, u8, usize), usize> = HashMap::new();
    let mut tuplets: Vec<Tuplet> = Vec::new();
    let mut ties: Vec<TieRequest> = Vec::new();
    let mut clef_marks: Vec<ClefMark> = Vec::new();
    let mut opening_clefs: HashMap<StaffId, Clef> = HashMap::new();
    for line in &ast.lines {
        let Some(part) = parts.get(line.alias.as_str()) else {
            l.err(
                PtfError::at(
                    line.span.line,
                    line.span.col,
                    format!("no part has the alias {:?}", line.alias),
                )
                .hint("declare parts with a part line, such as: part vln \"Violin\""),
            );
            continue;
        };
        let Some(&(staff, clef)) = part.staves.get(line.staff - 1) else {
            l.err(PtfError::at(
                line.span.line,
                line.span.col,
                format!(
                    "{} has {} staff(s), so there is no staff {}",
                    line.alias,
                    part.staves.len(),
                    line.staff
                ),
            ));
            continue;
        };
        opening_clefs.insert(staff, clef);
        let who = describe_line(line);
        for (k, bar) in line.bars.iter().enumerate() {
            let number = line.first + k as i64;
            if number < first_number {
                continue; // reported above
            }
            let mi = index_of(number);
            let key3 = (staff, line.voice, mi);
            if let Some(other) = covered.insert(key3, line.span.line) {
                l.err(
                    PtfError::at(
                        bar.span.line,
                        bar.span.col,
                        format!("{who} bar {number} is also written on line {other}"),
                    )
                    .bar(number),
                );
                continue;
            }
            check_echoes(&mut l, bar, number, time_at[mi], key_at[mi]);
            let len = lengths[mi];
            let mut mark = |offset: Fraction, clef: Clef, span: Span| {
                clef_marks.push(ClefMark {
                    staff,
                    measure: mi,
                    offset,
                    clef,
                    span,
                    bar: number,
                })
            };
            for echo in &bar.echoes {
                if let Echo::Clef(c, span) = echo {
                    mark(Fraction::ZERO, *c, *span);
                }
            }
            match &bar.content {
                BarContent::Empty if line.voice == 1 => {
                    l.err(
                        PtfError::at(
                            bar.span.line,
                            bar.span.col,
                            format!("{who} bar {number} is empty"),
                        )
                        .hint("voice 1 is always present; write R for a bar of rests")
                        .bar(number),
                    );
                }
                BarContent::Empty => {}
                BarContent::Rest(id, span) => {
                    if id.is_some() && NoteValue::from_length(len).is_none() {
                        l.err(PtfError::at(
                            span.line,
                            span.col,
                            format!("no single rest fills a bar of {len}, so R cannot carry one rest's ID"),
                        )
                        .hint("write the rests out, each with its ID")
                        .bar(number));
                    }
                    slots.insert(key3, Slot::Rests(id.map(|r| l.raw(r))));
                }
                BarContent::Items(items) => {
                    let before = l.errors.len();
                    let mut events = Vec::new();
                    let mut total = Fraction::ZERO;
                    for item in items {
                        match item {
                            Item::Event(e) => {
                                total += e.value.length();
                                let ev = make_event(
                                    &mut l,
                                    e,
                                    None,
                                    key3,
                                    mi,
                                    events.len(),
                                    number,
                                    &mut ties,
                                );
                                events.push(ev);
                            }
                            Item::Tuplet(t) => {
                                let ratio = Fraction::new(t.normal as i64, t.actual.max(1) as i64);
                                for (i, c, span) in &t.clefs {
                                    let written: Fraction = t.events[..*i]
                                        .iter()
                                        .map(|e| e.value.length())
                                        .fold(Fraction::ZERO, |a, b| a + b);
                                    mark(total + written * ratio, *c, *span);
                                }
                                let tid = l.id(t.id, TupletId, IdAllocator::tuplet);
                                let written: Fraction = t
                                    .events
                                    .iter()
                                    .map(|e| e.value.length())
                                    .fold(Fraction::ZERO, |a, b| a + b);
                                let want = t.unit.length() * Fraction::from_int(t.actual as i64);
                                if !(2..=32).contains(&t.actual)
                                    || t.normal == 0
                                    || t.actual == t.normal
                                {
                                    l.err(PtfError::at(
                                        t.span.line,
                                        t.span.col,
                                        format!("{}:{} is not a supported tuplet ratio", t.actual, t.normal),
                                    )
                                    .hint("the first number is 2 to 32 and the two numbers differ")
                                    .bar(number));
                                } else if written != want {
                                    l.err(PtfError::at(
                                        t.span.line,
                                        t.span.col,
                                        format!(
                                            "the tuplet {}:{}/{} must hold {want} of written values, but its events add up to {written}",
                                            t.actual,
                                            t.normal,
                                            super::parse::value_text(t.unit)
                                        ),
                                    )
                                    .bar(number));
                                }
                                total += t.unit.length() * Fraction::from_int(t.normal as i64);
                                let mut members = Vector::new();
                                for e in &t.events {
                                    let ev = make_event(
                                        &mut l,
                                        e,
                                        Some(tid),
                                        key3,
                                        mi,
                                        events.len(),
                                        number,
                                        &mut ties,
                                    );
                                    members.push_back(ev.id);
                                    events.push(ev);
                                }
                                tuplets.push(Tuplet {
                                    id: tid,
                                    actual: t.actual,
                                    normal: t.normal,
                                    unit: t.unit,
                                    events: members,
                                });
                            }
                            Item::Clef(c, span) => mark(total, *c, *span),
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
                        l.err(PtfError::at(
                            bar.span.line,
                            bar.span.col,
                            format!("{who} bar {number} adds up to {total}, but the bar is {len} long"),
                        )
                        .hint(format!("the bar is {dir} by {by}"))
                        .bar(number));
                    }
                    if l.errors.len() == before {
                        slots.insert(key3, Slot::Events(events));
                    }
                }
            }
        }
    }

    // Ties: each tied note goes to the note of the same pitch in the next event.
    let mut targets: HashMap<NoteId, NoteId> = HashMap::new();
    let mut taken: HashSet<NoteId> = HashSet::new();
    for t in &ties {
        let next = match slots.get(&(t.key.0, t.key.1, t.measure)) {
            Some(Slot::Events(evs)) if t.pos + 1 < evs.len() => Some(&evs[t.pos + 1]),
            _ => match slots.get(&(t.key.0, t.key.1, t.measure + 1)) {
                Some(Slot::Events(evs)) => evs.first(),
                _ => None,
            },
        };
        let after = (t.key.0, t.key.1, t.measure + 1);
        let same_bar_has_more = matches!(
            slots.get(&(t.key.0, t.key.1, t.measure)),
            Some(Slot::Events(evs)) if t.pos + 1 < evs.len()
        );
        if !slots.contains_key(&(t.key.0, t.key.1, t.measure))
            || (!same_bar_has_more && covered.contains_key(&after) && !slots.contains_key(&after))
        {
            continue; // a bar involved had errors, already reported
        }
        // Prefer the same spelling; otherwise the same sounding pitch (an enharmonic
        // respelling), not already the target of another tie.
        if let Some(want) = t.explicit {
            match next.and_then(|ev| ev.notes().find(|n| n.id == want)) {
                Some(n) if n.pitch.midi() == t.pitch.midi() && !taken.contains(&want) => {
                    targets.insert(t.note, want);
                    taken.insert(want);
                }
                _ => l.err(PtfError::at(
                    t.span.line,
                    t.span.col,
                    format!("the tie from {} goes to {want}, which is not a free {} in the next event", t.pitch, t.pitch),
                )
                .bar(t.bar)),
            }
            continue;
        }
        let target = next.and_then(|ev| {
            ev.notes()
                .find(|n| n.pitch == t.pitch && !taken.contains(&n.id))
                .or_else(|| {
                    ev.notes()
                        .find(|n| n.pitch.midi() == t.pitch.midi() && !taken.contains(&n.id))
                })
        });
        match target {
            Some(n) => {
                targets.insert(t.note, n.id);
                taken.insert(n.id);
            }
            None => l.err(
                PtfError::at(
                    t.span.line,
                    t.span.col,
                    format!(
                        "the tie from {} has no {} in the next event to go to",
                        t.pitch, t.pitch
                    ),
                )
                .hint("a tie joins a note to the same pitch in the very next event of the voice")
                .bar(t.bar),
            ),
        }
    }

    let clef_changes = resolve_clefs(&mut l, clef_marks, &opening_clefs, &lengths);
    let harmony = match super::harmony::read(&ast.harmony, |bar| {
        let i = bar.checked_sub(first_number)? as usize;
        Some((*measure_ids.get(i)?, *lengths.get(i)?))
    }) {
        Ok(h) => h,
        Err(es) => {
            for e in es {
                l.err(e);
            }
            Vec::new()
        }
    };
    let slurs = if l.errors.is_empty() {
        pair_slurs(&mut l)
    } else {
        Vec::new()
    };

    if !l.errors.is_empty() {
        return Err(l.errors);
    }

    // A span's notes that the document does not have are dropped, as they are after an
    // edit removes them: a document written with edit IDs leaves out single notes' IDs.
    let mut note_ids: HashSet<NoteId> = HashSet::new();
    let mut single: HashMap<u64, NoteId> = HashMap::new();
    for slot in slots.values() {
        if let Slot::Events(evs) = slot {
            for e in evs {
                note_ids.extend(e.notes().map(|n| n.id));
                if let (1, Some(n)) = (e.note_count(), e.notes().next()) {
                    single.insert(e.id.raw(), n.id);
                }
            }
        }
    }

    // Assemble, in staff order then measure order so IDs from R come out predictably.
    let mut keys: Vec<_> = slots.keys().copied().collect();
    keys.sort_by_key(|(s, v, m)| (*m, *s, *v));
    for k in keys {
        let (staff, voice, mi) = k;
        let loc = EventLoc {
            staff,
            measure: measure_ids[mi],
            voice,
        };
        match slots.remove(&k).expect("key listed") {
            Slot::Rests(None) => builder.add_voice(loc),
            Slot::Rests(Some(raw)) => {
                let value = NoteValue::from_length(lengths[mi]).expect("checked above");
                builder.add_event(
                    loc,
                    Event {
                        id: EventId(raw),
                        value,
                        tuplet: None,
                        kind: EventKind::Rest,
                        explicit: false,
                    },
                );
            }
            Slot::Events(evs) => {
                for mut ev in evs {
                    if let EventKind::Pitched { notes } = &mut ev.kind {
                        for n in notes.iter_mut() {
                            n.tie_to = targets.get(&n.id).copied();
                        }
                    }
                    builder.add_event(loc, ev);
                }
            }
        }
    }
    for t in tuplets {
        builder.add_tuplet(t);
    }
    for (staff, mi, offset, clef) in clef_changes {
        builder.add_clef_change(staff, measure_ids[mi], offset, clef);
    }
    let mut slur_at = HashMap::new();
    for (s, span, bar) in slurs {
        slur_at.insert(s.id, (span, bar));
        builder.add_slur(s);
    }
    let mut harmony_at = HashMap::new();
    for h in harmony {
        let id = l.id(h.id, AnnotationId, IdAllocator::annotation);
        let mut notes: Vec<NoteId> = Vec::new();
        for n in &h.harmony.notes {
            let n = NoteId(l.raw(n.raw()));
            if note_ids.contains(&n) {
                notes.push(n);
            }
        }
        for e in &h.note_events {
            if let Some(n) = single.get(&l.raw(*e)) {
                notes.push(*n);
            }
        }
        harmony_at.insert(id, (h.span, h.bar));
        builder.add_annotation(Annotation {
            id,
            kind: AnnotationKind::Harmony(HarmonySpan {
                start: h.start,
                end: h.end,
                harmony: Harmony { notes, ..h.harmony },
            }),
        });
    }
    builder.finish(l.fresh.peek()).map_err(|problems| {
        problems
            .into_iter()
            .take(MAX_ERRORS)
            .map(|v| {
                // A slur's problem is reported where the slur starts.
                if let Some(AnyId::Slur(id)) = v.location.first()
                    && let Some((span, bar)) = slur_at.get(id)
                {
                    return PtfError::at(span.line, span.col, v.message).bar(*bar);
                }
                if let Some(AnyId::Annotation(id)) = v.location.first()
                    && let Some((span, bar)) = harmony_at.get(id)
                {
                    return PtfError::at(span.line, span.col, v.message).bar(*bar);
                }
                let ids: Vec<String> = v.location.iter().map(describe_id).collect();
                let mut e = PtfError::general(v.message);
                if !ids.is_empty() {
                    e = e.hint(format!("at {}", ids.join(", ")));
                }
                e
            })
            .collect()
    })
}

#[allow(clippy::too_many_arguments)]
fn slur_mark(
    l: &mut Loader,
    key3: (StaffId, u8, usize),
    measure: usize,
    pos: usize,
    event: EventId,
    note: Option<NoteId>,
    m: &SlurMark,
    bar: i64,
) {
    let order = l.slurs.len();
    l.slurs.push(SlurReq {
        staff: key3.0,
        voice: key3.1,
        measure,
        pos,
        order,
        end: SlurEnd { event, note },
        open: m.open,
        id: m.id,
        span: m.span,
        bar,
    });
}

/// Pairs slur marks into slurs. Marks with an ID pair by ID; the others pair like
/// brackets within each staff and voice, in score order.
fn pair_slurs(l: &mut Loader) -> Vec<(Slur, Span, i64)> {
    let mut reqs = std::mem::take(&mut l.slurs);
    reqs.sort_by_key(|r| (r.staff, r.voice, r.measure, r.pos, r.order));
    let mut out = Vec::new();
    let mut by_id: HashMap<u64, (Vec<&SlurReq>, Vec<&SlurReq>)> = HashMap::new();
    let mut stacks: HashMap<(StaffId, u8), Vec<&SlurReq>> = HashMap::new();
    let mut pairs: Vec<(Option<u64>, &SlurReq, &SlurReq)> = Vec::new();
    for r in &reqs {
        if let Some(id) = r.id {
            let e = by_id.entry(id).or_default();
            if r.open {
                e.0.push(r)
            } else {
                e.1.push(r)
            }
            continue;
        }
        let stack = stacks.entry((r.staff, r.voice)).or_default();
        if r.open {
            stack.push(r);
        } else if let Some(open) = stack.pop() {
            pairs.push((None, open, r));
        } else {
            l.err(
                PtfError::at(r.span.line, r.span.col, "this \")\" ends a slur that was never started")
                    .hint("a slur starts with ( after a note and ends with ) after a later note in the same staff and voice; give both ends the slur's ID (sp12) to join other voices or staves")
                    .bar(r.bar),
            );
        }
    }
    for stack in stacks.values() {
        for r in stack {
            l.err(
                PtfError::at(r.span.line, r.span.col, "this slur is never ended")
                    .hint("end it with ) after a later note in the same staff and voice")
                    .bar(r.bar),
            );
        }
    }
    let mut ids: Vec<u64> = by_id.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let (opens, closes) = &by_id[&id];
        match (opens.as_slice(), closes.as_slice()) {
            ([a], [b]) => pairs.push((Some(id), a, b)),
            _ => {
                let r = opens.first().or(closes.first()).expect("one mark at least");
                l.err(
                    PtfError::at(
                        r.span.line,
                        r.span.col,
                        format!(
                            "slur sp{id} needs one ( and one ), but has {} and {}",
                            opens.len(),
                            closes.len()
                        ),
                    )
                    .bar(r.bar),
                );
            }
        }
    }
    for (id, a, b) in pairs {
        if a.end.event == b.end.event {
            l.err(
                PtfError::at(
                    a.span.line,
                    a.span.col,
                    "a slur must reach a later note or chord",
                )
                .bar(a.bar),
            );
            continue;
        }
        let sid = l.id(id, SlurId, IdAllocator::slur);
        out.push((
            Slur {
                id: sid,
                start: a.end,
                end: b.end,
            },
            a.span,
            a.bar,
        ));
    }
    out
}

fn describe_id(id: &AnyId) -> String {
    match id {
        AnyId::Part(i) => i.to_string(),
        AnyId::Staff(i) => i.to_string(),
        AnyId::Measure(i) => i.to_string(),
        AnyId::Event(i) => i.to_string(),
        AnyId::Note(i) => i.to_string(),
        AnyId::Tuplet(i) => i.to_string(),
        AnyId::Slur(i) => i.to_string(),
        AnyId::Annotation(i) => i.to_string(),
    }
}

fn describe_line(line: &MusicLine) -> String {
    let mut s = line.alias.clone();
    if line.staff != 1 {
        s += &format!(" staff {}", line.staff);
    }
    if line.voice != 1 {
        s += &format!(" voice {}", line.voice);
    }
    s
}

/// Turns the clefs written in music lines into clef changes. A clef that restates the
/// clef in force (as a chunk's first bar does) changes nothing. Lines for different
/// voices of a staff may each write a clef at the same place, but must agree.
fn resolve_clefs(
    l: &mut Loader,
    mut marks: Vec<ClefMark>,
    opening: &HashMap<StaffId, Clef>,
    lengths: &[Fraction],
) -> Vec<(StaffId, usize, Fraction, Clef)> {
    let mut out = Vec::new();
    for m in &marks {
        if m.offset >= lengths[m.measure] {
            l.err(
                PtfError::at(m.span.line, m.span.col, "a clef change cannot end a bar")
                    .hint("put it at the start of the next bar")
                    .bar(m.bar),
            );
        }
    }
    marks.retain(|m| m.offset < lengths[m.measure]);
    marks.sort_by_key(|m| (m.staff, m.measure, m.offset));
    let mut current: HashMap<StaffId, Clef> = opening.clone();
    let mut last: Option<&ClefMark> = None;
    for m in &marks {
        if let Some(p) = last
            && (p.staff, p.measure, p.offset) == (m.staff, m.measure, m.offset)
        {
            if p.clef != m.clef {
                l.err(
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
        last = Some(m);
        let in_force = current[&m.staff];
        if m.measure == 0 && m.offset.is_zero() {
            if m.clef != in_force {
                l.err(
                    PtfError::at(
                        m.span.line,
                        m.span.col,
                        format!(
                            "the score starts in {} clef on this staff, as its part line says",
                            clef_name(in_force)
                        ),
                    )
                    .hint("set a staff's opening clef with clefs on its part line")
                    .bar(m.bar),
                );
            }
            continue;
        }
        if m.clef != in_force {
            out.push((m.staff, m.measure, m.offset, m.clef));
            current.insert(m.staff, m.clef);
        }
    }
    out
}

fn check_echoes(
    l: &mut Loader,
    bar: &Bar,
    number: i64,
    time: (TimeSignature, Source),
    key: (KeySignature, Source),
) {
    for echo in &bar.echoes {
        match *echo {
            Echo::Time(t, span) if t != time.0 => l.err(
                PtfError::at(
                    span.line,
                    span.col,
                    format!(
                        "this line says bar {number} is in {}/{}, but it is in {}/{}",
                        t.numerator, t.denominator, time.0.numerator, time.0.denominator
                    ),
                )
                .hint(format!("echoes only check the bar; {}", time.1.describe()))
                .bar(number),
            ),
            Echo::Key(k, span)
                if k.fifths != key.0.fifths
                    || (k.mode.is_some() && key.0.mode.is_some() && k.mode != key.0.mode) =>
            {
                l.err(
                    PtfError::at(
                        span.line,
                        span.col,
                        format!(
                            "this line says bar {number} is in {}, but it is in {}",
                            key_text(k),
                            key_text(key.0)
                        ),
                    )
                    .hint(format!("echoes only check the bar; {}", key.1.describe()))
                    .bar(number),
                )
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_event(
    l: &mut Loader,
    e: &EventAst,
    tuplet: Option<TupletId>,
    key3: (StaffId, u8, usize),
    measure: usize,
    pos: usize,
    bar: i64,
    ties: &mut Vec<TieRequest>,
) -> Event {
    let id = l.id(e.id, EventId, IdAllocator::event);
    let mut tie = |n: &Note, explicit: Option<u64>, span: Span| {
        ties.push(TieRequest {
            key: (key3.0, key3.1),
            measure,
            pos,
            note: n.id,
            explicit: explicit.map(NoteId),
            pitch: n.pitch,
            span,
            bar,
        })
    };
    let (kind, explicit) = match &e.body {
        EventBody::Rest { explicit } => (EventKind::Rest, *explicit),
        EventBody::Note(n) => {
            let note = Note {
                id: l.id(n.id, NoteId, IdAllocator::note),
                pitch: n.pitch,
                tie_to: None,
            };
            if e.tie {
                tie(&note, e.tie_to.map(|r| l.raw(r)), e.span);
            }
            (
                EventKind::Pitched {
                    notes: Vector::unit(note),
                },
                false,
            )
        }
        EventBody::Chord(ns) => {
            let mut notes = Vector::new();
            for (i, n) in ns.iter().enumerate() {
                if ns[..i].iter().any(|m| m.pitch == n.pitch) {
                    l.err(
                        PtfError::at(
                            n.span.line,
                            n.span.col,
                            format!("{} is in this chord twice", n.pitch),
                        )
                        .bar(bar),
                    );
                }
                let note = Note {
                    id: l.id(n.id, NoteId, IdAllocator::note),
                    pitch: n.pitch,
                    tie_to: None,
                };
                if e.tie || n.tie {
                    tie(&note, n.tie_to.map(|r| l.raw(r)), n.span);
                }
                notes.push_back(note);
            }
            // A one-note chord is a single note: its slurs belong to the event.
            let narrow = ns.len() > 1;
            for (n, ast) in notes.iter().zip(ns) {
                for m in &ast.slurs {
                    let note = narrow.then_some(n.id);
                    slur_mark(l, key3, measure, pos, id, note, m, bar);
                }
            }
            (EventKind::Pitched { notes }, false)
        }
    };
    for m in &e.slurs {
        slur_mark(l, key3, measure, pos, id, None, m, bar);
    }
    Event {
        id,
        value: e.value,
        tuplet,
        kind,
        explicit,
    }
}
