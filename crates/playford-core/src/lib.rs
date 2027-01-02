//! Playford's core: the score model, stable IDs, commands, validation, transactions,
//! undo and previews. It has no UI and depends on no other Playford crate.
//!
//! The only way to change a score is to run [`Command`]s through a [`Document`]. See
//! [the design](https://github.com/TekGadgt/playford/blob/main/docs/DESIGN.md).

mod annotation;
mod build;
mod clef;
mod command;
mod describe;
mod describe_diff;
mod diff;
mod document;
mod edit;
mod error;
mod exec;
mod fraction;
mod ids;
pub mod instrument;
mod model;
mod navigate;
pub mod notation;
mod pitch;
mod rebar;
mod replace;
mod resolve;
mod slur;
mod sound;
mod time;
mod validate;
mod values;

pub use annotation::{
    Annotation, AnnotationKind, Cadence, HARMONY_GRID, HarmonicFunction, Harmony, HarmonySpan,
    KeyName, MAX_SYMBOL_LEN, TimePoint, is_symbol_char, numeral_words, on_harmony_grid,
    symbol_problem, symbol_words,
};
pub use build::ScoreBuilder;

/// An offset within a bar of `time` as a beat, as commands take it: "3", "2 1/2".
pub fn beat_text(time: TimeSignature, offset: Fraction) -> String {
    resolve::format_beat_in(time, offset)
}
/// The offset in a bar of `time` of a beat written as commands take it ("3", "2.5",
/// "2 1/2"), counting from 1, or `None` if it is not a beat. It is not checked against
/// the bar's length.
pub fn beat_offset(time: TimeSignature, beat: &str) -> Option<Fraction> {
    let beats = resolve::parse_beat(beat)?;
    (beats >= Fraction::ONE).then(|| (beats - Fraction::ONE) * time.beat_length())
}
pub use command::{
    BarItem, ClefChangeSpec, Command, CommandOutput, EventRef, EventSpec, HarmonySpanSpec,
    InsertPoint, MeasureRef, NoteRef, NoteSpec, PartRef, Position, SlurRegion, SlurSpec, StaffRef,
    TimeRef, TimeScope, Transaction, TupletRef, TupletSpec, command_schema, transaction_schema,
};
pub use describe::{
    BarPiece, DescribeOptions, EventDescription, MAX_LISTED_EVENTS, NoteDescription, PitchSpelling,
    Target, TupletDescription, Verbosity, accidentals_words, clef_words, describe,
    describe_bar_chunks, describe_bar_pieces, describe_event, key_words, pitch_words, tempo_words,
    time_words, tuplet_name,
};
pub use describe_diff::describe_diff;
pub use diff::{
    Change, ClefInfo, EventInfo, HarmonyInfo, MeasureInfo, NoteInfo, PartInfo, ScoreDiff,
    SlurEndInfo, SlurInfo, diff, diff_schema,
};
pub use document::{Applied, Document, Preview, PreviewId};
#[doc(hidden)]
pub use edit::unnormalized_voices;

/// The filler rests Playford puts in the gap `[from, to)` of a bar of `len` in `time`,
/// grouped by the meter (DESIGN §3.5), or `None` if no rests fill it. `phase` shifts
/// metric positions: a pickup bar is counted from the end of a full bar.
pub fn filler_rests(
    time: TimeSignature,
    len: Fraction,
    phase: Fraction,
    from: Fraction,
    to: Fraction,
) -> Option<Vec<NoteValue>> {
    edit::metric_rests(time, len, phase, from, to).ok()
}
pub use error::{CommandError, ErrorCode};
pub use fraction::{Fraction, ParseFractionError};
pub use ids::{
    AnnotationId, AnyId, EventId, IdAllocator, MeasureId, NoteId, PartId, SlurId, StaffId, TupletId,
};
pub use instrument::{Family, Instrument};
pub use model::{
    DEFAULT_KEY, DEFAULT_TIME, Event, EventKind, EventLoc, MAX_EVENTS, MAX_MEASURES, MAX_PARTS,
    MAX_STAFF_MEASURES, MAX_TEXT_LEN, MAX_VOICES, Measure, Metadata, Note, Part, Score, Slur,
    SlurEnd, Staff, StaffMeasure, Tuplet, is_bidi_control, is_invisible, text_problem,
};
pub use navigate::{Caret, Move, navigate};
pub use pitch::{ParsePitchError, SpelledPitch, Step};
pub use sound::{Sounding, Timeline};
pub use validate::{Violation, validate};
pub use values::{
    BaseValue, Clef, KeySignature, MAX_DOTS, MAX_PER_MINUTE, MeasureKind, Mode, NoteValue, Paper,
    Tempo, TimeSignature, Transposition, interval_words, plural,
};

/// The README's examples, compiled and run as doctests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
