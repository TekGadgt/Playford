//! Reading MusicXML `score-partwise` into a score.
//!
//! The file is read in three passes:
//! 1. Each part's measures are read in document order into raw events (a note and the
//!    chord notes after it), clef marks and per-measure facts (time, key, length),
//!    with positions in integer ticks.
//! 2. The measures are settled across parts: their time and key signatures (keys in
//!    concert pitch), and their kind and length from the longest part.
//! 3. Each staff and voice of each bar becomes events: gaps are filled with filler
//!    rests, runs of tuplet notes are grouped into tuplets, notes Playford cannot
//!    write as one value are split into tied notes, and rests that are not where
//!    Playford would group them stay explicit. Then ties, slurs and clef changes are
//!    joined up, and the score is assembled and validated.
//!
//! Anything musical that does not fit is reported as a [`Loss`]; layout is skipped
//! (see the module docs in `mod.rs`).

use std::collections::{BTreeMap, HashMap, HashSet};

use imbl::Vector;
use playford_core::Paper;
use playford_core::{
    Annotation, AnnotationKind, BaseValue, Clef, DEFAULT_KEY, DEFAULT_TIME, Event, EventId,
    EventKind, EventLoc, Fraction, Harmony, HarmonySpan, IdAllocator, KeySignature, MAX_EVENTS,
    MAX_MEASURES, MAX_PARTS, MAX_STAFF_MEASURES, MAX_TEXT_LEN, MAX_VOICES, Measure, MeasureId,
    MeasureKind, Metadata, Mode, Note, NoteId, NoteValue, Part, ScoreBuilder, Slur, SlurEnd,
    SpelledPitch, Staff, StaffId, Step, Tempo, TimePoint, TimeSignature, Transposition, Tuplet,
    TupletId, filler_rests, on_harmony_grid,
};
use roxmltree::Node;

use super::export::{written_key, written_pitch};
use super::{ImportError, Imported, Loss};

/// Most ticks per quarter note once every `divisions` in the file is merged.
const MAX_TICKS_PER_QUARTER: i64 = 1_000_000;
/// Longest bar or note read, in whole notes.
const MAX_WHOLES: i64 = 64;
/// Most staves a part may have.
const MAX_STAVES: usize = 4;
/// Most XML nodes read.
const MAX_NODES: u32 = 20_000_000;
/// Largest file read, in bytes.
pub(super) const MAX_INPUT: usize = 64 * 1024 * 1024;

fn too_big(message: String) -> ImportError {
    ImportError {
        message,
        line: None,
    }
}

/// Reads a MusicXML document. Problems that make the whole file unreadable are errors;
/// everything else that cannot be kept is listed in [`Imported::losses`].
pub fn import(text: &str) -> Result<Imported, ImportError> {
    import_limited(text, MAX_EVENTS)
}

/// [`import`] with a given limit on notes, chords and rests, so tests can reach it.
fn import_limited(text: &str, max_events: usize) -> Result<Imported, ImportError> {
    if text.len() > MAX_INPUT {
        return Err(too_big(format!(
            "the file is larger than {} MiB",
            MAX_INPUT / (1024 * 1024)
        )));
    }
    // MusicXML never declares entities. Declared ones could expand to far more text
    // than the file holds, so a file declaring any is refused before parsing.
    if let Some(at) = text.find("<!ENTITY") {
        return Err(ImportError {
            message: "the file declares XML entities, which MusicXML does not use; Playford does not read them".into(),
            line: Some(text[..at].lines().count().max(1) as u32),
        });
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: MAX_NODES,
        // External entities are never fetched.
        ..roxmltree::ParsingOptions::default()
    };
    let xml = roxmltree::Document::parse_with_options(text, opts).map_err(|e| ImportError {
        message: format!("the file is not readable XML: {e}"),
        line: Some(e.pos().row),
    })?;
    let root = xml.root_element();
    match root.tag_name().name() {
        "score-partwise" => {}
        "score-timewise" => {
            return Err(ImportError {
                message: "timewise MusicXML is not supported yet; export the score as partwise MusicXML (the usual kind)".into(),
                line: None,
            });
        }
        other => {
            return Err(ImportError {
                message: format!(
                    "this is not a MusicXML score: its root element is <{other}>, not <score-partwise>"
                ),
                line: None,
            });
        }
    }
    let mut r = Reader {
        tpq: ticks_per_quarter(root)?,
        losses: Vec::new(),
        events: 0,
        max_events,
        line_starts: xml
            .input_text()
            .match_indices('\n')
            .map(|(i, _)| i + 1)
            .collect(),
    };
    r.score(root)
}

/// The tick base: a multiple of every `divisions` and of 32, so every bar length
/// in a time signature (down to /64) and every 128th is a whole number of ticks.
fn ticks_per_quarter(root: Node) -> Result<i64, ImportError> {
    let mut tpq: i64 = 32;
    for d in root.descendants().filter(|n| n.has_tag_name("divisions")) {
        let text = d.text().unwrap_or("").trim();
        let v = text
            .parse::<i64>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| ImportError {
                message: format!("divisions must be a positive whole number, not {text:?}"),
                line: None,
            })?;
        tpq = lcm(tpq, v)
            .filter(|t| *t <= MAX_TICKS_PER_QUARTER)
            .ok_or_else(|| ImportError {
                message: "the file's timing is too fine to read (its divisions do not share a common multiple below 1,000,000 per quarter note)".into(),
                line: None,
            })?;
    }
    Ok(tpq)
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

fn lcm(a: i64, b: i64) -> Option<i64> {
    (a / gcd(a, b)).checked_mul(b)
}

/// A loss before bar numbers are known: part and measure are indexes.
struct RawLoss {
    what: String,
    detail: Option<String>,
    part: Option<usize>,
    measure: Option<usize>,
    line: u32,
}

struct Reader {
    /// Ticks per quarter note.
    tpq: i64,
    losses: Vec<RawLoss>,
    /// Events made so far, kept under the model's limit as they are made.
    events: usize,
    max_events: usize,
    /// Byte offsets where each line after the first starts, for line numbers in
    /// constant work per lookup (roxmltree's own lookup rescans the file).
    line_starts: Vec<usize>,
}

/// Where a loss is: a part and measure index, and the node.
#[derive(Clone, Copy)]
struct At {
    part: usize,
    measure: usize,
    line: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimeMark {
    Sig(TimeSignature),
    Free,
}

#[derive(Default)]
struct RawMeasure {
    /// The furthest position reached, in ticks.
    end: i64,
    time: Option<TimeMark>,
    /// Written key.
    key: Option<KeySignature>,
    /// Marked `implicit="yes"`: not counted, as a pickup is.
    implicit: bool,
    /// A tempo mark at the start of the bar.
    tempo: Option<Tempo>,
    line: u32,
}

struct RawNote {
    /// Written pitch.
    pitch: SpelledPitch,
    tie_start: bool,
    /// Slur marks: start (true) or stop, and number.
    slurs: Vec<(bool, String)>,
    line: u32,
}

/// A note or rest and the chord notes that follow it.
struct RawEvent {
    measure: usize,
    start: i64,
    dur: i64,
    staff: usize,
    voice: String,
    line: u32,
    /// Rests: `Some(hidden)`; an invisible rest is a gap.
    rest: Option<bool>,
    notes: Vec<RawNote>,
    value: Option<NoteValue>,
    /// actual, normal, and the normal type if given.
    tuplet: Option<(u8, u8, Option<NoteValue>)>,
    /// Tuplet brackets starting and stopping on this event.
    bracket: (bool, bool),
}

struct RawClef {
    measure: usize,
    start: i64,
    staff: usize,
    clef: Clef,
}

struct RawPart {
    name: String,
    instrument: Option<String>,
    staves: usize,
    /// As written in the file: sounding = written + this.
    transpose: Option<Transposition>,
    events: Vec<RawEvent>,
    clefs: Vec<RawClef>,
    measures: Vec<RawMeasure>,
    /// Chord symbols as written: measure, position in ticks, and the chord (`None`:
    /// no chord, N.C.).
    harmony: Vec<(usize, i64, Option<playford_theory::ChordSymbol>, At)>,
}

/// A settled measure.
struct Shape {
    id: MeasureId,
    time: TimeSignature,
    /// Length in ticks.
    len: i64,
    kind: MeasureKind,
    time_set: Option<TimeSignature>,
    key_set: Option<KeySignature>,
}

impl Shape {
    fn phase(&self) -> Fraction {
        match self.kind {
            MeasureKind::Pickup { length } => self.time.bar_length() - length,
            _ => Fraction::ZERO,
        }
    }
}

/// A finished event, before it goes to the builder.
struct Ev {
    id: EventId,
    value: NoteValue,
    tuplet: Option<usize>,
    notes: Vec<Nt>,
    explicit: bool,
    /// A rest Playford may regroup.
    filler: bool,
    start: Fraction,
}

struct Nt {
    id: NoteId,
    pitch: SpelledPitch,
    tie_start: bool,
    tie_to: Option<NoteId>,
    slurs: Vec<(bool, String)>,
    /// The first note of its event: a slur on it is a slur on the event.
    first: bool,
    line: u32,
}

struct Tup {
    id: TupletId,
    actual: u8,
    normal: u8,
    unit: NoteValue,
    events: Vec<EventId>,
}

/// One item of a voice in a bar, before values are chosen.
enum Item<'a> {
    Gap(i64, i64),
    Ev(&'a RawEvent),
}

/// The paper of the file's page layout: A4 when its pages are A4 (either way
/// round), Letter otherwise.
fn paper(root: Node) -> Paper {
    let num = |n: Node, name: &str| text(n, name).and_then(|t| t.parse::<f64>().ok());
    let Some(defaults) = child(root, "defaults") else {
        return Paper::Letter;
    };
    // Millimetres to the tenth: as the file scales them, or the usual 7 mm staff.
    let mm_per_tenth = child(defaults, "scaling")
        .and_then(|s| Some(num(s, "millimeters")? / num(s, "tenths")?))
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(7.0 / 40.0);
    let size = child(defaults, "page-layout").and_then(|p| {
        Some((
            num(p, "page-width")? * mm_per_tenth,
            num(p, "page-height")? * mm_per_tenth,
        ))
    });
    match size {
        Some((w, h)) => {
            let (short, long) = (w.min(h), w.max(h));
            if (short - 210.0).abs() < 3.0 && (long - 297.0).abs() < 3.0 {
                Paper::A4
            } else {
                Paper::Letter
            }
        }
        None => Paper::Letter,
    }
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn text<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(n, name).and_then(|c| c.text()).map(str::trim)
}

/// Text as a name or title: whitespace runs become single spaces, and characters a
/// score may not hold (control characters, bidirectional overrides) are dropped.
fn clean(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| !c.is_control() && !playford_core::is_bidi_control(*c))
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn base_value(name: &str) -> Option<BaseValue> {
    BaseValue::ALL.into_iter().find(|b| b.name() == name)
}

impl Reader {
    fn line(&self, n: Node) -> u32 {
        let at = n.range().start;
        (self.line_starts.partition_point(|&s| s <= at) + 1) as u32
    }

    fn at(&self, part: usize, measure: usize, n: Node) -> At {
        At {
            part,
            measure,
            line: self.line(n),
        }
    }

    fn lose(&mut self, at: At, what: &str, detail: Option<String>) {
        self.losses.push(RawLoss {
            what: what.into(),
            detail,
            part: Some(at.part),
            measure: Some(at.measure),
            line: at.line,
        });
    }

    fn whole(&self, ticks: i64) -> Fraction {
        Fraction::new(ticks, 4 * self.tpq)
    }

    fn ticks(&self, f: Fraction) -> i64 {
        let t = f * Fraction::from_int(4 * self.tpq);
        debug_assert!(t.is_integer());
        t.numer()
    }

    fn score(&mut self, root: Node) -> Result<Imported, ImportError> {
        let mut meta = Metadata::default();
        let title = child(root, "work")
            .and_then(|w| text(w, "work-title"))
            .or_else(|| text(root, "movement-title"))
            .map(clean)
            .filter(|t| !t.is_empty());
        meta.title = title.map(|t| self.shorten(t, "title", root));
        meta.composer = child(root, "identification")
            .into_iter()
            .flat_map(|i| i.children())
            .find(|c| c.has_tag_name("creator") && c.attribute("type") == Some("composer"))
            .and_then(|c| c.text())
            .map(clean)
            .filter(|t| !t.is_empty())
            .map(|t| self.shorten(t, "composer", root));
        meta.paper = paper(root);

        // The part list: names and instruments by part ID.
        let mut listed: HashMap<&str, (Option<String>, Option<String>)> = HashMap::new();
        if let Some(list) = child(root, "part-list") {
            for sp in list.children().filter(|c| c.has_tag_name("score-part")) {
                let Some(id) = sp.attribute("id") else {
                    continue;
                };
                let name = text(sp, "part-name")
                    .map(clean)
                    .filter(|t| !t.is_empty())
                    .or_else(|| {
                        text(sp, "part-abbreviation")
                            .map(clean)
                            .filter(|t| !t.is_empty())
                    });
                let instrument = child(sp, "score-instrument")
                    .and_then(|si| text(si, "instrument-name"))
                    .map(clean)
                    .filter(|t| !t.is_empty());
                // A name the table does not know: its standard sound may say what it is.
                let sound = child(sp, "score-instrument")
                    .and_then(|si| text(si, "instrument-sound"))
                    .map(|t| t.trim().to_string());
                let instrument = match (&instrument, sound) {
                    (Some(n), _) if playford_core::instrument::find(n).is_some() => instrument,
                    (_, Some(sound)) => playford_core::instrument::INSTRUMENTS
                        .iter()
                        .find(|i| i.sound == sound)
                        .map(|i| i.id.to_string())
                        .or(instrument),
                    _ => instrument,
                };
                listed.insert(id, (name, instrument));
            }
        }

        let part_nodes: Vec<Node> = root.children().filter(|c| c.has_tag_name("part")).collect();
        if part_nodes.is_empty() {
            return Err(ImportError {
                message: "the score has no parts".into(),
                line: None,
            });
        }
        // Refused before any part is read: reading them (and numbering repeated
        // names) takes time that grows with their count.
        if part_nodes.len() > MAX_PARTS {
            return Err(ImportError {
                message: format!(
                    "the score has {} parts; Playford takes at most {MAX_PARTS}",
                    part_nodes.len()
                ),
                line: Some(self.line(part_nodes[MAX_PARTS])),
            });
        }
        let mut parts = Vec::new();
        let mut names: HashSet<String> = HashSet::new();
        for (i, node) in part_nodes.iter().enumerate() {
            let (name, instrument) = node
                .attribute("id")
                .and_then(|id| listed.get(id).cloned())
                .unwrap_or_default();
            let name = name.unwrap_or_else(|| format!("Part {}", i + 1));
            let mut name = self.shorten(name, "part name", *node);
            // Part names are unique in Playford (they are how parts are named in
            // commands and PTF), so a repeated name gets a number.
            if names.contains(&name.to_lowercase()) {
                let base = name.clone();
                let mut k = 2;
                while names.contains(&format!("{base} {k}").to_lowercase()) {
                    k += 1;
                }
                name = format!("{base} {k}");
                self.losses.push(RawLoss {
                    what: "repeated part name".into(),
                    detail: Some(format!("{base:?} renamed {name:?}")),
                    part: None,
                    measure: None,
                    line: self.line(*node),
                });
            }
            names.insert(name.to_lowercase());
            let instrument = instrument.map(|t| self.shorten(t, "instrument name", *node));
            parts.push(self.part(i, *node, name, instrument)?);
        }
        let count = parts.iter().map(|p| p.measures.len()).max().unwrap_or(0);
        if count == 0 {
            return Err(ImportError {
                message: "the score has no measures".into(),
                line: None,
            });
        }
        // The model's limits, checked before any bar is filled.
        if count > MAX_MEASURES {
            return Err(too_big(format!(
                "the score has {count} bars; Playford holds at most {MAX_MEASURES}"
            )));
        }
        let staves: usize = parts.iter().map(|p| p.staves).sum();
        if staves.saturating_mul(count) > MAX_STAFF_MEASURES {
            return Err(too_big(format!(
                "the score has {staves} staves of {count} bars; Playford holds at most {MAX_STAFF_MEASURES} staff-bars"
            )));
        }
        self.build(meta, parts, count)
    }

    /// Text longer than the model allows is cut, and the cut reported.
    fn shorten(&mut self, t: String, what: &str, n: Node) -> String {
        if t.chars().count() <= MAX_TEXT_LEN {
            return t;
        }
        self.losses.push(RawLoss {
            what: "text shortened".into(),
            detail: Some(format!("the {what}, to {MAX_TEXT_LEN} characters")),
            part: None,
            measure: None,
            line: self.line(n),
        });
        t.chars().take(MAX_TEXT_LEN).collect()
    }

    // --- pass 1: one part ------------------------------------------------------

    fn part(
        &mut self,
        index: usize,
        node: Node,
        name: String,
        instrument: Option<String>,
    ) -> Result<RawPart, ImportError> {
        let mut p = RawPart {
            name,
            instrument,
            staves: 1,
            transpose: None,
            events: Vec::new(),
            clefs: Vec::new(),
            measures: Vec::new(),
            harmony: Vec::new(),
        };
        // Ticks per division, from the latest <divisions>.
        let mut per_div = self.tpq;
        let max_ticks = MAX_WHOLES * 4 * self.tpq;
        for (mi, m) in node
            .children()
            .filter(|c| c.has_tag_name("measure"))
            .enumerate()
        {
            let mut raw = RawMeasure {
                line: self.line(m),
                implicit: m.attribute("implicit") == Some("yes"),
                ..RawMeasure::default()
            };
            let mut pos: i64 = 0;
            // Start of the last event, for chord notes, and whether it may take one.
            let mut last: Option<usize> = None;
            for c in m.children().filter(|c| c.is_element()) {
                let at = self.at(index, mi, c);
                match c.tag_name().name() {
                    "attributes" => self.attributes(c, at, pos, &mut p, &mut raw, &mut per_div),
                    "note" => {
                        self.note(c, at, &mut pos, &mut last, per_div, &mut p);
                        raw.end = raw.end.max(pos);
                    }
                    "backup" | "forward" => {
                        let backup = c.has_tag_name("backup");
                        // A backup past the start of the bar just goes to the start.
                        let d = if backup {
                            text(c, "duration")
                                .and_then(|t| t.parse::<i64>().ok())
                                .map(|d| d.max(0).saturating_mul(per_div))
                        } else {
                            self.duration(c, at, per_div)
                        };
                        let Some(d) = d else {
                            continue;
                        };
                        if backup {
                            pos = pos.saturating_sub(d).max(0);
                        } else {
                            pos += d;
                            raw.end = raw.end.max(pos);
                        }
                        last = None;
                    }
                    "direction" => {
                        let offset = child(c, "offset")
                            .and_then(|o| o.text())
                            .and_then(|t| t.trim().parse::<i64>().ok())
                            .unwrap_or(0);
                        self.direction(c, at, pos == 0 && offset == 0, &mut raw.tempo)
                    }
                    "harmony" => {
                        let offset = text(c, "offset")
                            .and_then(|t| t.parse::<i64>().ok())
                            .unwrap_or(0)
                            .saturating_mul(per_div);
                        if let Some(chord) = self.harmony(c, at) {
                            let t = pos.saturating_add(offset).clamp(0, max_ticks);
                            p.harmony.push((mi, t, chord, at));
                        }
                    }
                    "figured-bass" => self.lose(at, "figured bass", None),
                    "barline" => self.barline(c, at),
                    "sound" => {
                        if c.attribute("tempo").is_some() {
                            self.lose(at, "tempo", None);
                        }
                    }
                    "print" | "listening" | "grouping" | "link" | "bookmark" => {}
                    other => self.lose(at, other, None),
                }
                if pos > max_ticks {
                    self.lose(
                        at,
                        "bar too long to read",
                        Some(format!("longer than {MAX_WHOLES} whole notes")),
                    );
                    pos = max_ticks;
                }
            }
            raw.end = raw.end.min(max_ticks);
            p.measures.push(raw);
        }
        Ok(p)
    }

    /// A `<harmony>`: `Some(None)` for no chord, `Some(chord)`, or `None` (reported) if
    /// Playford cannot hold it.
    fn harmony(&mut self, n: Node, at: At) -> Option<Option<playford_theory::ChordSymbol>> {
        let name = |n: Node, tag: &str| -> Option<playford_theory::PitchName> {
            let r = child(n, tag)?;
            let step = text(r, &format!("{tag}-step"))?;
            let step = Step::ALL
                .into_iter()
                .find(|s| step.len() == 1 && step.starts_with(s.letter()))?;
            let alter = match text(r, &format!("{tag}-alter")) {
                None => 0,
                Some(a) => {
                    a.parse::<f64>()
                        .ok()
                        .filter(|a| a.fract() == 0.0 && a.abs() <= 2.0)? as i8
                }
            };
            Some(playford_theory::PitchName { step, alter })
        };
        let kind = text(n, "kind").unwrap_or("");
        if kind == "none" {
            return Some(None);
        }
        let Some(root) = name(n, "root") else {
            self.lose(
                at,
                "chord symbol",
                Some("one without a root (a numeral or function)".into()),
            );
            return None;
        };
        let mut added = Vec::new();
        for d in n.children().filter(|c| c.has_tag_name("degree")) {
            let value = text(d, "degree-value").and_then(|v| v.parse::<u8>().ok());
            let alter = text(d, "degree-alter")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            match (value, text(d, "degree-type")) {
                (Some(v), Some("add")) if alter.fract() == 0.0 && alter.abs() <= 2.0 => {
                    added.push((v, alter as i8))
                }
                _ => {
                    self.lose(
                        at,
                        "chord symbol",
                        Some(format!("a {kind} chord with a changed degree")),
                    );
                    return None;
                }
            }
        }
        let Some(quality) = super::harmony::quality(kind, &added) else {
            self.lose(
                at,
                "chord symbol",
                Some(format!("a chord of kind {kind:?}")),
            );
            return None;
        };
        let bass = if child(n, "bass").is_some() {
            match name(n, "bass") {
                Some(b) => Some(b),
                None => {
                    self.lose(at, "chord symbol", Some("its bass note".into()));
                    None
                }
            }
        } else {
            None
        };
        Some(Some(playford_theory::ChordSymbol {
            root,
            quality,
            bass,
        }))
    }

    /// A duration in ticks, or `None` (reported) if missing or unreadable.
    fn duration(&mut self, n: Node, at: At, per_div: i64) -> Option<i64> {
        let Some(t) = text(n, "duration") else {
            self.lose(at, "note or rest without a duration", None);
            return None;
        };
        let divs = match t.parse::<i64>() {
            Ok(v) if v >= 0 => v,
            _ => match t.parse::<f64>() {
                Ok(v) if v.is_finite() && v >= 0.0 => {
                    self.lose(at, "duration rounded", Some(format!("{t} divisions")));
                    v.round() as i64
                }
                _ => {
                    self.lose(at, "unreadable duration", Some(t.to_string()));
                    return None;
                }
            },
        };
        divs.checked_mul(per_div)
            .filter(|d| *d <= MAX_WHOLES * 4 * self.tpq)
            .or_else(|| {
                self.lose(at, "note too long to read", None);
                None
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn attributes(
        &mut self,
        n: Node,
        at: At,
        pos: i64,
        p: &mut RawPart,
        raw: &mut RawMeasure,
        per_div: &mut i64,
    ) {
        // Key and time changes belong at the start of a bar.
        let at_start = pos == 0;
        for c in n.children().filter(|c| c.is_element()) {
            let at = At {
                line: self.line(c),
                ..at
            };
            match c.tag_name().name() {
                "divisions" => {
                    // Checked when the tick base was worked out.
                    let v: i64 = c.text().unwrap_or("1").trim().parse().unwrap_or(1);
                    *per_div = self.tpq / v.max(1);
                }
                "key" => {
                    if c.attribute("number").is_some_and(|n| n != "1") {
                        continue; // one key per part; staff keys follow the first
                    }
                    let Some(fifths) = text(c, "fifths").and_then(|f| f.parse::<i8>().ok()) else {
                        self.lose(
                            at,
                            "key signature without sharps or flats (non-traditional key)",
                            None,
                        );
                        continue;
                    };
                    let mode = match text(c, "mode") {
                        Some("major" | "ionian") => Some(Mode::Major),
                        Some("minor" | "aeolian") => Some(Mode::Minor),
                        Some(m @ ("dorian" | "phrygian" | "lydian" | "mixolydian" | "locrian")) => {
                            self.lose(at, "mode of a key", Some(m.to_string()));
                            None
                        }
                        _ => None,
                    };
                    if !at_start {
                        self.lose(at, "key change in the middle of a bar", None);
                        continue;
                    }
                    raw.key = Some(KeySignature::new(fifths, mode));
                }
                "time" => {
                    if !at_start {
                        self.lose(at, "time signature change in the middle of a bar", None);
                        continue;
                    }
                    if child(c, "senza-misura").is_some() {
                        raw.time = Some(TimeMark::Free);
                        continue;
                    }
                    match self.time(c, at) {
                        Some(t) => raw.time = Some(TimeMark::Sig(t)),
                        None => self.lose(at, "unreadable time signature", None),
                    }
                }
                "staves" => {
                    let v: usize = c.text().unwrap_or("1").trim().parse().unwrap_or(1);
                    if v > MAX_STAVES {
                        self.lose(at, "staves past the fourth", Some(format!("{v} staves")));
                    }
                    p.staves = p.staves.max(v.clamp(1, MAX_STAVES));
                }
                "clef" => {
                    let staff: usize = c
                        .attribute("number")
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(1);
                    if staff == 0 || staff > MAX_STAVES {
                        continue;
                    }
                    let clef = self.clef(c, at);
                    p.clefs.push(RawClef {
                        measure: at.measure,
                        start: pos,
                        staff: staff - 1,
                        clef,
                    });
                }
                "transpose" => {
                    let num = |name| {
                        text(c, name)
                            .and_then(|t| t.parse::<i64>().ok())
                            .unwrap_or(0)
                            .clamp(-1000, 1000)
                    };
                    let octaves = num("octave-change");
                    let d = num("diatonic") + 7 * octaves;
                    let s = num("chromatic") + 12 * octaves;
                    let t = match (i8::try_from(d), i8::try_from(s)) {
                        (Ok(diatonic), Ok(chromatic)) => Transposition {
                            diatonic,
                            chromatic,
                        },
                        _ => {
                            self.lose(at, "transposition too large", None);
                            continue;
                        }
                    };
                    match p.transpose {
                        None => p.transpose = Some(t),
                        Some(old) if old != t => self.lose(at, "change of transposition", None),
                        Some(_) => {}
                    }
                }
                "directive" => self.lose(at, "text", None),
                // Display only.
                "staff-details" | "measure-style" | "instruments" | "part-symbol" | "for-part"
                | "footnote" | "level" => {}
                other => self.lose(at, other, None),
            }
        }
    }

    fn time(&mut self, n: Node, at: At) -> Option<TimeSignature> {
        let beats: Vec<&str> = n
            .children()
            .filter(|c| c.has_tag_name("beats"))
            .filter_map(|c| c.text())
            .collect();
        let types: Vec<&str> = n
            .children()
            .filter(|c| c.has_tag_name("beat-type"))
            .filter_map(|c| c.text())
            .collect();
        if beats.len() != 1 || types.len() != 1 {
            self.lose(
                at,
                "composite time signature",
                Some("read as its first part".into()),
            );
        }
        let b = beats.first()?.trim();
        let ty: u8 = types.first()?.trim().parse().ok()?;
        // Additive numerators such as 3+2 are summed.
        let mut sum: u32 = 0;
        for piece in b.split('+') {
            sum = sum.checked_add(piece.trim().parse::<u32>().ok()?)?;
        }
        if b.contains('+') {
            self.lose(
                at,
                "beat grouping in a time signature",
                Some(format!("{b}/{ty}, read as {sum}/{ty}")),
            );
        }
        let t = TimeSignature::new(u8::try_from(sum).ok()?, ty);
        t.check().ok()?;
        Some(t)
    }

    fn clef(&mut self, n: Node, at: At) -> Clef {
        let sign = text(n, "sign").unwrap_or("G");
        let line: Option<i32> = text(n, "line").and_then(|l| l.parse().ok());
        let octave: i32 = text(n, "clef-octave-change")
            .and_then(|l| l.parse().ok())
            .unwrap_or(0);
        let (clef, exact) = match (sign, line, octave) {
            ("G", None | Some(2), 0) => (Clef::Treble, true),
            ("G", None | Some(2), -1) => (Clef::Treble8vb, true),
            ("F", None | Some(4), 0) => (Clef::Bass, true),
            ("C", None | Some(3), 0) => (Clef::Alto, true),
            ("C", Some(4), 0) => (Clef::Tenor, true),
            ("percussion", _, _) => (Clef::Percussion, true),
            ("G", _, _) => (Clef::Treble, false),
            ("F", _, _) => (Clef::Bass, false),
            ("C", _, _) => (Clef::Alto, false),
            _ => (Clef::Treble, false),
        };
        if !exact {
            let mut desc = sign.to_string();
            if let Some(l) = line {
                desc += &format!(" on line {l}");
            }
            if octave != 0 {
                desc += &format!(", octave change {octave}");
            }
            self.lose(
                at,
                "clef",
                Some(format!("{desc}, read as {clef:?}").to_lowercase()),
            );
        }
        clef
    }

    fn note(
        &mut self,
        n: Node,
        at: At,
        pos: &mut i64,
        last: &mut Option<usize>,
        per_div: i64,
        p: &mut RawPart,
    ) {
        if child(n, "grace").is_some() {
            self.lose(at, "grace note", None);
            return;
        }
        let chord = child(n, "chord").is_some();
        let Some(dur) = self.duration(n, at, per_div) else {
            return;
        };
        let start = match (chord, *last) {
            (true, Some(i)) => p.events[i].start,
            _ => *pos,
        };
        if !chord {
            *pos += dur;
        }
        if child(n, "cue").is_some() {
            self.lose(at, "cue note", None);
            if !chord {
                *last = None;
            }
            return;
        }
        let staff: usize = text(n, "staff").and_then(|s| s.parse().ok()).unwrap_or(1);
        if staff == 0 || staff > MAX_STAVES {
            self.lose(at, "note on a staff past the fourth", None);
            return;
        }
        p.staves = p.staves.max(staff);
        let voice = text(n, "voice").unwrap_or("1").to_string();

        // Pitch or rest.
        let mut rest = None;
        let mut pitch = None;
        if child(n, "rest").is_some() {
            rest = Some(n.attribute("print-object") == Some("no"));
        } else if let Some(pn) = child(n, "pitch") {
            pitch = self.pitch(pn, at, "step", "octave", true);
        } else if let Some(un) = child(n, "unpitched") {
            pitch = self.pitch(un, at, "display-step", "display-octave", false);
        }
        if rest.is_none() && pitch.is_none() {
            return; // reported
        }

        let value = text(n, "type").and_then(|t| {
            let b = base_value(t);
            if b.is_none() {
                self.lose(at, "note value Playford does not have", Some(t.to_string()));
            }
            b
        });
        let dots = n.children().filter(|c| c.has_tag_name("dot")).count();
        // With impossible dots the written type is ignored: the duration decides.
        let value = value
            .map(|b| NoteValue::new(b, dots.min(255) as u8))
            .filter(|v| v.check().is_ok());
        let tuplet = child(n, "time-modification").and_then(|tm| {
            let a = text(tm, "actual-notes")?.parse::<u8>().ok()?;
            let nn = text(tm, "normal-notes")?.parse::<u8>().ok()?;
            let unit = text(tm, "normal-type").and_then(base_value).map(|b| {
                let dots = tm
                    .children()
                    .filter(|c| c.has_tag_name("normal-dot"))
                    .count();
                NoteValue::new(b, dots.min(3) as u8)
            });
            (a > 0 && nn > 0 && a != nn).then_some((a, nn, unit))
        });

        // Ties, slurs and the rest of the notations.
        let mut tie_start = n
            .children()
            .any(|c| c.has_tag_name("tie") && c.attribute("type") == Some("start"));
        let mut slurs = Vec::new();
        let mut bracket = (false, false);
        for no in n.children().filter(|c| c.has_tag_name("notations")) {
            for c in no.children().filter(|c| c.is_element()) {
                let at = At {
                    line: self.line(c),
                    ..at
                };
                match c.tag_name().name() {
                    "tied" => tie_start |= c.attribute("type") == Some("start"),
                    "slur" => {
                        if let Some(kind @ ("start" | "stop")) = c.attribute("type") {
                            let number = c.attribute("number").unwrap_or("1").to_string();
                            slurs.push((kind == "start", number));
                        }
                    }
                    "tuplet" => match c.attribute("type") {
                        Some("start") => bracket.0 = true,
                        Some("stop") => bracket.1 = true,
                        _ => {}
                    },
                    "footnote" | "level" => {}
                    "articulations" | "ornaments" | "technical" => {
                        let what = match c.tag_name().name() {
                            "articulations" => "articulation",
                            "ornaments" => "ornament",
                            _ => "technical mark",
                        };
                        for m in c.children().filter(|m| m.is_element()) {
                            if what == "ornament" && m.has_tag_name("accidental-mark") {
                                continue; // belongs to the ornament before it
                            }
                            self.lose(at, what, Some(m.tag_name().name().replace('-', " ")));
                        }
                    }
                    "dynamics" => self.lose(at, "dynamics", dynamics_text(c)),
                    "fermata" => self.lose(at, "fermata", None),
                    "arpeggiate" | "non-arpeggiate" => self.lose(at, "arpeggio", None),
                    "glissando" | "slide" => self.lose(at, "glissando", None),
                    other => self.lose(at, &other.replace('-', " "), None),
                }
            }
        }
        if child(n, "lyric").is_some() {
            self.lose(at, "lyrics", None);
        }

        let line = at.line;
        if chord && let Some(i) = *last {
            let ev = &mut p.events[i];
            if let (Some(pitch), None) = (pitch, ev.rest) {
                ev.notes.push(RawNote {
                    pitch,
                    tie_start,
                    slurs,
                    line,
                });
                return;
            }
        }
        p.events.push(RawEvent {
            measure: at.measure,
            start,
            dur,
            staff: staff - 1,
            voice,
            line,
            rest,
            notes: pitch
                .map(|pitch| RawNote {
                    pitch,
                    tie_start,
                    slurs,
                    line,
                })
                .into_iter()
                .collect(),
            value,
            tuplet,
            bracket,
        });
        *last = Some(p.events.len() - 1);
    }

    fn pitch(
        &mut self,
        n: Node,
        at: At,
        step_name: &str,
        octave_name: &str,
        required: bool,
    ) -> Option<SpelledPitch> {
        let step = match text(n, step_name) {
            Some(s) => Step::ALL
                .into_iter()
                .find(|st| st.letter().to_string() == s),
            None if !required => Some(Step::B),
            None => None,
        };
        let octave = match text(n, octave_name) {
            Some(o) => o.parse::<i8>().ok(),
            None if !required => Some(4),
            None => None,
        };
        let alter = match text(n, "alter") {
            None => Some(0),
            Some(a) => match a.parse::<i8>() {
                Ok(v) => Some(v),
                Err(_) => a.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| {
                    self.lose(at, "microtone", Some(format!("alteration {a}, rounded")));
                    v.round().clamp(-3.0, 3.0) as i8
                }),
            },
        };
        let (Some(step), Some(octave), Some(alter)) = (step, octave, alter) else {
            self.lose(at, "unreadable pitch", None);
            return None;
        };
        let p = SpelledPitch::new(step, alter, octave);
        if let Err(e) = p.check() {
            self.lose(at, "pitch Playford cannot hold", Some(e));
            return None;
        }
        Some(p)
    }

    /// Reads a direction. A tempo mark at the start of a bar is kept in `tempo`, with
    /// the direction's words as its text; everything else is reported as lost.
    /// The tempo a direction marks: its metronome mark (one beat unit and a whole
    /// number a minute), or failing that its playback tempo in quarter notes a minute.
    /// Words in the direction become the tempo's text.
    fn tempo_mark(&self, n: Node) -> Option<Tempo> {
        let metronome = n.descendants().find(|d| d.has_tag_name("metronome"));
        let mut tempo = match metronome {
            Some(m) => {
                let units: Vec<Node> = m
                    .children()
                    .filter(|c| c.has_tag_name("beat-unit"))
                    .collect();
                if units.len() != 1 {
                    return None;
                }
                let base = base_value(units[0].text()?.trim())?;
                let dots = m
                    .children()
                    .filter(|c| c.has_tag_name("beat-unit-dot"))
                    .count();
                let per_minute: u16 = text(m, "per-minute")?.trim().parse().ok()?;
                Tempo::new(NoteValue::new(base, u8::try_from(dots).ok()?), per_minute)
            }
            None => {
                let quarters: f64 = child(n, "sound")?.attribute("tempo")?.trim().parse().ok()?;
                if !quarters.is_finite() || quarters < 1.0 {
                    return None;
                }
                Tempo::new(
                    NoteValue::plain(BaseValue::Quarter),
                    quarters.round().min(1000.0) as u16,
                )
            }
        };
        let words: Vec<String> = n
            .descendants()
            .filter(|d| d.has_tag_name("words"))
            .filter_map(|w| w.text().map(clean))
            .filter(|t| !t.is_empty())
            .collect();
        if !words.is_empty() {
            let text: String = words
                .join(" ")
                .chars()
                .take(playford_core::MAX_TEXT_LEN)
                .collect();
            tempo.text = Some(text);
        }
        tempo.check().ok()?;
        Some(tempo)
    }

    fn direction(&mut self, n: Node, at: At, at_start: bool, tempo: &mut Option<Tempo>) {
        let mark = self.tempo_mark(n);
        let kept = match mark {
            Some(t) if at_start && tempo.is_none() => {
                *tempo = Some(t);
                true
            }
            Some(t) => {
                let why = if at_start {
                    "a second tempo mark at the start of the bar"
                } else {
                    "a tempo mark after the start of a bar"
                };
                self.lose(
                    at,
                    "tempo",
                    Some(format!("{why} ({})", playford_core::tempo_words(&t))),
                );
                true
            }
            None => false,
        };
        for dt in n.children().filter(|c| c.has_tag_name("direction-type")) {
            for c in dt.children().filter(|c| c.is_element()) {
                let at = At {
                    line: self.line(c),
                    ..at
                };
                let (what, detail) = match c.tag_name().name() {
                    "dynamics" => ("dynamics", dynamics_text(c)),
                    "wedge" => match c.attribute("type") {
                        Some("stop" | "continue") => continue,
                        t => ("hairpin", t.map(str::to_string)),
                    },
                    "words" if kept => continue,
                    "metronome" if kept => continue,
                    "words" => ("text", c.text().map(clean).filter(|t| !t.is_empty())),
                    "metronome" => ("tempo mark", None),
                    "rehearsal" => ("rehearsal mark", c.text().map(clean)),
                    "segno" | "coda" => ("segno or coda", None),
                    "pedal" => match c.attribute("type") {
                        Some("stop" | "continue" | "change") => continue,
                        _ => ("pedal marking", None),
                    },
                    "octave-shift" => match c.attribute("type") {
                        Some("stop" | "continue") => continue,
                        _ => ("octave line", None),
                    },
                    "dashes" | "bracket" => match c.attribute("type") {
                        Some("stop" | "continue") => continue,
                        _ => ("line", None),
                    },
                    // Display only.
                    "image" | "other-direction" if c.text().is_none_or(|t| t.trim().is_empty()) => {
                        continue;
                    }
                    other => (other, None),
                };
                self.lose(at, &what.replace('-', " "), detail);
            }
        }
        if !kept
            && let Some(s) = child(n, "sound")
            && s.attribute("tempo").is_some()
            && !n.descendants().any(|d| d.has_tag_name("metronome"))
        {
            self.lose(
                at,
                "tempo",
                s.attribute("tempo").map(|t| format!("{t} per minute")),
            );
        }
    }

    fn barline(&mut self, n: Node, at: At) {
        for c in n.children().filter(|c| c.is_element()) {
            let at = At {
                line: self.line(c),
                ..at
            };
            match c.tag_name().name() {
                "repeat" => self.lose(at, "repeat", c.attribute("direction").map(str::to_string)),
                "ending" => {
                    if c.attribute("type") == Some("start") {
                        self.lose(
                            at,
                            "ending (volta)",
                            c.attribute("number").map(str::to_string),
                        );
                    }
                }
                "fermata" => self.lose(at, "fermata", None),
                "segno" | "coda" => self.lose(at, "segno or coda", None),
                // Bar line style is display; a final or double bar is not kept either.
                "bar-style" | "footnote" | "level" | "wavy-line" => {}
                other => self.lose(at, other, None),
            }
        }
    }

    // --- pass 2 and 3 --------------------------------------------------------------

    /// Chord symbols from every part become harmony spans, each lasting until the next
    /// symbol in any part or the end of the score. Where parts have symbols at the same
    /// time, the top one counts.
    fn chords(
        &mut self,
        parts: &[RawPart],
        shapes: &[Shape],
        ids: &mut IdAllocator,
        builder: &mut ScoreBuilder,
    ) {
        let mut starts = Vec::with_capacity(shapes.len());
        let mut t = 0i64;
        for s in shapes {
            starts.push(t);
            t += s.len;
        }
        let total = t;
        let mut marks: Vec<(i64, Option<playford_theory::ChordSymbol>, At)> = Vec::new();
        // The first chord symbol at a time is kept, whichever part it is in.
        let mut taken: HashSet<i64> = HashSet::new();
        for p in parts {
            let model_t = p
                .transpose
                .map_or(Transposition::default(), |x| Transposition {
                    diatonic: x.diatonic.saturating_neg(),
                    chromatic: x.chromatic.saturating_neg(),
                });
            for (mi, ticks, chord, at) in &p.harmony {
                let Some(start) = starts.get(*mi) else {
                    continue;
                };
                let time = (start + ticks.min(&shapes[*mi].len)).min(total);
                if !taken.insert(time) {
                    continue;
                }
                let chord = chord.map(|c| playford_theory::ChordSymbol {
                    root: super::harmony::concert(c.root, model_t),
                    quality: c.quality,
                    bass: c.bass.map(|b| super::harmony::concert(b, model_t)),
                });
                marks.push((time, chord, *at));
            }
        }
        marks.sort_by_key(|(t, _, _)| *t);
        let tpq = self.tpq;
        let point = |t: i64, end: bool| -> TimePoint {
            let k = if end {
                starts.partition_point(|s| *s < t).saturating_sub(1)
            } else {
                starts.partition_point(|s| *s <= t).saturating_sub(1)
            };
            TimePoint {
                measure: shapes[k].id,
                offset: Fraction::new(t - starts[k], 4 * tpq),
            }
        };
        for (k, (t, chord, at)) in marks.iter().enumerate() {
            let Some(chord) = chord else { continue };
            let end = marks.get(k + 1).map_or(total, |m| m.0);
            if *t >= end || *t >= total {
                continue;
            }
            let (start, end) = (point(*t, false), point(end, true));
            if !on_harmony_grid(start.offset) || !on_harmony_grid(end.offset) {
                self.lose(
                    *at,
                    "chord symbol",
                    Some("at a point Playford's harmony grid does not have".into()),
                );
                continue;
            }
            builder.add_annotation(Annotation {
                id: ids.annotation(),
                kind: AnnotationKind::Harmony(HarmonySpan {
                    start,
                    end,
                    harmony: Harmony {
                        symbol: chord.to_string(),
                        ..Harmony::default()
                    },
                }),
            });
        }
    }

    fn build(
        &mut self,
        meta: Metadata,
        parts: Vec<RawPart>,
        count: usize,
    ) -> Result<Imported, ImportError> {
        let mut ids = IdAllocator::starting_at(1);
        let mut builder = ScoreBuilder::new();
        builder.set_metadata(meta);
        let mut staff_ids: Vec<Vec<StaffId>> = Vec::new();
        for p in &parts {
            let xml_t = p.transpose.unwrap_or_default();
            let part_id = ids.part();
            let staves: Vec<Staff> = (0..p.staves)
                .map(|s| Staff {
                    id: ids.staff(),
                    part: part_id,
                    clef: p
                        .clefs
                        .iter()
                        .find(|c| c.staff == s && c.measure == 0 && c.start == 0)
                        .map_or(Clef::Treble, |c| c.clef),
                })
                .collect();
            staff_ids.push(staves.iter().map(|s| s.id).collect());
            let model_t = Transposition {
                diatonic: xml_t.diatonic.saturating_neg(),
                chromatic: xml_t.chromatic.saturating_neg(),
            };
            builder.add_part(
                Part {
                    id: part_id,
                    name: p.name.clone(),
                    instrument: p.instrument.clone(),
                    transposition: model_t,
                    staves: Vector::new(),
                },
                staves,
            );
        }
        let shapes = self.shapes(&parts, count, &mut ids);
        for (i, s) in shapes.iter().enumerate() {
            // The top part with a tempo mark in this bar gives it.
            let tempo = parts
                .iter()
                .find_map(|p| p.measures.get(i).and_then(|m| m.tempo.clone()));
            for (pi, p) in parts.iter().enumerate() {
                if let Some(m) = p.measures.get(i)
                    && let Some(t) = &m.tempo
                    && Some(t) != tempo.as_ref()
                {
                    let at = At {
                        part: pi,
                        measure: i,
                        line: m.line,
                    };
                    self.lose(
                        at,
                        "tempo",
                        Some(format!(
                            "a different tempo mark from a part above ({})",
                            playford_core::tempo_words(t)
                        )),
                    );
                }
            }
            builder.add_measure(Measure {
                tempo,
                id: s.id,
                kind: s.kind,
                time: s.time_set,
                key: s.key_set,
            });
        }

        for (pi, p) in parts.iter().enumerate() {
            self.part_music(pi, p, &shapes, &staff_ids[pi], &mut ids, &mut builder)?;
        }
        self.chords(&parts, &shapes, &mut ids, &mut builder);

        let losses = self.finish_losses(&parts, &shapes);
        let doc = builder.finish(ids.peek()).map_err(|problems| ImportError {
            message: format!(
                "the imported score did not come out valid (a bug in the importer): {}",
                problems
                    .iter()
                    .take(5)
                    .map(|p| p.message.clone())
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            line: None,
        })?;
        Ok(Imported {
            document: doc,
            losses,
        })
    }

    /// Settles every measure's time, key, kind and length across the parts.
    fn shapes(&mut self, parts: &[RawPart], count: usize, ids: &mut IdAllocator) -> Vec<Shape> {
        let mut out = Vec::with_capacity(count);
        let mut time = DEFAULT_TIME;
        let mut key = DEFAULT_KEY;
        let mut free = false;
        let mut prev_free = false;
        // Parts whose staves are all percussion do not decide keys.
        let percussion: Vec<bool> = parts
            .iter()
            .map(|p| {
                (0..p.staves).all(|s| {
                    p.clefs
                        .iter()
                        .find(|c| c.staff == s && c.measure == 0 && c.start == 0)
                        .is_some_and(|c| c.clef == Clef::Percussion)
                })
            })
            .collect();
        for m in 0..count {
            let at = |pi: usize| At {
                part: pi,
                measure: m,
                line: parts[pi].measures.get(m).map_or(0, |r| r.line),
            };
            // Time: the first part that states one decides; the others must agree.
            let mut time_set = None;
            let marks: Vec<(usize, TimeMark)> = parts
                .iter()
                .enumerate()
                .filter_map(|(i, p)| Some((i, p.measures.get(m)?.time?)))
                .collect();
            if let Some(&(_, mark)) = marks.first() {
                if let Some(&(pi, _)) = marks.iter().find(|(_, t)| *t != mark) {
                    self.lose(at(pi), "time signature that differs between parts", None);
                }
                match mark {
                    TimeMark::Free => free = true,
                    TimeMark::Sig(t) => {
                        free = false;
                        // After free bars the meter is restated; a restatement of
                        // the meter in force is not a change.
                        if !(prev_free && t == time) {
                            time_set = Some(t);
                        }
                        time = t;
                    }
                }
            }
            if m == 0 {
                time_set = Some(time);
            }

            // Key, in concert pitch.
            let mut key_set = None;
            let keys: Vec<(usize, KeySignature)> = parts
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let k = p.measures.get(m)?.key?;
                    Some((i, concert_key(k, p.transpose.unwrap_or_default())))
                })
                .collect();
            let decider = keys
                .iter()
                .find(|(i, _)| !percussion[*i])
                .or(keys.first())
                .copied();
            if let Some((_, k)) = decider {
                for (pi, other) in &keys {
                    if !percussion[*pi] && other.fifths != k.fifths {
                        self.lose(at(*pi), "key signature that differs between parts", None);
                        break;
                    }
                }
                let fixed = KeySignature::new(
                    match k.fifths {
                        f if f > 7 => f - 12,
                        f if f < -7 => f + 12,
                        f => f,
                    },
                    k.mode,
                );
                if fixed.check().is_err() {
                    self.lose(
                        at(decider.unwrap().0),
                        "key signature Playford cannot hold",
                        Some(format!("{} fifths", k.fifths)),
                    );
                } else {
                    key_set = Some(fixed);
                    key = fixed;
                }
            }
            if m == 0 {
                key_set = Some(key);
            }

            // Length and kind, from the longest part.
            let bar = self.ticks(time.bar_length());
            let content = parts
                .iter()
                .filter_map(|p| p.measures.get(m).map(|r| r.end))
                .max()
                .unwrap_or(0);
            let (kind, len) = if free {
                let len = if content > 0 { content } else { bar };
                (
                    MeasureKind::Free {
                        length: self.whole(len),
                    },
                    len,
                )
            } else if content == 0 || content == bar {
                (MeasureKind::Regular, bar)
            } else if m == 0
                && content < bar
                && parts
                    .iter()
                    .any(|p| p.measures.first().is_some_and(|r| r.implicit))
            {
                (
                    MeasureKind::Pickup {
                        length: self.whole(content),
                    },
                    content,
                )
            } else {
                (
                    MeasureKind::Irregular {
                        length: self.whole(content),
                    },
                    content,
                )
            };
            // A bar must be a length rests can fill: an odd length (from odd durations)
            // is rounded up to the next 128th.
            let fillable = |len: i64, kind: &MeasureKind| {
                let phase = match kind {
                    MeasureKind::Pickup { length } => time.bar_length() - *length,
                    _ => Fraction::ZERO,
                };
                let len = self.whole(len);
                filler_rests(time, len, phase, Fraction::ZERO, len).is_some()
            };
            let (kind, len) = if fillable(len, &kind) {
                (kind, len)
            } else {
                let step = self.tpq / 32;
                let rounded = (len + step - 1) / step * step;
                let length = self.whole(rounded);
                self.lose(
                    at(0),
                    "bar length rounded",
                    Some(format!("{} to {length} of a whole note", self.whole(len))),
                );
                let kind = match kind {
                    MeasureKind::Free { .. } => MeasureKind::Free { length },
                    MeasureKind::Pickup { .. } if length < time.bar_length() => {
                        MeasureKind::Pickup { length }
                    }
                    _ if length == time.bar_length() => MeasureKind::Regular,
                    _ => MeasureKind::Irregular { length },
                };
                (kind, rounded)
            };
            prev_free = free;
            out.push(Shape {
                id: ids.measure(),
                time,
                len,
                kind,
                time_set,
                key_set,
            });
        }
        out
    }

    /// Pass 3 for one part: voices, events, tuplets, ties, slurs and clefs.
    fn part_music(
        &mut self,
        pi: usize,
        p: &RawPart,
        shapes: &[Shape],
        staves: &[StaffId],
        ids: &mut IdAllocator,
        builder: &mut ScoreBuilder,
    ) -> Result<(), ImportError> {
        let xml_t = p.transpose.unwrap_or_default();
        let voice_of = self.voices(pi, p);

        // Bucket the events by staff, voice and measure, in document order.
        let mut buckets: BTreeMap<(usize, u8, usize), Vec<&RawEvent>> = BTreeMap::new();
        for e in &p.events {
            let Some(&v) = voice_of.get(&(e.staff, e.voice.clone())) else {
                continue; // reported
            };
            if e.measure < shapes.len() {
                buckets.entry((e.staff, v, e.measure)).or_default().push(e);
            }
        }

        let mut tuplets: Vec<Tup> = Vec::new();
        let mut voices: BTreeMap<(usize, u8, usize), Vec<Ev>> = BTreeMap::new();
        for (&(staff, voice, m), evs) in &buckets {
            let at = At {
                part: pi,
                measure: m,
                line: evs.first().map_or(0, |e| e.line),
            };
            let made = self.bar(evs, &shapes[m], xml_t, at, ids, &mut tuplets);
            // One bar of one voice holds at most a few thousand events (its length
            // in 128ths), so counting after each bar keeps memory bounded.
            self.events += made.len();
            if self.events > self.max_events {
                return Err(too_big(format!(
                    "the score has more than {} notes, chords and rests; Playford holds at most that many",
                    self.max_events
                )));
            }
            voices.insert((staff, voice, m), made);
        }

        // Ties: to the very next event of the voice.
        let keys: Vec<(usize, u8, usize)> = voices.keys().copied().collect();
        let mut order: Vec<(usize, u8, usize, usize)> = Vec::new();
        for k in &keys {
            for i in 0..voices[k].len() {
                order.push((k.0, k.1, k.2, i));
            }
        }
        for (n, &(s, v, m, i)) in order.iter().enumerate() {
            let ties: Vec<(usize, SpelledPitch, u32)> = voices[&(s, v, m)][i]
                .notes
                .iter()
                .enumerate()
                .filter(|(_, nt)| nt.tie_start && nt.tie_to.is_none())
                .map(|(k, nt)| (k, nt.pitch, nt.line))
                .collect();
            if ties.is_empty() {
                continue;
            }
            // The next event in the same staff and voice, in this bar or the next.
            // Every voice fills its bar, so the last event of a bar is followed by the
            // first of the next bar, if the voice is there.
            let next = order.get(n + 1).filter(|&&(s2, v2, m2, i2)| {
                s2 == s && v2 == v && (m2 == m || (m2 == m + 1 && i2 == 0))
            });
            let mut taken: HashSet<NoteId> = HashSet::new();
            for (k, pitch, line) in ties {
                let target = next.and_then(|&(s2, v2, m2, i2)| {
                    let nx = &voices[&(s2, v2, m2)][i2];
                    nx.notes
                        .iter()
                        .find(|t| !taken.contains(&t.id) && t.pitch == pitch)
                        .or_else(|| {
                            nx.notes
                                .iter()
                                .find(|t| !taken.contains(&t.id) && t.pitch.midi() == pitch.midi())
                        })
                        .map(|t| t.id)
                });
                match target {
                    Some(t) => {
                        taken.insert(t);
                        voices.get_mut(&(s, v, m)).expect("key")[i].notes[k].tie_to = Some(t);
                    }
                    None => self.lose(
                        At {
                            part: pi,
                            measure: m,
                            line,
                        },
                        "tie with no matching next note",
                        Some(format!("{pitch}")),
                    ),
                }
            }
        }

        // Slurs, paired by number in document order.
        let slurs = self.slurs(pi, &voices);

        // Clef changes, moved to where an event starts.
        let clefs = self.clef_changes(p, shapes, &voices);

        // Hand everything to the builder.
        for ((staff, voice, m), evs) in voices {
            let loc = EventLoc {
                staff: staves[staff],
                measure: shapes[m].id,
                voice,
            };
            builder.add_voice(loc);
            for ev in evs {
                let kind = if ev.notes.is_empty() {
                    EventKind::Rest
                } else {
                    EventKind::Pitched {
                        notes: ev
                            .notes
                            .iter()
                            .map(|n| Note {
                                id: n.id,
                                pitch: n.pitch,
                                tie_to: n.tie_to,
                            })
                            .collect(),
                    }
                };
                builder.add_event(
                    loc,
                    Event {
                        id: ev.id,
                        value: ev.value,
                        tuplet: ev.tuplet.map(|t| tuplets[t].id),
                        kind,
                        explicit: ev.explicit,
                    },
                );
            }
        }
        for t in tuplets {
            builder.add_tuplet(Tuplet {
                id: t.id,
                actual: t.actual,
                normal: t.normal,
                unit: t.unit,
                events: t.events.into_iter().collect(),
            });
        }
        for (staff, m, offset, clef) in clefs {
            builder.add_clef_change(staves[staff], shapes[m].id, offset, clef);
        }
        for (start, end) in slurs {
            builder.add_slur(Slur {
                id: ids.slur(),
                start,
                end,
            });
        }
        Ok(())
    }

    /// Maps each (staff, MusicXML voice) of a part to a voice 1 to 4 of that staff.
    /// Voices numbered the common way (1 to 4 on the first staff, 5 to 8 on the
    /// second, and so on) keep their place; the others take the lowest free numbers in
    /// the order they appear.
    fn voices(&mut self, pi: usize, p: &RawPart) -> HashMap<(usize, String), u8> {
        let mut seen: Vec<(usize, &str, &RawEvent)> = Vec::new();
        let mut known: HashSet<(usize, &str)> = HashSet::new();
        for e in &p.events {
            if known.insert((e.staff, e.voice.as_str())) {
                seen.push((e.staff, e.voice.as_str(), e));
            }
        }
        let mut out = HashMap::new();
        let mut used: HashMap<usize, HashSet<u8>> = HashMap::new();
        let mut rest = Vec::new();
        for &(staff, v, e) in &seen {
            match v.parse::<usize>() {
                Ok(n) if n >= 1 && (n - 1) / 4 == staff => {
                    let voice = ((n - 1) % 4 + 1) as u8;
                    used.entry(staff).or_default().insert(voice);
                    out.insert((staff, v.to_string()), voice);
                }
                _ => rest.push((staff, v, e)),
            }
        }
        for (staff, v, e) in rest {
            let taken = used.entry(staff).or_default();
            match (1..=MAX_VOICES).find(|n| !taken.contains(n)) {
                Some(n) => {
                    taken.insert(n);
                    out.insert((staff, v.to_string()), n);
                }
                None => self.lose(
                    At {
                        part: pi,
                        measure: e.measure,
                        line: e.line,
                    },
                    "voice past the fourth on a staff",
                    Some(format!("voice {v}, left out")),
                ),
            }
        }
        out
    }

    /// One voice of one bar as events. Every event and tuplet gets its IDs here.
    fn bar(
        &mut self,
        evs: &[&RawEvent],
        shape: &Shape,
        xml_t: Transposition,
        at: At,
        ids: &mut IdAllocator,
        tuplets: &mut Vec<Tup>,
    ) -> Vec<Ev> {
        // Tuplets made for this bar, dropped again if the bar is given up.
        let first_tuplet = tuplets.len();
        let mut sorted: Vec<&RawEvent> = evs.to_vec();
        sorted.sort_by_key(|e| e.start);
        let mut items: Vec<Item> = Vec::new();
        let mut cursor = 0;
        for e in sorted {
            let at = At { line: e.line, ..at };
            if e.rest == Some(true) || e.dur == 0 {
                continue; // an invisible rest is a gap
            }
            if e.start < cursor {
                self.lose(at, "note overlapping another in the same voice", None);
                continue;
            }
            if e.start + e.dur > shape.len {
                self.lose(at, "note running past the bar line", None);
                continue;
            }
            if e.start > cursor {
                items.push(Item::Gap(cursor, e.start));
            }
            items.push(Item::Ev(e));
            cursor = e.start + e.dur;
        }
        if cursor < shape.len {
            items.push(Item::Gap(cursor, shape.len));
        }

        // Tuplet runs: consecutive events with the same ratio.
        let mut out: Vec<Ev> = Vec::new();
        let mut k = 0;
        while k < items.len() {
            match &items[k] {
                Item::Gap(a, b) => {
                    if !self.gap(*a, *b, shape, &mut out, ids) {
                        self.lose(
                            at,
                            "voice that could not be read in this bar",
                            Some("a gap no rests fill".into()),
                        );
                        tuplets.truncate(first_tuplet);
                        return Vec::new();
                    }
                    k += 1;
                }
                Item::Ev(e) if e.tuplet.is_some() => {
                    let ratio = e.tuplet.map(|(a, n, _)| (a, n));
                    let mut run = Vec::new();
                    while let Some(Item::Ev(e2)) = items.get(k) {
                        if e2.tuplet.map(|(a, n, _)| (a, n)) != ratio {
                            break;
                        }
                        run.push(*e2);
                        k += 1;
                    }
                    if !self.tuplet_run(&run, xml_t, at, ids, tuplets, &mut out) {
                        let (a, b) = (run[0].start, run.last().map_or(0, |e| e.start + e.dur));
                        self.lose(at, "tuplet that could not be read", Some("left out".into()));
                        if !self.gap(a, b, shape, &mut out, ids) {
                            self.lose(at, "voice that could not be read in this bar", None);
                            tuplets.truncate(first_tuplet);
                            return Vec::new();
                        }
                    }
                }
                Item::Ev(e) => {
                    if !self.plain(e, xml_t, at, ids, &mut out)
                        && !self.gap(e.start, e.start + e.dur, shape, &mut out, ids)
                    {
                        self.lose(at, "voice that could not be read in this bar", None);
                        tuplets.truncate(first_tuplet);
                        return Vec::new();
                    }
                    k += 1;
                }
            }
        }

        // Rests that are not where Playford would put them stay explicit: each run of
        // rests is compared with Playford's grouping of the same span.
        let mut i = 0;
        while i < out.len() {
            let real_rest = |e: &Ev| e.notes.is_empty() && !e.filler && e.tuplet.is_none();
            if !real_rest(&out[i]) {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < out.len() && real_rest(&out[j]) {
                j += 1;
            }
            let from = out[i].start;
            let to = out[j - 1].start + out[j - 1].value.length();
            let values: Vec<NoteValue> = out[i..j].iter().map(|e| e.value).collect();
            let grouped = filler_rests(shape.time, self.whole(shape.len), shape.phase(), from, to)
                .is_some_and(|want| want == values);
            for e in &mut out[i..j] {
                e.explicit = !grouped;
                e.filler = grouped;
            }
            i = j;
        }

        // Regroup each run of filler rests as the builder will, so their starts are
        // final (clef changes may sit on them).
        let mut done: Vec<Ev> = Vec::with_capacity(out.len());
        let mut rest = out.into_iter().peekable();
        while let Some(e) = rest.next() {
            if !e.filler {
                done.push(e);
                continue;
            }
            let mut run = vec![e];
            while let Some(next) = rest.next_if(|n| n.filler) {
                run.push(next);
            }
            let from = run[0].start;
            let to = run[run.len() - 1].start + run[run.len() - 1].value.length();
            match filler_rests(shape.time, self.whole(shape.len), shape.phase(), from, to) {
                Some(values) => {
                    let mut pos = from;
                    for (k, v) in values.into_iter().enumerate() {
                        done.push(Ev {
                            id: run.get(k).map_or_else(|| ids.event(), |e| e.id),
                            value: v,
                            tuplet: None,
                            notes: Vec::new(),
                            explicit: false,
                            filler: true,
                            start: pos,
                        });
                        pos += v.length();
                    }
                }
                None => done.extend(run),
            }
        }
        done
    }

    /// Filler rests for a gap; false if none fill it.
    fn gap(&self, a: i64, b: i64, shape: &Shape, out: &mut Vec<Ev>, ids: &mut IdAllocator) -> bool {
        let (from, to) = (self.whole(a), self.whole(b));
        let Some(values) = filler_rests(shape.time, self.whole(shape.len), shape.phase(), from, to)
        else {
            return false;
        };
        let mut pos = from;
        for v in values {
            out.push(Ev {
                id: ids.event(),
                value: v,
                tuplet: None,
                notes: Vec::new(),
                explicit: false,
                filler: true,
                start: pos,
            });
            pos += v.length();
        }
        true
    }

    /// An event's notes in concert pitch, and the unisons left out.
    fn notes(
        &self,
        e: &RawEvent,
        xml_t: Transposition,
        ids: &mut IdAllocator,
    ) -> (Vec<Nt>, Vec<(SpelledPitch, u32)>) {
        let mut out: Vec<Nt> = Vec::new();
        let mut dup = Vec::new();
        for (k, n) in e.notes.iter().enumerate() {
            let pitch = written_pitch(n.pitch, xml_t);
            if out.iter().any(|o| o.pitch == pitch) {
                dup.push((pitch, n.line));
                continue;
            }
            out.push(Nt {
                id: ids.note(),
                pitch,
                tie_start: n.tie_start,
                tie_to: None,
                slurs: n.slurs.clone(),
                first: k == 0,
                line: n.line,
            });
        }
        (out, dup)
    }

    /// A note or rest outside tuplets: one event, or tied pieces if no one value fits.
    /// False (reported) if it cannot be written at all.
    fn plain(
        &mut self,
        e: &RawEvent,
        xml_t: Transposition,
        at: At,
        ids: &mut IdAllocator,
        out: &mut Vec<Ev>,
    ) -> bool {
        let at = At { line: e.line, ..at };
        let len = self.whole(e.dur);
        let values = match e
            .value
            .filter(|v| v.length() == len)
            .or_else(|| NoteValue::from_length(len))
        {
            Some(v) => vec![v],
            None => match split(len) {
                Some(vs) => vs,
                None => {
                    self.lose(at, "note too short to write", None);
                    return false;
                }
            },
        };
        let (notes, dups) = self.notes(e, xml_t, ids);
        for (p, line) in dups {
            self.lose(
                At { line, ..at },
                "unison in a chord",
                Some(format!("{p}, kept once")),
            );
        }
        let mut start = self.whole(e.start);
        let pieces = values.len();
        let mut prev: Option<usize> = None;
        for (k, v) in values.into_iter().enumerate() {
            let last = k + 1 == pieces;
            let piece_notes: Vec<Nt> = notes
                .iter()
                .map(|n| Nt {
                    id: if k == 0 { n.id } else { ids.note() },
                    pitch: n.pitch,
                    // Pieces are tied to each other; the last carries the file's tie.
                    tie_start: if last { n.tie_start } else { false },
                    tie_to: None,
                    slurs: n
                        .slurs
                        .iter()
                        .filter(|(start, _)| if *start { k == 0 } else { last })
                        .cloned()
                        .collect(),
                    first: n.first,
                    line: n.line,
                })
                .collect();
            if let Some(pi) = prev {
                for (a, b) in out[pi].notes.iter_mut().zip(&piece_notes) {
                    a.tie_to = Some(b.id);
                }
            }
            out.push(Ev {
                id: ids.event(),
                value: v,
                tuplet: None,
                notes: piece_notes,
                explicit: false,
                filler: false,
                start,
            });
            prev = Some(out.len() - 1);
            start += v.length();
        }
        true
    }

    /// A run of events with one tuplet ratio, cut into tuplets. False if it cannot be.
    fn tuplet_run(
        &mut self,
        run: &[&RawEvent],
        xml_t: Transposition,
        at: At,
        ids: &mut IdAllocator,
        tuplets: &mut Vec<Tup>,
        out: &mut Vec<Ev>,
    ) -> bool {
        let (a, n, _) = run[0].tuplet.expect("tuplet run");
        let ratio = Fraction::new(i64::from(a), i64::from(n));
        // Written values first; nothing is added until the whole run fits.
        let mut written = Vec::new();
        for e in run {
            let w = self.whole(e.dur) * ratio;
            match e
                .value
                .filter(|v| v.length() == w)
                .or_else(|| NoteValue::from_length(w))
            {
                Some(v) => written.push(v),
                None => return false,
            }
        }
        let actual = Fraction::from_int(i64::from(a));
        // Cut a stretch into tuplets that each hold `actual` units: the unit is the
        // normal type if given, else the first length that divides evenly.
        let cut = |s0: usize, s1: usize| -> Option<Vec<(usize, usize, NoteValue)>> {
            let mut groups = Vec::new();
            let mut from = s0;
            let mut acc = Fraction::ZERO;
            for (k, v) in written.iter().enumerate().take(s1).skip(s0) {
                acc += v.length();
                let close = match run[from].tuplet.and_then(|t| t.2) {
                    Some(u) if acc == u.length() * actual => Some(u),
                    Some(u) if acc > u.length() * actual => return None,
                    Some(_) => None,
                    None => NoteValue::from_length(acc / actual),
                };
                if let Some(u) = close {
                    groups.push((from, k + 1, u));
                    from = k + 1;
                    acc = Fraction::ZERO;
                }
            }
            if from < s1 {
                groups.push((from, s1, NoteValue::from_length(acc / actual)?));
            }
            Some(groups)
        };
        // Stretches: each bracket (start to stop) is one, and so is each stretch
        // between brackets.
        let mut stretches: Vec<(usize, usize, bool)> = Vec::new();
        let mut s0 = 0;
        let mut open = false;
        for (k, e) in run.iter().enumerate() {
            if e.bracket.0 && !open {
                if k > s0 {
                    stretches.push((s0, k, false));
                }
                s0 = k;
                open = true;
            }
            if e.bracket.1 && open {
                stretches.push((s0, k + 1, true));
                s0 = k + 1;
                open = false;
            }
        }
        if s0 < run.len() {
            stretches.push((s0, run.len(), false));
        }
        let mut groups: Vec<(usize, usize, NoteValue)> = Vec::new();
        for (s0, s1, bracketed) in stretches {
            // A bracket is one tuplet if its notes make a whole number of units.
            let whole: Fraction = written[s0..s1].iter().map(|v| v.length()).sum();
            let one = bracketed
                .then(|| match run[s0].tuplet.and_then(|t| t.2) {
                    Some(u) => (whole == u.length() * actual).then_some(u),
                    None => NoteValue::from_length(whole / actual),
                })
                .flatten();
            match one {
                Some(u) => groups.push((s0, s1, u)),
                None => match cut(s0, s1) {
                    Some(g) => groups.extend(g),
                    None => return false,
                },
            }
        }
        for (g0, g1, unit) in groups {
            let ti = tuplets.len();
            let mut members = Vec::new();
            for k in g0..g1 {
                let e = run[k];
                let (notes, dups) = self.notes(e, xml_t, ids);
                for (p, line) in dups {
                    self.lose(
                        At { line, ..at },
                        "unison in a chord",
                        Some(format!("{p}, kept once")),
                    );
                }
                let id = ids.event();
                members.push(id);
                out.push(Ev {
                    id,
                    value: written[k],
                    tuplet: Some(ti),
                    explicit: false,
                    filler: false,
                    notes,
                    start: self.whole(e.start),
                });
            }
            tuplets.push(Tup {
                id: ids.tuplet(),
                actual: a,
                normal: n,
                unit,
                events: members,
            });
        }
        true
    }

    /// Pairs slur marks by number, in time order, into slur ends.
    fn slurs(
        &mut self,
        pi: usize,
        voices: &BTreeMap<(usize, u8, usize), Vec<Ev>>,
    ) -> Vec<(SlurEnd, SlurEnd)> {
        struct Mark {
            start: bool,
            number: String,
            voice: (usize, u8),
            end: SlurEnd,
            time: (usize, Fraction),
            line: u32,
            measure: usize,
        }
        let mut marks: Vec<Mark> = Vec::new();
        for (&(staff, voice, m), evs) in voices {
            for ev in evs {
                for nt in &ev.notes {
                    for (start, number) in &nt.slurs {
                        marks.push(Mark {
                            start: *start,
                            number: number.clone(),
                            voice: (staff, voice),
                            end: SlurEnd {
                                event: ev.id,
                                note: (!nt.first && ev.notes.len() > 1).then_some(nt.id),
                            },
                            time: (m, ev.start),
                            line: nt.line,
                            measure: m,
                        });
                    }
                }
            }
        }
        // Slur numbers tell apart slurs that overlap in time, so marks pair in time
        // order (voices are written one after another, so file order is not time
        // order); at one time, stops come first.
        marks.sort_by_key(|k| (k.time, k.start, k.line));
        // Open slurs by number. Many files reuse a number in different voices at
        // once, so a stop takes an open slur of its own voice first.
        let mut open: HashMap<String, Vec<Mark>> = HashMap::new();
        let mut pairs: Vec<(Mark, Mark)> = Vec::new();
        let mut lone: Vec<Mark> = Vec::new();
        for k in marks {
            let list = open.entry(k.number.clone()).or_default();
            if k.start {
                if let Some(i) = list.iter().position(|o| o.voice == k.voice) {
                    // A second start in one voice: the first never ended.
                    lone.push(list.remove(i));
                }
                list.push(k);
            } else {
                let i = list
                    .iter()
                    .position(|o| o.voice == k.voice)
                    .or(if list.is_empty() { None } else { Some(0) });
                match i {
                    Some(i) => pairs.push((list.remove(i), k)),
                    None => lone.push(k),
                }
            }
        }
        lone.extend(open.into_values().flatten());
        lone.sort_by_key(|m| m.line);
        let at = |m: &Mark| At {
            part: pi,
            measure: m.measure,
            line: m.line,
        };
        for m in &lone {
            self.lose(at(m), "slur with only one end", None);
        }
        let mut out: Vec<(SlurEnd, SlurEnd)> = Vec::new();
        for (a, b) in pairs {
            if a.time >= b.time {
                self.lose(at(&a), "slur that does not reach a later note", None);
                continue;
            }
            if out.contains(&(a.end, b.end)) {
                self.lose(at(&a), "duplicate slur", None);
                continue;
            }
            out.push((a.end, b.end));
        }
        out
    }

    /// Clef changes after the opening clefs, each moved to the next place an event
    /// starts on its staff (or the next bar), and dropped if it changes nothing.
    fn clef_changes(
        &self,
        p: &RawPart,
        shapes: &[Shape],
        voices: &BTreeMap<(usize, u8, usize), Vec<Ev>>,
    ) -> Vec<(usize, usize, Fraction, Clef)> {
        let mut out = Vec::new();
        for staff in 0..p.staves {
            let mut marks: Vec<&RawClef> = p.clefs.iter().filter(|c| c.staff == staff).collect();
            marks.sort_by_key(|c| (c.measure, c.start));
            let mut in_force = marks
                .iter()
                .find(|c| c.measure == 0 && c.start == 0)
                .map_or(Clef::Treble, |c| c.clef);
            // Where each change lands, last one wins.
            let mut placed: BTreeMap<(usize, Fraction), Clef> = BTreeMap::new();
            for c in marks {
                if c.measure == 0 && c.start == 0 {
                    continue;
                }
                let offset = self.whole(c.start);
                let starts: Vec<Fraction> = {
                    let mut s: Vec<Fraction> = voices
                        .range((staff, 0, c.measure)..=(staff, MAX_VOICES, c.measure))
                        .filter(|((_, _, m), _)| *m == c.measure)
                        .flat_map(|(_, evs)| evs.iter().map(|e| e.start))
                        .collect();
                    s.push(Fraction::ZERO);
                    s.sort();
                    s
                };
                let spot = match starts.into_iter().find(|s| *s >= offset) {
                    Some(s) => Some((c.measure, s)),
                    None if c.measure + 1 < shapes.len() => Some((c.measure + 1, Fraction::ZERO)),
                    None => None,
                };
                if let Some(spot) = spot {
                    placed.insert(spot, c.clef);
                }
            }
            for ((m, offset), clef) in placed {
                if clef != in_force {
                    out.push((staff, m, offset, clef));
                    in_force = clef;
                }
            }
        }
        out
    }

    fn finish_losses(&mut self, parts: &[RawPart], shapes: &[Shape]) -> Vec<Loss> {
        let pickup = matches!(
            shapes.first().map(|s| s.kind),
            Some(MeasureKind::Pickup { .. })
        );
        let mut raw = std::mem::take(&mut self.losses);
        raw.sort_by_key(|l| (l.part, l.measure, l.line));
        raw.into_iter()
            .map(|l| Loss {
                what: l.what,
                detail: l.detail,
                part: l.part.and_then(|p| parts.get(p)).map(|p| p.name.clone()),
                bar: l
                    .measure
                    .map(|m| if pickup { m as i64 } else { m as i64 + 1 }),
                line: (l.line > 0).then_some(l.line),
            })
            .collect()
    }
}

/// The key a written key sounds in.
fn concert_key(k: KeySignature, xml_t: Transposition) -> KeySignature {
    written_key(k, xml_t)
}

/// Values for a length no one value has, longest first, so they can be tied.
fn split(len: Fraction) -> Option<Vec<NoteValue>> {
    let mut out = Vec::new();
    let mut left = len;
    while left.is_positive() {
        let v = BaseValue::ALL
            .iter()
            .flat_map(|b| (0..=3).rev().map(move |d| NoteValue::new(*b, d)))
            .find(|v| v.length() <= left)?;
        out.push(v);
        left -= v.length();
        if out.len() > 16 {
            return None;
        }
    }
    Some(out)
}

fn dynamics_text(n: Node) -> Option<String> {
    let names: Vec<String> = n
        .children()
        .filter(|c| c.is_element())
        .map(|c| {
            if c.has_tag_name("other-dynamics") {
                c.text().unwrap_or("").trim().to_string()
            } else {
                c.tag_name().name().to_string()
            }
        })
        .collect();
    (!names.is_empty()).then(|| names.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_control_characters_are_cleaned_not_refused() {
        // A C1 control (U+009B, a terminal escape that XML 1.0 allows) and an
        // override, in the title and a part name.
        let text = "<score-partwise><work><work-title>Evil\u{9b}2J Song</work-title></work><part-list><score-part id=\"P1\"><part-name>Vio\u{202E}lin</part-name></score-part></part-list><part id=\"P1\"><measure><attributes><divisions>1</divisions></attributes><note><rest/><duration>4</duration></note></measure></part></score-partwise>";
        let imported = import_limited(text, 1000).unwrap_or_else(|e| panic!("{}", e.message));
        let score = imported.document.score();
        assert_eq!(score.metadata().title.as_deref(), Some("Evil2J Song"));
        assert_eq!(score.parts().next().unwrap().name, "Violin");
    }

    /// The event limit is checked bar by bar, before the score is built.
    #[test]
    fn the_event_limit_stops_the_import_early() {
        let bar = "<measure><note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration></note><note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration></note></measure>";
        let text = format!(
            "<score-partwise><part-list><score-part id=\"P1\"><part-name>Flute</part-name></score-part></part-list><part id=\"P1\"><measure><attributes><divisions>1</divisions><time><beats>2</beats><beat-type>4</beat-type></time></attributes></measure>{}</part></score-partwise>",
            bar.repeat(60)
        );
        assert!(import_limited(&text, 200).is_ok());
        let e = import_limited(&text, 100).err().expect("refused");
        assert!(
            e.message.contains("more than 100 notes, chords and rests"),
            "{e}"
        );
    }
}
