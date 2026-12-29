//! Engraving for Playford: a score laid out as SMuFL glyphs, lines, beams, curves
//! and text, in staff spaces, each tagged with the part of the score it draws.
//!
//! ```
//! use playford_render::{Font, layout, svg};
//!
//! let doc = playford_io::ptf::load(
//!     "ptf 1\npart fl \"Flute\" clefs treble\n\
//!      global 1: | time 4/4 key G major |\n\
//!      fl 1: | G4:8 A4:8 B4:4 D5:2 |\n",
//! )
//! .unwrap();
//! let font = Font::bravura();
//! let display = layout(doc.score(), &font);
//! let picture = svg(&display, &font, playford_render::DEFAULT_SCALE);
//! assert!(picture.starts_with("<svg"));
//! ```
//!
//! The layout is the plain one of M4 phase C in [the design]: the whole score as one
//! continuous strip with simple, proportional spacing and straight beams. It improves
//! one feature at a time behind the same [`Display`].
//!
//! This crate reads no files: a font comes in as bytes ([`Font::new`]), or is the
//! bundled Bravura ([`Font::bravura`], the default `bravura` feature). The one
//! exception is the `system-fonts` feature, off by default, with which
//! [`TextFont::for_display`] looks through the computer's fonts for text the PDF
//! writer's Times cannot show.
//!
//! [the design]: https://github.com/TekGadgt/playford/blob/main/docs/DESIGN.md

mod display;
mod font;
pub mod glyphs;
mod layout;
mod pdf;
mod svg;
mod text;

pub use display::{Anchor, Bar, Display, Item, Owner, Rect, Shape, System};
pub use font::{Cmd, Defaults, Font, FontError, Glyph};
pub use layout::{PAGE_GAP, PageSize, SPACE_MM, View, layout, layout_pages, layout_view};
pub use pdf::pdf;
pub use svg::{DEFAULT_SCALE, svg};
pub use text::{Piece, SetText, TextFont, TextGlyph, set_text};

/// The README's examples, compiled and run as doctests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
