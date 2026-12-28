//! One score being worked on: its document, with undo, and where it is being read.

use playford_core::{Document, EventId, Transaction, diff};
use playford_io::ptf::IdMode;

use crate::entry::Entry;
use crate::look::Focus;
use crate::voice::{plan_voice, rules, voice_checks};
use crate::{Failure, bar_range, report};

/// A document and the reading position, as `playford shell` keeps them between
/// commands. Each method returns what the shell prints.
pub struct Session {
    doc: Document,
    focus: Focus,
    pub(crate) ids: IdMode,
    pub(crate) entry: Entry,
    saved_version: u64,
}

impl Session {
    pub fn new(doc: Document) -> Session {
        Session {
            saved_version: doc.version(),
            doc,
            focus: Focus::new(),
            ids: IdMode::None,
            entry: Entry::default(),
        }
    }

    /// Whether the document has changed since it was opened or last marked saved.
    pub fn dirty(&self) -> bool {
        self.doc.version() != self.saved_version
    }

    /// Records that the document as it is now has been saved.
    pub fn mark_saved(&mut self) {
        self.saved_version = self.doc.version();
    }

    /// The event being read, found again after edits (see [`Focus`]).
    pub fn focus_event(&mut self) -> Option<EventId> {
        self.focus.event(self.doc.score())
    }

    /// Moves the reading position to an event, as `go` does, and says it.
    pub fn focus_on(&mut self, event: EventId) -> Option<String> {
        self.focus.land_on(self.doc.score(), event)
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    /// The document, for what the session does not wrap (previews, saving).
    pub fn doc_mut(&mut self) -> &mut Document {
        &mut self.doc
    }

    /// Applies a transaction and says what changed.
    pub fn apply(&mut self, tx: &Transaction) -> Result<String, Failure> {
        let before = self.doc.score().clone();
        self.doc
            .apply(tx)
            .map_err(|e| Failure(report::command_error(&e)))?;
        Ok(self.changes(&before))
    }

    /// What changed since `before`, a change to a line, or "no changes".
    pub fn changes(&self, before: &playford_core::Score) -> String {
        let d = diff(before, self.doc.score());
        report::diff_text(before, self.doc.score(), &d)
    }

    /// Steps back: "undo: LABEL", then what changed.
    pub fn undo(&mut self) -> Result<String, Failure> {
        self.history(true)
    }

    /// Steps forward again: "redo: LABEL", then what changed.
    pub fn redo(&mut self) -> Result<String, Failure> {
        self.history(false)
    }

    fn history(&mut self, back: bool) -> Result<String, Failure> {
        let before = self.doc.score().clone();
        let label = if back {
            self.doc.undo()
        } else {
            self.doc.redo()
        }
        .map_err(|e| Failure(report::command_error(&e)))?;
        let verb = if back { "undo" } else { "redo" };
        Ok(format!(
            "{verb}: {}\n{}",
            report::safe(&label),
            self.changes(&before)
        ))
    }

    /// A reading or moving command (`where`, `next`, `next bar`, `up`, `go 5`,
    /// `describe`, ...; see [`crate::look::NAV_HELP`]), or `None` if `verb` is not one.
    pub fn step(&mut self, verb: &str, arg: &str) -> Option<Result<String, Failure>> {
        self.focus.step(self.doc.score(), verb, arg)
    }

    /// Voices the harmony into `parts`, as `playford voice` does: what changed, then
    /// what the voicer could not do and what the checks found (which the CLI prints
    /// to standard error), a line each.
    pub fn voice(
        &mut self,
        parts: &[String],
        chorale: bool,
        bars: Option<&str>,
    ) -> Result<(String, Vec<String>), Failure> {
        let score = self.doc.score();
        let range = bars.map(|b| bar_range(score, b)).transpose()?;
        let plan = plan_voice(score, parts, chorale, range, rules(&[], &[])?, &[], &[])?;
        let changes = self.apply(&plan.transaction)?;
        let mut notes = plan.notes.clone();
        notes.extend(voice_checks(self.doc.score(), &plan));
        Ok((changes, notes))
    }

    /// The analysis, as `playford analyze` prints it (chords, not every slice).
    pub fn analyze(&self, bars: Option<&str>) -> Result<String, Failure> {
        let score = self.doc.score();
        let opts = playford_theory::Options {
            bars: bars.map(|b| bar_range(score, b)).transpose()?,
            rules: rules(&[], &[])?,
            ..Default::default()
        };
        Ok(report::safe_lines(
            &playford_theory::analyze(score, &opts).text(false),
        ))
    }

    /// A shell line for `voice` or `analyze`, or `None` for other verbs:
    /// `voice [chorale] [BARS] PART[, PART...]` and `analyze [BARS]`.
    pub fn work(&mut self, verb: &str, arg: &str) -> Option<Result<String, Failure>> {
        match verb {
            "voice" => Some(self.voice_line(arg)),
            // The analysis ends in a newline; the shell adds its own.
            "analyze" => Some(
                match arg.split_whitespace().collect::<Vec<_>>()[..] {
                    [] => self.analyze(None),
                    [bars] => self.analyze(Some(bars)),
                    _ => Err(Failure(
                        "analyze takes bars or nothing, e.g. `analyze 5-8`".into(),
                    )),
                }
                .map(|t| t.trim_end_matches('\n').to_string()),
            ),
            _ => None,
        }
    }

    fn voice_line(&mut self, arg: &str) -> Result<String, Failure> {
        let mut rest = arg.trim();
        let mut chorale = false;
        let mut bars = None;
        loop {
            let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
            if word == "chorale" {
                chorale = true;
            } else if word.starts_with(|c: char| c.is_ascii_digit()) {
                bars = Some(word);
            } else {
                break;
            }
            rest = after.trim_start();
        }
        let parts: Vec<String> = rest
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(String::from)
            .collect();
        if parts.is_empty() {
            return Err(Failure(
                "voice takes the parts to voice into, e.g. `voice Piano` or `voice 1-4 Violin, Cello`"
                    .into(),
            ));
        }
        let (changes, notes) = self.voice(&parts, chorale, bars)?;
        Ok(std::iter::once(changes)
            .chain(notes)
            .collect::<Vec<_>>()
            .join("\n"))
    }
}
