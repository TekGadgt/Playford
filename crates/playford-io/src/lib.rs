//! Text format (PTF), MusicXML, MIDI and native file I/O. See [the design](https://github.com/TekGadgt/playford/blob/main/docs/DESIGN.md),
//! §5.

pub mod midi;
pub mod musicxml;
pub mod ptf;

/// The README's examples, compiled and run as doctests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
