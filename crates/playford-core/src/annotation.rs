//! Annotations (DESIGN §3.9): information about the music rather than music. Harmony
//! spans are the first kind.
//!
//! A harmony span is placed in time across the whole score: a start and an end, each a
//! measure and an offset in it. A start is always inside its bar (`offset < length`) and
//! an end is never at a bar's very start (`0 < offset <= length`), so a point on a bar
//! line has one form for each. Spans do not overlap.
//!
//! Commands may leave spans anywhere for a moment. After every transaction, [`settle`]
//! restores the rules:
//! - a point past the end of its bar (after the bar was shortened) is cut back: a start
//!   moves to the start of the next bar, an end to the end of its own bar;
//! - a span left with no length is removed;
//! - a span that overlaps a later one is cut back to where the later one starts;
//! - note IDs that no longer exist are dropped.
//!
//! Structural edits move spans by time: rebarring ([`take_from_run`] and
//! [`place_in_run`]), inserting or deleting time in the whole score ([`take_points`] and
//! [`place_points`]), and removing measures ([`cut_removed`]).

use std::borrow::Cow;
use std::collections::HashMap as StdHashMap;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::command::{HarmonySpanSpec, MeasureRef, TimeRef};
use crate::error::{CommandError, ErrorCode};
use crate::fraction::Fraction;
use crate::ids::*;
use crate::model::{Score, text_problem};
use crate::pitch::Step;
use crate::resolve;
use crate::values::Mode;

/// A point in time: a measure and an offset from its start, in whole notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimePoint {
    pub measure: MeasureId,
    pub offset: Fraction,
}

/// An annotation and its ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub id: AnnotationId,
    pub kind: AnnotationKind,
}

/// The kinds of annotation. Each has its own anchoring rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnnotationKind {
    Harmony(HarmonySpan),
}

impl Annotation {
    pub fn harmony(&self) -> Option<&HarmonySpan> {
        match &self.kind {
            AnnotationKind::Harmony(h) => Some(h),
        }
    }
}

/// A harmony span (DESIGN §7.2): what chord sounds from `start` to `end`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarmonySpan {
    pub start: TimePoint,
    /// Exclusive. At a bar line, the end of the bar before it.
    pub end: TimePoint,
    pub harmony: Harmony,
}

/// What a harmony span says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Harmony {
    /// The chord symbol, as written: "C", "F#m7", "G7/B", "Bbmaj7", "Dsus4". No spaces.
    pub symbol: String,
    /// A Roman numeral in `key`: "I", "V65", "viiø7", "bVI". No spaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roman: Option<String>,
    /// The key the span is read in: "G major", "F# minor".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<HarmonicFunction>,
    /// A cadence that ends on this span.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cadence: Option<Cadence>,
    /// How sure the analysis is, from 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 100))]
    pub confidence: Option<u8>,
    /// A short reason for the reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    /// The notes the span explains (its chord tones), when the analysis names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<NoteId>,
}

/// Longest chord symbol or Roman numeral, in characters.
pub const MAX_SYMBOL_LEN: usize = 32;

impl Harmony {
    /// The span's content in words, for descriptions: "F sharp minor 7 over A (ii65 in E
    /// major, predominant)". Accidentals, slashes and the chord's quality are spelled
    /// out, because screen readers do not all read them well; Roman numerals are read
    /// as written.
    pub fn words(&self) -> String {
        let mut out = symbol_words(&self.symbol);
        let mut more = Vec::new();
        match (&self.roman, &self.key) {
            (Some(r), Some(k)) => more.push(format!("{} in {}", numeral_words(r), k.words())),
            (Some(r), None) => more.push(numeral_words(r)),
            (None, Some(k)) => more.push(format!("in {}", k.words())),
            (None, None) => {}
        }
        if let Some(f) = self.function {
            more.push(f.name().to_string());
        }
        if let Some(c) = self.cadence {
            more.push(format!("{} cadence", c.name()));
        }
        if let Some(c) = self.confidence {
            more.push(format!("confidence {c}"));
        }
        if !more.is_empty() {
            out += &format!(" ({})", more.join(", "));
        }
        out
    }
}

/// A chord symbol or numeral with its accidentals and slashes in words: "F#m7/A" is
/// "F sharp minor 7 over A", "bVI" is "flat VI".
pub fn symbol_words(s: &str) -> String {
    if matches!(s.trim(), "N.C." | "N.C" | "NC") {
        return "no chord".to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let digit_at = |j: usize| chars.get(j).is_some_and(|c| c.is_ascii_digit());
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, words: &mut Vec<String>| {
        if !word.is_empty() {
            words.push(std::mem::take(word));
        }
    };
    for (i, c) in chars.iter().enumerate() {
        let after_letter = i > 0 && "ABCDEFG".contains(chars[i - 1]);
        let accidental = match c {
            '#' | '♯' => Some("sharp"),
            '♭' => Some("flat"),
            // An altered extension too: the b of "7b9" or "m7b5".
            // (But "m7b5" is the half-diminished seventh, named as a whole.)
            'b' if i == 0
                || after_letter
                || (digit_at(i + 1)
                    && !(i >= 2
                        && chars[i - 2..i] == ['m', '7']
                        && chars.get(i + 1) == Some(&'5'))) =>
            {
                Some("flat")
            }
            _ => None,
        };
        if let Some(a) = accidental {
            flush(&mut word, &mut words);
            words.push(a.to_string());
        } else if *c == '/' && i > 0 && digit_at(i - 1) && digit_at(i + 1) {
            // "6/9" is one chord, a sixth with a ninth, not a slash chord.
            flush(&mut word, &mut words);
        } else if *c == '/' {
            flush(&mut word, &mut words);
            words.push("over".to_string());
        } else {
            if i > 0
                && "ABCDEFG".contains(chars[i - 1])
                && word.len() == 1
                && words.last().is_none_or(|w| w == "over")
            {
                // A letter name stands alone: "F m7", not "Fm7".
                flush(&mut word, &mut words);
            }
            word.push(*c);
        }
    }
    flush(&mut word, &mut words);
    // The chord's quality, after its root and the root's accidental, said in words, as
    // a screen reader would otherwise say "m" as a letter.
    let mut root = false;
    for w in words.iter_mut() {
        let is_root = w.len() == 1 && "ABCDEFG".contains(w.as_str());
        if root && w != "sharp" && w != "flat" {
            *w = quality_words(w);
            root = false;
        } else if is_root {
            root = true;
        }
    }
    words.join(" ")
}

/// A Roman numeral in words, for speech, where "vi" and "VI" sound alike: the number
/// in words, then its quality as a chord symbol says it ("minor" for lower case,
/// "diminished", "half-diminished", "augmented"; nothing for a plain upper-case
/// numeral), then the figures (an inversion's one by one), and an applied chord's
/// slash as "of". "ii65" is "two minor 6 5", "V7/V" is "five 7 of five", "vii°7" is
/// "seven diminished 7", "bVI" is "flat six". What is not a plain numeral ("N6") is said
/// as [`symbol_words`] says it.
pub fn numeral_words(s: &str) -> String {
    s.split('/')
        .map(|part| one_numeral_words(part).unwrap_or_else(|| symbol_words(part)))
        .collect::<Vec<_>>()
        .join(" of ")
}

const NUMBER_WORDS: [&str; 8] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven",
];

fn one_numeral_words(s: &str) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    let mut rest = s;
    loop {
        if let Some(r) = rest.strip_prefix('b').or_else(|| rest.strip_prefix('♭')) {
            words.push("flat".into());
            rest = r;
        } else if let Some(r) = rest.strip_prefix('#').or_else(|| rest.strip_prefix('♯')) {
            words.push("sharp".into());
            rest = r;
        } else {
            break;
        }
    }
    let len = rest
        .find(|c: char| !matches!(c, 'I' | 'V' | 'i' | 'v'))
        .unwrap_or(rest.len());
    let (letters, mut rest) = rest.split_at(len);
    let lower = letters.chars().all(|c| c.is_ascii_lowercase());
    if letters.is_empty() || !(lower || letters.chars().all(|c| c.is_ascii_uppercase())) {
        return None;
    }
    let n = match letters.to_ascii_uppercase().as_str() {
        "I" => 1,
        "II" => 2,
        "III" => 3,
        "IV" => 4,
        "V" => 5,
        "VI" => 6,
        "VII" => 7,
        _ => return None,
    };
    words.push(NUMBER_WORDS[n].into());
    let marked = [
        ("°", "diminished"),
        ("ø", "half-diminished"),
        ("+", "augmented"),
    ]
    .into_iter()
    .find_map(|(mark, word)| rest.strip_prefix(mark).map(|r| (r, word)));
    match marked {
        Some((r, word)) => {
            words.push(word.into());
            rest = r;
        }
        None if lower => words.push("minor".into()),
        None => {}
    }
    // Figures as digits, as chord symbols say them ("7"), but an inversion's said one
    // by one ("6 5", "4 3", "4 2", "6 4"), not as a number.
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (figures, rest) = rest.split_at(digits);
    match figures {
        "" => {}
        "9" | "11" | "13" | "7" | "6" | "2" => words.push(figures.into()),
        f => words.extend(f.chars().map(String::from)),
    }
    if !rest.is_empty() {
        words.push(quality_words(rest));
    }
    Some(words.join(" "))
}

/// A chord symbol's quality in words: "m7" is "minor 7", "maj9" is "major 9".
fn quality_words(q: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("m7b5", "half-diminished 7"),
        ("maj", "major"),
        ("min", "minor"),
        ("dim", "diminished"),
        ("aug", "augmented"),
        ("m", "minor"),
        ("°", "diminished"),
        ("ø", "half-diminished"),
        ("+", "augmented"),
        ("Δ", "major"),
    ];
    for (short, long) in NAMES {
        if let Some(rest) = q.strip_prefix(short) {
            return if rest.is_empty() {
                long.to_string()
            } else {
                format!("{long} {rest}")
            };
        }
    }
    match q.find(|c: char| !c.is_ascii_digit()) {
        // "7sus4": the number, then the rest.
        Some(i) if i > 0 => format!("{} {}", &q[..i], &q[i..]),
        _ => q.to_string(),
    }
}

/// Whether a character may be part of a chord symbol or Roman numeral: ASCII letters
/// and digits, `# . / - ! _ + ( )`, and any other non-ASCII character that is not a
/// space, a control character, a bidirectional control or invisible (`ø`, `°`, `Δ`,
/// `♭`). PTF's harmony lines read exactly
/// these as one word, so whatever is allowed here can be saved and loaded again.
pub fn is_symbol_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '#' | '.' | '/' | '-' | '!' | '_' | '+' | '(' | ')')
        || (!c.is_ascii()
            && !c.is_whitespace()
            && !c.is_control()
            && !crate::model::is_bidi_control(c)
            && !crate::model::is_invisible(c))
}

/// Spans start and end on a grid of this many points per whole note (2^10 · 3 · 5 · 7):
/// every note value, dotted value and common tuplet falls on it, and keeping to it
/// bounds the fractions PTF must write and read.
pub const HARMONY_GRID: i64 = 107_520;

/// Whether a time is on the grid of [`HARMONY_GRID`].
pub fn on_harmony_grid(t: Fraction) -> bool {
    (t * Fraction::from_int(HARMONY_GRID)).is_integer()
}

/// Why a symbol or numeral is not allowed, if it is not.
pub fn symbol_problem(what: &str, s: &str) -> Option<String> {
    if s.is_empty() {
        return Some(format!("the {what} is empty"));
    }
    if s.chars().count() > MAX_SYMBOL_LEN {
        return Some(format!(
            "the {what} is longer than {MAX_SYMBOL_LEN} characters"
        ));
    }
    if let Some(c) = s.chars().find(|c| !is_symbol_char(*c)) {
        return Some(format!("the {what} {s:?} contains {c:?}, which it may not"));
    }
    if s == "r" || s == "R" {
        return Some(format!("the {what} {s:?} would read as a rest in PTF"));
    }
    None
}

impl Harmony {
    /// Why this content is not allowed, if it is not.
    pub fn problem(&self) -> Option<String> {
        symbol_problem("chord symbol", &self.symbol)
            .or_else(|| {
                self.roman
                    .as_deref()
                    .and_then(|r| symbol_problem("Roman numeral", r))
            })
            .or_else(|| {
                self.confidence
                    .filter(|c| *c > 100)
                    .map(|c| format!("confidence {c} is over 100"))
            })
            .or_else(|| {
                self.rationale
                    .as_deref()
                    .and_then(|r| text_problem("rationale", r))
            })
    }
}

/// A harmonic function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HarmonicFunction {
    Tonic,
    Predominant,
    Dominant,
    Other,
}

impl HarmonicFunction {
    pub const ALL: [HarmonicFunction; 4] = [
        HarmonicFunction::Tonic,
        HarmonicFunction::Predominant,
        HarmonicFunction::Dominant,
        HarmonicFunction::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            HarmonicFunction::Tonic => "tonic",
            HarmonicFunction::Predominant => "predominant",
            HarmonicFunction::Dominant => "dominant",
            HarmonicFunction::Other => "other",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name() == s)
    }
}

/// A cadence ending on a span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Cadence {
    Authentic,
    Half,
    Plagal,
    Deceptive,
}

impl Cadence {
    pub const ALL: [Cadence; 4] = [
        Cadence::Authentic,
        Cadence::Half,
        Cadence::Plagal,
        Cadence::Deceptive,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Cadence::Authentic => "authentic",
            Cadence::Half => "half",
            Cadence::Plagal => "plagal",
            Cadence::Deceptive => "deceptive",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == s)
    }
}

/// A key by name, as an analysis reads it: a tonic and a mode. In JSON and PTF,
/// "G major" or "F# minor".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyName {
    pub step: Step,
    /// -2 to 2.
    pub alter: i8,
    pub mode: Mode,
}

impl fmt::Display for KeyName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let acc = if self.alter >= 0 {
            "#".repeat(self.alter as usize)
        } else {
            "b".repeat(self.alter.unsigned_abs() as usize)
        };
        let mode = match self.mode {
            Mode::Major => "major",
            Mode::Minor => "minor",
        };
        write!(f, "{}{acc} {mode}", self.step.letter())
    }
}

impl KeyName {
    /// The name in words, for descriptions: "F sharp minor".
    pub fn words(&self) -> String {
        let acc = match self.alter {
            -2 => " double flat",
            -1 => " flat",
            1 => " sharp",
            2 => " double sharp",
            _ => "",
        };
        let mode = match self.mode {
            Mode::Major => "major",
            Mode::Minor => "minor",
        };
        format!("{}{acc} {mode}", self.step.letter())
    }
}

impl FromStr for KeyName {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let err = || {
            format!(
                "not a key: {s:?} (write a tonic and a mode, such as \"G major\" or \"F# minor\")"
            )
        };
        let mut words = s.split_whitespace();
        let (Some(tonic), Some(mode), None) = (words.next(), words.next(), words.next()) else {
            return Err(err());
        };
        let mode = match mode.to_ascii_lowercase().as_str() {
            "major" => Mode::Major,
            "minor" => Mode::Minor,
            _ => return Err(err()),
        };
        let p: crate::pitch::SpelledPitch = format!("{tonic}4").parse().map_err(|_| err())?;
        Ok(KeyName {
            step: p.step,
            alter: p.alter,
            mode,
        })
    }
}

impl Serialize for KeyName {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for KeyName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = Cow::<str>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for KeyName {
    fn schema_name() -> Cow<'static, str> {
        "KeyName".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^[A-G](##|#|bb|b)? (major|minor)$",
            "description": "A key: tonic and mode, such as \"G major\" or \"F# minor\"."
        })
    }
}

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

/// Where every measure starts, from the start of the score, and the score's length.
pub(crate) struct Timeline {
    index: StdHashMap<MeasureId, usize>,
    pub(crate) starts: Vec<Fraction>,
    pub(crate) lens: Vec<Fraction>,
}

impl Timeline {
    pub(crate) fn of(score: &Score) -> Self {
        let lens: Vec<Fraction> = score.measure_shapes().into_iter().map(|(_, l)| l).collect();
        let mut starts = Vec::with_capacity(lens.len());
        let mut t = Fraction::ZERO;
        for l in &lens {
            starts.push(t);
            t += *l;
        }
        let index = score
            .measures
            .iter()
            .enumerate()
            .map(|(i, m)| (*m, i))
            .collect();
        Timeline {
            index,
            starts,
            lens,
        }
    }

    pub(crate) fn time(&self, p: TimePoint) -> Option<Fraction> {
        self.index
            .get(&p.measure)
            .map(|&i| self.starts[i] + p.offset)
    }

    pub(crate) fn index(&self, m: MeasureId) -> Option<usize> {
        self.index.get(&m).copied()
    }
}

/// A start point for time `t` in bars that start at `starts` with lengths `lens`: in
/// the bar holding `t`, or past the end of the last bar if `t` is at or past its end.
fn start_at(measures: &[MeasureId], starts: &[Fraction], t: Fraction) -> Option<TimePoint> {
    let k = starts.partition_point(|s| *s <= t).checked_sub(1)?;
    Some(TimePoint {
        measure: measures[k],
        offset: t - starts[k],
    })
}

/// An end point for time `t`: in the bar that holds the instant just before `t`.
fn end_at(measures: &[MeasureId], starts: &[Fraction], t: Fraction) -> Option<TimePoint> {
    let k = starts.partition_point(|s| *s < t).checked_sub(1);
    let k = k.unwrap_or(0);
    let m = *measures.get(k)?;
    Some(TimePoint {
        measure: m,
        offset: t - starts[k],
    })
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

impl Score {
    /// Every annotation, in no particular order.
    pub fn annotations(&self) -> impl Iterator<Item = &Annotation> {
        self.annotations.values()
    }

    pub fn annotation(&self, id: AnnotationId) -> Option<&Annotation> {
        self.annotations.get(&id)
    }

    /// Harmony spans in time order, with their IDs.
    pub fn harmony_spans(&self) -> Vec<(AnnotationId, &HarmonySpan)> {
        let tl = Timeline::of(self);
        let mut out: Vec<(AnnotationId, &HarmonySpan, Fraction)> = self
            .annotations
            .values()
            .filter_map(|a| {
                let h = a.harmony()?;
                Some((a.id, h, tl.time(h.start).unwrap_or(Fraction::ZERO)))
            })
            .collect();
        out.sort_by_key(|(id, _, t)| (*t, *id));
        out.into_iter().map(|(id, h, _)| (id, h)).collect()
    }
}

/// Where a span starts and ends, readably: "bar 2, beat 1" and "bar 3, beat 3". An
/// end at a bar line is beat 1 of the next bar, or "the end of bar N" at the end of
/// the score.
pub(crate) fn describe_span(score: &Score, h: &HarmonySpan) -> (String, String) {
    let si = score.measure_index(h.start.measure).unwrap_or(0);
    let ei = score.measure_index(h.end.measure).unwrap_or(0);
    let from = resolve::describe_position(score, si, h.start.offset);
    let to = if h.end.offset < score.measure_length(ei) {
        resolve::describe_position(score, ei, h.end.offset)
    } else if ei + 1 < score.measure_count() {
        resolve::describe_position(score, ei + 1, Fraction::ZERO)
    } else {
        format!("the end of bar {}", score.measure_number(ei))
    };
    (from, to)
}

/// The harmony of bar `index` in words, or `None` if it has none: "Harmony: G (I in G
/// major) from beat 1, C from beat 3." A span from the bar before "continues". Brief
/// descriptions give symbols only.
pub(crate) fn bar_harmony_words(score: &Score, index: usize, full: bool) -> Option<String> {
    let tl = Timeline::of(score);
    let (b0, b1) = (*tl.starts.get(index)?, tl.starts[index] + tl.lens[index]);
    let mut items = Vec::new();
    for (_, h) in score.harmony_spans() {
        let (Some(s), Some(e)) = (tl.time(h.start), tl.time(h.end)) else {
            continue;
        };
        if e <= b0 || s >= b1 {
            continue;
        }
        let what = if full {
            h.harmony.words()
        } else {
            symbol_words(&h.harmony.symbol)
        };
        if s < b0 {
            items.push(format!("{what} continues"));
        } else {
            let beat = resolve::format_beat(score, index, h.start.offset);
            items.push(format!("{what} from beat {beat}"));
        }
    }
    (!items.is_empty()).then(|| format!("Harmony: {}.", items.join(", ")))
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// The start of a span: a bar and a beat inside it.
fn resolve_start(score: &Score, r: &TimeRef) -> Result<TimePoint, CommandError> {
    let (index, measure) = resolve::measure(score, &r.measure)?;
    let offset = resolve::beat_offset(score, index, r.beat.as_deref())?;
    check_grid(score, index, offset)?;
    Ok(TimePoint { measure, offset })
}

fn check_grid(score: &Score, index: usize, offset: Fraction) -> Result<(), CommandError> {
    if on_harmony_grid(offset) {
        return Ok(());
    }
    Err(CommandError::invalid(format!(
        "a harmony span cannot start or end at {}",
        resolve::describe_position(score, index, offset)
    ))
    .hint("spans go on a fine grid that every note value and common tuplet falls on; this point is between its points"))
}

/// The end of a span: a bar and a beat inside it, or beat 1 of the bar after the last.
/// Beat 1 of a bar is the end of the bar before.
fn resolve_end(score: &Score, r: &TimeRef) -> Result<TimePoint, CommandError> {
    let n = score.measure_count();
    let at_start = r
        .beat
        .as_deref()
        .and_then(resolve::parse_beat)
        .is_none_or(|b| b == Fraction::ONE);
    if let MeasureRef::Number { number } = r.measure
        && n > 0
        && number == score.measure_number(n - 1) + 1
        && at_start
    {
        let last = score.measures[n - 1];
        return Ok(TimePoint {
            measure: last,
            offset: score.measure_length(n - 1),
        });
    }
    let (index, measure) = resolve::measure(score, &r.measure)?;
    let offset = resolve::beat_offset(score, index, r.beat.as_deref())?;
    check_grid(score, index, offset)?;
    if offset.is_zero() {
        if index == 0 {
            return Err(CommandError::invalid(
                "a span cannot end at the very start of the score",
            ));
        }
        return Ok(TimePoint {
            measure: score.measures[index - 1],
            offset: score.measure_length(index - 1),
        });
    }
    Ok(TimePoint { measure, offset })
}

fn check_content(h: &Harmony, score: &Score) -> Result<(), CommandError> {
    if let Some(p) = h.problem() {
        return Err(CommandError::invalid(p));
    }
    for n in &h.notes {
        if score.note(*n).is_none() {
            return Err(CommandError::not_found(format!("note {n}")));
        }
    }
    Ok(())
}

fn describe_point(score: &Score, tl: &Timeline, p: TimePoint) -> String {
    let i = tl.index(p.measure).unwrap_or(0);
    resolve::describe_position(score, i, p.offset)
}

/// The span `[start, end)` of new harmony, checked: it must have length, and must not
/// overlap the spans in `others`.
fn check_place(
    score: &Score,
    tl: &Timeline,
    start: TimePoint,
    end: TimePoint,
    others: &[(AnnotationId, Fraction, Fraction)],
) -> Result<(Fraction, Fraction), CommandError> {
    let (s, e) = (
        tl.time(start).expect("resolved"),
        tl.time(end).expect("resolved"),
    );
    if s >= e {
        return Err(CommandError::invalid(format!(
            "the span ends at {}, which is not after its start at {}",
            describe_point(score, tl, end),
            describe_point(score, tl, start)
        )));
    }
    if let Some((id, ..)) = others.iter().find(|(_, os, oe)| *os < e && s < *oe) {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            format!(
                "the span from {} overlaps harmony span {id}",
                describe_point(score, tl, start)
            ),
        )
        .at(*id)
        .hint("remove it first, or use replace_harmony for a range of bars"));
    }
    Ok((s, e))
}

fn harmony_times(score: &Score, tl: &Timeline) -> Vec<(AnnotationId, Fraction, Fraction)> {
    score
        .annotations
        .values()
        .filter_map(|a| {
            let h = a.harmony()?;
            Some((a.id, tl.time(h.start)?, tl.time(h.end)?))
        })
        .collect()
}

/// `add_harmony`.
pub(crate) fn add_harmony(
    score: &mut Score,
    ids: &mut IdAllocator,
    from: &TimeRef,
    to: &TimeRef,
    harmony: &Harmony,
) -> Result<Vec<AnyId>, CommandError> {
    let start = resolve_start(score, from)?;
    let end = resolve_end(score, to)?;
    check_content(harmony, score)?;
    let tl = Timeline::of(score);
    let others = harmony_times(score, &tl);
    check_place(score, &tl, start, end, &others)?;
    let id = ids.annotation();
    score.annotations.insert(
        id,
        Annotation {
            id,
            kind: AnnotationKind::Harmony(HarmonySpan {
                start,
                end,
                harmony: harmony.clone(),
            }),
        },
    );
    Ok(vec![AnyId::Annotation(id)])
}

fn harmony_mut(score: &mut Score, id: AnnotationId) -> Result<&mut HarmonySpan, CommandError> {
    match score.annotations.get_mut(&id).map(|a| &mut a.kind) {
        Some(AnnotationKind::Harmony(h)) => Ok(h),
        None => Err(CommandError::not_found(format!("annotation {id}"))),
    }
}

/// `set_harmony`: new content for a span, in the same place.
pub(crate) fn set_harmony(
    score: &mut Score,
    id: AnnotationId,
    harmony: &Harmony,
) -> Result<(), CommandError> {
    check_content(harmony, score)?;
    harmony_mut(score, id)?.harmony = harmony.clone();
    Ok(())
}

/// `remove_annotation`.
pub(crate) fn remove_annotation(score: &mut Score, id: AnnotationId) -> Result<(), CommandError> {
    score
        .annotations
        .remove(&id)
        .map(|_| ())
        .ok_or_else(|| CommandError::not_found(format!("annotation {id}")))
}

/// `replace_harmony`: see the command's docs.
pub(crate) fn replace_harmony(
    score: &mut Score,
    ids: &mut IdAllocator,
    from: &MeasureRef,
    count: u32,
    spans: &[HarmonySpanSpec],
) -> Result<Vec<AnyId>, CommandError> {
    let (first, _) = resolve::measure(score, from)?;
    let last = first + count as usize;
    if count == 0 || last > score.measure_count() {
        return Err(CommandError::invalid(format!(
            "the score has no {count} measures from bar {}",
            score.measure_number(first)
        )));
    }
    let tl = Timeline::of(score);
    let (lo, hi) = (tl.starts[first], tl.starts[last - 1] + tl.lens[last - 1]);
    // Resolve and check every new span before changing anything.
    let mut placed: Vec<(
        Option<AnnotationId>,
        TimePoint,
        TimePoint,
        Fraction,
        Fraction,
        Harmony,
    )> = Vec::new();
    for spec in spans {
        let start = resolve_start(score, &spec.from)?;
        let end = resolve_end(score, &spec.to)?;
        // Notes that are gone (with the music a chunk replaced just before) are dropped.
        let mut harmony = spec.harmony.clone();
        harmony.notes.retain(|n| score.note(*n).is_some());
        check_content(&harmony, score)?;
        let taken: Vec<(AnnotationId, Fraction, Fraction)> = placed
            .iter()
            .map(|(id, _, _, s, e, _)| (id.unwrap_or(AnnotationId(0)), *s, *e))
            .collect();
        let (s, e) = check_place(score, &tl, start, end, &taken)?;
        if s < lo || e > hi {
            return Err(CommandError::invalid(format!(
                "the span from {} is outside the bars being replaced",
                describe_point(score, &tl, start)
            )));
        }
        if let Some(id) = spec.id {
            if placed.iter().any(|p| p.0 == Some(id)) {
                return Err(CommandError::invalid(format!(
                    "annotation {id} is written twice"
                )));
            }
            match score.annotations.get(&id) {
                Some(a) if a.harmony().is_some() => {}
                Some(_) => {
                    return Err(CommandError::invalid(format!(
                        "annotation {id} is not a harmony span"
                    )));
                }
                None => return Err(CommandError::not_found(format!("annotation {id}"))),
            }
        }
        // A span kept by ID that crossed an edge, written from (or to) that edge, keeps
        // its part outside: a chunk can only write what is inside it.
        let (mut start, mut end) = (start, end);
        if let Some(h) = spec
            .id
            .and_then(|id| score.annotations.get(&id))
            .and_then(|a| a.harmony())
        {
            if s == lo && tl.time(h.start).is_some_and(|t| t < lo) {
                start = h.start;
            }
            if e == hi && tl.time(h.end).is_some_and(|t| t > hi) {
                end = h.end;
            }
        }
        placed.push((spec.id, start, end, s, e, harmony));
    }
    // Clear the range: spans inside go, spans across its edges are cut back.
    let kept: Vec<AnnotationId> = placed.iter().filter_map(|p| p.0).collect();
    let measures: Vec<MeasureId> = score.measures.iter().copied().collect();
    for (id, s, e) in harmony_times(score, &tl) {
        if e <= lo || s >= hi {
            continue;
        }
        if s < lo && !kept.contains(&id) {
            // The part before the range stays.
            let end = end_at(&measures, &tl.starts, lo).expect("inside the score");
            if e > hi {
                // A span across the whole range: its part after the range becomes a new
                // span with the same content.
                let h = score.annotations[&id].harmony().expect("harmony").clone();
                let start = start_at(&measures, &tl.starts, hi).expect("inside");
                let new = ids.annotation();
                score.annotations.insert(
                    new,
                    Annotation {
                        id: new,
                        kind: AnnotationKind::Harmony(HarmonySpan {
                            start,
                            end: h.end,
                            harmony: h.harmony,
                        }),
                    },
                );
            }
            harmony_mut(score, id).expect("harmony").end = end;
        } else if e > hi && !kept.contains(&id) {
            let start = start_at(&measures, &tl.starts, hi).expect("inside");
            harmony_mut(score, id).expect("harmony").start = start;
        } else {
            score.annotations.remove(&id);
        }
    }
    let mut created = Vec::new();
    for (id, start, end, _, _, harmony) in placed {
        let id = id.unwrap_or_else(|| {
            let id = ids.annotation();
            created.push(AnyId::Annotation(id));
            id
        });
        score.annotations.insert(
            id,
            Annotation {
                id,
                kind: AnnotationKind::Harmony(HarmonySpan {
                    start,
                    end,
                    harmony,
                }),
            },
        );
    }
    Ok(created)
}

// ---------------------------------------------------------------------------
// Structural edits
// ---------------------------------------------------------------------------

/// Which end of a span a taken point is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Start,
    End,
}

/// A span's point taken out of some measures, with its time from their start.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Taken {
    id: AnnotationId,
    side: Side,
    pub(crate) t: Fraction,
}

/// The points of spans that lie in `measures` (which start at `starts`), with their
/// times on the same clock as `starts`. The spans are left as they are until
/// [`place_points`] puts the points back.
pub(crate) fn take_points(
    score: &Score,
    measures: &[MeasureId],
    starts: &[Fraction],
) -> Vec<Taken> {
    if score.annotations.is_empty() {
        return Vec::new();
    }
    let at: StdHashMap<MeasureId, Fraction> = measures
        .iter()
        .copied()
        .zip(starts.iter().copied())
        .collect();
    let mut out = Vec::new();
    for a in score.annotations.values() {
        let Some(h) = a.harmony() else { continue };
        for (side, p) in [(Side::Start, h.start), (Side::End, h.end)] {
            if let Some(s) = at.get(&p.measure) {
                out.push(Taken {
                    id: a.id,
                    side,
                    t: *s + p.offset,
                });
            }
        }
    }
    out
}

/// Maps each taken point's time.
pub(crate) fn map_points(taken: &mut [Taken], f: impl Fn(Fraction, Side) -> Fraction) {
    for p in taken {
        p.t = f(p.t, p.side);
    }
}

/// Puts points taken by [`take_points`] back in `measures`, which now start at
/// `starts` and are `lens` long. A point past their end goes at the end of the last;
/// [`settle`] then cuts back what that leaves.
pub(crate) fn place_points(
    score: &mut Score,
    taken: Vec<Taken>,
    measures: &[MeasureId],
    starts: &[Fraction],
    lens: &[Fraction],
) {
    let (Some(&last), Some(&last_start), Some(&last_len)) =
        (measures.last(), starts.last(), lens.last())
    else {
        return;
    };
    let total = last_start + last_len;
    for p in taken {
        let point = if p.t >= total {
            TimePoint {
                measure: last,
                offset: last_len + (p.t - total),
            }
        } else {
            match p.side {
                Side::Start => start_at(measures, starts, p.t.max(starts[0])),
                Side::End => end_at(measures, starts, p.t),
            }
            .expect("inside the measures")
        };
        if let Ok(h) = harmony_mut(score, p.id) {
            match p.side {
                Side::Start => h.start = point,
                Side::End => h.end = point,
            }
        }
    }
}

/// Before rebarring a run of measures with old lengths `lens`: their points, by time
/// from the run's start.
pub(crate) fn take_from_run(
    score: &Score,
    measures: &[MeasureId],
    lens: &[Fraction],
) -> Vec<Taken> {
    let mut starts = Vec::with_capacity(lens.len());
    let mut t = Fraction::ZERO;
    for l in lens {
        starts.push(t);
        t += *l;
    }
    take_points(score, measures, &starts)
}

/// After rebarring: the points back in the new run of `measures`, each `len` long.
pub(crate) fn place_in_run(
    score: &mut Score,
    taken: Vec<Taken>,
    measures: &[MeasureId],
    len: Fraction,
) {
    let starts: Vec<Fraction> = (0..measures.len())
        .map(|k| len * Fraction::from_int(k as i64))
        .collect();
    let lens = vec![len; measures.len()];
    place_points(score, taken, measures, &starts, &lens);
}

/// Before measures `start..end` are removed: points in them move to the edge of what
/// remains (a start to the bar after, an end to the bar before), so spans are cut back
/// to the bars that remain; spans wholly inside are removed.
pub(crate) fn cut_removed(score: &mut Score, start: usize, end: usize) {
    if score.annotations.is_empty() {
        return;
    }
    let removed: std::collections::HashSet<MeasureId> =
        (start..end).map(|i| score.measures[i]).collect();
    let after = score.measure_id_at(end);
    let before = start
        .checked_sub(1)
        .map(|i| (score.measures[i], score.measure_length(i)));
    let mut gone = Vec::new();
    for (_, a) in score.annotations.iter_mut() {
        let AnnotationKind::Harmony(h) = &mut a.kind;
        let s_in = removed.contains(&h.start.measure);
        let e_in = removed.contains(&h.end.measure);
        if s_in && e_in {
            gone.push(a.id);
            continue;
        }
        if s_in {
            match after {
                Some(m) => {
                    h.start = TimePoint {
                        measure: m,
                        offset: Fraction::ZERO,
                    }
                }
                None => gone.push(a.id),
            }
        }
        if e_in {
            match before {
                Some((m, len)) => {
                    h.end = TimePoint {
                        measure: m,
                        offset: len,
                    }
                }
                None => gone.push(a.id),
            }
        }
    }
    for id in gone {
        score.annotations.remove(&id);
    }
}

/// Restores the rules in the module docs. Cheap when there are no annotations.
pub(crate) fn settle(score: &mut Score) {
    if score.annotations.is_empty() {
        return;
    }
    let tl = Timeline::of(score);
    let measures: Vec<MeasureId> = score.measures.iter().copied().collect();
    let total = tl.starts.last().copied().unwrap_or(Fraction::ZERO)
        + tl.lens.last().copied().unwrap_or(Fraction::ZERO);
    let mut spans: Vec<(AnnotationId, Fraction, Fraction)> = Vec::new();
    let mut gone = Vec::new();
    for a in score.annotations.values() {
        let Some(h) = a.harmony() else { continue };
        let (Some(si), Some(ei)) = (tl.index(h.start.measure), tl.index(h.end.measure)) else {
            gone.push(a.id);
            continue;
        };
        // A point past its bar's end is cut back to the bar line.
        let s = tl.starts[si] + h.start.offset.min(tl.lens[si]);
        let e = tl.starts[ei] + h.end.offset.min(tl.lens[ei]);
        let (s, e) = (s.max(Fraction::ZERO), e.min(total));
        if s >= e {
            gone.push(a.id);
        } else {
            spans.push((a.id, s, e));
        }
    }
    for id in gone {
        score.annotations.remove(&id);
    }
    spans.sort_by_key(|(id, s, _)| (*s, *id));
    for k in 0..spans.len() {
        if let Some(&(_, next, _)) = spans.get(k + 1)
            && spans[k].2 > next
        {
            spans[k].2 = next;
        }
    }
    let notes_gone = |n: &NoteId, score: &Score| score.note(*n).is_none();
    for (id, s, e) in spans {
        if s >= e {
            score.annotations.remove(&id);
            continue;
        }
        let start = start_at(&measures, &tl.starts, s).expect("inside");
        let end = end_at(&measures, &tl.starts, e).expect("inside");
        let stale: Vec<NoteId> = score.annotations[&id]
            .harmony()
            .expect("harmony")
            .harmony
            .notes
            .iter()
            .filter(|n| notes_gone(n, score))
            .copied()
            .collect();
        let h = harmony_mut(score, id).expect("harmony");
        if h.start != start {
            h.start = start;
        }
        if h.end != end {
            h.end = end;
        }
        if !stale.is_empty() {
            h.harmony.notes.retain(|n| !stale.contains(n));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_cannot_hide_or_reorder_characters() {
        for bad in ["G7\u{202E}", "C\u{200B}", "V\u{2066}7"] {
            assert!(symbol_problem("chord symbol", bad).is_some(), "{bad:?}");
            assert!(symbol_problem("Roman numeral", bad).is_some(), "{bad:?}");
        }
        assert!(symbol_problem("Roman numeral", "viiø7/V").is_none());
    }

    #[test]
    fn symbols_are_read_in_words() {
        assert_eq!(symbol_words("F#m7/A"), "F sharp minor 7 over A");
        assert_eq!(symbol_words("Bbmaj7"), "B flat major 7");
        assert_eq!(symbol_words("Am"), "A minor");
        assert_eq!(symbol_words("Bm7b5"), "B half-diminished 7");
        assert_eq!(symbol_words("C#dim7"), "C sharp diminished 7");
        assert_eq!(symbol_words("Gsus4"), "G sus4");
        assert_eq!(symbol_words("G7sus4"), "G 7 sus4");
        assert_eq!(symbol_words("Eaug"), "E augmented");
        assert_eq!(symbol_words("bVI"), "flat VI");
        assert_eq!(symbol_words("G7b9"), "G 7 flat 9");
        assert_eq!(symbol_words("C7#11"), "C 7 sharp 11");
        assert_eq!(symbol_words("Dm7b5/Ab"), "D half-diminished 7 over A flat");
        assert_eq!(symbol_words("C6/9"), "C 6 9");
        assert_eq!(symbol_words("C6/9/E"), "C 6 9 over E");
        assert_eq!(symbol_words("N.C."), "no chord");
        assert_eq!(numeral_words("V7/ii"), "five 7 of two minor");
        assert_eq!(numeral_words("vii°7/bVI"), "seven diminished 7 of flat six");
        // Case is heard: "minor" for lower case, nothing for upper.
        assert_eq!(numeral_words("vi"), "six minor");
        assert_eq!(numeral_words("VI"), "six");
        assert_eq!(numeral_words("ii65"), "two minor 6 5");
        assert_eq!(numeral_words("I64"), "one 6 4");
        assert_eq!(numeral_words("V42"), "five 4 2");
        assert_eq!(numeral_words("viiø7"), "seven half-diminished 7");
        assert_eq!(numeral_words("III+"), "three augmented");
        assert_eq!(numeral_words("IVmaj7"), "four major 7");
        assert_eq!(numeral_words("#iv°7"), "sharp four diminished 7");
        // Not a plain numeral: said as before.
        assert_eq!(numeral_words("N6"), "N6");
        assert_eq!(symbol_words("C"), "C");
        assert_eq!(symbol_words("G7/B"), "G 7 over B");
        assert_eq!(symbol_words("V65"), "V65");
    }

    #[test]
    fn keys_parse_and_print() {
        let k: KeyName = "F# minor".parse().unwrap();
        assert_eq!(k.to_string(), "F# minor");
        assert_eq!(k.words(), "F sharp minor");
        assert!("H major".parse::<KeyName>().is_err());
        assert!("C".parse::<KeyName>().is_err());
    }
}
