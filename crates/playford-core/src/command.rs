//! Commands (DESIGN §4). Every change to a score is one of these.
//!
//! Commands are plain data. The JSON Schema generated from [`Command`] is the set of
//! AI tool definitions, so the UI and AI cannot drift apart. In JSON a command looks
//! like `{"command": "set_pitch", "note": {"note": 42}, "pitch": "F#4"}`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::annotation::Harmony;
use crate::ids::*;
use crate::pitch::SpelledPitch;
use crate::values::*;

/// A part, by ID or by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PartRef {
    Id {
        id: PartId,
    },
    /// Matched without regard to case.
    Name {
        name: String,
    },
}

/// A measure, by ID or by bar number (a pickup bar is bar 0; otherwise bars start at 1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MeasureRef {
    Id { id: MeasureId },
    Number { number: i64 },
}

/// A staff, by ID or by part and staff number.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum StaffRef {
    Id {
        id: StaffId,
    },
    InPart {
        part: PartRef,
        /// Staff number within the part, from 1 at the top. Defaults to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        staff: Option<u8>,
    },
}

/// A musical position, as a person or a model would say it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Position {
    pub part: PartRef,
    /// Staff number within the part, from 1. Defaults to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff: Option<u8>,
    /// Voice 1 to 4. Defaults to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<u8>,
    /// Bar number (a pickup bar is bar 0; otherwise bars start at 1).
    pub measure: i64,
    /// Beat within the bar, counting from 1 in the meter's beat unit (dotted beats in
    /// compound meters). Fractions of a beat are written "2.5" or "2 1/3". Defaults to "1".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<String>,
}

/// An event (rest, note or chord).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EventRef {
    Event {
        event: EventId,
    },
    /// The event this note belongs to.
    Note {
        note: NoteId,
    },
    /// The event that starts exactly at this position.
    Position {
        position: Position,
    },
}

/// One note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum NoteRef {
    Note {
        note: NoteId,
    },
    /// A note of this event. `pitch` may be left out if the event has only one note.
    Event {
        event: EventId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch: Option<SpelledPitch>,
    },
    /// A note of the event starting at this position. `pitch` may be left out if the
    /// event has only one note.
    Position {
        position: Position,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pitch: Option<SpelledPitch>,
    },
}

/// A tuplet, by ID or by one of its events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TupletRef {
    Tuplet {
        tuplet: TupletId,
    },
    /// The tuplet this event belongs to.
    Event {
        event: EventId,
    },
    /// The tuplet containing the event that starts at this position.
    Position {
        position: Position,
    },
}

/// Where to write a new event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum InsertPoint {
    /// At the start of an existing event. `voice` defaults to that event's voice.
    Event {
        event: EventId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<u8>,
    },
    Position {
        position: Position,
    },
}

fn is_default_scope(s: &TimeScope) -> bool {
    *s == TimeScope::Voice
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One event written by `replace_bars`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventSpec {
    /// Keep this existing event's ID, editing it in place. It must be in the bars being
    /// replaced, in the same staff and voice. Leave it out for a new event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<EventId>,
    pub value: NoteValue,
    /// The notes; none for a rest, several for a chord.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<NoteSpec>,
    /// For a rest: keep it exactly as written. Other rests are regrouped by the meter.
    #[serde(default, skip_serializing_if = "is_false")]
    pub explicit: bool,
}

/// One note of an [`EventSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoteSpec {
    pub pitch: SpelledPitch,
    /// Keep this existing note's ID. It must belong to the event being kept. If left
    /// out, a kept event's note of the same pitch keeps its ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<NoteId>,
    /// Tie to the same pitch in the next event of the voice (even past the last bar
    /// being replaced).
    #[serde(default, skip_serializing_if = "is_false")]
    pub tie: bool,
    /// The note the tie goes to, when it is not the one `tie` would pick (the same
    /// spelling first, then the same sounding pitch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tie_to: Option<NoteId>,
}

/// Bars of one staff and voice whose slur ends `replace_slurs` replaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SlurRegion {
    pub staff: StaffRef,
    /// Voice 1 to 4. Defaults to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<u8>,
    pub from: MeasureRef,
    pub count: u32,
}

/// A slur written by `replace_slurs`. With an ID it is an existing slur, and an end
/// left out stays where it is; without one it is new and needs both ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SlurSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<SlurId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<EventRef>,
    /// Narrows the start to the note of this pitch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pitch: Option<SpelledPitch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<EventRef>,
    /// Narrows the end to the note of this pitch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_pitch: Option<SpelledPitch>,
}

/// A clef change written by `replace_clefs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClefChangeSpec {
    pub measure: MeasureRef,
    /// Beat within the bar, counting from 1. Defaults to "1".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<String>,
    pub clef: Clef,
}

/// A point in time for an annotation: a bar and a beat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimeRef {
    pub measure: MeasureRef,
    /// Beat within the bar, counting from 1. Defaults to "1".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<String>,
}

/// A harmony span written by `replace_harmony`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HarmonySpanSpec {
    /// Keep this existing span's ID. Leave out for a new span.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<AnnotationId>,
    pub from: TimeRef,
    /// Where the span ends: beat 1 of a bar ends it at the bar line before.
    pub to: TimeRef,
    #[serde(flatten)]
    pub harmony: Harmony,
}

/// A tuplet written by `replace_bars`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TupletSpec {
    /// Keep this existing tuplet's ID. Leave out for a new tuplet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<TupletId>,
    pub actual: u8,
    pub normal: u8,
    pub unit: NoteValue,
    /// Written values must add up to `actual` units.
    pub events: Vec<EventSpec>,
}

/// One item in a bar written by `replace_bars`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum BarItem {
    Tuplet { tuplet: TupletSpec },
    Event(EventSpec),
}

/// What `insert_time` and `delete_time` move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeScope {
    /// Only the voice at the point: the staff's other voices stay where they are.
    #[default]
    Voice,
    /// Every voice of every staff, and their clef changes.
    Score,
}

/// Every change to a score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Set the title, composer and/or paper. Fields left out are unchanged; an empty
    /// title or composer clears it.
    SetMetadata {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        composer: Option<String>,
        /// The paper the score is laid out on: `letter` (the default) or `a4`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paper: Option<Paper>,
    },
    /// Say which parts the voice-leading checks compare as one group: each group a
    /// list of parts, no part in two. Parts in no group follow the default: a score
    /// of up to eight parts is one texture, a larger one is checked by instrument
    /// family. An empty list goes back to the default for every part.
    SetCheckGroups {
        groups: Vec<Vec<PartRef>>,
    },
    /// Add a part, filled with rests in every existing measure. Returns the part and staff IDs.
    AddPart {
        /// Display name, unique within the score.
        name: String,
        /// The instrument, as free text. An ID or name from the instrument table
        /// (`playford instruments`), such as "clarinet-bb" or "Clarinet in Bb", gives
        /// the part that instrument's range data, and its staves and transposition
        /// when those are left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instrument: Option<String>,
        /// One clef per staff, top to bottom. Defaults to the instrument's staves, or a
        /// single treble staff.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        staves: Option<Vec<Clef>>,
        /// Written pitch relative to concert pitch, for transposing instruments.
        /// Defaults to the instrument's transposition, or none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transposition: Option<Transposition>,
        /// Insert above this part. Defaults to the bottom of the score.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<PartRef>,
    },
    /// Rename a part and/or change how it is written. Fields left out are
    /// unchanged. A new transposition keeps the music's concert pitches, so the
    /// written notes move: a part changed from concert pitch to clarinet in B flat
    /// (`{"diatonic": 1, "chromatic": 2}`) sounds the same and is written a major
    /// second higher.
    SetPart {
        part: PartRef,
        /// The new name, unique within the score.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transposition: Option<Transposition>,
    },
    /// Remove a part and everything in it.
    RemovePart {
        part: PartRef,
    },
    /// Insert empty measures (full of rests). Returns the new measure IDs. A score with
    /// no measures starts in 4/4, C major.
    InsertMeasures {
        /// Insert before this measure. Defaults to the end of the score.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<MeasureRef>,
        count: u32,
    },
    /// Remove measures and their content. Time and key signatures that were in force
    /// after the removed range stay in force.
    RemoveMeasures {
        from: MeasureRef,
        count: u32,
    },
    /// Change the time signature from this measure until the next time signature change.
    /// Music in regular bars is re-flowed into bars of the new length: notes that cross
    /// a new bar line become tied notes. The range keeps its number of bars; bars are
    /// added at its end only when the music needs more. Tuplets may not cross a new bar
    /// line. Pickup, irregular and free bars keep their length.
    SetTimeSignature {
        measure: MeasureRef,
        time: TimeSignature,
    },
    /// Change the key signature from this measure until the next key signature change.
    /// Notes keep their spelled pitches.
    SetKeySignature {
        measure: MeasureRef,
        key: KeySignature,
    },
    /// Set the tempo mark at the start of a measure, or remove it (leave `tempo` out).
    /// A tempo lasts until the next tempo mark. A score with no tempo mark plays at
    /// quarter = 120.
    SetTempo {
        measure: MeasureRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tempo: Option<Tempo>,
    },
    /// Make a measure regular, a pickup, irregular or free. Shortening a measure
    /// requires the cut-off part to hold only rests.
    SetMeasureKind {
        measure: MeasureRef,
        kind: MeasureKind,
    },
    /// Write a note, chord or rest at a position, replacing the rests there.
    /// Returns the event and note IDs.
    WriteEvent {
        at: InsertPoint,
        value: NoteValue,
        /// Concert pitches. An empty list writes a rest, which is kept exactly as written;
        /// several pitches write a chord.
        #[serde(default)]
        pitches: Vec<SpelledPitch>,
        /// Replace notes in the way instead of failing.
        #[serde(default, skip_serializing_if = "is_false")]
        overwrite: bool,
        /// If the event is too long for the bar, continue it into the following bars as
        /// tied notes (or split rests) instead of failing. Returns the extra IDs too.
        #[serde(default, skip_serializing_if = "is_false")]
        split_at_barlines: bool,
    },
    /// Change an event's written value. Shortening leaves rests behind; lengthening
    /// consumes following rests, or fails if notes are in the way unless `overwrite` is set.
    SetDuration {
        event: EventRef,
        value: NoteValue,
        #[serde(default, skip_serializing_if = "is_false")]
        overwrite: bool,
        /// If the new value is too long for the bar, continue the event into the following
        /// bars as tied notes instead of failing. Returns the IDs of the added pieces.
        #[serde(default, skip_serializing_if = "is_false")]
        split_at_barlines: bool,
    },
    /// Change a note's pitch. Ties that no longer connect equal pitches are removed.
    SetPitch {
        note: NoteRef,
        pitch: SpelledPitch,
    },
    /// Add a pitch to an event. A rest becomes a note; a note becomes a chord. The
    /// event keeps its ID. Returns the new note ID.
    AddNote {
        event: EventRef,
        pitch: SpelledPitch,
    },
    /// Remove one note. Removing the last note turns the event into a rest, which is
    /// regrouped with neighbouring rests by the meter.
    RemoveNote {
        note: NoteRef,
    },
    /// Turn an event into a rest. The rest is regrouped with neighbouring rests by the
    /// meter, so the event keeps its ID only if the rest it leaves is unchanged.
    DeleteEvent {
        event: EventRef,
    },
    /// Tie a note to the note of the same pitch in the next event of its voice.
    Tie {
        note: NoteRef,
    },
    /// Remove the tie starting at a note.
    Untie {
        note: NoteRef,
    },
    /// Create a tuplet of rests: `actual` units in the time of `normal` units (a triplet
    /// of eighths is actual 3, normal 2, unit eighth). It replaces the rests where it
    /// goes. Write into it with write_event at positions inside it. Returns the tuplet
    /// and event IDs.
    CreateTuplet {
        at: InsertPoint,
        actual: u8,
        normal: u8,
        unit: NoteValue,
        /// Replace notes in the way instead of failing.
        #[serde(default, skip_serializing_if = "is_false")]
        overwrite: bool,
    },
    /// Remove a tuplet and everything in it, leaving rests.
    RemoveTuplet {
        tuplet: TupletRef,
    },
    /// Remove voice 2, 3 or 4 from one staff in one measure.
    RemoveVoice {
        staff: StaffRef,
        measure: MeasureRef,
        voice: u8,
    },
    /// Change the clef at a position on one staff: at the very start of the score this
    /// is the staff's own clef; anywhere else it adds or replaces a clef change, which
    /// applies to every voice of the staff from there on. A note or rest must start at
    /// the position in some voice (the position's voice is not used). Setting the clef
    /// already in force changes nothing.
    SetClef {
        at: Position,
        clef: Clef,
    },
    /// Remove the clef change at a position on one staff.
    RemoveClef {
        at: Position,
    },
    /// Add a slur from one note or chord to a later one in the same part (they may be
    /// in different voices or staves). A note reference, or a pitch, narrows that end to
    /// one note of a chord, as for a slur over a melody's top notes. Returns the slur ID.
    AddSlur {
        from: EventRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_pitch: Option<SpelledPitch>,
        to: EventRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_pitch: Option<SpelledPitch>,
    },
    RemoveSlur {
        slur: SlurId,
    },
    /// Replace every slur with an end in these bars of these staves and voices (how a
    /// PTF chunk is applied, after its `replace_bars`). An end whose event an earlier
    /// command in the transaction removed counts as in these bars. Returns the IDs of
    /// new slurs.
    ReplaceSlurs {
        regions: Vec<SlurRegion>,
        #[serde(default)]
        slurs: Vec<SlurSpec>,
    },
    /// Replace every clef change on one staff in `count` measures from `from` with
    /// these (how a PTF chunk is applied). Each must be where a note or rest starts.
    /// One at the very start of the score sets the staff's own clef; ones that restate
    /// the clef in force change nothing.
    ReplaceClefs {
        staff: StaffRef,
        from: MeasureRef,
        count: u32,
        #[serde(default)]
        changes: Vec<ClefChangeSpec>,
    },
    /// Add a harmony span (a chord symbol and, optionally, its Roman numeral, key,
    /// function, cadence, confidence, rationale and notes) from one point to another.
    /// Spans may not overlap. `to` may be beat 1 of the bar after the last. Returns the
    /// span's ID.
    AddHarmony {
        from: TimeRef,
        to: TimeRef,
        #[serde(flatten)]
        harmony: Harmony,
    },
    /// Replace what a harmony span says, keeping its place.
    SetHarmony {
        annotation: AnnotationId,
        #[serde(flatten)]
        harmony: Harmony,
    },
    RemoveAnnotation {
        annotation: AnnotationId,
    },
    /// Replace every harmony span in `count` measures from `from` with these (how a PTF
    /// chunk or an analysis writes harmony). Spans crossing the edges of the range are
    /// cut back to the outside; new spans must lie inside it and not overlap. Returns
    /// the IDs of new spans.
    ReplaceHarmony {
        from: MeasureRef,
        count: u32,
        #[serde(default)]
        spans: Vec<HarmonySpanSpec>,
    },
    /// Insert time at a point: `count` times `value` of rests, pushing the music from
    /// there on later and re-flowing it into the bars, so notes that come to cross a bar
    /// line become tied notes. Bars are added at the end of the score when the music
    /// needs them; time signatures, keys and bar kinds stay with their bars. The point
    /// may not be inside a note, chord, explicit rest or tuplet (inside a rest Playford
    /// filled in is fine). Tuplets may not come to cross a bar line. Returns the IDs of
    /// added measures.
    InsertTime {
        at: InsertPoint,
        value: NoteValue,
        /// How many of `value`. Defaults to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u32>,
        /// `voice` (the default) moves only the voice at the point; `score` moves every
        /// staff and voice.
        #[serde(default, skip_serializing_if = "is_default_scope")]
        scope: TimeScope,
    },
    /// Delete `count` times `value` of time from a point, removing the music in it and
    /// pulling the music after it earlier, re-flowed into the bars; the end of the score
    /// fills with rests. The deleted span must start and end where events start or end
    /// (inside rests Playford filled in is fine), and may not cut a tuplet.
    DeleteTime {
        at: InsertPoint,
        value: NoteValue,
        /// How many of `value`. Defaults to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u32>,
        /// `voice` (the default) or `score`, as for `insert_time`.
        #[serde(default, skip_serializing_if = "is_default_scope")]
        scope: TimeScope,
    },
    /// Replace everything one voice of one staff holds in consecutive measures (how
    /// a PTF chunk is applied). Each bar must add up to its length. Events, notes and
    /// tuplets given with IDs are edited in place; ones without IDs are new; events
    /// in these bars whose IDs are not given are removed. An event given with the ID
    /// of one elsewhere in the score (another staff, voice or bar, but not inside a
    /// tuplet) is moved here, leaving a rest where it was. Rests are regrouped by the
    /// meter unless marked explicit. Returns the IDs of new events, notes and tuplets.
    ReplaceBars {
        staff: StaffRef,
        /// Voice 1 to 4. Defaults to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<u8>,
        /// The first measure replaced.
        from: MeasureRef,
        /// One entry per measure from `from` on. An empty list is a bar of rests;
        /// null leaves the voice out of that bar (voices 2 to 4 only).
        bars: Vec<Option<Vec<BarItem>>>,
    },
}

impl Command {
    /// The command's name as it appears in JSON.
    pub fn name(&self) -> &'static str {
        match self {
            Command::SetMetadata { .. } => "set_metadata",
            Command::SetCheckGroups { .. } => "set_check_groups",
            Command::AddPart { .. } => "add_part",
            Command::SetPart { .. } => "set_part",
            Command::RemovePart { .. } => "remove_part",
            Command::InsertMeasures { .. } => "insert_measures",
            Command::RemoveMeasures { .. } => "remove_measures",
            Command::SetTimeSignature { .. } => "set_time_signature",
            Command::SetKeySignature { .. } => "set_key_signature",
            Command::SetTempo { .. } => "set_tempo",
            Command::SetMeasureKind { .. } => "set_measure_kind",
            Command::WriteEvent { .. } => "write_event",
            Command::SetDuration { .. } => "set_duration",
            Command::SetPitch { .. } => "set_pitch",
            Command::AddNote { .. } => "add_note",
            Command::RemoveNote { .. } => "remove_note",
            Command::DeleteEvent { .. } => "delete_event",
            Command::Tie { .. } => "tie",
            Command::Untie { .. } => "untie",
            Command::CreateTuplet { .. } => "create_tuplet",
            Command::RemoveTuplet { .. } => "remove_tuplet",
            Command::RemoveVoice { .. } => "remove_voice",
            Command::ReplaceBars { .. } => "replace_bars",
            Command::SetClef { .. } => "set_clef",
            Command::RemoveClef { .. } => "remove_clef",
            Command::ReplaceClefs { .. } => "replace_clefs",
            Command::AddSlur { .. } => "add_slur",
            Command::RemoveSlur { .. } => "remove_slur",
            Command::ReplaceSlurs { .. } => "replace_slurs",
            Command::AddHarmony { .. } => "add_harmony",
            Command::SetHarmony { .. } => "set_harmony",
            Command::RemoveAnnotation { .. } => "remove_annotation",
            Command::ReplaceHarmony { .. } => "replace_harmony",
            Command::InsertTime { .. } => "insert_time",
            Command::DeleteTime { .. } => "delete_time",
        }
    }
}

/// A list of commands that succeeds or fails as a whole, and becomes one undo step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Transaction {
    /// Shown in the undo history and announced by screen readers.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub commands: Vec<Command>,
}

impl Transaction {
    pub fn new(label: impl Into<String>, commands: Vec<Command>) -> Self {
        Transaction {
            label: label.into(),
            commands,
        }
    }

    pub fn single(command: Command) -> Self {
        Transaction {
            label: String::new(),
            commands: vec![command],
        }
    }

    /// The label, or a default made from the command names.
    pub fn display_label(&self) -> String {
        if !self.label.is_empty() {
            return self.label.clone();
        }
        match self.commands.as_slice() {
            [] => "empty".to_string(),
            [c] => c.name().replace('_', " "),
            [c, rest @ ..] => format!("{} and {} more", c.name().replace('_', " "), rest.len()),
        }
    }
}

/// What one command created.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandOutput {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<AnyId>,
}

/// JSON Schema for [`Command`]: the AI tool definitions.
pub fn command_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Command)).expect("schema serializes")
}

/// JSON Schema for [`Transaction`].
pub fn transaction_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Transaction)).expect("schema serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip_through_json() {
        let json = r#"{"command":"write_event",
            "at":{"position":{"part":{"name":"Violin I"},"measure":12,"beat":"3"}},
            "value":{"base":"quarter","dots":1},
            "pitches":["C#5"]}"#;
        let cmd: Command = serde_json::from_str(json).unwrap();
        let Command::WriteEvent {
            at,
            pitches,
            overwrite,
            ..
        } = &cmd
        else {
            panic!()
        };
        assert!(!overwrite);
        assert_eq!(pitches[0].to_string(), "C#5");
        assert!(matches!(at, InsertPoint::Position { position } if position.measure == 12));
        let back: Command = serde_json::from_value(serde_json::to_value(&cmd).unwrap()).unwrap();
        assert_eq!(cmd, back);
    }

    #[test]
    fn note_refs_resolve_their_variant() {
        let r: NoteRef = serde_json::from_str(r#"{"note":5}"#).unwrap();
        assert_eq!(r, NoteRef::Note { note: NoteId(5) });
        let r: NoteRef = serde_json::from_str(r#"{"event":5,"pitch":"E4"}"#).unwrap();
        assert!(matches!(
            r,
            NoteRef::Event {
                event: EventId(5),
                pitch: Some(_)
            }
        ));
        let r: MeasureRef = serde_json::from_str(r#"{"number":0}"#).unwrap();
        assert_eq!(r, MeasureRef::Number { number: 0 });
    }
}
