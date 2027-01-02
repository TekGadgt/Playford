//! Harmonic generation (DESIGN §7.2): the model writes a chord progression for some
//! bars from the music already there (a melody, a bass, or both), the key and a
//! style, and Playford's deterministic voicer realizes it in the chosen staves; or,
//! with `realize: "model"`, the model writes the voicing itself and the voice-leading
//! rules check it (see the `written` module).
//!
//! The answer is checked before anything is proposed: places, symbols and keys as in
//! analysis; notes already in the music that sound at a chord's start or through most
//! of it must be chord tones unless the model says the clash is deliberate; and every
//! chord must be one the voicer can voice on the sixteenth grid. What fails goes back
//! for repair. The result is one transaction, the harmony spans and the voiced notes,
//! previewed like any other change.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use playford_core::{Document, Fraction, NoteId, PartId, Score, StaffId, Transaction};
use playford_theory::{PartPattern, Rest, Rules, Texture, VoiceOptions, Weights};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::feature::{Context, Feature, FeatureInfo, Outcome, PREAMBLE, arg_bool, score_context};
use crate::harmony::{
    Answer, MAX_SLICES, NO_CHORD, SpanAnswer, answer_format, build_with, report, without_harmony,
};
use crate::provider::{AiError, Effort, Message, Request};
use crate::written::Sheet;
use playford_theory::ChordSymbol;

pub fn schema() -> Value {
    schema_for(false, false)
}

/// The answer's schema; with `arrange`, it also has the arrangement: which parts
/// being voiced sit out where; with `music`, the notes the model writes itself.
fn schema_for(arrange: bool, music: bool) -> Value {
    let mut s = json!({
        "type": "object",
        "properties": {
            "summary": {"type": "string", "description": "Two to four plain sentences: the plan of the progression, its keys and cadences."},
            "spans": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "bar": {"type": "integer", "description": "Bar number, as in the score."},
                        "beat": {"type": "string", "description": "Where the chord starts in the bar, counting beats from 1: \"1\", \"3\", \"2 1/2\"."},
                        "symbol": {"type": "string", "description": "Chord symbol, or \"N.C.\" for no harmony."},
                        "roman": {"type": "string", "description": "Roman numeral in `key`: \"V65\", \"ii7\", \"vii°7/V\", \"bVI\"."},
                        "key": {"type": "string", "description": "\"G major\", \"F# minor\"."},
                        "function": {"type": "string", "enum": ["tonic", "predominant", "dominant", "other"]},
                        "cadence": {"type": "string", "enum": ["authentic", "half", "plagal", "deceptive"], "description": "Only on the chord a cadence ends on."},
                        "rationale": {"type": "string", "description": "One short plain sentence on why this chord; it may be read aloud."},
                        "dissonance": {"type": "boolean", "description": "True when a note already in the music, at the chord's start or held through most of it, is deliberately not a chord tone (a suspension, appoggiatura or pedal)."}
                    },
                    "required": ["bar", "beat", "symbol", "key", "rationale"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["summary", "spans"],
        "additionalProperties": false
    });
    if arrange {
        s["properties"]["arrangement"] = json!({
            "type": "array",
            "description": "Passages where some of the parts being voiced sit out, in order and not overlapping; empty when every part plays throughout.",
            "items": {
                "type": "object",
                "properties": {
                    "from_bar": {"type": "integer", "description": "First bar of the passage, as in the score."},
                    "to_bar": {"type": "integer", "description": "Last bar of the passage."},
                    "resting": {"type": "array", "items": {"type": "string"}, "description": "Names of the parts that sit out for the whole passage."},
                    "rationale": {"type": "string", "description": "One short plain sentence on why; it may be read aloud."}
                },
                "required": ["from_bar", "to_bar", "resting", "rationale"],
                "additionalProperties": false
            }
        });
    }
    if music {
        s["properties"]["music"] = json!({
            "type": "string",
            "description": "The voicing: PTF music lines for the parts being voiced, one line per staff and voice used, without IDs."
        });
        s["required"] = json!(["summary", "spans", "music"]);
    }
    s
}

/// The model's answer: the chords, and with an ensemble to voice, who sits out where,
/// or the notes it writes itself.
#[derive(Clone, Debug, Deserialize)]
struct Arranged {
    #[serde(flatten)]
    answer: Answer,
    #[serde(default)]
    arrangement: Vec<Passage>,
    #[serde(default)]
    music: Option<String>,
}

/// Who writes the notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Realize {
    /// Playford's deterministic voicer.
    Voicer,
    /// The model, checked by the voice-leading rules.
    Model,
}

impl Realize {
    fn from_args(args: &Value) -> Result<Realize, AiError> {
        match args["realize"].as_str().map(str::trim) {
            None | Some("") | Some("voicer") => Ok(Realize::Voicer),
            Some("model") => Ok(Realize::Model),
            Some(t) => Err(AiError::Invalid(format!(
                "realize is \"voicer\" or \"model\", not {t:?}"
            ))),
        }
    }
}

/// Bars where some parts being voiced rest.
#[derive(Clone, Debug, Deserialize)]
struct Passage {
    from_bar: i64,
    to_bar: i64,
    resting: Vec<String>,
    rationale: String,
}

/// The rests an arrangement asks for, and a line for each passage; or what is wrong
/// with it.
fn plan_rests(
    score: &Score,
    range: &Range<usize>,
    target: &Target,
    passages: &[Passage],
) -> Result<(Vec<Rest>, Vec<String>), String> {
    let mut rests = Vec::new();
    let mut lines = Vec::new();
    let mut after: Option<i64> = None;
    let (first, last) = (
        score.measure_number(range.start),
        score.measure_number(range.end - 1),
    );
    for p in passages {
        let place = |n: i64| {
            score
                .measure_index_for_number(n)
                .filter(|i| range.contains(i))
                .ok_or_else(|| {
                    format!(
                        "arrangement: bar {n} is not one of the bars harmonized ({first} to {last})"
                    )
                })
        };
        let (a, b) = (place(p.from_bar)?, place(p.to_bar)?);
        if b < a {
            return Err(format!(
                "arrangement: a passage from bar {} to bar {} runs backwards",
                p.from_bar, p.to_bar
            ));
        }
        if after.is_some_and(|end| p.from_bar <= end) {
            return Err(format!(
                "arrangement: the passage from bar {} overlaps or comes before the one ending at bar {}; list passages in order without overlaps",
                p.from_bar,
                after.unwrap_or_default()
            ));
        }
        after = Some(p.to_bar);
        let mut names = Vec::new();
        for name in &p.resting {
            let part = target
                .parts
                .iter()
                .copied()
                .find(|id| {
                    score
                        .part(*id)
                        .is_some_and(|q| q.name.eq_ignore_ascii_case(name.trim()))
                })
                .ok_or_else(|| {
                    format!(
                        "arrangement: {:?} is not one of the parts being voiced ({})",
                        name.trim(),
                        target.names
                    )
                })?;
            if rests
                .iter()
                .any(|r: &Rest| r.part == part && r.bars == (a..b + 1))
            {
                continue;
            }
            rests.push(Rest {
                part,
                bars: a..b + 1,
            });
            names.push(score.part(part).map_or("", |q| q.name.as_str()).to_string());
        }
        if names.is_empty() {
            continue;
        }
        let bars = if a == b {
            format!("bar {}", p.from_bar)
        } else {
            format!("bars {}–{}", p.from_bar, p.to_bar)
        };
        lines.push(format!(
            "{bars}: {} {}. {}",
            names.join(" and "),
            if names.len() == 1 { "rests" } else { "rest" },
            p.rationale.trim()
        ));
    }
    Ok((rests, lines))
}

fn system(style: &str, realized: &str) -> String {
    format!(
        "{PREAMBLE}\n\n\
You are a composer and arranger. Harmonize the bars you are given in the {style} style: \
write the chord progression they call for, working from the music already there (a \
melody, a bass, or both) and from the key. {realized}\n\n\
- Shape it as a musician would: a harmonic rhythm that suits the meter and tempo \
(often one or two chords a bar, quicker toward cadences), phrases that move away from \
the tonic and back, and cadences where phrases end. Use inversions, applied chords and \
modulations where they serve the music, not for their own sake.\n\
- Notes already in the music that sound at a chord's start, or through most of it, \
should be chord tones. A deliberate suspension, appoggiatura or pedal is fine: set \
dissonance to true and name it in the rationale. Passing and neighbour notes between \
chord tones need nothing.\n\
- Where the music already has a bass line, put the chords over it, with slash \
symbols for inversions (C/E).\n\
- Where there is no music yet, write a progression that fits the key, meter and style.\n\
- Chords change only on sixteenth-note positions.\n\n\
{}\n\
- rationale is one short sentence in plain words.",
        answer_format()
    )
}

/// Where the voiced notes go.
struct Target {
    texture: Texture,
    /// The parts voiced into, highest first.
    parts: Vec<PartId>,
    /// Part names, for the prompt and the report.
    names: String,
    /// Parts that rest for some bars.
    rests: Vec<Rest>,
    /// The rests in words: "Oboe rests in bars 5–8".
    rest_words: Vec<String>,
    /// How parts play their chords, and as the musician wrote them.
    patterns: Vec<PartPattern>,
    pattern_words: Vec<String>,
}

/// The `rests` argument: a list of "Part: bars".
fn rests(score: &Score, args: &Value) -> Result<(Vec<Rest>, Vec<String>), AiError> {
    let list = match &args["rests"] {
        Value::Null => return Ok((Vec::new(), Vec::new())),
        Value::Array(list) => list,
        _ => {
            return Err(AiError::Invalid(
                "rests is a list such as [\"Oboe: 5-8\"]".into(),
            ));
        }
    };
    let mut out = Vec::new();
    let mut words = Vec::new();
    for item in list {
        let spec = item.as_str().ok_or_else(|| {
            AiError::Invalid("each rest is a string such as \"Oboe: 5-8\"".into())
        })?;
        let r = Rest::parse(score, spec).map_err(AiError::Invalid)?;
        let name = score.part(r.part).map_or("", |p| p.name.as_str());
        let (a, b) = (
            score.measure_number(r.bars.start),
            score.measure_number(r.bars.end - 1),
        );
        words.push(if a == b {
            format!("{name} rests in bar {a}")
        } else {
            format!("{name} rests in bars {a}–{b}")
        });
        out.push(r);
    }
    Ok((out, words))
}

fn part_named(score: &Score, name: &str) -> Result<PartId, AiError> {
    score
        .parts()
        .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
        .map(|p| p.id)
        .ok_or_else(|| AiError::Invalid(format!("no part is named {:?}", name.trim())))
}

/// Whether a staff has notes (not only rests) in some bars.
fn has_notes(score: &Score, staff: StaffId, range: &Range<usize>) -> bool {
    range.clone().any(|i| {
        let Some(m) = score.measure_id_at(i) else {
            return false;
        };
        (1..=4u8).any(|v| {
            score.voice(staff, m, v).is_some_and(|evs| {
                evs.iter()
                    .any(|e| score.event(*e).is_some_and(|e| !e.is_rest()))
            })
        })
    })
}

/// The staves to voice into: the parts named in `into`, or else the one two-staff
/// part with nothing in these bars.
fn target(score: &Score, args: &Value, range: &Range<usize>) -> Result<Target, AiError> {
    let chorale = match args["texture"].as_str().map(str::trim) {
        None | Some("") | Some("keyboard") => false,
        Some("chorale") => true,
        Some(t) => {
            return Err(AiError::Invalid(format!(
                "texture is \"keyboard\" or \"chorale\", not {t:?}"
            )));
        }
    };
    let parts: Vec<PartId> = match args["into"].as_str().filter(|s| !s.trim().is_empty()) {
        Some(into) => into
            .split(',')
            .map(|n| part_named(score, n))
            .collect::<Result<_, _>>()?,
        // One empty piano (or other two-staff part) is the accompaniment; otherwise
        // every part with nothing in these bars joins in.
        None => {
            let empty: Vec<&playford_core::Part> = score
                .parts()
                .filter(|p| p.staves.iter().all(|s| !has_notes(score, *s, range)))
                .collect();
            let two: Vec<PartId> = empty
                .iter()
                .filter(|p| p.staves.len() == 2)
                .map(|p| p.id)
                .collect();
            match (two.as_slice(), empty.len()) {
                ([p], _) => vec![*p],
                (_, 0) => {
                    return Err(AiError::Invalid(
                        "every part has notes in these bars; say which to write the harmony into, with replace=true: into=\"Piano\", or several parts, highest first (into=\"Oboe, Clarinet, Horn, Bassoon\")".into(),
                    ));
                }
                _ => empty.iter().map(|p| p.id).collect(),
            }
        }
    };
    let texture = Texture::for_parts(score, &parts, chorale).map_err(AiError::Invalid)?;
    let names = parts
        .iter()
        .filter_map(|p| score.part(*p).map(|p| p.name.clone()))
        .collect::<Vec<_>>()
        .join(", ");
    let (rests, rest_words) = rests(score, args)?;
    for r in &rests {
        if !parts.contains(&r.part) {
            let name = score.part(r.part).map_or("", |p| p.name.as_str());
            return Err(AiError::Invalid(format!(
                "{name} rests, but it is not one of the parts being voiced ({names})"
            )));
        }
    }
    let pattern_words: Vec<String> = args["patterns"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|p| p.as_str())
                .map(|p| p.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    let patterns = match &args["patterns"] {
        Value::Null => Vec::new(),
        Value::Array(list) => list
            .iter()
            .map(|p| {
                let spec = p.as_str().ok_or_else(|| {
                    AiError::Invalid("each pattern is a string such as \"Piano: alberti 8\"".into())
                })?;
                PartPattern::parse(score, spec).map_err(AiError::Invalid)
            })
            .collect::<Result<_, _>>()?,
        _ => {
            return Err(AiError::Invalid(
                "patterns is a list such as [\"Piano: alberti 8\"]".into(),
            ));
        }
    };
    Ok(Target {
        texture,
        parts,
        names,
        rests,
        rest_words,
        patterns,
        pattern_words,
    })
}

/// What sounds outside the target staves, a line for each change of notes.
fn music_table(score: &Score, range: &Range<usize>, skip: &[StaffId]) -> (String, usize) {
    let analysis = playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    );
    let mut out = String::new();
    let mut lines = 0;
    let mut last: Option<Vec<NoteId>> = None;
    for s in &analysis.slices {
        let notes: Vec<_> = s
            .notes
            .iter()
            .filter(|n| !skip.contains(&n.staff))
            .collect();
        let ids: Vec<NoteId> = notes.iter().map(|n| n.note).collect();
        // A change in the target staves alone is no change here.
        if last.as_ref() == Some(&ids) && notes.iter().all(|n| !n.attacked) {
            continue;
        }
        last = Some(ids);
        let names: Vec<String> = notes
            .iter()
            .map(|n| {
                if n.attacked {
                    n.pitch.to_string()
                } else {
                    format!("({})", n.pitch)
                }
            })
            .collect();
        lines += 1;
        let _ = writeln!(
            out,
            "bar {} beat {}: {}",
            s.at.bar,
            s.at.beat,
            if names.is_empty() {
                "nothing".into()
            } else {
                names.join(" ")
            },
        );
    }
    (out, lines)
}

/// What is wrong with a chord against the notes that sound in it, outside `skip`:
/// notes at its start or through most of it that are not chord tones (unless the
/// answer says the clash is deliberate), and with `written` (the staves the model
/// wrote), essential tones that sound nowhere, unless those staves rest throughout
/// the chord, leaving it to the music already there.
fn chord_problem(
    analysis: &playford_theory::Analysis,
    skip: &[StaffId],
    s: &SpanAnswer,
    chord: &ChordSymbol,
    (from, to): (Fraction, Fraction),
    written: Option<&[StaffId]>,
) -> Result<(), String> {
    let inside = || {
        analysis
            .slices
            .iter()
            .filter(|sl| sl.start < to && sl.start + sl.duration > from)
            .flat_map(|sl| sl.notes.iter())
    };
    if let Some(staves) = written
        && inside().any(|n| staves.contains(&n.staff))
    {
        let sounding: Vec<u8> = inside()
            .map(|n| playford_theory::PitchName::of(n.pitch).pitch_class())
            .collect();
        let missing: Vec<String> = chord
            .tones()
            .iter()
            .filter(|(t, required)| *required && !sounding.contains(&t.pitch_class()))
            .map(|(t, _)| t.to_string())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "{} {} not sound anywhere in the chord; write {} into the voicing or choose another chord",
                missing.join(" and "),
                if missing.len() == 1 { "does" } else { "do" },
                if missing.len() == 1 { "it" } else { "them" },
            ));
        }
    }
    {
        {
            if s.dissonance {
                return Ok(());
            }
            let tones: Vec<u8> = chord.tones().iter().map(|(t, _)| t.pitch_class()).collect();
            // Each note's time inside the span, and whether it sounds at the start.
            let mut held: HashMap<NoteId, (Fraction, bool, String, u8)> = HashMap::new();
            for sl in analysis
                .slices
                .iter()
                .filter(|sl| sl.start < to && sl.start + sl.duration > from)
            {
                let overlap = (sl.start + sl.duration).min(to) - sl.start.max(from);
                let at_start = sl.start <= from;
                for n in sl.notes.iter().filter(|n| !skip.contains(&n.staff)) {
                    let pc = playford_theory::PitchName::of(n.pitch).pitch_class();
                    let e = held.entry(n.note).or_insert((
                        Fraction::ZERO,
                        false,
                        n.pitch.to_string(),
                        pc,
                    ));
                    e.0 += overlap;
                    e.1 |= at_start;
                }
            }
            // "Most of it": more than half. A note that takes only the second half
            // (a passing note on the weak half of a half-note chord) is not held.
            let half = (to - from) * Fraction::new(1, 2);
            let mut clash: Vec<String> = held
                .values()
                .filter(|(len, at_start, _, pc)| (*at_start || *len > half) && !tones.contains(pc))
                .map(|(_, _, name, _)| name.clone())
                .collect();
            clash.sort();
            clash.dedup();
            if clash.is_empty() {
                Ok(())
            } else {
                Err(format!(
                    "{} {} at its start or through most of it but {} not in the chord; choose a chord that has {}, or set dissonance to true if it is a suspension, appoggiatura or pedal",
                    clash.join(" and "),
                    if clash.len() == 1 { "sounds" } else { "sound" },
                    if clash.len() == 1 { "is" } else { "are" },
                    if clash.len() == 1 { "it" } else { "them" },
                ))
            }
        }
    }
}

/// The harmony and the voiced notes for an answer, or what is wrong with it. With
/// `written`, the model's own voicing replaces the voicer's; then `strict` sends
/// what the voice-leading checks find back as well.
/// How a model's voicing sent back for the voice-leading checks says so.
const VOICE_LEADING: &str = "the voice-leading checks found: ";

fn build(
    score: &Score,
    range: Range<usize>,
    target: Option<&Target>,
    a: &Answer,
    rests: &[Rest],
    written: Option<(&Sheet, Option<&str>)>,
    strict: bool,
) -> Result<(Transaction, Vec<String>), String> {
    let skip = target.map(|t| t.texture.staves()).unwrap_or_default();
    if let (Some(target), Some((sheet, music))) = (target, written) {
        return build_written(score, range, target, a, rests, sheet, music, strict);
    }
    let analysis = playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    );
    let harmony = build_with(
        score,
        range.clone(),
        a,
        "Harmonize",
        |s, chord, from, to| {
            chord_problem(&analysis, &skip, s, chord, (from, to), None).map(|()| Vec::new())
        },
    )?;
    let Some(target) = target else {
        return Ok((harmony, Vec::new()));
    };
    let mut scratch = Document::scratch(score, 0);
    scratch
        .apply(&harmony)
        .map_err(|e| format!("the spans do not fit the score: {}", e.message))?;
    let voiced = playford_theory::voice(
        scratch.score(),
        &VoiceOptions {
            bars: Some(range.clone()),
            texture: target.texture.clone(),
            around: None,
            weights: Weights::following(&Rules::default()),
            rests: rests.to_vec(),
            patterns: target.patterns.clone(),
        },
    )?;
    let mut problems: Vec<String> = voiced
        .skipped
        .iter()
        .filter(|s| s.symbol != NO_CHORD)
        .map(|s| {
            format!(
                "bar {}: Playford's voicer cannot voice {}: {}; choose another chord",
                s.bar, s.symbol, s.reason
            )
        })
        .collect();
    if voiced.moved > 0 {
        problems.push(format!(
            "{} chord{} not start on a sixteenth-note position; move them onto one",
            voiced.moved,
            if voiced.moved == 1 { " does" } else { "s do" }
        ));
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let mut commands = harmony.commands;
    commands.extend(voiced.transaction.commands);
    let tx = Transaction {
        label: format!(
            "Harmonize bars {} to {}",
            score.measure_number(range.start),
            score.measure_number(range.end - 1)
        ),
        commands,
    };
    let mut after = Document::scratch(score, 0);
    after
        .apply(&tx)
        .map_err(|e| format!("the voiced notes do not fit the score: {}", e.message))?;
    // Figures are judged by the chords under them: check the voicings held.
    if let Some(held) = &voiced.held {
        after
            .apply(held)
            .map_err(|e| format!("the voiced notes do not fit the score: {}", e.message))?;
    }
    Ok((tx, checks(after.score(), &range, &target.texture)))
}

/// The model's own voicing and its chords, or what is wrong with them: the music
/// must stay in the staves and bars being written, add up, keep the musician's rests
/// and the instruments' ranges, and fit the chords; with `strict`, the voice-leading
/// checks must find nothing.
#[allow(clippy::too_many_arguments)]
fn build_written(
    score: &Score,
    range: Range<usize>,
    target: &Target,
    a: &Answer,
    rests: &[Rest],
    sheet: &Sheet,
    music: Option<&str>,
    strict: bool,
) -> Result<(Transaction, Vec<String>), String> {
    let music = music.ok_or("music is missing; write the voicing as PTF music lines")?;
    let notes = sheet.music(score, music)?;
    let mut voiced = Document::scratch(score, 0);
    voiced
        .apply(&notes)
        .map_err(|e| format!("the music does not fit the score: {}", e.message))?;
    let mut problems = Vec::new();
    for r in rests {
        let Some(part) = voiced.score().part(r.part) else {
            continue;
        };
        if part
            .staves
            .iter()
            .any(|s| has_notes(voiced.score(), *s, &r.bars))
        {
            let (x, y) = (
                score.measure_number(r.bars.start),
                score.measure_number(r.bars.end - 1),
            );
            problems.push(format!(
                "{} plays in bars {x}–{y}, where the musician has it rest; write rests there",
                part.name
            ));
        }
    }
    let analysis = playford_theory::analyze(
        voiced.score(),
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    );
    let staves = target.texture.staves();
    let harmony = match build_with(
        voiced.score(),
        range.clone(),
        a,
        "Harmonize",
        |s, chord, from, to| {
            chord_problem(&analysis, &[], s, chord, (from, to), Some(&staves)).map(|()| Vec::new())
        },
    ) {
        Ok(h) => Some(h),
        Err(e) => {
            problems.push(e);
            None
        }
    };
    let mine = |i: &&playford_theory::analysis::IssueReport| {
        i.events.iter().any(|e| {
            voiced
                .score()
                .event_loc(*e)
                .is_some_and(|l| staves.contains(&l.staff))
        })
    };
    let line = |i: &playford_theory::analysis::IssueReport| {
        format!("bar {} beat {}: {}", i.at.bar, i.at.beat, i.message)
    };
    let (errors, warnings): (Vec<_>, Vec<_>) = analysis
        .issues
        .iter()
        .filter(mine)
        .filter(|i| i.severity != playford_theory::Severity::Info)
        .partition(|i| i.severity == playford_theory::Severity::Error);
    problems.extend(errors.iter().map(|i| line(i)));
    let warnings: Vec<String> = warnings.iter().map(|i| line(i)).collect();
    if strict && !warnings.is_empty() {
        problems.push(format!(
            "{VOICE_LEADING}{} Rewrite the voicing so they pass; if one is deliberate, keep it and say why in the summary",
            warnings.join(" ")
        ));
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let mut commands = notes.commands;
    commands.extend(harmony.expect("no problems").commands);
    let tx = Transaction {
        label: format!(
            "Harmonize bars {} to {}",
            score.measure_number(range.start),
            score.measure_number(range.end - 1)
        ),
        commands,
    };
    Document::scratch(score, 0)
        .apply(&tx)
        .map_err(|e| format!("the voiced notes do not fit the score: {}", e.message))?;
    Ok((tx, warnings))
}

/// What the voice-leading checks find in the voiced staves: a line each.
fn checks(score: &Score, range: &Range<usize>, texture: &Texture) -> Vec<String> {
    let staves = texture.staves();
    playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    )
    .issues
    .iter()
    .filter(|i| {
        i.events.iter().any(|e| {
            score
                .event_loc(*e)
                .is_some_and(|l| staves.contains(&l.staff))
        })
    })
    .map(|i| format!("bar {} beat {}: {}", i.at.bar, i.at.beat, i.message))
    .collect()
}

/// The instructions for a model writing its own voicing.
fn written_words(score: &Score, t: &Target, sheet: &Sheet) -> String {
    let parts = sheet.part_words(score);
    let mut said = format!(
        "You also write the voicing yourself, in `music`: the notes of {} in these bars, as PTF music lines without IDs, one line per staff and voice you use, starting {}. {}. Write pitches as they sound, transposing parts too: PTF holds concert pitch, and a part line's `transpose` only says how the part is printed. Choose whatever texture suits the music and the style: held or repeated chords, broken figures, a bass line that moves, counter-lines. Every bar adds up to its length; a staff or voice you leave out rests, and whatever these staves hold in these bars now is replaced.\n\n\
Playford checks the result and sends back what it finds: that every essential tone of each chord sounds somewhere in its span; that notes at a chord's start, or held through most of it, are chord tones (set dissonance to true for a deliberate suspension, appoggiatura or accented passing note, and name it); that each part stays in its range; and the common-practice voice-leading rules against everything that sounds (parallel fifths and octaves, direct fifths and octaves in the outer lines, voice crossing, spacing over an octave between upper lines, leading tones and sevenths that do not resolve, augmented intervals and leaps over an octave). Write so that they pass. A style that breaks a rule on purpose may keep it; say so in the summary.",
        t.names,
        sheet
            .line_heads()
            .iter()
            .map(|h| format!("`{h} | ... |`"))
            .collect::<Vec<_>>()
            .join(", "),
        parts,
    );
    if !t.rest_words.is_empty() {
        let _ = write!(
            said,
            " The musician has some parts sit out; write rests for them there: {}.",
            t.rest_words.join("; ")
        );
    }
    if !t.pattern_words.is_empty() {
        let _ = write!(
            said,
            " The musician asks for these figures: {}.",
            t.pattern_words.join("; ")
        );
    }
    said
}

/// Writes a chord progression for the score, or some bars, and voices it.
pub struct Harmonize;

impl Feature for Harmonize {
    fn info(&self) -> FeatureInfo {
        FeatureInfo {
            id: "harmonize",
            title: "Harmonize",
            description: "Writes a chord progression for the bars from the music already there (a melody, a bass, or both), the key and a style, and voices it into a piano or other parts, deciding which of them sit out where. Replaces the harmony in those bars and the music of the staves it voices into.",
            args_schema: json!({
                "type": "object",
                "properties": {
                    "into": {"type": "string", "description": "The parts to voice into, by name and comma-separated: one part with two staves (\"Piano\"), or any one-staff parts, up to eight voices in all (\"Flute,Oboe,Clarinet,Bassoon\"; each plays in its instrument's range). By default the one two-staff part with nothing in these bars, or else every part with nothing in them."},
                    "texture": {"type": "string", "enum": ["keyboard", "chorale"], "description": "For a two-staff part: \"keyboard\" (three voices above the bass, the default) or \"chorale\" (two voices a staff)."},
                    "voice": {"type": "boolean", "description": "Write the voiced notes (the default) or, when false, only the chord symbols."},
                    "realize": {"type": "string", "enum": ["voicer", "model"], "description": "Who writes the voiced notes: Playford's voicer (the default: held chords or a chosen pattern, always within the rules), or the model, in any texture it likes (figures, counter-lines, a walking bass), checked by the same voice-leading rules and sent back to fix what they find once."},
                    "replace": {"type": "boolean", "description": "Allow voicing into staves that already have notes in these bars, replacing them."},
                    "arrange": {"type": "boolean", "description": "Let the model decide which of the parts being voiced sit out where (the default); false keeps every part playing except where rests says."},
                    "patterns": {"type": "array", "items": {"type": "string"}, "description": "How parts play their chords: \"Piano: alberti 8\", \"Horn: repeated 4\", or a pattern alone for every part. Patterns: held (the default), repeated, broken, broken down, alberti, each with a note value."},
                    "rests": {"type": "array", "items": {"type": "string"}, "description": "Parts being voiced into that sit out for some bars, each as \"Part: bars\" (\"Oboe: 5-8\"). The lowest part still playing takes the bass."},
                    "style": {"type": "string", "description": "\"common practice\" (the default), \"jazz\", \"pop\", \"hymn\", \"modal\" and so on."},
                    "notes": {"type": "string", "description": "Anything the composer should know: \"end on a half cadence\", \"keep to diatonic chords\"."}
                },
                "additionalProperties": false,
            }),
            changes_score: true,
            alternatives: false,
        }
    }

    fn run(&self, cx: &Context) -> Result<Outcome, AiError> {
        let count = cx.score.measure_count();
        let range = cx.bars.clone().unwrap_or(0..count);
        if range.is_empty() {
            return Err(AiError::Invalid(
                "the score has no bars to harmonize".into(),
            ));
        }
        let style = cx.args["style"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("common practice");
        let voice = arg_bool(&cx.args, "voice")?.unwrap_or(true);
        let replace = arg_bool(&cx.args, "replace")?.unwrap_or(false);
        let realize = Realize::from_args(&cx.args)?;
        if realize == Realize::Model && !voice {
            return Err(AiError::Invalid(
                "realize=\"model\" has the model write the voiced notes; with voice=false nothing is voiced".into(),
            ));
        }
        // The model writing its own notes rests parts by writing rests.
        let arrange =
            voice && realize == Realize::Voicer && arg_bool(&cx.args, "arrange")?.unwrap_or(true);
        let target = if voice {
            Some(target(cx.score, &cx.args, &range)?)
        } else {
            if !cx.args["rests"].is_null() {
                return Err(AiError::Invalid(
                    "rests say which parts sit out while the chords are voiced; with voice=false nothing is voiced".into(),
                ));
            }
            None
        };
        // Old chords in these bars would sway the model, and they are being replaced.
        let score = without_harmony(cx.score, Some(range.clone()));
        let skip = target
            .as_ref()
            .map(|t| t.texture.staves())
            .unwrap_or_default();
        if let Some(t) = &target {
            let busy = skip.iter().any(|s| has_notes(&score, *s, &range));
            if busy && !replace {
                return Err(AiError::Invalid(format!(
                    "{} already has notes in these bars; pass replace=true to write over them, or choose another part",
                    t.names
                )));
            }
            // The voicer's own refusals (music in a voice it does not write), before
            // anything is spent.
            if realize == Realize::Voicer {
                playford_theory::voice(
                    &score,
                    &VoiceOptions {
                        bars: Some(range.clone()),
                        texture: t.texture.clone(),
                        around: None,
                        weights: Weights::following(&Rules::default()),
                        rests: t.rests.clone(),
                        patterns: t.patterns.clone(),
                    },
                )
                .map_err(AiError::Invalid)?;
            }
        }
        let sheet = target
            .as_ref()
            .filter(|_| realize == Realize::Model)
            .map(|t| Sheet::new(&score, &t.parts, &range));
        let (table, lines) = music_table(&score, &range, &skip);
        if lines > MAX_SLICES {
            return Err(AiError::Invalid(format!(
                "these bars change {lines} times, more than {MAX_SLICES} for one request; harmonize fewer bars (--bars)"
            )));
        }
        let realized = match (&target, &sheet) {
            (Some(t), Some(sheet)) => written_words(&score, t, sheet),
            (Some(t), None) => {
                let mut said = format!(
                    "Playford's voicer will realize your chords in {} ({}), each chord held for its span{}, under and around the music already there, so choose chords, not voicings; a slash bass (G7/B) sets the bass note. With fewer than four voices, the fifth is what gets left out, so make sure the chord still reads. Whatever {} holds in these bars now is replaced.",
                    t.names,
                    t.texture.description,
                    if t.pattern_words.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " or played in the pattern the musician chose ({})",
                            t.pattern_words.join("; ")
                        )
                    },
                    t.names
                );
                if !t.rest_words.is_empty() {
                    let _ = write!(
                        said,
                        " The musician has some parts sit out, so the chords there have fewer voices, and the lowest part still playing takes the bass: {}.",
                        t.rest_words.join("; ")
                    );
                }
                if arrange {
                    let _ = write!(
                        said,
                        "\n\nYou also arrange. In `arrangement`, list the passages where some of {} sit out, or leave it empty for everyone to play throughout. Rest a part only where the music gains from it: a quieter or lighter phrase, an entry saved for a climax, a contrast between sections. A resting part's chords lose a voice, and the lowest part still playing takes the bass, so where the harmony needs a bass keep a part that can carry one, and keep enough parts for each chord to read. Rests the musician set stay whatever the arrangement says.",
                        t.names
                    );
                }
                said
            }
            (None, _) => "Your chords become chord symbols in the score.".into(),
        };
        let mut user = format!(
            "{}\n\n<music note=\"what already sounds outside the staves being written, at each change; notes in brackets are held from before\">\n{}</music>\n\n\
             Harmonize bars {} to {}.",
            score_context(&score, cx.bars.clone()),
            if table.is_empty() {
                "nothing\n".into()
            } else {
                table
            },
            cx.score.measure_number(range.start),
            cx.score.measure_number(range.end - 1),
        );
        if let Some(n) = cx.args["notes"].as_str().filter(|n| !n.trim().is_empty()) {
            let _ = write!(user, "\n\n<musician_notes>\n{n}\n</musician_notes>");
        }
        let mut r = Request::new(system(style, &realized), vec![Message::user(user)]);
        r.effort = Some(Effort::High);
        r.max_tokens = 32_000;
        // The musician's rests, and the arrangement's.
        let rests_for = |a: &Arranged| -> Result<(Vec<Rest>, Vec<String>), String> {
            let Some(t) = &target else {
                return Ok((Vec::new(), Vec::new()));
            };
            let (mut rests, lines) = plan_rests(&score, &range, t, &a.arrangement)?;
            rests.extend(t.rests.iter().cloned());
            Ok((rests, lines))
        };
        // The voice-leading checks go back to a model writing its own notes once;
        // what it keeps after that is reported.
        let warned = std::cell::Cell::new(false);
        fn written<'a>(
            sheet: &'a Option<Sheet>,
            a: &'a Arranged,
        ) -> Option<(&'a Sheet, Option<&'a str>)> {
            sheet.as_ref().map(|sh| (sh, a.music.as_deref()))
        }
        let arranged: Arranged = cx.session.structured(
            r,
            schema_for(target.is_some() && arrange, sheet.is_some()),
            |a: &Arranged| {
                let (rests, _) = rests_for(a)?;
                let strict = !warned.get();
                let result = build(
                    &score,
                    range.clone(),
                    target.as_ref(),
                    &a.answer,
                    &rests,
                    written(&sheet, a),
                    strict,
                );
                // Only the voice-leading findings go back just once; a voicing
                // sent back for other reasons (PTF, ranges, rests) is still held to
                // them on the next try.
                if sheet.is_some()
                    && result
                        .as_ref()
                        .is_err_and(|why| why.contains(VOICE_LEADING))
                {
                    warned.set(true);
                }
                result.map(|_| ())
            },
        )?;
        let (rests, plan) = rests_for(&arranged).map_err(AiError::Unusable)?;
        let (tx, issues) = build(
            &score,
            range,
            target.as_ref(),
            &arranged.answer,
            &rests,
            written(&sheet, &arranged),
            false,
        )
        .map_err(AiError::Unusable)?;
        let answer = arranged.answer;
        let mut text = report(&answer, None);
        if !plan.is_empty() {
            text.push_str("\nArrangement:\n");
            for line in &plan {
                let _ = writeln!(text, "  {line}");
            }
        }
        if let Some(t) = &target {
            if sheet.is_some() {
                let _ = write!(text, "\nWritten by the model into {}.", t.names);
            } else {
                let _ = write!(
                    text,
                    "\nVoiced into {} ({}).",
                    t.names, t.texture.description
                );
            }
            if !t.rest_words.is_empty() {
                let _ = write!(text, " {}.", t.rest_words.join("; "));
            }
            if issues.is_empty() {
                text.push_str(" The voice-leading checks found nothing.\n");
            } else {
                let _ = writeln!(text, " The voice-leading checks found:");
                for i in &issues {
                    let _ = writeln!(text, "  {i}");
                }
            }
        }
        Ok(Outcome {
            text,
            transaction: Some(tx),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::Log;
    use crate::mock::Scripted;
    use crate::pipeline::Session;

    /// A melody in the violin, and an empty piano.
    const SCORE: &str = r#"ptf 1
part vln "Violin"
part pno "Piano" clefs treble bass
global 1-4: | time 4/4 key C major | | | |
vln 1-4: | E5:2 C5:2 | D5:2 B4:2 | C5:2 E5:2 | C5:1 |
pno.1 1-4: | R | R | R | R |
pno.2 1-4: | R | R | R | R |
"#;

    fn span(bar: i64, beat: &str, symbol: &str, roman: &str) -> Value {
        json!({"bar": bar, "beat": beat, "symbol": symbol, "roman": roman, "key": "C major",
               "rationale": "Because."})
    }

    fn answer(spans: Vec<Value>) -> String {
        json!({"summary": "A phrase in C ending on a full cadence.", "spans": spans}).to_string()
    }

    fn good() -> String {
        answer(vec![
            span(1, "1", "C", "I"),
            span(1, "3", "Am", "vi"),
            span(2, "1", "G", "V"),
            span(2, "3", "G7", "V7"),
            span(3, "1", "C", "I"),
            span(3, "3", "C/E", "I6"),
            span(4, "1", "C", "I"),
        ])
    }

    fn run(
        score: &Score,
        args: Value,
        replies: &[&str],
    ) -> (Result<Outcome, AiError>, Vec<Request>) {
        let p = Scripted::texts(replies);
        let log = Log::off();
        let session = Session::new(&p, &log, "harmonize", None);
        let cx = Context {
            score,
            bars: None,
            args,
            session: &session,
        };
        (Harmonize.run(&cx), p.requests())
    }

    #[test]
    fn the_schema_uses_only_what_providers_accept() {
        assert_eq!(
            crate::pipeline::schema_problems(&schema()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_melody_is_harmonized_and_voiced_into_the_empty_piano() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let (out, requests) = run(doc.score(), json!({}), &[&good()]);
        let out = out.unwrap();
        assert_eq!(requests.len(), 1);
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("bar 2 beat 3: B4"), "{sent}");
        assert!(sent.contains("realize your chords in Piano"), "{sent}");
        assert!(
            out.text.contains("Voiced into Piano (4 voices"),
            "{}",
            out.text
        );
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let s = d.score();
        assert_eq!(s.harmony_spans().len(), 7);
        let piano = s.parts().find(|p| p.name == "Piano").unwrap();
        let range = 0..s.measure_count();
        assert!(piano.staves.iter().all(|st| has_notes(s, *st, &range)));
    }

    #[test]
    fn a_quintet_harmonizes_its_melody_in_the_other_four() {
        let quintet = r#"ptf 1
part fl "Flute"
part ob "Oboe"
part cl "Clarinet"
part hn "Horn"
part bn "Bassoon" clefs bass
global 1-4: | time 4/4 key C major | | | |
fl 1-4: | E5:2 C5:2 | D5:2 B4:2 | C5:2 E5:2 | C5:1 |
ob 1-4: | R | R | R | R |
cl 1-4: | R | R | R | R |
hn 1-4: | R | R | R | R |
bn 1-4: | R | R | R | R |
"#;
        let doc = playford_io::ptf::load(quintet).unwrap();
        let (out, requests) = run(doc.score(), json!({}), &[&good()]);
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(
            sent.contains("realize your chords in Oboe, Clarinet, Horn, Bassoon"),
            "{sent}"
        );
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let s = d.score();
        let range = 0..s.measure_count();
        let notes_of = |name: &str| -> Vec<i32> {
            let p = s.parts().find(|p| p.name == name).unwrap();
            let staff = p.staves[0];
            let a = playford_theory::analyze(s, &playford_theory::Options::default());
            a.slices
                .iter()
                .flat_map(|sl| sl.notes.iter())
                .filter(|n| n.staff == staff)
                .map(|n| n.pitch.midi())
                .collect()
        };
        for name in ["Oboe", "Clarinet", "Horn", "Bassoon"] {
            let p = s.parts().find(|p| p.name == name).unwrap();
            assert!(has_notes(s, p.staves[0], &range), "{name} is empty");
            let r = playford_theory::instrument::of_part(p).unwrap().comfortable;
            for m in notes_of(name) {
                assert!(r.0 <= m && m <= r.1, "{name} plays {m}, outside {r:?}");
            }
        }
        // The bassoon has the bass, and nothing goes above the flute's melody.
        let flute = notes_of("Flute");
        let top = *flute.iter().min().unwrap();
        for name in ["Oboe", "Clarinet", "Horn"] {
            for m in notes_of(name) {
                assert!(m <= top + 7, "{name} plays {m} well above the melody");
            }
        }
    }

    #[test]
    fn parts_can_sit_out_while_the_others_voice_the_chords() {
        let trio = r#"ptf 1
part vln "Violin"
part vla "Viola"
part vc "Cello"
global 1-4: | time 4/4 key C major | | | |
vln 1-4: | E5:2 C5:2 | D5:2 B4:2 | C5:2 E5:2 | C5:1 |
"#;
        let doc = playford_io::ptf::load(trio).unwrap();
        let args = json!({"into": "Viola, Cello", "rests": ["Cello: 2"]});
        let (out, requests) = run(doc.score(), args, &[&good()]);
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("Cello rests in bar 2"), "{sent}");
        assert!(out.text.contains("Cello rests in bar 2."), "{}", out.text);
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let s = d.score();
        let cello = s.parts().find(|p| p.name == "Cello").unwrap().staves[0];
        let viola = s.parts().find(|p| p.name == "Viola").unwrap().staves[0];
        assert!(!has_notes(s, cello, &(1..2)));
        assert!(has_notes(s, cello, &(0..1)) && has_notes(s, cello, &(2..4)));
        assert!(has_notes(s, viola, &(0..4)));

        // Rests name parts being voiced, and only when voicing.
        for (args, says) in [
            (
                json!({"into": "Viola", "rests": ["Cello: 2"]}),
                "not one of the parts",
            ),
            (
                json!({"into": "Viola", "rests": "Viola: 2"}),
                "rests is a list",
            ),
            (
                json!({"voice": false, "rests": ["Viola: 2"]}),
                "nothing is voiced",
            ),
        ] {
            let (out, requests) = run(doc.score(), args, &[&good()]);
            let e = out.unwrap_err().to_string();
            assert!(e.contains(says), "{e}");
            assert!(requests.is_empty());
        }
    }

    /// A wind quintet: the melody in the flute, the other four empty.
    const QUINTET: &str = r#"ptf 1
part fl "Flute"
part ob "Oboe"
part cl "Clarinet"
part hn "Horn"
part bn "Bassoon" clefs bass
global 1-4: | time 4/4 key C major | | | |
fl 1-4: | E5:2 C5:2 | D5:2 B4:2 | C5:2 E5:2 | C5:1 |
"#;

    fn arranged(arrangement: Value) -> String {
        let mut a: Value = serde_json::from_str(&good()).unwrap();
        a["arrangement"] = arrangement;
        a.to_string()
    }

    fn staff_of(s: &Score, name: &str) -> StaffId {
        s.parts().find(|p| p.name == name).unwrap().staves[0]
    }

    #[test]
    fn the_model_decides_who_sits_out() {
        let doc = playford_io::ptf::load(QUINTET).unwrap();
        let reply = arranged(json!([
            {"from_bar": 3, "to_bar": 4, "resting": ["oboe"], "rationale": "A lighter close."}
        ]));
        let (out, requests) = run(doc.score(), json!({}), &[&reply]);
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("You also arrange"), "{sent}");
        assert!(sent.contains("\"arrangement\""), "{sent}");
        assert!(
            out.text
                .contains("Arrangement:\n  bars 3–4: Oboe rests. A lighter close."),
            "{}",
            out.text
        );
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let s = d.score();
        assert!(has_notes(s, staff_of(s, "Oboe"), &(0..2)));
        assert!(!has_notes(s, staff_of(s, "Oboe"), &(2..4)));
        for name in ["Clarinet", "Horn", "Bassoon"] {
            assert!(has_notes(s, staff_of(s, name), &(0..4)), "{name}");
        }
    }

    #[test]
    fn a_wrong_arrangement_is_sent_back() {
        let doc = playford_io::ptf::load(QUINTET).unwrap();
        for (plan, says) in [
            (
                json!([{"from_bar": 1, "to_bar": 2, "resting": ["Flute"], "rationale": "x"}]),
                "\\\"Flute\\\" is not one of the parts being voiced",
            ),
            (
                json!([{"from_bar": 3, "to_bar": 9, "resting": ["Horn"], "rationale": "x"}]),
                "bar 9 is not one of the bars harmonized (1 to 4)",
            ),
            (
                json!([{"from_bar": 3, "to_bar": 2, "resting": ["Horn"], "rationale": "x"}]),
                "runs backwards",
            ),
            (
                json!([
                    {"from_bar": 2, "to_bar": 3, "resting": ["Horn"], "rationale": "x"},
                    {"from_bar": 3, "to_bar": 4, "resting": ["Oboe"], "rationale": "x"}
                ]),
                "without overlaps",
            ),
        ] {
            let (out, requests) = run(doc.score(), json!({}), &[&arranged(plan), &good()]);
            out.unwrap();
            assert_eq!(requests.len(), 2);
            let repair = serde_json::to_string(&requests[1]).unwrap();
            assert!(repair.contains(says), "{says}: {repair}");
        }
    }

    #[test]
    fn the_musicians_rests_stay_beside_the_arrangement() {
        let doc = playford_io::ptf::load(QUINTET).unwrap();
        let reply = arranged(json!([
            {"from_bar": 4, "to_bar": 4, "resting": ["Horn"], "rationale": "Space for the cadence."}
        ]));
        let (out, requests) = run(doc.score(), json!({"rests": ["Oboe: 1"]}), &[&reply]);
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(
            sent.contains("The musician has some parts sit out"),
            "{sent}"
        );
        assert!(out.text.contains("bar 4: Horn rests."), "{}", out.text);
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let s = d.score();
        assert!(!has_notes(s, staff_of(s, "Oboe"), &(0..1)));
        assert!(has_notes(s, staff_of(s, "Oboe"), &(1..4)));
        assert!(!has_notes(s, staff_of(s, "Horn"), &(3..4)));
        assert!(has_notes(s, staff_of(s, "Horn"), &(0..3)));
    }

    #[test]
    fn chords_alone_and_arrange_false_are_not_arranged() {
        let doc = playford_io::ptf::load(QUINTET).unwrap();
        let (out, requests) = run(doc.score(), json!({"voice": false}), &[&good()]);
        out.unwrap();
        let schema = requests[0].output_schema.as_ref().unwrap();
        assert!(schema["properties"].get("arrangement").is_none());
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(!sent.contains("You also arrange"));
        let (out, requests) = run(doc.score(), json!({"arrange": false}), &[&good()]);
        out.unwrap();
        let schema = requests[0].output_schema.as_ref().unwrap();
        assert!(schema["properties"].get("arrangement").is_none());
        assert_eq!(
            crate::pipeline::schema_problems(&schema_for(true, false)),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_pattern_is_told_to_the_model_and_checked_as_held_chords() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let (out, requests) = run(
            doc.score(),
            json!({"patterns": ["Piano: alberti 8"], "arrange": false}),
            &[&good()],
        );
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(
            sent.contains("played in the pattern the musician chose (Piano: alberti 8)"),
            "{sent}"
        );
        // The figure's leaps are not reported as voice leading.
        assert!(!out.text.contains("augmented"), "{}", out.text);
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let s = d.score();
        let rh = s.parts().find(|p| p.name == "Piano").unwrap().staves[0];
        let m = s.measure_id_at(0).unwrap();
        assert_eq!(s.voice(rh, m, 1).unwrap().len(), 8);
        let (out, _) = run(
            doc.score(),
            json!({"patterns": ["Piano: waltz"]}),
            &[&good()],
        );
        assert!(out.unwrap_err().to_string().contains("a pattern is held"));
    }

    #[test]
    fn chords_that_clash_with_the_melody_are_sent_back() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        // F under the opening E5.
        let mut bad = good();
        bad = bad.replacen("\"symbol\":\"C\"", "\"symbol\":\"F\"", 1);
        let (out, requests) = run(doc.score(), json!({}), &[&bad, &good()]);
        out.unwrap();
        assert_eq!(requests.len(), 2);
        let repair = serde_json::to_string(&requests[1].messages).unwrap();
        assert!(repair.contains("E5 sounds at its start"), "{repair}");
    }

    #[test]
    fn a_passing_note_on_the_weak_half_is_not_a_clash() {
        // From a real run: Em over G5 F#5, the F# passing down to the next bar's E.
        let tune = r#"ptf 1
part vn "Violin"
part pno "Piano" clefs treble bass
global 1-2: | time 4/4 key G major | |
vn 1-2: | B4:4 D5:4 G5:4 F#5:4 | E5:1 |
pno.1 1-2: | R | R |
pno.2 1-2: | R | R |
"#;
        let doc = playford_io::ptf::load(tune).unwrap();
        let reply = answer(vec![
            span(1, "1", "G", "I"),
            span(1, "3", "Em", "vi"),
            span(2, "1", "C", "IV"),
        ]);
        let (out, requests) = run(doc.score(), json!({}), &[&reply]);
        out.unwrap();
        assert_eq!(requests.len(), 1);
    }

    #[test]
    fn a_deliberate_clash_is_allowed() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let mut spans: Vec<Value> = serde_json::from_str::<Value>(&good()).unwrap()["spans"]
            .as_array()
            .unwrap()
            .clone();
        spans[0]["symbol"] = json!("F");
        spans[0]["dissonance"] = json!(true);
        let (out, requests) = run(doc.score(), json!({}), &[&answer(spans)]);
        out.unwrap();
        assert_eq!(requests.len(), 1);
    }

    #[test]
    fn chords_alone_need_no_part() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let (out, _) = run(doc.score(), json!({"voice": "false"}), &[&good()]);
        let tx = out.unwrap().transaction.unwrap();
        assert_eq!(tx.commands.len(), 1);
    }

    #[test]
    fn a_part_with_music_is_not_written_over_unasked() {
        let full = SCORE.replace(
            "pno.1 1-4: | R | R | R | R |",
            "pno.1 1-4: | C4:1 | R | R | R |",
        );
        let doc = playford_io::ptf::load(&full).unwrap();
        let (out, requests) = run(doc.score(), json!({"into": "Piano"}), &[&good()]);
        let e = out.unwrap_err();
        assert!(e.to_string().contains("replace=true"), "{e}");
        // Nothing was spent.
        assert!(requests.is_empty());
        let (out, _) = run(
            doc.score(),
            json!({"into": "Piano", "replace": true}),
            &[&good()],
        );
        out.unwrap();
    }

    #[test]
    fn without_an_empty_piano_it_asks_where_to_write() {
        let doc = playford_io::ptf::load(
            "ptf 1\npart vln \"Violin\"\nglobal 1-1: | time 4/4 key C major |\nvln 1-1: | C5:1 |\n",
        )
        .unwrap();
        let (out, requests) = run(doc.score(), json!({}), &[&good()]);
        assert!(out.unwrap_err().to_string().contains("into="));
        assert!(requests.is_empty());
    }

    /// Chords for SCORE that the hand voicing below fits.
    fn written_spans() -> Vec<Value> {
        vec![
            span(1, "1", "C", "I"),
            span(1, "3", "Am", "vi"),
            span(2, "1", "G", "V"),
            span(2, "3", "G7", "V7"),
            span(3, "1", "C", "I"),
            span(4, "1", "C", "I"),
        ]
    }

    /// A voicing the checks pass: the piano under the violin, with a passing bass.
    const CLEAN: &str = "piano.1 1-4: | <C4 E4>:2 <C4 E4>:2 | <B3 G4>:2 <D4 F4>:2 | <C4 E4>:2 <C4 G4>:2 | <E4 G4>:1 |\n\
                         piano.2 1-4: | C3:2 A2:2 | G2:4 B2:4 G2:2 | C3:2 G2:2 | C3:1 |";

    /// The same with parallel fifths into the A minor chord.
    const FIFTHS: &str = "piano.1 1-4: | <C4 G4>:2 <C4 E4>:2 | <B3 G4>:2 <D4 F4>:2 | <C4 E4>:2 <C4 G4>:2 | <E4 G4>:1 |\n\
                          piano.2 1-4: | C3:2 A2:2 | G2:4 B2:4 G2:2 | C3:2 G2:2 | C3:1 |";

    fn written(music: &str) -> String {
        json!({"summary": "A phrase in C.", "spans": written_spans(), "music": music}).to_string()
    }

    fn sent_back(requests: &[Request]) -> String {
        serde_json::to_string(&requests[1].messages).unwrap()
    }

    #[test]
    fn the_model_can_write_the_voicing_itself() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let (out, requests) = run(doc.score(), json!({"realize": "model"}), &[&written(CLEAN)]);
        let out = out.unwrap();
        assert_eq!(requests.len(), 1);
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(
            sent.contains("You also write the voicing yourself"),
            "{sent}"
        );
        assert!(sent.contains("`piano.1 1-4: | ... |`"), "{sent}");
        assert!(!sent.contains("You also arrange"));
        let schema = requests[0].output_schema.as_ref().unwrap();
        assert!(
            schema["required"]
                .as_array()
                .unwrap()
                .contains(&json!("music"))
        );
        assert!(schema["properties"].get("arrangement").is_none());
        assert_eq!(
            crate::pipeline::schema_problems(schema),
            Vec::<String>::new()
        );
        assert!(
            out.text.contains("Written by the model into Piano.")
                && out.text.contains("found nothing"),
            "{}",
            out.text
        );
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let text = playford_io::ptf::write(d.score(), &Default::default());
        assert!(
            text.contains("piano.2 1-4: | C3:2 A2:2 | G2:4 B2:4 G2:2 |"),
            "{text}"
        );
        assert_eq!(d.score().harmony_spans().len(), 6);
    }

    #[test]
    fn what_the_checks_find_goes_back_once_then_is_reported() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let (out, requests) = run(
            doc.score(),
            json!({"realize": "model"}),
            &[&written(FIFTHS), &written(FIFTHS)],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 2);
        assert!(sent_back(&requests).contains("Parallel fifths"));
        assert!(out.text.contains("Parallel fifths"), "{}", out.text);
        // Fixed on the second try, nothing is left to report.
        let (out, requests) = run(
            doc.score(),
            json!({"realize": "model"}),
            &[&written(FIFTHS), &written(CLEAN)],
        );
        assert_eq!(requests.len(), 2);
        assert!(out.unwrap().text.contains("found nothing"));
    }

    #[test]
    fn a_voicing_sent_back_for_another_reason_is_still_held_to_the_checks() {
        // A line for another part first, then parallel fifths: the fifths still go
        // back.
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let wrong_part = "violin 1-4: | C5:1 | C5:1 | C5:1 | C5:1 |";
        let (out, requests) = run(
            doc.score(),
            json!({"realize": "model"}),
            &[&written(wrong_part), &written(FIFTHS), &written(CLEAN)],
        );
        assert_eq!(requests.len(), 3);
        let last = serde_json::to_string(&requests[2].messages).unwrap();
        assert!(last.contains("Parallel fifths"), "{last}");
        assert!(out.unwrap().text.contains("found nothing"));
    }

    #[test]
    fn written_music_that_does_not_fit_goes_back() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let second = CLEAN.lines().nth(1).unwrap();
        for (music, says) in [
            (
                "violin 1-4: | C5:1 | C5:1 | C5:1 | C5:1 |".to_string(),
                "not one of the parts being voiced",
            ),
            (
                format!("piano.1 1-5: | R | R | R | R | R |\n{second}"),
                "reach outside bars 1 to 4",
            ),
            (
                format!("global 1: | |\n{second}"),
                "music holds only music lines",
            ),
            (
                format!("piano.1 1-4: | C4:2 | R | R | R |\n{second}"),
                "music line 1",
            ),
            // No third in the G chord.
            (
                CLEAN
                    .replace("<B3 G4>:2", "<D4 G4>:2")
                    .replace("G2:4 B2:4", "G2:2"),
                "B does not sound anywhere in the chord",
            ),
            // Out of the piano's range.
            (CLEAN.replace("C3:1 |", "C0:1 |"), "range"),
            ("".to_string(), "music is empty"),
        ] {
            let (out, requests) = run(
                doc.score(),
                json!({"realize": "model"}),
                &[&written(&music), &written(CLEAN)],
            );
            assert!(out.is_ok(), "{says}: {:?}", out.err());
            assert_eq!(requests.len(), 2, "{says}");
            let back = sent_back(&requests);
            assert!(back.contains(says), "{says}: {back}");
        }
    }

    #[test]
    fn a_written_voicing_keeps_the_musicians_rests() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let resting = CLEAN.replace("<E4 G4>:1 |", "R |").replace("C3:1 |", "R |");
        let (out, requests) = run(
            doc.score(),
            json!({"realize": "model", "rests": ["Piano: 4"]}),
            &[&written(CLEAN), &written(&resting)],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 2);
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(
            sent.contains("write rests for them there: Piano rests in bar 4"),
            "{sent}"
        );
        assert!(sent_back(&requests).contains("Piano plays in bars 4–4"));
        assert!(out.text.contains("Piano rests in bar 4"), "{}", out.text);
        assert!(
            run(
                doc.score(),
                json!({"realize": "model", "voice": false}),
                &[]
            )
            .0
            .unwrap_err()
            .to_string()
            .contains("nothing is voiced")
        );
    }
}
