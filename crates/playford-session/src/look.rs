//! Reading a score in words: `playford describe`, and moving through a score in
//! `playford shell` (DESIGN §8).

use std::ops::Range;

use playford_core::{
    Caret, DescribeOptions, EventDescription, EventId, Move, NoteId, PartId, Score, StaffId,
    Target, Verbosity, describe, describe_bar_chunks, describe_bar_pieces, describe_event,
    navigate,
};

use crate::Failure;
use crate::report;

/// What `playford describe` is asked to describe.
pub struct Ask {
    pub bars: Option<Range<usize>>,
    pub parts: Option<Vec<PartId>>,
    pub event: Option<String>,
    pub note: Option<String>,
    pub json: bool,
}

pub fn describe_cmd(score: &Score, ask: Ask, opts: DescribeOptions) -> Result<String, Failure> {
    let fail = |e: playford_core::CommandError| Failure(report::command_error(&e));
    if let Some(text) = &ask.event {
        let id = EventId(parse_id(text, 'e')?);
        let d = describe_event(score, id, opts)
            .ok_or_else(|| Failure(format!("event {text} does not exist")))?;
        return Ok(if ask.json {
            serde_json::to_string_pretty(&d).expect("description serializes")
        } else {
            d.text(opts.verbosity, None)
        });
    }
    let target = if let Some(text) = &ask.note {
        Target::Note {
            note: NoteId(parse_id(text, 'n')?),
        }
    } else if let Some(bars) = &ask.bars {
        Target::Bars {
            staves: staves_of(score, ask.parts.as_deref()),
            first: score.measure_id_at(bars.start).expect("checked range"),
            last: score.measure_id_at(bars.end - 1).expect("checked range"),
        }
    } else if ask.parts.is_some() {
        Target::Bars {
            staves: staves_of(score, ask.parts.as_deref()),
            first: score
                .measure_id_at(0)
                .ok_or_else(|| Failure("the score has no bars".into()))?,
            last: score
                .measure_id_at(score.measure_count() - 1)
                .expect("has bars"),
        }
    } else if opts.verbosity == Verbosity::Full && score.measure_count() > 0 {
        // The whole score in full: what it is, then every bar.
        let head = describe(score, &Target::Score, opts).map_err(fail)?;
        let all = Target::Bars {
            staves: Vec::new(),
            first: score.measure_id_at(0).expect("has bars"),
            last: score
                .measure_id_at(score.measure_count() - 1)
                .expect("has bars"),
        };
        return bar_text(score, head.into(), &all, opts, ask.json);
    } else {
        Target::Score
    };
    if matches!(target, Target::Bars { .. }) {
        return bar_text(score, None, &target, opts, ask.json);
    }
    let text = describe(score, &target, opts).map_err(fail)?;
    Ok(if ask.json {
        serde_json::to_string_pretty(&serde_json::json!({ "text": text })).expect("text serializes")
    } else {
        text
    })
}

/// Bars described a bar to a line (in full), so a screen reader can go line by line;
/// as JSON, the text and each bar's piece with its number, start and time.
fn bar_text(
    score: &Score,
    head: Option<String>,
    target: &Target,
    opts: DescribeOptions,
    json: bool,
) -> Result<String, Failure> {
    let Target::Bars {
        staves,
        first,
        last,
    } = target
    else {
        unreachable!("only bars are described in pieces")
    };
    let bars = describe_bar_chunks(score, staves, *first, *last, opts)
        .map_err(|e| Failure(report::command_error(&e)))?;
    let lines: Vec<&str> = head.iter().chain(&bars).map(String::as_str).collect();
    Ok(if json {
        // Each bar on its own, tagged with where it falls, so a reader can follow playback.
        let pieces = describe_bar_pieces(score, staves, *first, *last, opts)
            .map_err(|e| Failure(report::command_error(&e)))?;
        let text = lines.join(" ");
        serde_json::to_string_pretty(&serde_json::json!({ "text": text, "bars": pieces }))
            .expect("text serializes")
    } else {
        lines.join("\n")
    })
}

fn staves_of(score: &Score, parts: Option<&[PartId]>) -> Vec<StaffId> {
    match parts {
        None => Vec::new(),
        Some(parts) => score
            .parts()
            .filter(|p| parts.contains(&p.id))
            .flat_map(|p| p.staves.iter().copied())
            .collect(),
    }
}

/// An ID as `show --ids` prints it ("@e12", "e12") or as a bare number.
pub fn parse_id(text: &str, prefix: char) -> Result<u64, Failure> {
    let t = text.trim();
    let t = t.strip_prefix('@').unwrap_or(t);
    let t = t.strip_prefix(prefix).unwrap_or(t);
    t.parse().map_err(|_| {
        Failure(format!(
            "{text:?} is not an ID; write it as `show --ids full` prints it, such as {prefix}12"
        ))
    })
}

/// Where the shell is reading: an event, and the caret at its start, which finds a
/// place again after an edit removes the event.
pub struct Focus {
    event: Option<EventId>,
    caret: Option<Caret>,
    last: Option<EventDescription>,
}

pub const NAV_HELP: &str = "\
Reading and moving (each move says where it lands):
  where                say everything about the current event
  next, prev           the next or previous event in this voice
  next bar, prev bar   the first event of the next or previous bar
  start, end           the first or last event of this bar
  first, last          the first or last event of the score in this voice
  up, down             the same moment on the staff above or below
  next part, prev part the same moment in the part below or above
  next voice, prev voice  the same moment in another voice of this staff
  go BAR [BEAT]        bar BAR (at BEAT) on this staff, e.g. `go 12`, `go 12 2 1/2`
  go ID                an event or note by ID, e.g. `go e40`
  describe [full] [concert] [score|BARS] [PART]
                       this bar (or BARS, or the score) in words, e.g. `describe 5-8`";

impl Default for Focus {
    fn default() -> Self {
        Focus::new()
    }
}

impl Focus {
    pub fn new() -> Focus {
        Focus {
            event: None,
            caret: None,
            last: None,
        }
    }

    /// The current event, found again after edits: the same event if it still
    /// exists, otherwise whatever sounds at the caret, otherwise the start.
    fn current(&mut self, score: &Score) -> Option<EventId> {
        if let Some(e) = self.event
            && score.event(e).is_some()
        {
            return Some(e);
        }
        let found = self
            .caret
            .filter(|c| c.is_valid(score))
            .and_then(|c| {
                c.event(score)
                    .or_else(|| Caret { voice: 1, ..c }.event(score))
            })
            .map(|(e, _)| e)
            .or_else(|| first_event(score));
        self.last = None;
        self.set(score, found);
        found
    }

    /// The current event (see [`Focus::step`]), found again after edits.
    pub fn event(&mut self, score: &Score) -> Option<EventId> {
        self.current(score)
    }

    /// Moves to an event and says it briefly, or `None` if it does not exist.
    pub fn land_on(&mut self, score: &Score, to: EventId) -> Option<String> {
        score.event(to)?;
        Some(self.land(score, to, Verbosity::Brief))
    }

    fn set(&mut self, score: &Score, e: Option<EventId>) {
        self.event = e;
        self.caret = e.and_then(|e| Caret::at_event(score, e));
    }

    /// Runs a reading or moving command, if `verb` is one. Returns `None` for other
    /// verbs.
    pub fn step(
        &mut self,
        score: &Score,
        verb: &str,
        arg: &str,
    ) -> Option<Result<String, Failure>> {
        let m = match (verb, arg) {
            ("next", "") => Move::Next,
            ("prev", "") => Move::Previous,
            ("next", "bar") => Move::NextBar,
            ("prev", "bar") => Move::PreviousBar,
            ("next", "part") => Move::PartDown,
            ("prev", "part") => Move::PartUp,
            ("next", "voice") => Move::NextVoice,
            ("prev", "voice") => Move::PreviousVoice,
            ("start", "") => Move::BarStart,
            ("end", "") => Move::BarEnd,
            ("first", "") => Move::ScoreStart,
            ("last", "") => Move::ScoreEnd,
            ("up", "") => Move::StaffUp,
            ("down", "") => Move::StaffDown,
            ("where", "") => return Some(self.where_(score)),
            ("go", _) => return Some(self.go(score, arg)),
            ("describe", _) => return Some(self.describe(score, arg)),
            ("next" | "prev", _) => {
                return Some(Err(Failure(format!(
                    "{verb} takes nothing, bar, part or voice, not {arg:?}"
                ))));
            }
            _ => return None,
        };
        Some(self.move_by(score, m))
    }

    fn move_by(&mut self, score: &Score, m: Move) -> Result<String, Failure> {
        let at = self
            .current(score)
            .ok_or_else(|| Failure("the score has no music to move through".into()))?;
        let Some(to) = navigate(score, at, m) else {
            let edge = match m {
                Move::Next | Move::NextBar => "no more music after this in this voice",
                Move::Previous | Move::PreviousBar => "no music before this in this voice",
                Move::StaffDown => "this is the bottom staff",
                Move::StaffUp => "this is the top staff",
                Move::PartDown => "this is the last part",
                Move::PartUp => "this is the first part",
                Move::NextVoice => "no later voice in this bar",
                Move::PreviousVoice => "no earlier voice in this bar",
                _ => "nowhere to go",
            };
            return Ok(edge.to_string());
        };
        if to == at && self.last.is_some() {
            return Ok("already there".into());
        }
        Ok(self.land(score, to, Verbosity::Brief))
    }

    /// Moves to an event and says it, relative to the last one said.
    fn land(&mut self, score: &Score, to: EventId, verbosity: Verbosity) -> String {
        self.set(score, Some(to));
        let d = describe_event(score, to, DescribeOptions::default()).expect("event exists");
        let text = d.text(verbosity, self.last.as_ref());
        self.last = Some(d);
        report::safe(&text)
    }

    fn where_(&mut self, score: &Score) -> Result<String, Failure> {
        let at = self
            .current(score)
            .ok_or_else(|| Failure("the score has no music".into()))?;
        let d = describe_event(score, at, DescribeOptions::default()).expect("event exists");
        let text = d.text(Verbosity::Full, None);
        self.last = Some(d);
        Ok(report::safe(&text))
    }

    fn go(&mut self, score: &Score, arg: &str) -> Result<String, Failure> {
        let mut words = arg.split_whitespace();
        let first = words.next().ok_or_else(|| {
            Failure("go takes a bar number or an ID, e.g. `go 12` or `go e40`".into())
        })?;
        if first.starts_with(['e', 'n', '@']) {
            let to = if first.trim_start_matches('@').starts_with('n') {
                let n = NoteId(parse_id(first, 'n')?);
                score
                    .note_event(n)
                    .ok_or_else(|| Failure(format!("note {first} does not exist")))?
            } else {
                let e = EventId(parse_id(first, 'e')?);
                score
                    .event(e)
                    .ok_or_else(|| Failure(format!("event {first} does not exist")))?
                    .id
            };
            return Ok(self.land(score, to, Verbosity::Brief));
        }
        let bar: i64 = first
            .parse()
            .map_err(|_| Failure(format!("{first:?} is not a bar number or an ID")))?;
        let index = score
            .measure_index_for_number(bar)
            .ok_or_else(|| Failure(format!("bar {bar} does not exist")))?;
        let (staff, voice) = match self.current(score).and_then(|e| score.event_loc(e)) {
            Some(loc) => (loc.staff, loc.voice),
            None => (
                score
                    .staves()
                    .next()
                    .ok_or_else(|| Failure("the score has no staves".into()))?
                    .id,
                1,
            ),
        };
        let mut caret = Caret::at_bar(score, staff, voice, index).expect("bar and staff exist");
        let beat = words.collect::<Vec<_>>().join(" ");
        if !beat.is_empty() {
            let time = score.time_signature_at(index);
            let offset = playford_core::beat_offset(time, &beat)
                .filter(|o| *o < score.measure_length(index))
                .ok_or_else(|| Failure(format!("beat {beat:?} is not in bar {bar}")))?;
            caret.offset = offset;
        }
        let to = caret
            .event(score)
            .or_else(|| Caret { voice: 1, ..caret }.event(score))
            .map(|(e, _)| e)
            .expect("voice 1 fills every bar");
        Ok(self.land(score, to, Verbosity::Brief))
    }

    fn describe(&mut self, score: &Score, arg: &str) -> Result<String, Failure> {
        let mut opts = DescribeOptions::default();
        let mut rest = Vec::new();
        for w in arg.split_whitespace() {
            match w {
                "full" => opts.verbosity = Verbosity::Full,
                "concert" => opts.pitch = playford_core::PitchSpelling::Concert,
                _ => rest.push(w),
            }
        }
        let fail = |e: playford_core::CommandError| Failure(report::command_error(&e));
        if rest.first() == Some(&"score") {
            return describe(score, &Target::Score, opts)
                .map(|t| report::safe(&t))
                .map_err(fail);
        }
        let bars = match rest.first() {
            Some(w) if w.starts_with(|c: char| c.is_ascii_digit()) => {
                let r = crate::bar_range(score, w)?;
                rest.remove(0);
                r
            }
            _ => {
                let at = self
                    .current(score)
                    .ok_or_else(|| Failure("the score has no bars".into()))?;
                let loc = score.event_loc(at).expect("event exists");
                let i = score.measure_index(loc.measure).expect("measure exists");
                i..i + 1
            }
        };
        let name = rest.join(" ");
        let parts = if name.is_empty() {
            None
        } else {
            crate::part_ids(score, &[name])?
        };
        let target = Target::Bars {
            staves: staves_of(score, parts.as_deref()),
            first: score.measure_id_at(bars.start).expect("checked range"),
            last: score.measure_id_at(bars.end - 1).expect("checked range"),
        };
        describe(score, &target, opts)
            .map(|t| report::safe(&t))
            .map_err(fail)
    }
}

fn first_event(score: &Score) -> Option<EventId> {
    let staff = score.staves().next()?.id;
    let m = score.measure_id_at(0)?;
    score.voice(staff, m, 1)?.front().copied()
}
