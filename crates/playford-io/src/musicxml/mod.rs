//! MusicXML (DESIGN §5, §10).
//!
//! Export writes MusicXML 4.0 `score-partwise`. It covers everything the model holds.
//! A part whose instrument the table knows also gets that instrument's standard sound
//! (`strings.violin`) and a `midi-instrument` with its General MIDI program and the
//! channel the MIDI export gives it, so other programs recognize and play it.
//! Two things are added that the model leaves to engraving, so other programs show
//! the score well: accidentals, worked out from the key and the bar, and simple
//! beaming by beat.
//!
//! Some things in the model have no MusicXML equivalent:
//! - The difference between explicit and filler rests: both are written as rests.
//! - Ties between differently spelled notes: written as ties, which some programs drop.
//! - IDs: not written. They do not survive a round trip through another program anyway.
//! - A time signature set on a free bar: MusicXML marks a bar either free
//!   (`senza-misura`) or metered, so the meter is written on the next metered bar.
//!   For the same reason the meter is always restated after free bars, so a
//!   restatement there cannot be told from none.
//! - Which end of a slur on a chord is narrowed to the chord's first note, and which
//!   covers the whole chord: both are written on the first note.
//! - Of a harmony span, only its chord symbol, as a `<harmony>` above the top part
//!   (at written pitch if that part transposes), with an N.C. where a span ends and no
//!   other starts. Roman numerals, keys, functions, cadences, confidences, reasons and
//!   notes are not written, nor spans whose symbols `playford-theory` cannot read.
//!
//! Import reads `score-partwise` (any version; `.mxl` and timewise files are refused
//! for now). A score exported by Playford comes back unchanged, apart from the list
//! above. Other files are read as follows:
//! - **Kept:** parts and their names (made unique), instruments (an instrument name the
//!   table does not know is replaced by the table's instrument for its standard sound,
//!   when it has one), staves, clefs and
//!   clef changes, transposition (notes and keys come in at concert pitch), time
//!   and key signatures, pickups (bars marked `implicit`), irregular and free bars,
//!   notes, chords, rests, voices, tuplets, ties and slurs, title and composer, and
//!   tempo marks at the start of a bar (a metronome mark with one beat unit and a
//!   whole number a minute, or failing that the playback tempo as quarter notes a
//!   minute; the direction's words become the tempo's text; the top part's mark wins),
//!   and chord symbols of the kinds Playford reads, from any part, each lasting until
//!   the next (the top part's wins where two parts have one at the same time; N.C.
//!   ends one).
//! - **Voices:** numbered the common way (1 to 4 on the first staff, 5 to 8 on the
//!   second, and so on) they keep their place; others take the lowest free voice of
//!   their staff. A staff holds at most four.
//! - **Rests:** a run of rests grouped as Playford groups them becomes filler rests;
//!   other rests stay explicit, as written. Gaps (from `forward`, invisible rests,
//!   or voices that stop early) are filled with filler rests.
//! - **Adjusted, not lost:** a note no single value can write becomes tied notes; a
//!   clef change between events moves to the next event on its staff; a sloppy
//!   `backup` past the start of a bar stops at the start.
//! - **Lost, and reported** with part, bar and line as a [`Loss`]: everything else
//!   musical, such as dynamics, hairpins, articulations, ornaments, fermatas,
//!   lyrics, chord symbols of other kinds or with changed degrees, text, tempo marks after the start of a bar or that
//!   disagree with a part above, other metronome marks, repeats and endings, grace and cue
//!   notes, key and time changes in the middle of a bar, unusual clefs (read as the
//!   nearest Playford has), microtones (rounded), nested tuplets, and ties or slurs
//!   Playford cannot join (to a different voice, or with a missing end).
//! - **Ignored, not reported:** layout and appearance, which Playford works out
//!   itself: positions, page and system breaks, fonts, colours, stem directions,
//!   beaming, which accidentals are shown, bar line styles, part brackets, notehead
//!   styles and playback settings.

mod export;
mod harmony;
mod import;

use std::fmt;

use playford_core::Document;

pub use export::{ExportError, export};
pub use import::import;

/// Reads a MusicXML file's bytes: UTF-8 (with or without a byte-order mark) or
/// UTF-16 with a byte-order mark. Compressed MusicXML (`.mxl`) is refused for now.
pub fn import_bytes(bytes: &[u8]) -> Result<Imported, ImportError> {
    let refuse = |message: &str| ImportError {
        message: message.into(),
        line: None,
    };
    if bytes.len() > import::MAX_INPUT {
        return Err(refuse("the file is larger than 64 MiB"));
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return Err(refuse(
            "this is compressed MusicXML (.mxl), which Playford cannot read yet; unzip it and import the .musicxml file inside",
        ));
    }
    let utf16 = |be: bool| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if be {
                    u16::from_be_bytes(*c)
                } else {
                    u16::from_le_bytes(*c)
                }
            })
            .collect();
        String::from_utf16(&units).map_err(|_| refuse("the file is not valid UTF-16 text"))
    };
    let text = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => std::str::from_utf8(rest)
            .map(str::to_string)
            .map_err(|_| refuse("the file is not valid UTF-8 text"))?,
        [0xFF, 0xFE, ..] => utf16(false)?,
        [0xFE, 0xFF, ..] => utf16(true)?,
        _ => std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|_| refuse("the file is not UTF-8 or UTF-16 text"))?,
    };
    import(&text)
}

/// Something in an imported file that Playford could not keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// What was lost, in a few words: "dynamics", "grace note", "articulation".
    pub what: String,
    /// More about it, such as which articulation.
    pub detail: Option<String>,
    /// The part's name, if the loss is in one.
    pub part: Option<String>,
    /// The bar number in the imported score.
    pub bar: Option<i64>,
    /// The line of the file.
    pub line: Option<u32>,
}

impl Loss {
    /// Where the loss is, in words: "Violin, bar 3 (line 120)".
    pub fn place(&self) -> String {
        let mut s = String::new();
        if let Some(p) = &self.part {
            s += p;
        }
        if let Some(b) = self.bar {
            if !s.is_empty() {
                s += ", ";
            }
            s += &format!("bar {b}");
        }
        if let Some(l) = self.line {
            if s.is_empty() {
                s = format!("line {l}");
            } else {
                s += &format!(" (line {l})");
            }
        }
        s
    }
}

/// A score read from MusicXML, and what could not be kept.
pub struct Imported {
    pub document: Document,
    pub losses: Vec<Loss>,
}

/// Why a file could not be imported at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportError {
    pub message: String,
    pub line: Option<u32>,
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(l) => write!(f, "line {l}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for ImportError {}

/// Losses of one kind, for reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LossGroup {
    pub what: String,
    pub count: usize,
    /// Distinct details, in order of first appearance.
    pub details: Vec<String>,
    /// Every place, in file order.
    pub places: Vec<String>,
}

/// Groups losses by what was lost, most frequent first.
pub fn summarize(losses: &[Loss]) -> Vec<LossGroup> {
    let mut groups: Vec<LossGroup> = Vec::new();
    for l in losses {
        let i = match groups.iter().position(|g| g.what == l.what) {
            Some(i) => i,
            None => {
                groups.push(LossGroup {
                    what: l.what.clone(),
                    count: 0,
                    details: Vec::new(),
                    places: Vec::new(),
                });
                groups.len() - 1
            }
        };
        let g = &mut groups[i];
        g.count += 1;
        if let Some(d) = &l.detail
            && !g.details.contains(d)
        {
            g.details.push(d.clone());
        }
        g.places.push(l.place());
    }
    groups.sort_by(|a, b| b.count.cmp(&a.count).then(a.what.cmp(&b.what)));
    groups
}
