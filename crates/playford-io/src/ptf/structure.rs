//! The structural side of applying a chunk (crates/playford-cli/docs/PTF.md, "How documents are used"):
//! bars and parts the score lacks, and time signatures, keys and bar kinds that differ
//! from the score, become ordinary commands that run before the chunk's music.
//!
//! Bar numbers in a chunk are the numbers after its bars are inserted. A bar is new
//! when its global cell says `new`, or when it is past the end of the score (those
//! must follow on from the last bar). A part is new when no part has its name (and it
//! gives no ID). A time signature or key a chunk sets lasts to the chunk's last bar:
//! the score's own resumes after it, restated there if needed, so a chunk never
//! changes music outside its bars. A cell that leaves the time or key out keeps the
//! score's. In bars whose length the chunk changes, its music lines are written as new
//! music: the old content of those voices is cleared first, so IDs given there are not
//! kept. Other staves' music in those bars is re-flowed, which must not need more bars.
//!
//! The commands are tried on a scratch copy of the score, and the music is checked
//! against the result. New bars and parts are referred to by number and name, since
//! their IDs are only known when the real transaction runs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use playford_core::{
    Command, CommandError, Document, EventId, MeasureKind, MeasureRef, PartId, PartRef, Score,
    StaffId, StaffRef, Transaction, TupletId,
};

use super::ast::*;
use super::{MAX_ERRORS, PtfError};

/// Where scratch IDs start: far above any real score's, so they never meet an ID a
/// chunk mentions.
const SCRATCH_IDS: u64 = 1 << 40;

pub(super) struct Plan {
    /// The score as the structural commands leave it.
    pub score: Score,
    pub commands: Vec<Command>,
    pub lines: Vec<usize>,
    /// Part aliases to parts of the planned score.
    pub parts: HashMap<String, PartId>,
    /// Events and tuplets the structural commands clear: IDs a chunk gives for them are
    /// not kept.
    pub cleared_events: HashSet<EventId>,
    pub cleared_tuplets: HashSet<TupletId>,
    /// Whether anything structural changes.
    pub changes: bool,
}

struct Planner {
    errors: Vec<PtfError>,
}

impl Planner {
    fn err(&mut self, e: PtfError) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(e);
        }
    }
}

/// Runs commands on a scratch document, turning a failure into an error at the line
/// the command came from.
fn try_on(doc: &mut Document, commands: &[Command], lines: &[usize]) -> Result<(), PtfError> {
    if commands.is_empty() {
        return Ok(());
    }
    doc.apply(&Transaction::new("plan", commands.to_vec()))
        .map(|_| ())
        .map_err(|e: CommandError| {
            let line = e.command_index.and_then(|i| lines.get(i)).copied();
            let mut message = e.message.clone();
            if let Some(p) = &e.position {
                message = format!("{message} ({p})");
            }
            PtfError {
                line,
                column: None,
                bar: None,
                message,
                hint: e.hint.clone(),
            }
        })
}

fn kind_of(k: KindDecl) -> MeasureKind {
    match k {
        KindDecl::Regular => MeasureKind::Regular,
        KindDecl::Pickup(length) => MeasureKind::Pickup { length },
        KindDecl::Irregular(length) => MeasureKind::Irregular { length },
        KindDecl::Free(length) => MeasureKind::Free { length },
    }
}

pub(super) fn plan(orig: &Score, ast: &Ast) -> Result<Plan, Vec<PtfError>> {
    let mut p = Planner { errors: Vec::new() };
    let mut commands: Vec<Command> = Vec::new();
    let mut lines: Vec<usize> = Vec::new();

    // Parts: by ID if given, else by name; a name the score lacks is a new part.
    let mut existing: HashMap<String, PartId> = HashMap::new();
    let mut new_names: HashMap<String, String> = HashMap::new();
    for (k, decl) in ast.parts.iter().enumerate() {
        let found = match decl.id {
            Some(id) => match orig.part(PartId(id)) {
                Some(part) => Some(part.id),
                None => {
                    p.err(
                        PtfError::at(
                            decl.span.line,
                            decl.span.col,
                            format!("the score has no part p{id}"),
                        )
                        .hint("the chunk may be out of date; leave the ID out to add a new part"),
                    );
                    continue;
                }
            },
            None => orig
                .parts()
                .find(|q| q.name.to_lowercase() == decl.name.to_lowercase())
                .map(|q| q.id),
        };
        if let Some(id) = found {
            existing.insert(decl.alias.clone(), id);
            continue;
        }
        if decl.clefs.iter().any(|(_, id)| id.is_some()) {
            p.err(
                PtfError::at(
                    decl.span.line,
                    decl.span.col,
                    format!(
                        "{:?} is a new part, so its staves have no IDs yet",
                        decl.name
                    ),
                )
                .hint("leave out the staff IDs, or name a part the score has"),
            );
            continue;
        }
        // It goes above the next part the chunk names that the score has.
        let before = ast.parts[k + 1..].iter().find_map(|d| {
            let id = match d.id {
                Some(id) => orig.part(PartId(id)).map(|q| q.id),
                None => orig
                    .parts()
                    .find(|q| q.name.to_lowercase() == d.name.to_lowercase())
                    .map(|q| q.id),
            }?;
            Some(PartRef::Id { id })
        });
        let transposition =
            (decl.transposition != Default::default()).then_some(decl.transposition);
        commands.push(Command::AddPart {
            name: decl.name.clone(),
            instrument: decl.instrument.clone(),
            staves: (!decl.clefs.is_empty()).then(|| decl.clefs.iter().map(|c| c.0).collect()),
            transposition,
            before,
        });
        lines.push(decl.span.line);
        new_names.insert(decl.alias.clone(), decl.name.clone());
    }

    // Bars: which numbers the chunk mentions, and which are new.
    let count = orig.measure_count();
    let mut cells: BTreeMap<i64, &Cell> = BTreeMap::new();
    for g in &ast.globals {
        for (k, cell) in g.cells.iter().enumerate() {
            let bar = g.first + k as i64;
            if cells.insert(bar, cell).is_some() {
                p.err(
                    PtfError::at(
                        cell.span.line,
                        cell.span.col,
                        format!("bar {bar} is in two global lines"),
                    )
                    .hint("each bar may appear in only one global line")
                    .bar(bar),
                );
            }
        }
    }
    // A chunk that builds the bars of a score with none may start with a pickup.
    let adds_pickup = match cells.get(&0).and_then(|c| c.kind) {
        Some(KindDecl::Pickup(length)) if count == 0 => Some(length),
        _ => None,
    };
    let first: i64 = if orig.has_pickup() || adds_pickup.is_some() {
        0
    } else {
        1
    };
    // The line that first mentions each bar, for errors and command lines.
    let mut mentioned: BTreeMap<i64, Span> = BTreeMap::new();
    for (bar, cell) in &cells {
        mentioned.entry(*bar).or_insert(cell.span);
    }
    for l in &ast.lines {
        for (k, b) in l.bars.iter().enumerate() {
            mentioned.entry(l.first + k as i64).or_insert(b.span);
        }
    }
    if let Some((&low, span)) = mentioned.first_key_value()
        && low < first
    {
        p.err(
            PtfError::at(
                span.line,
                span.col,
                if low == 0 {
                    "the score has no pickup, so there is no bar 0".to_string()
                } else {
                    format!("bar {low} does not exist")
                },
            )
            .hint("a chunk adds a pickup only to a score with no bars; use set_measure_kind on the first bar")
            .bar(low),
        );
    }
    let marked: BTreeSet<i64> = cells
        .iter()
        .filter(|(_, c)| c.new)
        .map(|(b, _)| *b)
        .collect();
    if orig.has_pickup() && marked.contains(&0) {
        let span = cells[&0].span;
        p.err(
            PtfError::at(
                span.line,
                span.col,
                "bars cannot be inserted before the pickup",
            )
            .bar(0),
        );
    }
    // Final bar numbers in order: an existing bar's index, or None for a new bar.
    let mut assign: Vec<Option<usize>> = Vec::new();
    let mut j = 0;
    while j < count {
        let n = first + assign.len() as i64;
        if marked.contains(&n) {
            assign.push(None);
        } else {
            assign.push(Some(j));
            j += 1;
        }
    }
    let last_existing = first + assign.len() as i64 - 1;
    let max = mentioned
        .last_key_value()
        .map_or(last_existing, |(b, _)| *b)
        .max(last_existing);
    // The chunk's last bar: its time and key last to here.
    let chunk_end = mentioned.last_key_value().map_or(max, |(b, _)| *b);
    let mut gap_reported = false;
    for n in last_existing + 1..=max {
        if !mentioned.contains_key(&n) && !gap_reported {
            gap_reported = true;
            let (later, span) = mentioned.range(n..).next().expect("max is mentioned");
            p.err(
                PtfError::at(
                    span.line,
                    span.col,
                    format!(
                        "bar {later} is past the end of the score, but bar {n} is not in the chunk"
                    ),
                )
                .hint(format!(
                    "bars added at the end must follow on from the score's last bar ({last_existing})"
                ))
                .bar(*later),
            );
        }
        assign.push(None);
    }
    let number_of = |pos: usize| first + pos as i64;
    let line_of = |n: i64| mentioned.get(&n).map_or(1, |s| s.line);

    // Measure IDs and pickups in the cells.
    for (&bar, cell) in &cells {
        let Some(slot) = usize::try_from(bar - first)
            .ok()
            .and_then(|i| assign.get(i))
        else {
            continue;
        };
        match (slot, cell.id) {
            (None, Some(_)) => p.err(
                PtfError::at(
                    cell.span.line,
                    cell.span.col,
                    format!("bar {bar} is new, so it has no ID yet"),
                )
                .hint("leave the measure ID out of a new bar")
                .bar(bar),
            ),
            (Some(i), Some(id)) => {
                let m = orig.measure_id_at(*i).expect("index");
                if m.raw() != id {
                    p.err(
                        PtfError::at(
                            cell.span.line,
                            cell.span.col,
                            format!("bar {bar} is m{}, not m{id}", m.raw()),
                        )
                        .hint("the chunk may be out of date; ask for the bars again")
                        .bar(bar),
                    );
                }
            }
            _ => {}
        }
        let is_pickup = matches!(cell.kind, Some(KindDecl::Pickup(_)));
        let was_pickup = orig.has_pickup() && *slot == Some(0);
        let adding = adds_pickup.is_some() && bar == 0;
        if is_pickup && !was_pickup && !adding {
            p.err(
                PtfError::at(
                    cell.span.line,
                    cell.span.col,
                    format!("a chunk cannot make bar {bar} a pickup"),
                )
                .hint("only the first bar can be a pickup; use set_measure_kind")
                .bar(bar),
            );
        }
        if was_pickup && cell.kind.is_some() && !is_pickup {
            p.err(
                PtfError::at(
                    cell.span.line,
                    cell.span.col,
                    "a chunk cannot turn the pickup into a full bar",
                )
                .hint("use set_measure_kind")
                .bar(bar),
            );
        }
    }
    if !p.errors.is_empty() {
        return Err(p.errors);
    }

    // New bars, run by run: before the existing bar that follows, or at the end.
    let mut k = 0;
    while k < assign.len() {
        if assign[k].is_some() {
            k += 1;
            continue;
        }
        let start = k;
        while k < assign.len() && assign[k].is_none() {
            k += 1;
        }
        let before = assign[k..].iter().flatten().next().map(|i| MeasureRef::Id {
            id: orig.measure_id_at(*i).expect("index"),
        });
        commands.push(Command::InsertMeasures {
            before,
            count: (k - start) as u32,
        });
        lines.push(line_of(number_of(start)));
    }
    if let Some(length) = adds_pickup {
        // Bar 1 of the bars just added (numbered from 1 until it is a pickup).
        commands.push(Command::SetMeasureKind {
            measure: MeasureRef::Number { number: 1 },
            kind: MeasureKind::Pickup { length },
        });
        lines.push(line_of(0));
    }

    let mut doc = Document::scratch(orig, SCRATCH_IDS);
    try_on(&mut doc, &commands, &lines).map_err(|e| vec![e])?;
    let base = doc.score().clone();
    let mref = |n: i64| -> MeasureRef {
        let pos = (n - first) as usize;
        match assign.get(pos).copied().flatten() {
            Some(i) => MeasureRef::Id {
                id: orig.measure_id_at(i).expect("index"),
            },
            None => MeasureRef::Number { number: n },
        }
    };

    // Time signatures, keys and bar kinds that differ, tried in bar order.
    let mut trial = Document::scratch(&base, SCRATCH_IDS * 2);
    let mut changes: Vec<(Command, usize)> = Vec::new();
    for (&bar, cell) in &cells {
        let mut wanted = Vec::new();
        let s = trial.score();
        let Some(i) = s.measure_index_for_number(bar) else {
            continue;
        };
        if let Some(t) = cell.time
            && t != s.time_signature_at(i)
        {
            wanted.push(Command::SetTimeSignature {
                measure: mref(bar),
                time: t,
            });
        }
        if let Some(key) = cell.key
            && !super::chunk::same_key(key, s.key_signature_at(i))
        {
            wanted.push(Command::SetKeySignature {
                measure: mref(bar),
                key,
            });
        }
        if let Some(kind) = cell.kind {
            let want = kind_of(kind);
            if s.measure(s.measure_id_at(i).expect("index"))
                .map(|m| m.kind)
                != Some(want)
            {
                wanted.push(Command::SetMeasureKind {
                    measure: mref(bar),
                    kind: want,
                });
            }
        }
        for c in wanted {
            try_on(&mut trial, std::slice::from_ref(&c), &[cell.span.line]).map_err(|e| vec![e])?;
            changes.push((c, cell.span.line));
        }
    }

    // Tempo marks: a chunk states every mark in the bars of its global lines, so a mark
    // the chunk leaves out is removed. Done after the meters, which may move marks.
    for (&bar, cell) in &cells {
        let s = trial.score();
        let Some(i) = s.measure_index_for_number(bar) else {
            continue;
        };
        let now = s
            .measure(s.measure_id_at(i).expect("index"))
            .and_then(|m| m.tempo.clone());
        if now != cell.tempo {
            let c = Command::SetTempo {
                measure: mref(bar),
                tempo: cell.tempo.clone(),
            };
            try_on(&mut trial, std::slice::from_ref(&c), &[cell.span.line]).map_err(|e| vec![e])?;
            changes.push((c, cell.span.line));
        }
    }

    // The score's own time and key resume after the chunk.
    let mut restores: Vec<(Command, usize)> = Vec::new();
    if let Some(after) = base.measure_index_for_number(chunk_end + 1) {
        let now = trial.score();
        let line = line_of(chunk_end);
        if now.time_signature_at(after) != base.time_signature_at(after) {
            restores.push((
                Command::SetTimeSignature {
                    measure: mref(chunk_end + 1),
                    time: base.time_signature_at(after),
                },
                line,
            ));
        }
        if now.key_signature_at(after) != base.key_signature_at(after) {
            restores.push((
                Command::SetKeySignature {
                    measure: mref(chunk_end + 1),
                    key: base.key_signature_at(after),
                },
                line,
            ));
        }
    }

    // Bars whose length changes: find them on a trial run with the restores first.
    let mut trial = Document::scratch(&base, SCRATCH_IDS * 2);
    let ordered: Vec<(Command, usize)> = restores.iter().chain(&changes).cloned().collect();
    let (cmds, ls): (Vec<Command>, Vec<usize>) = ordered.iter().cloned().unzip();
    try_on(&mut trial, &cmds, &ls).map_err(|e| vec![e])?;
    let shapes_before = base.measure_shapes();
    let shapes_after = trial.score().measure_shapes();
    let changed: BTreeSet<usize> = (0..base.measure_count())
        .filter(|&i| {
            let mid = base.measure_id_at(i).expect("index");
            trial
                .score()
                .measure_index(mid)
                .is_none_or(|j| shapes_after[j].1 != shapes_before[i].1)
        })
        .collect();

    // Clear the chunk's voices in those bars first, so their old music is not re-flowed.
    let mut aliases: HashMap<String, PartId> = HashMap::new();
    for decl in &ast.parts {
        let id = existing.get(&decl.alias).copied().or_else(|| {
            let name = new_names.get(&decl.alias)?;
            base.parts().find(|q| &q.name == name).map(|q| q.id)
        });
        if let Some(id) = id {
            aliases.insert(decl.alias.clone(), id);
        }
    }
    let mut clears: Vec<(Command, usize)> = Vec::new();
    let mut cleared_events = HashSet::new();
    let mut cleared_tuplets = HashSet::new();
    if !changed.is_empty() {
        let mut regions: BTreeMap<(StaffId, u8), (BTreeSet<usize>, usize)> = BTreeMap::new();
        for l in &ast.lines {
            let Some(staff) = aliases
                .get(&l.alias)
                .and_then(|id| base.part(*id))
                .and_then(|part| part.staves.get(l.staff - 1).copied())
            else {
                continue;
            };
            for k in 0..l.bars.len() {
                if let Some(i) = base.measure_index_for_number(l.first + k as i64)
                    && changed.contains(&i)
                {
                    regions
                        .entry((staff, l.voice))
                        .or_insert_with(|| (BTreeSet::new(), l.span.line))
                        .0
                        .insert(i);
                }
            }
        }
        for ((staff, voice), (bars, line)) in regions {
            for &i in &bars {
                let mid = base.measure_id_at(i).expect("index");
                for e in base.voice(staff, mid, voice).into_iter().flatten() {
                    cleared_events.insert(*e);
                    if let Some(t) = base.event(*e).and_then(|ev| ev.tuplet) {
                        cleared_tuplets.insert(t);
                    }
                }
            }
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for &i in &bars {
                match runs.last_mut() {
                    Some((_, end)) if *end == i => *end = i + 1,
                    _ => runs.push((i, i + 1)),
                }
            }
            let staff_ref = match orig.staff(staff) {
                Some(_) => StaffRef::Id { id: staff },
                None => {
                    let part = base
                        .part(base.staff(staff).expect("staff").part)
                        .expect("part");
                    StaffRef::InPart {
                        part: PartRef::Name {
                            name: part.name.clone(),
                        },
                        staff: part.staves.index_of(&staff).map(|n| n as u8 + 1),
                    }
                }
            };
            for (a, b) in runs {
                clears.push((
                    Command::ReplaceBars {
                        staff: staff_ref.clone(),
                        voice: Some(voice),
                        from: mref(base.measure_number(a)),
                        bars: (a..b)
                            .map(|_| if voice == 1 { Some(Vec::new()) } else { None })
                            .collect(),
                    },
                    line,
                ));
            }
        }
    }

    let rest: Vec<(Command, usize)> = clears.into_iter().chain(ordered).collect();
    let (more, more_lines): (Vec<Command>, Vec<usize>) = rest.into_iter().unzip();
    try_on(&mut doc, &more, &more_lines).map_err(|e| vec![e])?;
    if doc.score().measure_count() != base.measure_count() {
        let line = more_lines.last().copied();
        return Err(vec![PtfError {
            line,
            column: None,
            bar: None,
            message: "the new meter would re-flow music the chunk does not give (in other staves or voices) into more bars".into(),
            hint: Some("give every staff's music for those bars in the chunk, or change the time signature with set_time_signature first".into()),
        }]);
    }
    let changed_anything = !commands.is_empty() || !more.is_empty();
    commands.extend(more);
    lines.extend(more_lines);
    Ok(Plan {
        score: doc.score().clone(),
        commands,
        lines,
        parts: aliases,
        cleared_events,
        cleared_tuplets,
        changes: changed_anything,
    })
}
