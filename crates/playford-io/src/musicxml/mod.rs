//! MusicXML (DESIGN §5, §10).
//!
//! Export writes MusicXML 4.0 `score-partwise`. It covers everything the model holds.
//! Two things are added that the model leaves to engraving, so other programs show
//! the score well: accidentals, worked out from the key and the bar, and simple
//! beaming by beat.
//!
//! Some things in the model have no MusicXML equivalent:
//! - The difference between explicit and filler rests: both are written as rests.
//! - Ties between differently spelled notes: written as ties, which some programs drop.
//! - IDs: not written. They do not survive a round trip through another program anyway.

mod export;

pub use export::{ExportError, export};
