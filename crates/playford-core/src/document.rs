//! Documents: transactions, undo and redo, and previews (DESIGN §4.4).
//!
//! A transaction runs on a cheap copy of the score. If every command succeeds and the
//! validator finds nothing wrong, the copy replaces the score and the old score goes on
//! the undo stack. Otherwise the copy is discarded and the score is untouched.
//!
//! A preview runs a transaction on a fork without changing the document. Several
//! previews can be open at once (for example, alternatives offered by an AI feature).
//! Accepting one makes it a single undo step and discards the others. A preview made
//! before the document last changed is stale and cannot be accepted.

use std::collections::BTreeMap;

use crate::command::{CommandOutput, Transaction};
use crate::error::{CommandError, ErrorCode};
use crate::exec::execute;
use crate::ids::IdAllocator;
use crate::model::Score;
use crate::validate::validate;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PreviewId(pub u64);

#[derive(Clone, Debug)]
struct Step {
    label: String,
    score: Score,
}

/// The result of a transaction that ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub label: String,
    /// One output per command, in order.
    pub outputs: Vec<CommandOutput>,
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub id: PreviewId,
    pub label: String,
    /// The document version the preview was made from.
    pub base_version: u64,
    /// The score as it would be if the preview were accepted.
    pub score: Score,
    pub outputs: Vec<CommandOutput>,
}

#[derive(Clone, Debug)]
pub struct Document {
    score: Score,
    ids: IdAllocator,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Increases on every change to `score`.
    version: u64,
    previews: BTreeMap<PreviewId, Preview>,
    next_preview: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    /// An empty document: no parts, no measures.
    pub fn new() -> Self {
        Document {
            score: Score::new(),
            ids: IdAllocator::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            version: 0,
            previews: BTreeMap::new(),
            next_preview: 1,
        }
    }

    /// A document holding a loaded score, with no history. `ids` must issue only IDs
    /// larger than any in `score`.
    pub(crate) fn from_score(score: Score, ids: IdAllocator) -> Self {
        debug_assert!(score.max_id() < ids.peek());
        Document {
            score,
            ids,
            ..Self::new()
        }
    }

    /// A document over a copy of `score`, with no history, issuing IDs from
    /// `next_id` or just past the score's largest ID, whichever is larger. For trying
    /// out changes, such as a chunk's structural commands before its music is checked.
    pub fn scratch(score: &Score, next_id: u64) -> Self {
        let next = next_id.max(score.max_id() + 1);
        Self::from_score(score.clone(), IdAllocator::starting_at(next))
    }

    pub fn score(&self) -> &Score {
        &self.score
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// The next ID the document will issue (saved with the document).
    pub fn next_id(&self) -> u64 {
        self.ids.peek()
    }

    /// Runs a transaction on a copy of `score`. Shared by `apply` and `preview`.
    fn run(
        &mut self,
        base: &Score,
        tx: &Transaction,
    ) -> Result<(Score, Vec<CommandOutput>), CommandError> {
        if let Some(problem) = crate::model::text_problem("transaction label", &tx.label) {
            return Err(CommandError::invalid(problem));
        }
        let mut work = base.clone();
        let mut outputs = Vec::with_capacity(tx.commands.len());
        for (i, cmd) in tx.commands.iter().enumerate() {
            match execute(&mut work, &mut self.ids, cmd) {
                Ok(out) => outputs.push(out),
                Err(mut e) => {
                    e.command_index = Some(i);
                    return Err(e);
                }
            }
        }
        // Once per transaction, not per command: a transaction may clear clef changes
        // and set them again (as a PTF chunk does), and settling in between would drop
        // later changes that only looked redundant for a moment.
        crate::clef::settle(&mut work);
        crate::slur::settle(&mut work, base);
        crate::annotation::settle(&mut work);
        if work.event_count() > crate::model::MAX_EVENTS {
            let mut e = crate::edit::too_many_events();
            e.command_index = tx.commands.len().checked_sub(1);
            return Err(e);
        }
        let mut problems = validate(&work);
        if work.max_id() >= self.ids.peek() {
            problems.push(crate::validate::Violation {
                message: "an ID was used that the allocator did not issue".into(),
                location: Vec::new(),
            });
        }
        if let Some(first) = problems.first() {
            let mut e = CommandError::new(
                ErrorCode::Internal,
                format!(
                    "the transaction would leave the score invalid ({} problem(s)); first: {}",
                    problems.len(),
                    first.message
                ),
            )
            .hint("this is a bug in Playford; the score was not changed");
            e.location = first.location.clone();
            return Err(e);
        }
        Ok((work, outputs))
    }

    fn commit(&mut self, label: String, score: Score) {
        let old = std::mem::replace(&mut self.score, score);
        self.undo.push(Step { label, score: old });
        self.redo.clear();
        self.version += 1;
    }

    /// Runs a transaction. On success it becomes one undo step; on failure the score is
    /// unchanged and the error names the failing command.
    pub fn apply(&mut self, tx: &Transaction) -> Result<Applied, CommandError> {
        let base = self.score.clone();
        let (score, outputs) = self.run(&base, tx)?;
        let label = tx.display_label();
        self.commit(label.clone(), score);
        Ok(Applied { label, outputs })
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Label of the step `undo` would reverse.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }

    /// Label of the step `redo` would repeat.
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    /// Labels of the steps `undo` can reverse, oldest first.
    pub fn undo_labels(&self) -> impl Iterator<Item = &str> {
        self.undo.iter().map(|s| s.label.as_str())
    }

    /// Labels of the steps `redo` can repeat, the next one first.
    pub fn redo_labels(&self) -> impl Iterator<Item = &str> {
        self.redo.iter().rev().map(|s| s.label.as_str())
    }

    /// Reverses the last step and returns its label.
    pub fn undo(&mut self) -> Result<String, CommandError> {
        let step = self.undo.pop().ok_or_else(|| {
            CommandError::new(ErrorCode::NothingToUndo, "there is nothing to undo")
        })?;
        let current = std::mem::replace(&mut self.score, step.score);
        self.redo.push(Step {
            label: step.label.clone(),
            score: current,
        });
        self.version += 1;
        Ok(step.label)
    }

    /// Repeats the last undone step and returns its label.
    pub fn redo(&mut self) -> Result<String, CommandError> {
        let step = self.redo.pop().ok_or_else(|| {
            CommandError::new(ErrorCode::NothingToRedo, "there is nothing to redo")
        })?;
        let current = std::mem::replace(&mut self.score, step.score);
        self.undo.push(Step {
            label: step.label.clone(),
            score: current,
        });
        self.version += 1;
        Ok(step.label)
    }

    /// Runs a transaction on a fork without changing the document.
    pub fn preview(&mut self, tx: &Transaction) -> Result<PreviewId, CommandError> {
        let base = self.score.clone();
        let (score, outputs) = self.run(&base, tx)?;
        let id = PreviewId(self.next_preview);
        self.next_preview += 1;
        self.previews.insert(
            id,
            Preview {
                id,
                label: tx.display_label(),
                base_version: self.version,
                score,
                outputs,
            },
        );
        Ok(id)
    }

    pub fn previews(&self) -> impl Iterator<Item = &Preview> {
        self.previews.values()
    }

    pub fn get_preview(&self, id: PreviewId) -> Option<&Preview> {
        self.previews.get(&id)
    }

    /// What accepting a preview would change, compared with the current score.
    pub fn diff_preview(&self, id: PreviewId) -> Option<crate::diff::ScoreDiff> {
        self.previews
            .get(&id)
            .map(|p| crate::diff::diff(&self.score, &p.score))
    }

    /// Whether a preview can still be accepted.
    pub fn is_current(&self, id: PreviewId) -> bool {
        self.previews
            .get(&id)
            .is_some_and(|p| p.base_version == self.version)
    }

    /// Makes a preview the score, as one undo step, and discards all other previews.
    pub fn accept_preview(&mut self, id: PreviewId) -> Result<Applied, CommandError> {
        let p = self.previews.get(&id).ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!("preview {} does not exist", id.0),
            )
        })?;
        if p.base_version != self.version {
            return Err(CommandError::new(
                ErrorCode::StalePreview,
                "the score has changed since this preview was made",
            )
            .hint("make the preview again from the current score"));
        }
        let p = self.previews.remove(&id).expect("checked above");
        self.previews.clear();
        self.commit(p.label.clone(), p.score);
        Ok(Applied {
            label: p.label,
            outputs: p.outputs,
        })
    }

    /// Discards a preview.
    pub fn reject_preview(&mut self, id: PreviewId) -> Result<(), CommandError> {
        self.previews.remove(&id).map(|_| ()).ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!("preview {} does not exist", id.0),
            )
        })
    }
}
