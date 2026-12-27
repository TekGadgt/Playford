//! PTF, the Playford Text Format (`crates/playford-cli/docs/PTF.md`): a compact text form of the score
//! that models read and write, and, with every ID written, Playford's native file format.
//!
//! - [`parse`] turns text into an [`ast::Ast`] (syntax only).
//! - [`load`] parses and builds a [`Document`], checking bar lengths, ties and IDs.
//! - [`write()`] turns a score back into text; [`save`] writes a whole document losslessly.
//! - [`chunk`] checks some bars of some staves against a score and turns them into a
//!   transaction; [`preview_chunk`] opens that as a preview.

pub mod ast;
mod chunk;
mod harmony;
mod lex;
mod load;
mod parse;
mod structure;
mod write;

use std::fmt;

pub use chunk::{Chunk, chunk, preview_chunk};
pub use load::{load, load_ast};
pub use parse::{clef_name, parse};
pub use write::{IdMode, WriteOptions, save, write};

#[cfg(doc)]
use playford_core::Document;

/// A problem in a PTF document, with where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PtfError {
    /// 1-based line, if the problem has one place in the text.
    pub line: Option<usize>,
    /// 1-based column, counted in characters.
    pub column: Option<usize>,
    /// The bar number, for problems in the music.
    pub bar: Option<i64>,
    pub message: String,
    pub hint: Option<String>,
}

impl PtfError {
    pub(crate) fn at(line: usize, column: usize, message: impl Into<String>) -> Self {
        PtfError {
            line: Some(line),
            column: Some(column),
            bar: None,
            message: message.into(),
            hint: None,
        }
    }

    pub(crate) fn general(message: impl Into<String>) -> Self {
        PtfError {
            line: None,
            column: None,
            bar: None,
            message: message.into(),
            hint: None,
        }
    }

    pub(crate) fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(crate) fn bar(mut self, bar: i64) -> Self {
        self.bar = Some(bar);
        self
    }
}

impl fmt::Display for PtfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (Some(l), Some(c)) => write!(f, "line {l}, column {c}: ")?,
            (Some(l), None) => write!(f, "line {l}: ")?,
            _ => {}
        }
        if let Some(b) = self.bar {
            write!(f, "bar {b}: ")?;
        }
        write!(f, "{}", self.message)?;
        if let Some(h) = &self.hint {
            write!(f, " (hint: {h})")?;
        }
        Ok(())
    }
}

impl std::error::Error for PtfError {}

/// The longest bar PTF reads, and the longest harmony span length, in whole notes.
pub(crate) const MAX_BAR_LENGTH: i64 = 16;

/// The most errors reported for one document; past this, later lines are not checked.
pub(crate) const MAX_ERRORS: usize = 100;

/// The largest ID PTF reads (2^53, so IDs stay exact as JSON numbers).
pub(crate) const MAX_ID: u64 = 1 << 53;

/// Past this next ID, a loaded document's IDs are renumbered from 1. Below it, the
/// 2^52 IDs up to [`MAX_ID`] can never be used up, so a document that loads always
/// saves as one that loads again.
pub(crate) const MAX_LOADED_ID: u64 = 1 << 52;

/// The largest document PTF accepts, in bytes.
pub const MAX_DOCUMENT_BYTES: usize = 32 << 20;
