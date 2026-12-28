//! Music theory engine ([the design](https://github.com/TekGadgt/playford/blob/main/docs/DESIGN.md), §6). Deterministic, with no AI: it works out the facts
//! (what sounds when, which chords those notes can be, which keys fit, what breaks the
//! part-writing rules) so that models and people can do the interpreting.
//!
//! - [`slice`](mod@slice): the notes sounding across every staff, change by change, with IDs.
//! - [`chord`]: ranked chord readings of a slice, with symbols and Roman numerals.
//! - [`key`]: key estimates for a passage, and key regions bar by bar.
//! - [`check`]: voice-leading and range checks, each of which can be turned off.
//! - [`analysis`]: all of it for some bars, as JSON or text.
//! - [`voice`](mod@voice): the deterministic voicer, which realizes harmony spans as notes.

pub mod analysis;
pub mod check;
pub mod chord;
pub mod instrument;
pub mod key;
pub mod name;
pub mod slice;
pub mod spell;
pub mod symbol;
pub mod voice;

pub use analysis::{Analysis, Options, analyze};
pub use check::{Issue, Rule, Rules, Severity};
pub use chord::{Quality, Reading, identify};
pub use key::{Key, KeyEstimate, Region};
pub use name::{Distance, Interval, PitchName};
pub use slice::{Bars, Line, Slice, Sounding, slices};
pub use spell::spell;
pub use symbol::ChordSymbol;
pub use voice::{PartPattern, Pattern, Rest, Texture, VoiceOptions, Voiced, Weights, voice};

/// The README's examples, compiled and run as doctests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
