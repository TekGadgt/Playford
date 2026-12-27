//! Harmony lines (DESIGN §3.9, `crates/playford-cli/docs/PTF.md`): reading them into spans, and writing
//! spans back out.

use playford_core::{
    AnnotationId, Fraction, Harmony, HarmonySpan, KeyName, MeasureId, NoteValue, Score, TimePoint,
};

use super::PtfError;
use super::ast::{HarmonyItem, HarmonyLine, Span};
use super::write::IdMode;

/// A span read from harmony lines.
#[derive(Clone, Debug)]
pub(crate) struct ReadSpan {
    pub id: Option<u64>,
    pub start: TimePoint,
    pub end: TimePoint,
    pub harmony: Harmony,
    /// Notes named by their one-note events.
    pub note_events: Vec<u64>,
    pub span: Span,
    pub bar: i64,
}

/// Reads harmony lines into spans. `bar` gives a bar number's measure and length, or
/// `None` if there is no such bar. A `~` continues the span before it, which must end
/// just where the `~` starts: earlier in the line, or at the end of the harmony line
/// for the bars just before.
pub(crate) fn read(
    lines: &[HarmonyLine],
    bar: impl Fn(i64) -> Option<(MeasureId, Fraction)>,
) -> Result<Vec<ReadSpan>, Vec<PtfError>> {
    let mut errors = Vec::new();
    let mut out: Vec<ReadSpan> = Vec::new();
    let mut order: Vec<&HarmonyLine> = lines.iter().collect();
    order.sort_by_key(|l| l.first);
    let mut covered: Option<i64> = None;
    // The span a `~` would continue: it ends exactly where we are.
    let mut open: Option<usize> = None;
    for line in order {
        if covered.is_some_and(|last| line.first <= last) {
            errors.push(
                PtfError::at(
                    line.span.line,
                    line.span.col,
                    format!("bar {} is also covered by another harmony line", line.first),
                )
                .hint("each bar may appear in only one harmony line")
                .bar(line.first),
            );
            continue;
        }
        if covered != Some(line.first - 1) {
            open = None;
        }
        covered = Some(line.first + line.bars.len() as i64 - 1);
        let mut key: Option<KeyName> = None;
        for (k, cell) in line.bars.iter().enumerate() {
            let number = line.first + k as i64;
            let Some((measure, len)) = bar(number) else {
                errors.push(
                    PtfError::at(
                        cell.span.line,
                        cell.span.col,
                        format!("bar {number} does not exist"),
                    )
                    .hint("harmony lines may only name bars the score has")
                    .bar(number),
                );
                open = None;
                continue;
            };
            if cell.items.is_empty() {
                open = None;
                continue;
            }
            let mut at = Fraction::ZERO;
            let fail = |s: Span, m: String| PtfError::at(s.line, s.col, m).bar(number);
            for item in &cell.items {
                // Every length is on the grid and at most 16 whole notes, so `at` stays
                // small; past the bar, the cell is wrong and the rest is not read.
                if at > len {
                    break;
                }
                match item {
                    HarmonyItem::Key(k, _) => key = *k,
                    HarmonyItem::Rest(l, _) => {
                        at += *l;
                        open = None;
                    }
                    HarmonyItem::Chord(c) => {
                        let mut harmony = c.harmony.clone();
                        harmony.key = key;
                        out.push(ReadSpan {
                            id: c.id,
                            start: TimePoint {
                                measure,
                                offset: at,
                            },
                            end: TimePoint {
                                measure,
                                offset: (at + c.length).min(len),
                            },
                            harmony,
                            note_events: c.note_events.clone(),
                            span: c.span,
                            bar: number,
                        });
                        at += c.length;
                        open = Some(out.len() - 1);
                    }
                    HarmonyItem::Continue(l, s) => {
                        let Some(i) = open else {
                            errors.push(
                                fail(*s, "~ continues a span, but none ends here".into())
                                    .hint("~ goes on with the span just before it; start a span with its chord symbol"),
                            );
                            at += *l;
                            continue;
                        };
                        out[i].end = TimePoint {
                            measure,
                            offset: (at + *l).min(len),
                        };
                        at += *l;
                    }
                }
            }
            if at != len {
                errors.push(
                    PtfError::at(
                        cell.span.line,
                        cell.span.col,
                        format!("the harmony in this bar lasts {at}, but the bar is {len} long"),
                    )
                    .hint("a span that goes on past the bar line continues in the next bar with ~, such as ~:2")
                    .bar(number),
                );
                open = None;
            }
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// A span's length as PTF writes it: a note value if there is one, else a fraction
/// of a whole note with its denominator always written (`3/1`, not `3`, which would
/// read as a note value).
/// A length as written, in pieces: the first for the item itself, the rest for `~`
/// (or `r`) items after it.
fn length_text(len: Fraction) -> Vec<String> {
    pieces(len).into_iter().map(one_length).collect()
}

/// A rest of `len`: `r:…` items.
fn rests(len: Fraction) -> Vec<String> {
    length_text(len)
        .into_iter()
        .map(|l| format!("r:{l}"))
        .collect()
}

/// The longest length written as one item: its fraction always parses again.
const MAX_PIECE: i64 = 8;

/// A length cut into pieces of at most [`MAX_PIECE`] whole notes.
fn pieces(len: Fraction) -> Vec<Fraction> {
    let max = Fraction::from_int(MAX_PIECE);
    let mut out = Vec::new();
    let mut left = len;
    while left > max {
        out.push(max);
        left -= max;
    }
    out.push(left);
    out
}

fn one_length(len: Fraction) -> String {
    match NoteValue::from_length(len) {
        Some(v) => super::parse::value_text(v),
        None => format!("{}/{}", len.numer(), len.denom()),
    }
}

fn attrs(score: &Score, h: &Harmony, ids: IdMode) -> String {
    let mut a = Vec::new();
    if let Some(f) = h.function {
        a.push(format!("fn {}", f.name()));
    }
    if let Some(c) = h.cadence {
        a.push(format!("cad {}", c.name()));
    }
    if let Some(c) = h.confidence {
        a.push(format!("conf {c}"));
    }
    if let Some(r) = &h.rationale {
        a.push(format!("why {}", super::write::quote(r)));
    }
    if ids != IdMode::None && !h.notes.is_empty() {
        // Edit IDs leave out the IDs of single notes, so those are named by their event.
        let notes: Vec<String> = h
            .notes
            .iter()
            .map(|n| match score.note_event(*n) {
                Some(e)
                    if ids == IdMode::Edit
                        && score.event(e).is_some_and(|ev| ev.note_count() == 1) =>
                {
                    format!("e{}", e.raw())
                }
                _ => format!("n{}", n.raw()),
            })
            .collect();
        a.push(format!("notes {}", notes.join(" ")));
    }
    if a.is_empty() {
        String::new()
    } else {
        format!("{{{}}}", a.join(" "))
    }
}

/// The cells of a harmony line for bars `start..end`, or `None` if no span touches
/// them. A span that starts before `start` is written whole from there when
/// `start == first_written` (the reader cannot continue what it was not given),
/// and with `~` otherwise.
pub(crate) fn cells(
    score: &Score,
    start: usize,
    end: usize,
    first_written: usize,
    ids: IdMode,
) -> Option<Vec<String>> {
    let shapes = score.measure_shapes();
    let mut starts = Vec::with_capacity(shapes.len());
    let mut t = Fraction::ZERO;
    for (_, l) in &shapes {
        starts.push(t);
        t += *l;
    }
    // Bar indices by ID, once: looking each span's bar up in turn is linear in the
    // score, and this runs for every line of bars written.
    let index: std::collections::HashMap<_, usize> = (0..score.measure_count())
        .filter_map(|i| Some((score.measure_id_at(i)?, i)))
        .collect();
    let time = |p: TimePoint| index.get(&p.measure).map(|i| starts[*i] + p.offset);
    let (lo, hi) = (starts[start], starts[end - 1] + shapes[end - 1].1);
    let spans: Vec<(AnnotationId, &HarmonySpan, Fraction, Fraction)> = score
        .harmony_spans()
        .into_iter()
        .filter_map(|(id, h)| Some((id, h, time(h.start)?, time(h.end)?)))
        .filter(|(_, _, s, e)| *s < hi && *e > lo)
        .collect();
    if spans.is_empty() {
        return None;
    }
    let mut key: Option<KeyName> = None;
    let mut out = Vec::with_capacity(end - start);
    for i in start..end {
        let (b0, b1) = (starts[i], starts[i] + shapes[i].1);
        let mut items: Vec<String> = Vec::new();
        let mut at = b0;
        let mut any = false;
        for (id, h, s, e) in &spans {
            let (s0, e0) = ((*s).max(b0), (*e).min(b1));
            if s0 >= e0 {
                continue;
            }
            any = true;
            if s0 > at {
                items.extend(rests(s0 - at));
            }
            let mut lens = length_text(e0 - s0).into_iter();
            let len = lens.next().expect("at least one piece");
            let continues = *s < b0 && !(i == first_written);
            if continues {
                items.push(format!("~:{len}"));
            } else {
                if h.harmony.key != key {
                    items.push(match h.harmony.key {
                        Some(k) => format!("{{key {k}}}"),
                        None => "{key none}".into(),
                    });
                    key = h.harmony.key;
                }
                let mut item = h.harmony.symbol.clone();
                if let Some(r) = &h.harmony.roman {
                    item.push('=');
                    item.push_str(r);
                }
                item.push(':');
                item.push_str(&len);
                item.push_str(&attrs(score, &h.harmony, ids));
                if ids != IdMode::None {
                    item.push_str(&format!("@a{}", id.raw()));
                }
                items.push(item);
            }
            items.extend(lens.map(|l| format!("~:{l}")));
            at = e0;
        }
        if any && at < b1 {
            items.extend(rests(b1 - at));
        }
        out.push(items.join(" "));
    }
    Some(out)
}
