//! Part and full-score generation (DESIGN §7.3), at the full-score scope: a new piece
//! from a musician's request, in two steps.
//!
//! 1. **Plan.** The model turns the request into a score plan: the parts and their
//!    instruments, the meter, key and tempo, and the sections in order, each with its
//!    length, character and harmonic outline. Playford checks it by building it: the
//!    parts, signatures and bars become a skeleton score, and the outline becomes
//!    harmony spans on it. The plan can stop there (`stage: "plan"`), to be read,
//!    edited and passed back (`plan`).
//! 2. **Write.** The model writes the music a section at a time, all parts together,
//!    as PTF music lines (`written`), seeing the plan and the music so far. Each
//!    section must add up, stay in its bars and parts, and keep to the instruments'
//!    ranges; a planned chord whose essential tones do not sound goes back once. What
//!    the voice-leading checks find is reported, not sent back.
//!
//! The result is one change: the bars of the empty score removed, then one chunk that
//! adds the parts, bars and signatures and holds every section's music, then the
//! planned harmony. New parts and bars are named in it by name and number, since their
//! IDs are only known when it runs.

use std::cell::Cell;
use std::fmt::Write as _;
use std::ops::Range;
use std::str::FromStr;

use playford_core::{
    Cadence, Command, Document, HarmonicFunction, KeyName, MeasureRef, PartId, Score, Transaction,
    instrument,
};
use playford_io::ptf::{self, IdMode, WriteOptions};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::feature::{Context, Feature, FeatureInfo, Outcome, PREAMBLE, arg_bool, score_context};
use crate::harmony::{self, SpanAnswer, answer_format, build_with};
use crate::provider::{AiError, Effort, Message, Request};
use crate::written::Sheet;

/// Most bars a piece has.
pub const MAX_BARS: i64 = 128;
/// Most bars a section has: each is written in one answer, which must add up.
pub const MAX_SECTION: i64 = 32;
/// Most parts a piece has.
pub const MAX_PARTS: usize = 24;
/// Bars of the music so far shown with each section.
const BEFORE: usize = 16;

/// A score plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub title: String,
    pub summary: String,
    pub parts: Vec<PlanPart>,
    /// Which parts the voice-leading checks compare together, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Vec<String>>,
    pub time: String,
    pub key: String,
    pub tempo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo_text: Option<String>,
    /// An upbeat bar before section 1's bar 1, as a note value ("4", "8", "4.").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pickup: Option<String>,
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanPart {
    pub name: String,
    pub instrument: String,
    pub role: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    pub bars: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo_text: Option<String>,
    pub character: String,
    pub chords: Vec<PlanChord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanChord {
    /// Counted from 1 within the section.
    pub bar: i64,
    pub beat: String,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roman: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<HarmonicFunction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cadence: Option<Cadence>,
}

fn plan_schema() -> Value {
    let text = |d: &str| json!({"type": "string", "description": d});
    let chord = json!({
        "type": "object",
        "properties": {
            "bar": {"type": "integer", "description": "Bar within the section, counting from 1."},
            "beat": text("Where it starts in the bar, counting beats from 1: \"1\", \"3\", \"2 1/2\"."),
            "symbol": text("Chord symbol, or \"N.C.\" for no harmony."),
            "roman": text("Roman numeral in the key: \"V65\", \"ii7\", \"V7/V\"."),
            "key": text("Only when the numeral is in another key than the section's (a tonicization)."),
            "function": {"type": "string", "enum": ["tonic", "predominant", "dominant", "other"]},
            "cadence": {"type": "string", "enum": ["authentic", "half", "plagal", "deceptive"], "description": "Only on the chord a cadence ends on."}
        },
        "required": ["bar", "beat", "symbol"],
        "additionalProperties": false
    });
    let chords = json!({
        "type": "array",
        "description": "The section's harmonic outline in time order, the first at bar 1, beat 1; each chord lasts until the next starts, the last to the end of the section.",
        "items": chord
    });
    json!({
        "type": "object",
        "properties": {
            "title": text("The piece's title."),
            "summary": text("Two to four plain sentences: the form, the character, how the parts share the music. It may be read aloud."),
            "parts": {
                "type": "array",
                "description": "The parts in score order, top to bottom.",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": text("The part's name, unique: \"Violin I\", \"Piano\"."),
                        "instrument": text("An instrument ID from Playford's table: \"violin\", \"clarinet-bb\"."),
                        "role": text("What it does in the piece, in a few words: \"melody\", \"bass line and harmony\"."),
                    },
                    "required": ["name", "instrument", "role"],
                    "additionalProperties": false
                }
            },
            "groups": {
                "type": "array",
                "description": "Optional: which parts the voice-leading checks compare together, by name, when the parts are not one texture (a solo and its accompaniment: [[\"Flute\"], [\"Piano\"]]). Leave out for an ensemble of equal voices.",
                "items": {"type": "array", "items": {"type": "string"}}
            },
            "time": text("The opening time signature: \"3/4\", \"6/8\"."),
            "key": text("The opening key: \"D major\", \"F# minor\"."),
            "tempo": text("The opening tempo as a beat's note value, \"=\" and beats a minute: \"4=96\", \"4.=60\", \"2=72\"."),
            "tempo_text": text("Optional words for the tempo mark: \"Allegro\", \"Gently\"."),
            "pickup": text("Optional: an upbeat bar before the first full bar, its length as a note value: \"4\" a quarter, \"8\" an eighth, \"4.\" a dotted quarter. Leave out to start on a downbeat."),
            "sections": {
                "type": "array",
                "description": "The sections in order; together they are the whole piece.",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": text("\"A\", \"Intro\", \"B (development)\"."),
                        "bars": {"type": "integer", "description": "How many bars long."},
                        "key": text("The section's key, when it changes here: \"A major\". Leave out to keep the key before."),
                        "time": text("A new time signature from here. Leave out to keep it."),
                        "tempo": text("A new tempo from here, like the opening one. Leave out to keep it."),
                        "tempo_text": text("Words for a new tempo mark."),
                        "character": text("One or two sentences for whoever writes the notes: material, texture, dynamics, which part leads, how it ends."),
                        "chords": chords,
                    },
                    "required": ["name", "bars", "character", "chords"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["title", "summary", "parts", "time", "key", "tempo", "sections"],
        "additionalProperties": false
    })
}

pub(crate) fn section_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "description": {"type": "string", "description": "One or two plain sentences on what the section does; it may be read aloud."},
            "music": {"type": "string", "description": "PTF music lines for the section's bars, one line per staff and voice used, without IDs."}
        },
        "required": ["description", "music"],
        "additionalProperties": false
    })
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Written {
    pub description: String,
    pub music: String,
}

/// A plan, built: the skeleton score and what the sections are on it.
struct Laid {
    /// The commands that empty the score, and the score they leave.
    empty: Vec<Command>,
    emptied: Score,
    /// The emptied score with the plan's parts, bars and signatures in.
    skeleton: Score,
    /// Each section's bars, as measure indexes.
    ranges: Vec<Range<usize>>,
    /// The outline as harmony spans in score bar numbers, and each section's share.
    outline: harmony::Answer,
    shares: Vec<Range<usize>>,
}

/// Text for a PTF string: no quotes, backslashes or line breaks, which would end
/// the string or start an escape in it.
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '"' => '\'',
            '\\' => '/',
            c => c,
        })
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn time_ok(t: &str) -> bool {
    let Some((a, b)) = t.trim().split_once('/') else {
        return false;
    };
    a.parse::<u32>().is_ok_and(|a| a > 0) && b.parse::<u32>().is_ok_and(|b| b.is_power_of_two())
}

/// A tempo mark's text for a global cell: "tempo 4=96 \"Allegro\"".
fn tempo_cell(tempo: &str, words: Option<&str>) -> Result<String, String> {
    let t: String = tempo.split_whitespace().collect();
    let Some((beat, rate)) = t.split_once('=') else {
        return Err(format!(
            "tempo {tempo:?} is not a beat and a rate, such as \"4=96\""
        ));
    };
    if beat.is_empty()
        || !beat
            .trim_end_matches('.')
            .chars()
            .all(|c| c.is_ascii_digit())
    {
        return Err(format!("tempo {tempo:?}: {beat:?} is not a note value"));
    }
    if !rate.parse::<u32>().is_ok_and(|r| (1..=1000).contains(&r)) {
        return Err(format!(
            "tempo {tempo:?}: {rate:?} is not a rate from 1 to 1000"
        ));
    }
    let mut cell = format!("tempo {beat}={rate}");
    if let Some(w) = words.map(clean).filter(|w| !w.is_empty()) {
        let _ = write!(cell, " \"{w}\"");
    }
    Ok(cell)
}

/// A pickup's length as a fraction of a whole note, for a global cell: "4." gives
/// "3/8". A fraction ("1/4") is taken as it is.
fn pickup_fraction(p: &str) -> Result<String, String> {
    let p = p.trim();
    let bad = || format!("pickup {p:?} is not a note value such as \"4\", \"8\" or \"4.\"");
    if let Some((a, b)) = p.split_once('/') {
        return match (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
            (Ok(a), Ok(b)) if a > 0 && b.is_power_of_two() => Ok(format!("{a}/{b}")),
            _ => Err(bad()),
        };
    }
    let dots = p.len() - p.trim_end_matches('.').len();
    let n: u32 = p.trim_end_matches('.').parse().map_err(|_| bad())?;
    if !n.is_power_of_two() || n > 64 || dots > 2 {
        return Err(bad());
    }
    Ok(format!("{}/{}", (1u32 << (dots + 1)) - 1, n << dots))
}

/// Builds a plan on the score (which has no parts), or says what is wrong with it.
fn lay_out(score: &Score, plan: &Plan) -> Result<Laid, String> {
    let mut problems = Vec::new();
    // The parts.
    if plan.parts.is_empty() || plan.parts.len() > MAX_PARTS {
        problems.push(format!("a piece has 1 to {MAX_PARTS} parts"));
    }
    let mut found = Vec::new();
    for (i, p) in plan.parts.iter().enumerate() {
        let name = clean(&p.name);
        let at = format!("part {} ({name})", i + 1);
        if name.is_empty() {
            problems.push(format!("part {}: give it a name", i + 1));
        } else if plan.parts[..i]
            .iter()
            .any(|o| clean(&o.name).eq_ignore_ascii_case(&name))
        {
            problems.push(format!("{at}: another part has that name"));
        }
        match instrument::find(&p.instrument) {
            Some(ins) => found.push(ins),
            None => problems.push(format!(
                "{at}: {:?} is not an instrument in Playford's table; use one of its IDs",
                p.instrument
            )),
        }
    }
    for g in &plan.groups {
        for n in g {
            if !plan
                .parts
                .iter()
                .any(|p| clean(&p.name).eq_ignore_ascii_case(&clean(n)))
            {
                problems.push(format!("groups: no part is named {n:?}"));
            }
        }
    }
    // The signatures.
    if !time_ok(&plan.time) {
        problems.push(format!(
            "time {:?} is not a time signature such as \"3/4\"",
            plan.time
        ));
    }
    if let Err(e) = KeyName::from_str(&plan.key) {
        problems.push(format!("key: {e}"));
    }
    if let Err(e) = tempo_cell(&plan.tempo, None) {
        problems.push(e);
    }
    let pickup = match plan
        .pickup
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(pickup_fraction)
    {
        Some(Err(e)) => {
            problems.push(e);
            None
        }
        Some(Ok(f)) => Some(f),
        None => None,
    };
    // The sections.
    if plan.sections.is_empty() {
        problems.push("a piece has at least one section".into());
    }
    let total: i64 = plan.sections.iter().map(|s| s.bars.max(0)).sum();
    if total > MAX_BARS {
        problems.push(format!(
            "the sections come to {total} bars; a piece has at most {MAX_BARS}"
        ));
    }
    for (i, s) in plan.sections.iter().enumerate() {
        let at = format!("section {} ({})", i + 1, s.name.trim());
        if !(1..=MAX_SECTION).contains(&s.bars) {
            problems.push(format!(
                "{at}: a section is 1 to {MAX_SECTION} bars; split a longer one"
            ));
        }
        if let Some(t) = &s.time
            && !time_ok(t)
        {
            problems.push(format!(
                "{at}: time {t:?} is not a time signature such as \"3/4\""
            ));
        }
        if let Some(Err(e)) = s.key.as_deref().map(KeyName::from_str) {
            problems.push(format!("{at}: key: {e}"));
        }
        if let Some(Err(e)) = s.tempo.as_deref().map(|t| tempo_cell(t, None)) {
            problems.push(format!("{at}: {e}"));
        }
        // Section 1 may start in the pickup, bar 0.
        let lowest = if i == 0 && pickup.is_some() { 0 } else { 1 };
        match s.chords.first() {
            None => problems.push(format!("{at}: give it at least one chord")),
            Some(c) if !(lowest..=1).contains(&c.bar) || c.beat.trim() != "1" => {
                problems.push(format!(
                    "{at}: the first chord starts at bar 1, beat 1{}",
                    if lowest == 0 {
                        " (or in the pickup, bar 0)"
                    } else {
                        ""
                    }
                ))
            }
            _ => {}
        }
        for (j, c) in s.chords.iter().enumerate() {
            if !(lowest..=s.bars).contains(&c.bar) {
                problems.push(format!(
                    "{at}, chord {}: bar {} is not in the section's {} bars",
                    j + 1,
                    c.bar,
                    s.bars
                ));
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }

    // The skeleton, as a chunk: parts, groups and a global line, and no music.
    let mut text = String::from("ptf 1\n");
    if score.metadata().title.is_none() && !clean(&plan.title).is_empty() {
        let _ = writeln!(text, "title \"{}\"", clean(&plan.title));
    }
    for (i, (p, ins)) in plan.parts.iter().zip(&found).enumerate() {
        let _ = write!(
            text,
            "part p{} \"{}\" instrument \"{}\" clefs",
            i + 1,
            clean(&p.name),
            ins.id
        );
        for c in ins.clefs {
            let _ = write!(text, " {}", ptf::clef_name(*c));
        }
        let t = ins.transposition;
        if t.diatonic != 0 || t.chromatic != 0 {
            let _ = write!(text, " transpose {}/{}", t.diatonic, t.chromatic);
        }
        text.push('\n');
    }
    if !plan.groups.is_empty() {
        let alias = |n: &String| {
            plan.parts
                .iter()
                .position(|p| clean(&p.name).eq_ignore_ascii_case(&clean(n)))
                .map(|i| format!("p{}", i + 1))
                .expect("checked above")
        };
        let groups: Vec<String> = plan
            .groups
            .iter()
            .filter(|g| !g.is_empty())
            .map(|g| g.iter().map(alias).collect::<Vec<_>>().join(" "))
            .collect();
        let _ = writeln!(text, "groups {}", groups.join(" | "));
    }
    let mut cells = Vec::new();
    let (mut time, mut key) = (
        plan.time.trim().to_string(),
        KeyName::from_str(&plan.key).expect("checked"),
    );
    let tempo = tempo_cell(&plan.tempo, plan.tempo_text.as_deref())?;
    for (i, s) in plan.sections.iter().enumerate() {
        let mut cell = Vec::new();
        let new_time = s.time.as_deref().map(str::trim).filter(|t| *t != time);
        let new_key = s
            .key
            .as_deref()
            .map(|k| KeyName::from_str(k).expect("checked"))
            .filter(|k| *k != key);
        if i == 0 {
            if let Some(f) = &pickup {
                cell.push(format!("pickup {f}"));
            }
            cell.push(format!("time {time} key {key} {tempo}"));
        }
        if let Some(t) = new_time {
            time = t.to_string();
            cell.push(format!("time {time}"));
        }
        if let Some(k) = new_key {
            key = k;
            cell.push(format!("key {key}"));
        }
        if let Some(t) = &s.tempo {
            cell.push(tempo_cell(t, s.tempo_text.as_deref())?);
        }
        cells.push(cell.join(" "));
        // With a pickup, section 1 has it and then all its bars.
        let rest = if i == 0 && pickup.is_some() { 0 } else { 1 };
        cells.extend((rest..s.bars).map(|_| String::new()));
    }
    let first_bar = if pickup.is_some() { 0 } else { 1 };
    let _ = writeln!(
        text,
        "global {first_bar}-{}: |{}",
        first_bar + cells.len() as i64 - 1,
        cells
            .iter()
            .map(|c| if c.is_empty() {
                " |".to_string()
            } else {
                format!(" {c} |")
            })
            .collect::<String>()
    );

    let mut doc = Document::scratch(score, 0);
    let mut empty = Vec::new();
    if score.measure_count() > 0 {
        empty.push(Command::RemoveMeasures {
            from: MeasureRef::Id {
                id: score.measure_id_at(0).expect("has bars"),
            },
            count: score.measure_count() as u32,
        });
        doc.apply(&Transaction {
            label: "Empty the score".into(),
            commands: empty.clone(),
        })
        .map_err(|e| format!("Playford could not empty the score: {}", e.message))?;
    }
    let emptied = doc.score().clone();
    let chunk = ptf::chunk(&emptied, &text).map_err(|e| {
        format!(
            "the plan could not be built: {}",
            e.iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        )
    })?;
    doc.apply(&chunk.transaction)
        .map_err(|e| format!("the plan could not be built: {}", e.message))?;
    let skeleton = doc.score().clone();

    // The outline, on the skeleton.
    let mut ranges = Vec::new();
    let mut shares = Vec::new();
    let mut spans = Vec::new();
    let mut key = KeyName::from_str(&plan.key).expect("checked");
    let mut start = 0usize;
    let mut added = false;
    for (i, s) in plan.sections.iter().enumerate() {
        if let Some(k) = s.key.as_deref() {
            key = KeyName::from_str(k).expect("checked");
        }
        let first = spans.len();
        // Section 1's bar 1 is the score's bar 1, after a pickup or not.
        let bar_one = if i == 0 {
            1
        } else {
            skeleton.measure_number(start)
        };
        let upbeat = i == 0 && pickup.is_some();
        if upbeat && s.chords.first().is_some_and(|c| c.bar == 1) {
            // A pickup the outline does not harmonize.
            added = true;
            spans.push(SpanAnswer {
                bar: 0,
                beat: "1".into(),
                symbol: harmony::NO_CHORD.into(),
                roman: None,
                key: key.to_string(),
                function: None,
                cadence: None,
                confidence: None,
                rationale: String::new(),
                implied: false,
                dissonance: false,
            });
        }
        for c in &s.chords {
            spans.push(SpanAnswer {
                bar: bar_one + c.bar - 1,
                beat: c.beat.trim().to_string(),
                symbol: c.symbol.trim().to_string(),
                roman: c.roman.clone(),
                key: c
                    .key
                    .clone()
                    .filter(|k| !k.trim().is_empty())
                    .unwrap_or_else(|| key.to_string()),
                function: c.function,
                cadence: c.cadence,
                confidence: None,
                rationale: String::new(),
                implied: false,
                dissonance: false,
            });
        }
        shares.push(first..spans.len());
        let length = s.bars as usize + usize::from(upbeat);
        ranges.push(start..start + length);
        start += length;
    }
    let outline = harmony::Answer {
        summary: plan.summary.clone(),
        spans,
    };
    build_with(
        &skeleton,
        0..skeleton.measure_count(),
        &outline,
        "Planned harmony",
        |_, _, _, _| Ok(Vec::new()),
    )
    .map_err(|e| {
        // Say where in the plan, not where in the score.
        let mut said = e;
        for (i, share) in shares.iter().enumerate() {
            // The span Playford added over an unharmonized pickup is no chord of the plan.
            let skip = usize::from(i == 0 && added);
            for (j, k) in share.clone().enumerate().skip(skip) {
                said = said.replace(
                    &format!("span {} (", k + 1),
                    &format!("section {} chord {} (", i + 1, j + 1 - skip),
                );
            }
        }
        format!("the harmonic outline: {said}")
    })?;
    Ok(Laid {
        empty,
        emptied,
        skeleton,
        ranges,
        outline,
        shares,
    })
}

/// Where planned chords' essential tones do not sound, a line each.
fn harmony_gaps(score: &Score, range: &Range<usize>, spans: &[SpanAnswer]) -> Vec<String> {
    let analysis = playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    );
    let mut gaps = Vec::new();
    let part = harmony::Answer {
        summary: String::new(),
        spans: spans.to_vec(),
    };
    let _ = build_with(score, range.clone(), &part, "", |s, chord, from, to| {
        let sounding: Vec<u8> = analysis
            .slices
            .iter()
            .filter(|sl| sl.start < to && sl.start + sl.duration > from)
            .flat_map(|sl| sl.notes.iter())
            .map(|n| playford_theory::PitchName::of(n.pitch).pitch_class())
            .collect();
        let missing: Vec<String> = chord
            .tones()
            .iter()
            .filter(|(t, required)| *required && !sounding.contains(&t.pitch_class()))
            .map(|(t, _)| t.to_string())
            .collect();
        if !missing.is_empty() {
            gaps.push(format!(
                "bar {} beat {}, {}: {} {} not sound",
                s.bar,
                s.beat,
                s.symbol,
                missing.join(" and "),
                if missing.len() == 1 { "does" } else { "do" }
            ));
        }
        Ok(Vec::new())
    });
    gaps
}

/// A section written and checked.
struct Done {
    score: Score,
    found: Vec<String>,
    gaps: Vec<String>,
}

/// Why a section could not be used, and whether only for planned chords not sounding.
struct Failed {
    why: String,
    gaps_only: bool,
}

fn check_section(
    so_far: &Score,
    sheet: &Sheet,
    range: &Range<usize>,
    spans: &[SpanAnswer],
    w: &Written,
    strict: bool,
) -> Result<Done, Failed> {
    let fail = |why: String| Failed {
        why,
        gaps_only: false,
    };
    let tx = sheet.music(so_far, &w.music).map_err(fail)?;
    let mut doc = Document::scratch(so_far, 0);
    doc.apply(&tx)
        .map_err(|e| fail(format!("the music does not fit the score: {}", e.message)))?;
    let s = doc.score();
    let analysis = playford_theory::analyze(
        s,
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    );
    let mut errors = Vec::new();
    let mut found = Vec::new();
    for i in &analysis.issues {
        let line = format!("bar {} beat {}: {}", i.at.bar, i.at.beat, i.message);
        match i.severity {
            playford_theory::Severity::Error => errors.push(line),
            playford_theory::Severity::Warning => found.push(line),
            _ => {}
        }
    }
    if !errors.is_empty() {
        return Err(fail(errors.join(" ")));
    }
    let gaps = harmony_gaps(s, range, spans);
    if strict && !gaps.is_empty() {
        return Err(Failed {
            why: format!(
                "the planned chords do not all sound: {}. Write each chord's essential tones somewhere in its span (a melody note counts), or follow the plan more closely",
                gaps.join("; ")
            ),
            gaps_only: true,
        });
    }
    Ok(Done {
        score: s.clone(),
        found,
        gaps,
    })
}

/// The plan in words.
fn plan_words(plan: &Plan) -> String {
    let mut out = format!("{}\n{}\n\nParts:\n", plan.title.trim(), plan.summary.trim());
    for p in &plan.parts {
        let ins = instrument::find(&p.instrument).map_or(p.instrument.as_str(), |i| i.name);
        let _ = writeln!(out, "  {} ({ins}): {}", p.name.trim(), p.role.trim());
    }
    if !plan.groups.is_empty() {
        let g: Vec<String> = plan.groups.iter().map(|g| g.join(", ")).collect();
        let _ = writeln!(out, "Checked together: {}", g.join(" | "));
    }
    let total: i64 = plan.sections.iter().map(|s| s.bars).sum();
    let upbeat = plan
        .pickup
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!(", after a pickup ({})", p.trim()))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "\n{}, {}, tempo {}{}; {total} bars{upbeat}.\n\nSections:",
        plan.time.trim(),
        plan.key.trim(),
        plan.tempo.trim(),
        plan.tempo_text
            .as_deref()
            .map(|t| format!(" ({})", t.trim()))
            .unwrap_or_default()
    );
    let mut first = 1;
    for (i, s) in plan.sections.iter().enumerate() {
        let mut changes = Vec::new();
        if let Some(k) = &s.key {
            changes.push(k.trim().to_string());
        }
        if let Some(t) = &s.time {
            changes.push(t.trim().to_string());
        }
        if let Some(t) = &s.tempo {
            changes.push(format!("tempo {}", t.trim()));
        }
        let _ = writeln!(
            out,
            "{}. {}, bars {first} to {}{}: {}",
            i + 1,
            s.name.trim(),
            first + s.bars - 1,
            if changes.is_empty() {
                String::new()
            } else {
                format!(" ({})", changes.join(", "))
            },
            s.character.trim()
        );
        let chords: Vec<String> = s
            .chords
            .iter()
            .map(|c| {
                let mut w = format!("{}.{} {}", c.bar, c.beat.trim(), c.symbol.trim());
                if let Some(r) = c.roman.as_deref().filter(|r| !r.trim().is_empty()) {
                    let _ = write!(w, " ({})", r.trim());
                }
                w
            })
            .collect();
        let _ = writeln!(out, "   {}", chords.join(", "));
        first += s.bars;
    }
    out
}

/// The plan from the `plan` argument: an object, or its JSON as text.
fn given_plan(v: &Value) -> Result<Option<Plan>, AiError> {
    let bad = |e: serde_json::Error| AiError::Invalid(format!("plan is not a score plan: {e}"));
    match v {
        Value::Null => Ok(None),
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => serde_json::from_str(s).map(Some).map_err(bad),
        v => serde_json::from_value(v.clone()).map(Some).map_err(bad),
    }
}

fn instrument_list() -> String {
    instrument::INSTRUMENTS
        .iter()
        .map(|i| format!("{} ({})", i.id, i.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The measure references in a harmony command, by number: new bars' IDs are only
/// known when the change runs.
fn by_number(score: &Score, c: &mut Command) {
    let number = |m: &mut MeasureRef| {
        if let MeasureRef::Id { id } = m
            && let Some(i) = score.measure_index(*id)
        {
            *m = MeasureRef::Number {
                number: score.measure_number(i),
            };
        }
    };
    if let Command::ReplaceHarmony { from, spans, .. } = c {
        number(from);
        for s in spans {
            number(&mut s.from.measure);
            number(&mut s.to.measure);
        }
    }
}

/// The sections asked for, as indexes: "2", "1-3", "1,3", or a number; `None` when
/// not given.
fn chosen(v: &Value, count: usize) -> Result<Option<Vec<usize>>, AiError> {
    let bad = || {
        AiError::Invalid(format!(
            "sections are section numbers from 1 to {count}: \"2\", \"1-3\" or \"1,3\""
        ))
    };
    let text = match v {
        Value::Null => return Ok(None),
        Value::Number(n) => n.to_string(),
        Value::String(s) if s.trim().is_empty() => return Ok(None),
        Value::String(s) => s.clone(),
        _ => return Err(bad()),
    };
    let mut out = Vec::new();
    for piece in text.split(',') {
        let (a, b) = piece.split_once('-').unwrap_or((piece, piece));
        let (a, b): (usize, usize) = (
            a.trim().parse().map_err(|_| bad())?,
            b.trim().parse().map_err(|_| bad())?,
        );
        if a == 0 || b < a || b > count {
            return Err(bad());
        }
        for k in a - 1..b {
            if !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out.sort_unstable();
    Ok(Some(out))
}

/// A score's frame: its part and global lines, without IDs (parts, bars, meters,
/// keys, pickup and tempo marks).
fn frame(score: &Score) -> Vec<String> {
    ptf::write(
        score,
        &WriteOptions {
            ids: IdMode::None,
            ..WriteOptions::default()
        },
    )
    .lines()
    .filter(|l| l.starts_with("part ") || l.starts_with("global "))
    .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
    .collect()
}

/// The lines of a written skeleton that build it, for a chunk on the emptied score:
/// its header and global lines, and a global line of empty cells for every run of bars
/// the writer gave none (it writes them only where something changes), so the chunk
/// adds every bar whether or not music is written in it.
fn frame_text(skeleton: &Score, written: &str) -> String {
    let mut text = String::new();
    let mut covered = std::collections::BTreeSet::new();
    for line in written.lines() {
        let word = line.split_whitespace().next().unwrap_or("");
        if !matches!(
            word,
            "ptf" | "title" | "composer" | "part" | "groups" | "global"
        ) {
            continue;
        }
        text.push_str(line);
        text.push('\n');
        if word == "global" {
            let range = line[6..].split(':').next().unwrap_or("").trim();
            let (a, b) = range.split_once('-').unwrap_or((range, range));
            if let (Ok(a), Ok(b)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>()) {
                covered.extend(a..=b);
            }
        }
    }
    let count = skeleton.measure_count();
    let numbers: Vec<i64> = (0..count).map(|i| skeleton.measure_number(i)).collect();
    let mut k = 0;
    while k < numbers.len() {
        if covered.contains(&numbers[k]) {
            k += 1;
            continue;
        }
        let start = k;
        while k < numbers.len() && !covered.contains(&numbers[k]) {
            k += 1;
        }
        let _ = writeln!(
            text,
            "global {}-{}: |{}",
            numbers[start],
            numbers[k - 1],
            " |".repeat(k - start)
        );
    }
    text
}

/// Whether any part has a note in the bars.
fn any_notes(score: &Score, range: &Range<usize>) -> bool {
    let staves: Vec<playford_core::StaffId> = score
        .parts()
        .flat_map(|p| p.staves.iter().copied())
        .collect();
    crate::suggest::has_notes(score, &staves, range)
}

/// Writes a new piece from a request.
pub struct Compose;

impl Feature for Compose {
    fn info(&self) -> FeatureInfo {
        FeatureInfo {
            id: "compose",
            title: "Compose a piece",
            description: "Writes music from a request. Into a score with no parts (`playford new`), a whole piece: first a plan (parts, meter, key, tempo, and sections with their harmony), then the music, a section at a time; with stage=plan it stops at the plan, to be edited and passed back as plan. Into a score with parts, one part (part), new or rewritten, against the others, over the bars chosen or the whole score; or, with bars chosen and no part, those bars in the parts the score has (all, or parts).",
            args_schema: json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "What to write: \"a 16-bar jig for fiddle and guitar in D\". Needed unless a plan is given."},
                    "stage": {"type": "string", "enum": ["plan", "music"], "description": "plan: stop at the plan and give it back as data; music (the default): write the music too."},
                    "plan": {"type": "object", "description": "A plan from stage=plan, edited or not (an object, or its JSON as text): the music is written from it, with no new plan."},
                    "sections": {"type": "string", "description": "The plan's sections to write: \"1\", \"2-3\", \"1,3\". By default all of them, or, in a score the plan built, every one still empty. A score the plan built takes more sections later, with the same plan."},
                    "part": {"type": "string", "description": "In a score with parts: the part to write, by name. A part the score has is rewritten in the bars; a new name adds a part."},
                    "instrument": {"type": "string", "description": "A new part's instrument, from the table (\"cello\"). By default found from the part's name."},
                    "before": {"type": "string", "description": "Put a new part above this one. By default it goes where its instrument does in score order."},
                    "parts": {"type": "string", "description": "With bars chosen and no part: the parts to write in them, by name, separated by commas (\"Flute, Piano\"). By default every part."},
                    "replace": {"type": "boolean", "description": "Allow rewriting parts, or a plan's sections, that have notes."}
                },
                "additionalProperties": false,
            }),
            changes_score: true,
            alternatives: false,
        }
    }

    fn run(&self, cx: &Context) -> Result<Outcome, AiError> {
        let score = cx.score;
        // A score with parts: one part or some bars, or more sections of a plan.
        let continuing = score.parts().next().is_some();
        if continuing && cx.args["plan"].is_null() {
            return crate::part_scope::run(cx);
        }
        for arg in ["part", "parts", "instrument", "before", "replace"] {
            if continuing && arg == "replace" {
                continue;
            }
            if !cx.args[arg].is_null() {
                return Err(AiError::Invalid(if continuing {
                    format!(
                        "{arg} is for writing parts or bars without a plan; with a plan, compose writes the plan's sections (sections)"
                    )
                } else {
                    format!(
                        "{arg} is for writing one part into a score that has parts; this one has none, so compose writes a whole piece"
                    )
                }));
            }
        }
        if cx.bars.is_some() {
            return Err(AiError::Invalid(
                "compose writes the whole piece; it takes no bars".into(),
            ));
        }
        let stage = match cx.args["stage"].as_str().map(str::trim) {
            None | Some("") | Some("music") => false,
            Some("plan") => true,
            Some(s) => {
                return Err(AiError::Invalid(format!(
                    "stage is \"plan\" or \"music\", not {s:?}"
                )));
            }
        };
        let prompt = cx.args["prompt"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let given = given_plan(&cx.args["plan"])?;
        if stage && given.is_some() {
            return Err(AiError::Invalid(
                "a plan is given, so there is no plan to make; leave out stage, or the plan".into(),
            ));
        }
        // A plan's frame is laid out on an empty score; going on, the score must be it.
        let empty = Score::new();
        let base = if continuing { &empty } else { score };

        // The plan.
        let plan = match given {
            Some(p) => {
                lay_out(base, &p).map_err(|e| AiError::Invalid(format!("the plan given: {e}")))?;
                p
            }
            None => {
                let prompt = prompt
                    .ok_or_else(|| AiError::Invalid("say what to write, in prompt".into()))?;
                let system = format!(
                    "{PREAMBLE}\n\n\
You are a composer planning a new piece from a musician's request. Plan it as a score plan: \
the parts, the opening meter, key and tempo, and the form as sections in order, each with its \
length in bars, its character, and its harmonic outline. Another step writes the notes from the \
plan a section at a time, so make the plan clear and complete: the character says what each \
section's material, texture and dynamics are and which part leads, and the outline gives the \
harmonic rhythm the music will follow, with the cadences that end phrases and sections.\n\n\
- Choose instruments that suit the request, each by an ID from Playford's table: {}.\n\
- A piece is at most {MAX_BARS} bars and a section at most {MAX_SECTION}; split longer sections. \
Keep phrase lengths natural (4 and 8 bars, unless the style says otherwise).\n\
- A piece that starts on an upbeat has a pickup: its length as a note value. It comes before \
section 1's bar 1 and is not counted in the section's bars; section 1's chords may start in \
it, at bar 0 (otherwise it has no harmony).\n\
- Chords are counted within their section: bar 1 is the section's first full bar.\n\n\
{}",
                    instrument_list(),
                    answer_format(),
                );
                let mut r = Request::new(
                    system,
                    vec![Message::user(format!(
                        "<musician_request>\n{prompt}\n</musician_request>"
                    ))],
                );
                r.effort = Some(Effort::High);
                r.max_tokens = 16_000;
                cx.session
                    .structured(r, plan_schema(), |p: &Plan| lay_out(score, p).map(|_| ()))?
            }
        };
        let laid = lay_out(base, &plan).map_err(AiError::Unusable)?;
        if continuing {
            let (want, have) = (frame(&laid.skeleton), frame(score));
            if want != have {
                let differ = want
                    .iter()
                    .zip(&have)
                    .find(|(w, h)| w != h)
                    .map(|(w, h)| format!(": the plan has `{w}`, the score `{h}`"))
                    .unwrap_or_default();
                return Err(AiError::Invalid(format!(
                    "the score is not the one this plan built (its parts, bars, meters, keys and tempo marks must be as the plan says){differ}"
                )));
            }
        }
        let count = plan.sections.len();
        let asked = chosen(&cx.args["sections"], count)?;
        let todo: Vec<usize> = match (asked, continuing) {
            (Some(ks), _) => ks,
            (None, false) => (0..count).collect(),
            // Going on: the sections with no notes yet.
            (None, true) => (0..count)
                .filter(|k| !any_notes(score, &laid.ranges[*k]))
                .collect(),
        };
        if todo.is_empty() {
            return Err(AiError::Invalid(
                "every section has notes; say which to write again, with sections and replace=true"
                    .into(),
            ));
        }
        if continuing && !arg_bool(&cx.args, "replace")?.unwrap_or(false) {
            let full: Vec<String> = todo
                .iter()
                .filter(|k| any_notes(score, &laid.ranges[**k]))
                .map(|k| (k + 1).to_string())
                .collect();
            if !full.is_empty() {
                return Err(AiError::Invalid(format!(
                    "section {} has notes already; pass replace=true to write it again",
                    full.join(", ")
                )));
            }
        }
        if stage {
            return Ok(Outcome {
                text: format!(
                    "{}\nThis is the plan only. Pass it back as plan (edited or not) to write the music.",
                    plan_words(&plan)
                ),
                data: Some(serde_json::to_value(&plan).expect("serializes")),
                ..Default::default()
            });
        }

        // The music, a section at a time.
        let plan_json = serde_json::to_string_pretty(&plan).expect("serializes");
        let request = prompt.map_or_else(String::new, |p| {
            format!("\n\n<musician_request>\n{p}\n</musician_request>")
        });
        let mut so_far = if continuing {
            score.clone()
        } else {
            laid.skeleton.clone()
        };
        let parts: Vec<PartId> = so_far.parts().map(|p| p.id).collect();
        let mut written: Vec<(usize, String)> = Vec::new();
        let mut report = String::new();
        for &k in &todo {
            let section = &plan.sections[k];
            let range = &laid.ranges[k];
            let spans = &laid.outline.spans[laid.shares[k].clone()];
            let sheet = Sheet::new(&so_far, &parts, range);
            let (a, b) = sheet.bars();
            let heads = sheet
                .line_heads()
                .iter()
                .map(|h| format!("`{h} | ... |`"))
                .collect::<Vec<_>>()
                .join(", ");
            let system = format!(
                "{PREAMBLE}\n\n\
You are a composer writing a new piece from a plan, one section at a time. Write the section \
you are asked for, in every part, so that it carries out the plan: its character, its texture, \
and its harmonic outline, whose chords each sound (every essential tone somewhere in the \
chord's span, in any part). Make it follow on from the music before it (and lead into any after it), and give each part \
music its player would enjoy and can play.\n\n\
Write `music` as PTF music lines without IDs, one line per staff and voice used, starting \
{heads}. {}. Every bar adds up to its length; a staff or voice you leave out rests, and \
whatever these bars hold now is replaced. Write every \
part's pitches as they sound, transposing parts too: PTF holds concert pitch, and a part \
line's `transpose` only says how the part is printed. \
PTF has no dynamics, articulations or ornaments yet: leave them out, and \
mention any that matter in the description. Playford checks the section and sends back what does not fit: bars that do not add up, notes \
outside a part's range, planned chords that do not sound. It also reports what the \
common-practice voice-leading checks find, so follow them where the style does.",
                sheet.part_words(&so_far),
            );
            let window =
                range.start.saturating_sub(BEFORE)..(range.end + 4).min(so_far.measure_count());
            let chords: Vec<String> = spans
                .iter()
                .map(|s| {
                    let mut w = format!("bar {} beat {}: {}", s.bar, s.beat, s.symbol);
                    if let Some(r) = &s.roman {
                        let _ = write!(w, " ({r} in {})", s.key);
                    }
                    if let Some(c) = s.cadence {
                        let _ = write!(
                            w,
                            ", {} cadence",
                            serde_json::to_value(c)
                                .expect("serializes")
                                .as_str()
                                .unwrap_or("")
                        );
                    }
                    w
                })
                .collect();
            let user = format!(
                "The plan, as JSON:\n{plan_json}{request}\n\n{}\n\nWrite section {} of {count}, \"{}\": bars {a} to {b}. {}\nIts chords, in the score's bar numbers: {}.",
                score_context(&so_far, Some(window)),
                k + 1,
                section.name.trim(),
                section.character.trim(),
                chords.join("; "),
            );
            let mut r = Request::new(system, vec![Message::user(user)]);
            r.effort = Some(Effort::High);
            r.max_tokens = 32_000;
            let sent = Cell::new(false);
            let answer: Written = cx.session.structured(r, section_schema(), |w: &Written| {
                match check_section(&so_far, &sheet, range, spans, w, !sent.get()) {
                    Ok(_) => Ok(()),
                    Err(f) => {
                        if f.gaps_only {
                            sent.set(true);
                        }
                        Err(f.why)
                    }
                }
            })?;
            let done = check_section(&so_far, &sheet, range, spans, &answer, false)
                .map_err(|f| AiError::Unusable(f.why))?;
            let _ = writeln!(
                report,
                "\nSection {} ({}), bars {a} to {b}: {}",
                k + 1,
                section.name.trim(),
                answer.description.trim()
            );
            if !done.gaps.is_empty() {
                report.push_str("   Planned chords that do not sound:\n");
                for g in &done.gaps {
                    let _ = writeln!(report, "     {g}");
                }
            }
            if done.found.is_empty() {
                report.push_str("   The voice-leading checks found nothing.\n");
            } else {
                report.push_str("   The voice-leading checks found:\n");
                for f in &done.found {
                    let _ = writeln!(report, "     {f}");
                }
            }
            written.push((k, answer.music));
            so_far = done.score;
        }
        let left: Vec<String> = (0..count)
            .filter(|k| !any_notes(&so_far, &laid.ranges[*k]))
            .map(|k| format!("{} ({})", k + 1, plan.sections[k].name.trim()))
            .collect();
        if !left.is_empty() {
            let _ = write!(
                report,
                "\nStill to write: section{} {}. Accept this, then run compose again with the same plan (sections=N for one; without sections, every one still empty).\n",
                if left.len() == 1 { "" } else { "s" },
                left.join(", ")
            );
        }
        let shown = |s: &Score| {
            ptf::write(
                s,
                &WriteOptions {
                    ids: IdMode::None,
                    ..WriteOptions::default()
                },
            )
        };
        let unusable = |what: &str, e: String| {
            AiError::Unusable(format!(
                "Playford could not put the piece together ({what}): {e}"
            ))
        };
        let label = format!(
            "Compose: {}{}",
            plan.title.trim(),
            if todo.len() == count {
                String::new()
            } else {
                format!(
                    ", section{} {}",
                    if todo.len() == 1 { "" } else { "s" },
                    todo.iter()
                        .map(|k| (k + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        );
        let words = |report: &str| {
            if continuing {
                report.trim_start().to_string()
            } else {
                format!("{}{report}", plan_words(&plan))
            }
        };

        if continuing {
            // Each section's bars cleared and written, in the score as it is.
            let mut commands = Vec::new();
            for (k, music) in &written {
                let tx = Sheet::new(score, &parts, &laid.ranges[*k])
                    .music(score, music)
                    .map_err(|e| unusable("music", e))?;
                commands.extend(tx.commands);
            }
            let tx = Transaction { label, commands };
            let mut real = Document::scratch(score, score.max_id() + 1000);
            real.apply(&tx)
                .map_err(|e| unusable("applying", e.message))?;
            if shown(real.score()) != shown(&so_far) {
                return Err(unusable(
                    "checking",
                    "the change does not make the music that was checked".into(),
                ));
            }
            return Ok(Outcome {
                text: words(&report),
                transaction: Some(tx),
                data: Some(serde_json::to_value(&plan).expect("serializes")),
                ..Default::default()
            });
        }

        // One change: the skeleton's own lines, every section's music, the harmony.
        let skeleton = ptf::write(
            &laid.skeleton,
            &WriteOptions {
                ids: IdMode::None,
                ..WriteOptions::default()
            },
        );
        let mut text = frame_text(&laid.skeleton, &skeleton);
        for (_, m) in &written {
            text.push_str(m.trim_end());
            text.push('\n');
        }
        let chunk = ptf::chunk(&laid.emptied, &text).map_err(|e| {
            unusable(
                "music",
                e.iter()
                    .map(|e| e.to_string())
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })?;
        let mut harmony = build_with(
            &so_far,
            0..so_far.measure_count(),
            &laid.outline,
            "Planned harmony",
            |_, _, _, _| Ok(Vec::new()),
        )
        .map_err(|e| unusable("harmony", e))?;
        for c in &mut harmony.commands {
            by_number(&so_far, c);
        }
        let mut commands = laid.empty.clone();
        commands.extend(chunk.transaction.commands);
        commands.extend(harmony.commands.iter().cloned());
        let tx = Transaction { label, commands };
        // The change must make what was checked, whatever IDs it is given.
        let mut real = Document::scratch(score, score.max_id() + 1000);
        real.apply(&tx)
            .map_err(|e| unusable("applying", e.message))?;
        let mut checked = Document::scratch(&so_far, 0);
        checked
            .apply(&harmony)
            .map_err(|e| unusable("harmony", e.message))?;
        if shown(real.score()) != shown(checked.score()) {
            return Err(unusable(
                "checking",
                "the change does not make the music that was checked".into(),
            ));
        }
        Ok(Outcome {
            text: words(&report),
            transaction: Some(tx),
            data: Some(serde_json::to_value(&plan).expect("serializes")),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_are_made_safe_for_a_ptf_string() {
        assert_eq!(super::clean(" Op. 1 \\ \"Night\"\n"), "Op. 1 / 'Night'");
    }

    use super::*;
    use crate::log::Log;
    use crate::mock::Scripted;
    use crate::pipeline::Session;

    /// As `playford new` makes it: four empty bars and no parts.
    const NEW: &str = "ptf 1\nglobal 1-4: | time 4/4 | | | |\n";

    fn plan() -> Value {
        json!({
            "title": "Little Duo",
            "summary": "Two short phrases, the second in the dominant.",
            "parts": [
                {"name": "Violin", "instrument": "violin", "role": "melody"},
                {"name": "Cello", "instrument": "cello", "role": "bass"}
            ],
            "time": "3/4",
            "key": "D major",
            "tempo": "4=96",
            "tempo_text": "Andante",
            "sections": [
                {"name": "A", "bars": 2, "character": "A plain opening.",
                 "chords": [
                    {"bar": 1, "beat": "1", "symbol": "D", "roman": "I"},
                    {"bar": 2, "beat": "1", "symbol": "A7", "roman": "V7", "function": "dominant"}
                 ]},
                {"name": "B", "bars": 2, "key": "A major", "character": "It settles in A.",
                 "chords": [
                    {"bar": 1, "beat": "1", "symbol": "E", "roman": "V"},
                    {"bar": 2, "beat": "1", "symbol": "A", "roman": "I", "cadence": "authentic"}
                 ]}
            ]
        })
    }

    fn section(music: &str) -> String {
        json!({"description": "It goes.", "music": music}).to_string()
    }

    const A: &str = "violin 1-2: | F#5:2 A5:4 | E5:4 C#5:4 G5:4 |\ncello 1-2: | D3:2. | A2:2. |";
    const B: &str = "violin 3-4: | G#5:2 B5:4 | C#6:2 A5:4 |\ncello 3-4: | E3:2. | A2:2. |";

    fn run(
        score_text: &str,
        args: Value,
        replies: &[&str],
    ) -> (Result<Outcome, AiError>, Vec<Request>) {
        let doc = ptf::load(score_text).unwrap();
        let p = Scripted::texts(replies);
        let log = Log::off();
        let session = Session::new(&p, &log, "compose", None);
        let cx = Context {
            score: doc.score(),
            bars: None,
            args,
            session: &session,
        };
        (Compose.run(&cx), p.requests())
    }

    /// The score after the change, made on a document whose IDs start far from the
    /// ones the checks saw.
    fn after(score_text: &str, tx: &Transaction) -> String {
        let doc = ptf::load(score_text).unwrap();
        let mut d = Document::scratch(doc.score(), 9000);
        d.apply(tx).unwrap();
        ptf::write(d.score(), &Default::default())
    }

    #[test]
    fn the_schemas_use_only_what_providers_accept() {
        for s in [plan_schema(), section_schema()] {
            assert_eq!(crate::pipeline::schema_problems(&s), Vec::<String>::new());
        }
    }

    #[test]
    fn the_plan_stage_gives_the_plan_back_as_data() {
        let reply = plan().to_string();
        let (out, requests) = run(
            NEW,
            json!({"prompt": "a little duo", "stage": "plan"}),
            &[&reply],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 1);
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("clarinet-bb (Clarinet in B"), "{sent}");
        assert!(sent.contains("a little duo"));
        assert!(out.transaction.is_none());
        let back: Plan = serde_json::from_value(out.data.unwrap()).unwrap();
        assert_eq!(back, serde_json::from_value(plan()).unwrap());
        assert!(out.text.contains("Violin (Violin): melody"), "{}", out.text);
        assert!(
            out.text
                .contains("2. B, bars 3 to 4 (A major): It settles in A."),
            "{}",
            out.text
        );
        assert!(out.text.contains("1.1 D (I), 2.1 A7 (V7)"), "{}", out.text);
    }

    #[test]
    fn a_piece_is_planned_and_written_a_section_at_a_time() {
        let (p, a, b) = (plan().to_string(), section(A), section(B));
        let (out, requests) = run(NEW, json!({"prompt": "a little duo"}), &[&p, &a, &b]);
        let out = out.unwrap();
        assert_eq!(requests.len(), 3);
        let second = serde_json::to_string(&requests[1]).unwrap();
        assert!(
            second.contains("Write section 1 of 2, \\\"A\\\": bars 1 to 2."),
            "{second}"
        );
        assert!(second.contains("`violin 1-2: | ... |`"), "{second}");
        assert!(
            second.contains("bar 2 beat 1: A7 (V7 in D major)"),
            "{second}"
        );
        let third = serde_json::to_string(&requests[2]).unwrap();
        assert!(
            third.contains("bar 4 beat 1: A (I in A major), authentic cadence"),
            "{third}"
        );
        // The section before is in what the model sees.
        assert!(third.contains("F#5:2 A5:4"), "{third}");
        let text = after(NEW, out.transaction.as_ref().unwrap());
        assert!(text.contains("title \"Little Duo\""), "{text}");
        assert!(text.contains("instrument \"violin\""), "{text}");
        assert!(
            text.contains("| time 3/4 key D major tempo 4=96 \"Andante\" | | key A major | |"),
            "{text}"
        );
        assert!(
            text.contains(
                "violin 1-4:  | F#5:2 A5:4 | E5:4 C#5:4 G5:4 | G#5:2 B5:4 | C#6:2 A5:4 |"
            ),
            "{text}"
        );
        assert!(text.contains("harmony 1-4:"), "{text}");
        assert!(text.contains("A7=V7"), "{text}");
        assert!(
            out.text.contains("Section 2 (B), bars 3 to 4: It goes."),
            "{}",
            out.text
        );
        assert!(out.data.is_some());
    }

    #[test]
    fn sections_are_named_by_number() {
        let c = |v: Value| chosen(&v, 4).map_err(|e| e.to_string());
        assert_eq!(c(json!(null)).unwrap(), None);
        assert_eq!(c(json!(2)).unwrap(), Some(vec![1]));
        assert_eq!(c(json!("1-3")).unwrap(), Some(vec![0, 1, 2]));
        assert_eq!(c(json!("4, 1")).unwrap(), Some(vec![0, 3]));
        for bad in [
            json!("0"),
            json!("5"),
            json!("3-2"),
            json!("x"),
            json!(true),
        ] {
            assert!(c(bad.clone()).unwrap_err().contains("from 1 to 4"), "{bad}");
        }
    }

    #[test]
    fn a_piece_can_be_written_a_section_at_a_time() {
        // Section 1 only: the frame, the whole planned harmony, and its music.
        let (out, requests) = run(
            NEW,
            json!({"plan": plan(), "sections": "1"}),
            &[&section(A)],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 1);
        assert!(
            out.text.contains("Still to write: section 2 (B)."),
            "{}",
            out.text
        );
        let first = after(NEW, out.transaction.as_ref().unwrap());
        assert!(first.contains("harmony 1-4:"), "{first}");
        assert!(
            first.contains("| F#5:2 A5:4 | E5:4 C#5:4 G5:4 | R | R |"),
            "{first}"
        );

        // Then the rest, from the score as accepted: the model sees section 1.
        let (out, requests) = run(&first, json!({"plan": plan()}), &[&section(B)]);
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("Write section 2 of 2"), "{sent}");
        assert!(sent.contains("E5:4 C#5:4 G5:4"), "{sent}");
        assert!(!out.text.contains("Still to write"), "{}", out.text);
        let both = after(&first, out.transaction.as_ref().unwrap());
        // As if written at once.
        let (whole, _) = run(NEW, json!({"plan": plan()}), &[&section(A), &section(B)]);
        let whole = after(NEW, whole.unwrap().transaction.as_ref().unwrap());
        let plain = |t: &str| {
            ptf::write(
                ptf::load(t).unwrap().score(),
                &WriteOptions {
                    ids: IdMode::None,
                    ..WriteOptions::default()
                },
            )
        };
        assert_eq!(plain(&both), plain(&whole));

        // Nothing left; a section again only with replace.
        let (out, _) = run(&both, json!({"plan": plan()}), &[]);
        assert!(
            out.unwrap_err()
                .to_string()
                .contains("every section has notes")
        );
        let (out, _) = run(&both, json!({"plan": plan(), "sections": 2}), &[]);
        assert!(out.unwrap_err().to_string().contains("replace=true"));
        let again =
            section("violin 3-4: | B5:2 G#5:4 | A5:2 C#6:4 |\ncello 3-4: | E3:2. | A2:2. |");
        let (out, _) = run(
            &both,
            json!({"plan": plan(), "sections": 2, "replace": true}),
            &[&again],
        );
        let text = after(&both, out.unwrap().transaction.as_ref().unwrap());
        assert!(text.contains("| B5:2 G#5:4 | A5:2 C#6:4 |"), "{text}");
        assert!(text.contains("| F#5:2 A5:4 | E5:4 C#5:4 G5:4 |"), "{text}");

        // A score the plan did not build.
        let mut other = plan();
        other["key"] = json!("G major");
        let (out, _) = run(&first, json!({"plan": other}), &[]);
        let e = out.unwrap_err().to_string();
        assert!(e.contains("not the one this plan built"), "{e}");
        assert!(e.contains("key G major"), "{e}");
    }

    #[test]
    fn pickups_are_given_as_note_values() {
        for (given, fraction) in [
            ("4", "1/4"),
            ("8", "1/8"),
            ("4.", "3/8"),
            ("2..", "7/8"),
            ("1/4", "1/4"),
        ] {
            assert_eq!(pickup_fraction(given).unwrap(), fraction, "{given}");
        }
        for bad in ["3", "x", "4...", "0/4", ""] {
            assert!(pickup_fraction(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_piece_can_start_with_a_pickup() {
        let mut p = plan();
        p["pickup"] = json!("4");
        p["sections"][0]["chords"] = json!([
            {"bar": 0, "beat": "1", "symbol": "A", "roman": "V"},
            {"bar": 1, "beat": "1", "symbol": "D", "roman": "I"},
            {"bar": 2, "beat": "1", "symbol": "A7", "roman": "V7"}
        ]);
        let a = section(
            "violin 0-2: | C#5:4 | F#5:2 A5:4 | E5:4 C#5:4 G5:4 |\ncello 0-2: | A2:4 | D3:2. | A2:2. |",
        );
        let (p, b) = (p.to_string(), section(B));
        let (out, requests) = run(
            NEW,
            json!({"prompt": "a duo with an upbeat"}),
            &[&p, &a, &b],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 3);
        let first = serde_json::to_string(&requests[1]).unwrap();
        assert!(first.contains("bars 0 to 2."), "{first}");
        assert!(first.contains("`violin 0-2: | ... |`"), "{first}");
        assert!(first.contains("bar 0 beat 1: A (V in D major)"), "{first}");
        let third = serde_json::to_string(&requests[2]).unwrap();
        assert!(third.contains("bars 3 to 4."), "{third}");
        assert!(
            out.text.contains("4 bars, after a pickup (4)."),
            "{}",
            out.text
        );
        let text = after(NEW, out.transaction.as_ref().unwrap());
        assert!(
            text.contains(
                "| pickup 1/4 time 3/4 key D major tempo 4=96 \"Andante\" | | | key A major | |"
            ),
            "{text}"
        );
        assert!(
            text.contains("| C#5:4 | F#5:2 A5:4 | E5:4 C#5:4 G5:4 | G#5:2 B5:4 | C#6:2 A5:4 |"),
            "{text}"
        );
        assert!(
            text.contains("harmony 0-4: | {key D major} A=V:4 |"),
            "{text}"
        );

        // Only section 1 of a piece with a pickup.
        let mut p1 = plan();
        p1["pickup"] = json!("4");
        let a1 = section(
            "violin 0-2: | C#5:4 | F#5:2 A5:4 | E5:4 C#5:4 G5:4 |\ncello 0-2: | A2:4 | D3:2. | A2:2. |",
        );
        let (out, _) = run(NEW, json!({"plan": p1, "sections": "1"}), &[&a1]);
        let text = after(NEW, out.unwrap().transaction.as_ref().unwrap());
        assert!(text.contains("global 0-4:"), "{text}");

        // Only section 1, of a piece longer than one written line (the writer gives
        // global lines only where something changes): every bar is still added.
        let mut long = plan();
        long["pickup"] = json!("4");
        long["sections"][1]["bars"] = json!(14);
        let (out, _) = run(NEW, json!({"plan": long, "sections": "1"}), &[&a1]);
        let text = after(NEW, out.unwrap().transaction.as_ref().unwrap());
        assert_eq!(
            ptf::load(&text).unwrap().score().measure_count(),
            17,
            "{text}"
        );

        // A pickup the outline leaves out has no harmony.
        let mut p = plan();
        p["pickup"] = json!("4");
        let a = section(
            "violin 0-2: | A4:4 | F#5:2 A5:4 | E5:4 C#5:4 G5:4 |\ncello 0-2: | r:4 | D3:2. | A2:2. |",
        );
        let (out, _) = run(
            NEW,
            json!({"prompt": "x"}),
            &[&p.to_string(), &a, &section(B)],
        );
        let text = after(NEW, out.unwrap().transaction.as_ref().unwrap());
        assert!(
            text.contains("harmony 0-4: | | {key D major} D=I:2. |"),
            "{text}"
        );

        // Bar 0 is only for a pickup, and a pickup is a note value.
        let mut p = plan();
        p["sections"][0]["chords"][0]["bar"] = json!(0);
        p["pickup"] = json!("3");
        let (out, _) = run(NEW, json!({"plan": p}), &[]);
        let e = out.unwrap_err().to_string();
        assert!(e.contains("pickup \"3\" is not a note value"), "{e}");
        assert!(e.contains("the first chord starts at bar 1, beat 1"), "{e}");
    }

    #[test]
    fn plans_and_sections_that_do_not_fit_go_back() {
        let mut bad = plan();
        bad["parts"][1]["instrument"] = json!("theremin");
        bad["sections"][1]["chords"][0]["beat"] = json!("2");
        bad["sections"][0]["bars"] = json!(40);
        let (bad, p) = (bad.to_string(), plan().to_string());
        // A bar that does not add up, then a planned chord that does not sound (sent
        // back once), then the same again, which is kept and reported.
        let short = section("violin 1-2: | F#5:2 | E5:2. |\ncello 1-2: | D3:2. | A2:2. |");
        let thin = section("violin 1-2: | F#5:2 A5:4 | E5:2. |\ncello 1-2: | D3:2. | A2:2. |");
        let b = section(B);
        let (out, requests) = run(
            "ptf 1\n",
            json!({"prompt": "a little duo"}),
            &[&bad, &p, &short, &thin, &thin, &b],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 6);
        let back = serde_json::to_string(&requests[1].messages).unwrap();
        for says in [
            "\\\"theremin\\\" is not an instrument",
            "split a longer one",
            "section 2 (B): the first chord starts at bar 1, beat 1",
        ] {
            assert!(back.contains(says), "{says}: {back}");
        }
        let back = serde_json::to_string(&requests[3].messages).unwrap();
        assert!(back.contains("music line 1"), "{back}");
        let back = serde_json::to_string(&requests[4].messages).unwrap();
        assert!(
            back.contains(
                "the planned chords do not all sound: bar 2 beat 1, A7: C# and G do not sound"
            ),
            "{back}"
        );
        assert!(
            out.text
                .contains("Planned chords that do not sound:\n     bar 2 beat 1, A7"),
            "{}",
            out.text
        );
    }

    #[test]
    fn a_plan_given_is_written_without_planning_again() {
        let (a, b) = (section(A), section(B));
        let (out, requests) = run(NEW, json!({"plan": plan().to_string()}), &[&a, &b]);
        assert!(out.is_ok(), "{:?}", out.err());
        assert_eq!(requests.len(), 2);

        // Mistakes in a given plan are the musician's to fix: nothing is spent.
        let mut bad = plan();
        bad["key"] = json!("H major");
        let (out, requests) = run(NEW, json!({"plan": bad}), &[]);
        assert!(out.unwrap_err().to_string().contains("the plan given: key"));
        assert!(requests.is_empty());

        // A score with parts takes one part; a part is not for an empty score.
        let (out, _) = run(
            "ptf 1\npart vln \"Violin\"\nvln 1: | R |\n",
            json!({"prompt": "x"}),
            &[],
        );
        assert!(out.unwrap_err().to_string().contains("say which part"));
        let (out, _) = run(NEW, json!({"prompt": "x", "part": "Viola"}), &[]);
        assert!(out.unwrap_err().to_string().contains("this one has none"));
        let (out, _) = run(NEW, json!({"plan": plan(), "stage": "plan"}), &[]);
        assert!(out.unwrap_err().to_string().contains("no plan to make"));
    }
}
