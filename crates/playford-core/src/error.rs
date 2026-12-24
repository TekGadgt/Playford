//! Structured command errors (DESIGN §4.3). Written to be read by people and acted
//! on by models: these go back to the model unchanged during AI repair loops.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::AnyId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// An ID, part name or bar number does not exist.
    NotFound,
    /// An argument is malformed or out of its allowed range.
    InvalidArgument,
    /// A reference could mean more than one thing (e.g. an event ID that is a chord
    /// where one note is needed).
    Ambiguous,
    /// A position falls inside an event rather than at its start.
    PositionInsideEvent,
    /// Notes are in the way and `overwrite` was not set.
    Occupied,
    /// The event would extend past the end of the bar.
    CrossesBarline,
    /// The event would extend past the end of the tuplet it is written in.
    CrossesTuplet,
    /// The operation is valid music but not supported yet.
    Unsupported,
    /// The name or object conflicts with an existing one.
    Conflict,
    /// The preview's base score has changed since it was made.
    StalePreview,
    NothingToUndo,
    NothingToRedo,
    /// A bug in Playford: a command left the score invalid. The score is unchanged.
    Internal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandError {
    pub code: ErrorCode,
    /// Plain-language explanation.
    pub message: String,
    /// IDs of the objects involved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub location: Vec<AnyId>,
    /// Musical position involved, e.g. "bar 12, beat 3", when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    /// A suggestion for what to do instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Index of the failing command within its transaction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_index: Option<usize>,
}

impl CommandError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        CommandError {
            code,
            message: message.into(),
            location: Vec::new(),
            position: None,
            hint: None,
            command_index: None,
        }
    }

    pub fn at(mut self, id: impl Into<AnyId>) -> Self {
        self.location.push(id.into());
        self
    }

    pub fn position(mut self, pos: impl Into<String>) -> Self {
        self.position = Some(pos.into());
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(crate) fn not_found(what: impl fmt::Display) -> Self {
        CommandError::new(ErrorCode::NotFound, format!("{what} does not exist"))
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        CommandError::new(ErrorCode::InvalidArgument, message)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)?;
        if let Some(p) = &self.position {
            write!(f, " ({p})")?;
        }
        if let Some(h) = &self.hint {
            write!(f, " Hint: {h}")?;
        }
        Ok(())
    }
}

impl std::error::Error for CommandError {}

macro_rules! into_any {
    ($($t:ident => $v:ident),*) => {$(
        impl From<crate::ids::$t> for AnyId {
            fn from(id: crate::ids::$t) -> AnyId { AnyId::$v(id) }
        }
    )*};
}
into_any!(PartId => Part, StaffId => Staff, MeasureId => Measure, EventId => Event, NoteId => Note, TupletId => Tuplet, SlurId => Slur, AnnotationId => Annotation);
