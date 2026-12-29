//! The parsed form of a PTF document, before it is checked against the music
//! (bar lengths, ties, IDs) and turned into a score.

use playford_core::{
    Clef, Fraction, Harmony, KeyName, KeySignature, NoteValue, SpelledPitch, Tempo, TimeSignature,
    Transposition,
};

/// Where something starts in the text (1-based).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub col: usize,
}

/// One group of the `groups` line: its aliases, each where it was written.
pub type Group = Vec<(String, Span)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ast {
    pub title: Option<String>,
    pub composer: Option<String>,
    /// The `paper` line, if there is one.
    pub paper: Option<playford_core::Paper>,
    pub next_id: Option<u64>,
    pub parts: Vec<PartDecl>,
    pub globals: Vec<GlobalLine>,
    pub lines: Vec<MusicLine>,
    pub harmony: Vec<HarmonyLine>,
    /// The `groups` line: the parts the voice-leading checks compare together, by
    /// alias, a list for each group.
    pub groups: Option<(Vec<Group>, Span)>,
    /// The largest ID written anywhere, or 0.
    pub max_id: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartDecl {
    pub alias: String,
    pub name: String,
    pub instrument: Option<String>,
    pub clefs: Vec<(Clef, Option<u64>)>,
    pub transposition: Transposition,
    pub id: Option<u64>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlobalLine {
    pub first: i64,
    pub cells: Vec<Cell>,
    pub span: Span,
}

/// What a global line says about one bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    /// `new`: in a chunk, a bar inserted at this place.
    pub new: bool,
    pub id: Option<u64>,
    pub time: Option<TimeSignature>,
    pub key: Option<KeySignature>,
    pub tempo: Option<Tempo>,
    pub kind: Option<KindDecl>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindDecl {
    Regular,
    Pickup(Fraction),
    Irregular(Fraction),
    Free(Fraction),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicLine {
    pub alias: String,
    /// 1-based staff number within the part.
    pub staff: usize,
    pub voice: u8,
    pub first: i64,
    pub bars: Vec<Bar>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub echoes: Vec<Echo>,
    pub content: BarContent,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Echo {
    Time(TimeSignature, Span),
    Key(KeySignature, Span),
    Clef(Clef, Span),
}

#[derive(Clone, Debug, PartialEq)]
pub enum BarContent {
    /// Nothing between the bar lines: the voice is not used in this bar.
    Empty,
    /// `R`: rests for the whole bar. The ID is that of the single filler rest.
    Rest(Option<u64>, Span),
    Items(Vec<Item>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Event(EventAst),
    Tuplet(TupletAst),
    /// A clef change after the start of the bar.
    Clef(Clef, Span),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TupletAst {
    pub actual: u8,
    pub normal: u8,
    pub unit: NoteValue,
    pub id: Option<u64>,
    pub events: Vec<EventAst>,
    /// Clef changes inside the tuplet: each goes before the event at that index (or,
    /// at `events.len()`, after the last one).
    pub clefs: Vec<(usize, Clef, Span)>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EventAst {
    pub body: EventBody,
    pub value: NoteValue,
    /// `~` after the value: every note is tied.
    pub tie: bool,
    /// For a single note, an explicit tie target: `C4:2~n22`.
    pub tie_to: Option<u64>,
    /// Slur ends on the whole event, in the order written.
    pub slurs: Vec<SlurMark>,
    pub id: Option<u64>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EventBody {
    Rest {
        explicit: bool,
    },
    /// A single note; its ID is written as `@e1n2`.
    Note(NoteAst),
    Chord(Vec<NoteAst>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct NoteAst {
    pub pitch: SpelledPitch,
    /// Slur ends on this note of a chord.
    pub slurs: Vec<SlurMark>,
    pub tie: bool,
    /// An explicit tie target (`F#4~n22`), written only when the target is not the one
    /// the plain `~` rule would pick.
    pub tie_to: Option<u64>,
    pub id: Option<u64>,
    pub span: Span,
}

/// `(` or `)`: a slur starting or ending here, with the slur's ID if written (`(sp5`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlurMark {
    pub open: bool,
    pub id: Option<u64>,
    pub span: Span,
}

/// A harmony line: one cell per bar, like a global line. An empty cell has no harmony;
/// any other cell's lengths add up to the bar's.
#[derive(Clone, Debug, PartialEq)]
pub struct HarmonyLine {
    pub first: i64,
    pub bars: Vec<HarmonyBar>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HarmonyBar {
    pub items: Vec<HarmonyItem>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HarmonyItem {
    /// `{key G major}` or `{key none}`: the key of the spans after it in the line.
    Key(Option<KeyName>, Span),
    /// `G7=V7:2{fn dominant}@a5`: a span starting here.
    Chord(ChordAst),
    /// `~:2`: the span before goes on for this long.
    Continue(Fraction, Span),
    /// `r:4`: no harmony for this long.
    Rest(Fraction, Span),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChordAst {
    /// Everything but the key, which comes from `Key` items.
    pub harmony: Harmony,
    /// Notes named by their one-note events (`notes e22`), as edit IDs write them.
    pub note_events: Vec<u64>,
    pub length: Fraction,
    pub id: Option<u64>,
    pub span: Span,
}
