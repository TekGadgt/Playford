//! One score being worked on: its document, with undo, and where it is being read.

use playford_core::{Document, Transaction, diff};

use crate::look::Focus;
use crate::voice::{plan_voice, rules, voice_checks};
use crate::{Failure, bar_range, report};

/// A document and the reading position, as `playford shell` keeps them between
/// commands. Each method returns what the shell prints.
pub struct Session {
    doc: Document,
    focus: Focus,
}

impl Session {
    pub fn new(doc: Document) -> Session {
        Session {
            doc,
            focus: Focus::new(),
        }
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
}
