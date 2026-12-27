//! Harmonic analysis (DESIGN §7.2): the model reads the music with the theory engine's
//! facts and writes the harmony layer, a span for each chord with its numeral, key,
//! function, cadence, confidence and a reason. Its answer is checked against what
//! actually sounds: every essential tone of a claimed chord must sound inside its span
//! unless the model says the chord is implied. What fails goes back for repair.
//!
//! The result is a `replace_harmony` over the bars analyzed, so it is previewed like
//! any other change.

use std::fmt::Write as _;
use std::ops::Range;
use std::str::FromStr;

use playford_core::{
    Cadence, Command, Document, Fraction, HarmonicFunction, Harmony, HarmonySpanSpec, KeyName,
    MeasureRef, NoteId, Score, TimeRef, Transaction, beat_offset, symbol_problem,
};
use playford_theory::{Analysis, Bars, ChordSymbol, Quality};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::feature::{Context, Feature, FeatureInfo, Outcome, PREAMBLE, score_context};
use crate::provider::{AiError, Effort, Message, Request};

/// Most slices sent in one request; longer passages are analyzed some bars at a time.
pub const MAX_SLICES: usize = 3000;

/// The model's answer.
#[derive(Clone, Debug, Deserialize)]
pub struct Answer {
    pub summary: String,
    pub spans: Vec<SpanAnswer>,
}

/// One chord, from where it starts until the next one does.
#[derive(Clone, Debug, Deserialize)]
pub struct SpanAnswer {
    pub bar: i64,
    pub beat: String,
    pub symbol: String,
    #[serde(default)]
    pub roman: Option<String>,
    pub key: String,
    #[serde(default)]
    pub function: Option<HarmonicFunction>,
    #[serde(default)]
    pub cadence: Option<Cadence>,
    /// 0 to 100; analysis gives it, generation does not.
    #[serde(default)]
    pub confidence: Option<u8>,
    pub rationale: String,
    /// The chord is implied: not all its essential tones sound (analysis).
    #[serde(default)]
    pub implied: bool,
    /// A note already in the music at the chord's start, or held through most of it,
    /// is deliberately not a chord tone: a suspension, appoggiatura or pedal
    /// (generation).
    #[serde(default)]
    pub dissonance: bool,
}

/// The symbol for no harmony.
pub const NO_CHORD: &str = "N.C.";

pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "summary": {"type": "string", "description": "Two to four plain sentences: the keys, the cadences, anything notable."},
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
                        "confidence": {"type": "integer", "description": "0 to 100."},
                        "rationale": {"type": "string", "description": "One short plain sentence; it may be read aloud."},
                        "implied": {"type": "boolean", "description": "True when the chord's essential tones do not all sound."}
                    },
                    "required": ["bar", "beat", "symbol", "key", "confidence", "rationale"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["summary", "spans"],
        "additionalProperties": false
    })
}

/// The symbol suffixes Playford reads, for the prompt.
fn suffixes() -> String {
    Quality::ALL
        .iter()
        .map(|q| match q.suffix() {
            "" => "(nothing: major)".to_string(),
            s => s.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn system(style: &str) -> String {
    format!(
        "{PREAMBLE}\n\n\
You are a music analyst. Write the harmonic analysis of the music you are given, \
reading it as a trained musician would, in the {style} style.\n\n\
- Choose the chord each passage expresses, with its harmonic rhythm: one span for each \
change of chord, not one per change of notes. Separate chord tones from passing tones, \
neighbours, suspensions, appoggiaturas, anticipations and pedals, which belong to the \
chord around them.\n\
- Read intent: label applied chords by their target (V7/ii, vii°7/V), name \
modulations where the music settles in a new key (a passing tonicization stays in the \
home key), and mark cadences on the chord they end on.\n\
- Playford's engine lists every slice (each change of sounding notes) with candidate \
readings. It reads one slice at a time and so takes non-chord tones for chords; use it \
as evidence, not as an authority.\n\n\
{}\n\
- Every essential tone of a chord (root, third, a dissonant fifth, and any seventh or \
ninth in the symbol) must sound somewhere within its span. If the texture only implies \
the chord, set implied to true.\n\
- confidence is 0 to 100. rationale is one short sentence in plain words.",
        answer_format()
    )
}

/// How spans are written, for analysis and generation alike.
pub(crate) fn answer_format() -> String {
    format!(
        "Answer as JSON. Spans are in time order; each lasts until the next starts, and the \
last until the end of the music given. The first span starts at the first bar given, \
beat 1. Use the symbol \"{NO_CHORD}\" where no harmony sounds.\n\
- symbol: a root (A to G, with # or b), then one of: {}; then optionally / and a bass \
note. Examples: C, F#m7, G7/B, Bbmaj7, Dsus4, Bm7b5, C#dim7.\n\
- roman: figured-bass inversions (I6, V65, ii43, V42, I64), ° ø + for diminished, \
half-diminished and augmented, b or # before the numeral for chromatic roots, and \
X/Y for applied chords.",
        suffixes()
    )
}

/// The engine's slices, a line each: where, how long, what sounds and its readings.
fn slice_table(a: &Analysis) -> String {
    let mut out = String::new();
    for s in &a.slices {
        let names: Vec<String> = s.notes.iter().map(|n| n.pitch.to_string()).collect();
        let readings: Vec<&str> = s
            .readings
            .iter()
            .take(3)
            .map(|r| r.symbol.as_str())
            .collect();
        let _ = writeln!(
            out,
            "bar {} beat {} ({} of a whole note): {} | {}",
            s.at.bar,
            s.at.beat,
            s.duration,
            if names.is_empty() {
                "rest".into()
            } else {
                names.join(" ")
            },
            readings.join(", ")
        );
    }
    out
}

/// Turns an analysis into a transaction, or says what is wrong with it.
pub fn build(score: &Score, range: Range<usize>, a: &Answer) -> Result<Transaction, String> {
    // What sounds in each span, by pitch class, and which notes.
    let analysis = playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    );
    build_with(
        score,
        range,
        a,
        "Harmonic analysis",
        |s, chord, from_time, to_time| {
            let tones = chord.tones();
            let inside: Vec<_> = analysis
                .slices
                .iter()
                .filter(|sl| sl.start < to_time && sl.start + sl.duration > from_time)
                .collect();
            let sounding = |pc: u8| {
                inside
                    .iter()
                    .any(|sl| sl.notes.iter().any(|n| pc_of(n.pitch) == pc))
            };
            let missing: Vec<String> = tones
                .iter()
                .filter(|(t, required)| *required && !sounding(t.pitch_class()))
                .map(|(t, _)| t.to_string())
                .collect();
            if !missing.is_empty() && !s.implied {
                return Err(format!(
                    "{} {} not sound in the span; choose another chord, or set implied to true if the texture implies it",
                    missing.join(" and "),
                    if missing.len() == 1 { "does" } else { "do" }
                ));
            }
            if s.implied && tones.iter().all(|(t, _)| !sounding(t.pitch_class())) {
                return Err("none of its tones sound in the span".into());
            }
            let mut notes: Vec<NoteId> = Vec::new();
            for sl in &inside {
                for n in &sl.notes {
                    if tones.iter().any(|(t, _)| t.pitch_class() == pc_of(n.pitch))
                        && !notes.contains(&n.note)
                    {
                        notes.push(n.note);
                    }
                }
            }
            Ok(notes)
        },
    )
}

/// Turns an answer into a `replace_harmony` over `range`, or says what is wrong with
/// it. The places, symbols, numerals and keys are checked here; `check` judges each
/// chord against the music (from and to are in whole notes from the start of the
/// score) and gives the notes it explains.
pub(crate) fn build_with(
    score: &Score,
    range: Range<usize>,
    a: &Answer,
    label: &str,
    mut check: impl FnMut(&SpanAnswer, &ChordSymbol, Fraction, Fraction) -> Result<Vec<NoteId>, String>,
) -> Result<Transaction, String> {
    if range.is_empty() {
        return Err("there are no bars to work on".into());
    }
    if a.spans.is_empty() {
        return Err("there are no spans".into());
    }
    let bars = Bars::of(score);
    let (first, last) = (
        score.measure_number(range.start),
        score.measure_number(range.end - 1),
    );
    let mut problems = Vec::new();
    // Where each span starts: bar index, offset, and time from the start of the score.
    let mut starts: Vec<(usize, Fraction, Fraction)> = Vec::new();
    for (i, s) in a.spans.iter().enumerate() {
        let at = format!("span {} (bar {}, beat {})", i + 1, s.bar, s.beat);
        let Some(index) = score
            .measure_index_for_number(s.bar)
            .filter(|m| range.contains(m))
        else {
            problems.push(format!(
                "{at}: bar {} is not in bars {first} to {last}",
                s.bar
            ));
            continue;
        };
        let Some(offset) =
            beat_offset(bars.times[index], &s.beat).filter(|o| *o < score.measure_length(index))
        else {
            problems.push(format!("{at}: \"{}\" is not a beat in that bar", s.beat));
            continue;
        };
        starts.push((index, offset, bars.starts[index] + offset));
        if s.symbol != NO_CHORD {
            if let Some(p) = symbol_problem("chord symbol", &s.symbol) {
                problems.push(format!("{at}: {p}"));
            } else if ChordSymbol::parse(&s.symbol).is_none() {
                problems.push(format!(
                    "{at}: Playford cannot read the chord symbol \"{}\"",
                    s.symbol
                ));
            }
            if let Some(p) = s
                .roman
                .as_deref()
                .and_then(|r| symbol_problem("Roman numeral", r))
            {
                problems.push(format!("{at}: {p}"));
            }
            if let Err(e) = KeyName::from_str(&s.key) {
                problems.push(format!("{at}: {e}"));
            }
            if s.confidence.is_some_and(|c| c > 100) {
                problems.push(format!("{at}: confidence is out of 0 to 100"));
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    if starts[0].0 != range.start || starts[0].1 != Fraction::ZERO {
        problems.push(format!("the first span must start at bar {first}, beat 1"));
    }
    for w in starts.windows(2).enumerate() {
        if w.1[1].2 <= w.1[0].2 {
            problems.push(format!(
                "span {} does not start after span {}: spans must be in time order",
                w.0 + 2,
                w.0 + 1
            ));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }

    let end_time = bars.starts[range.end];
    let mut spans = Vec::new();
    for (i, s) in a.spans.iter().enumerate() {
        let (from_time, to_time) = (starts[i].2, starts.get(i + 1).map_or(end_time, |n| n.2));
        if s.symbol == NO_CHORD {
            continue;
        }
        let chord = ChordSymbol::parse(&s.symbol).expect("checked above");
        let notes = match check(s, &chord, from_time, to_time) {
            Ok(n) => n,
            Err(e) => {
                problems.push(format!(
                    "span {} (bar {}, beat {}, {}): {e}",
                    i + 1,
                    s.bar,
                    s.beat,
                    s.symbol
                ));
                continue;
            }
        };
        let time_ref = |(index, offset): (usize, Fraction)| TimeRef {
            measure: MeasureRef::Id {
                id: score.measure_id_at(index).expect("index in range"),
            },
            beat: Some(playford_core::beat_text(bars.times[index], offset)),
        };
        let to = match starts.get(i + 1) {
            Some(n) => time_ref((n.0, n.1)),
            None if range.end < score.measure_count() => time_ref((range.end, Fraction::ZERO)),
            None => TimeRef {
                measure: MeasureRef::Number {
                    number: score.measure_number(score.measure_count() - 1) + 1,
                },
                beat: None,
            },
        };
        spans.push(HarmonySpanSpec {
            id: None,
            from: time_ref((starts[i].0, starts[i].1)),
            to,
            harmony: Harmony {
                symbol: s.symbol.clone(),
                roman: s.roman.clone().filter(|r| !r.is_empty()),
                key: KeyName::from_str(&s.key).ok(),
                function: s.function,
                cadence: s.cadence,
                confidence: s.confidence,
                rationale: Some(s.rationale.trim().to_string()).filter(|r| !r.is_empty()),
                notes,
            },
        });
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let tx = Transaction {
        label: label.into(),
        commands: vec![Command::ReplaceHarmony {
            from: MeasureRef::Id {
                id: score.measure_id_at(range.start).expect("index in range"),
            },
            count: range.len() as u32,
            spans,
        }],
    };
    Document::scratch(score, 0)
        .apply(&tx)
        .map_err(|e| format!("the spans do not fit the score: {}", e.message))?;
    Ok(tx)
}

fn pc_of(p: playford_core::SpelledPitch) -> u8 {
    playford_theory::PitchName::of(p).pitch_class()
}

/// The score with its harmony layer taken out (in some bars, or all), so the model
/// reads the notes and not chords someone wrote in before (which would bias it).
pub fn without_harmony(score: &Score, bars: Option<Range<usize>>) -> Score {
    let count = score.measure_count();
    let bars = bars.unwrap_or(0..count);
    let bars = bars.start.min(count)..bars.end.min(count);
    let Some(first) = score.measure_id_at(bars.start).filter(|_| !bars.is_empty()) else {
        return score.clone();
    };
    if score.harmony_spans().is_empty() {
        return score.clone();
    }
    let tx = Transaction {
        label: String::new(),
        commands: vec![Command::ReplaceHarmony {
            from: MeasureRef::Id { id: first },
            count: bars.len() as u32,
            spans: Vec::new(),
        }],
    };
    let mut d = Document::scratch(score, 0);
    match d.apply(&tx) {
        Ok(_) => d.score().clone(),
        Err(_) => score.clone(),
    }
}

/// The answer in words, a chord to a line, with where it differs from the engine
/// when there is one to compare with.
pub(crate) fn report(a: &Answer, engine: Option<&Analysis>) -> String {
    let mut out = format!(
        "{}\n\nHarmony ({} spans):\n",
        a.summary.trim(),
        a.spans.len()
    );
    let mut differ = 0;
    for s in &a.spans {
        let mut line = format!("  bar {} beat {}  {}", s.bar, s.beat, s.symbol);
        if let Some(r) = &s.roman {
            let _ = write!(line, "  {r} in {}", s.key);
        }
        if let Some(c) = s.cadence {
            let _ = write!(line, ", {} cadence", c.name());
        }
        match s.confidence {
            Some(c) => write!(line, "  ({c}%) {}", s.rationale.trim()),
            None => write!(line, "  {}", s.rationale.trim()),
        }
        .ok();
        if let Some(e) = engine
            .into_iter()
            .flat_map(|e| e.chords.iter())
            .find(|c| c.at.bar == s.bar && c.at.beat == s.beat)
            && e.symbol != s.symbol
            && s.symbol != NO_CHORD
        {
            differ += 1;
            let _ = write!(line, " [engine: {}]", e.symbol);
        }
        out += &line;
        out.push('\n');
    }
    if differ > 0 {
        let _ = writeln!(
            out,
            "\n{differ} chord{} read differently from Playford's engine (shown in brackets).",
            if differ == 1 { " is" } else { "s are" }
        );
    }
    out
}

/// Reads the harmony of the score, or some bars, and proposes it as the harmony layer.
pub struct AnalyzeHarmony;

impl Feature for AnalyzeHarmony {
    fn info(&self) -> FeatureInfo {
        FeatureInfo {
            id: "harmony",
            title: "Analyze the harmony",
            description: "Reads the harmony as an analyst would (chords and harmonic rhythm, non-chord tones, applied chords, modulations, cadences) and proposes it as the harmony layer, each chord with its Roman numeral, key, function, confidence and a reason. Replaces the harmony in the bars analyzed.",
            args_schema: json!({
                "type": "object",
                "properties": {
                    "style": {"type": "string", "description": "The style to read it in: \"common practice\" (the default), \"jazz\", \"pop\", \"modal\" and so on."},
                    "notes": {"type": "string", "description": "Anything the analyst should know: \"the piece is in D Dorian\", \"bars 9-12 are a sequence\"."}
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
            return Err(AiError::Invalid("the score has no bars to analyze".into()));
        }
        let style = cx.args["style"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("common practice");
        let engine = playford_theory::analyze(
            cx.score,
            &playford_theory::Options {
                bars: Some(range.clone()),
                ..Default::default()
            },
        );
        if engine.slices.len() > MAX_SLICES {
            return Err(AiError::Invalid(format!(
                "these bars change {} times, more than {MAX_SLICES} for one analysis; analyze fewer bars (--bars)",
                engine.slices.len()
            )));
        }
        let mut user = format!(
            "{}\n\n<slices note=\"each change of sounding notes, with the engine's best readings\">\n{}</slices>\n\n\
             Analyze bars {} to {}.",
            score_context(&without_harmony(cx.score, None), cx.bars.clone()),
            slice_table(&engine),
            cx.score.measure_number(range.start),
            cx.score.measure_number(range.end - 1),
        );
        if let Some(n) = cx.args["notes"].as_str().filter(|n| !n.trim().is_empty()) {
            let _ = write!(user, "\n\n<musician_notes>\n{n}\n</musician_notes>");
        }
        let mut r = Request::new(system(style), vec![Message::user(user)]);
        r.effort = Some(Effort::High);
        r.max_tokens = 32_000;
        let answer: Answer = cx.session.structured(r, schema(), |a: &Answer| {
            build(cx.score, range.clone(), a).map(|_| ())
        })?;
        let tx = build(cx.score, range, &answer).map_err(AiError::Unusable)?;
        Ok(Outcome {
            text: report(&answer, Some(&engine)),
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

    const SCORE: &str = r#"ptf 1
part p "Piano" clefs treble bass
global 1-4: | time 4/4 key C major | | | |
p.1 1-4: | <C4 E4 G4>:2 <C4 E4 A4>:2 | <C4 F4 A4>:2 <B3 F4 G4>:2 | <B3 E4 G4>:2 <C#4 E4 G4>:2 | <A3 D4 F4>:1 |
p.2 1-4: | C3:2 A2:2 | D3:2 G3:2 | E3:2 A2:2 | D3:1 |
"#;

    fn span(bar: i64, beat: &str, symbol: &str, roman: &str) -> Value {
        json!({"bar": bar, "beat": beat, "symbol": symbol, "roman": roman, "key": "C major",
               "confidence": 90, "rationale": "Because."})
    }

    fn answer(spans: Vec<Value>) -> String {
        json!({"summary": "C major throughout.", "spans": spans}).to_string()
    }

    fn good() -> String {
        answer(vec![
            span(1, "1", "C", "I"),
            span(1, "3", "Am", "vi"),
            span(2, "1", "Dm7", "ii7"),
            span(2, "3", "G7", "V7"),
            span(3, "1", "Em", "iii"),
            span(3, "3", "A7", "V7/ii"),
            span(4, "1", "Dm", "ii"),
        ])
    }

    fn run(score: &Score, replies: &[&str]) -> (Result<Outcome, AiError>, Vec<Request>) {
        let p = Scripted::texts(replies);
        let log = Log::off();
        let session = Session::new(&p, &log, "harmony", None);
        let cx = Context {
            score,
            bars: None,
            args: json!({}),
            session: &session,
        };
        (AnalyzeHarmony.run(&cx), p.requests())
    }

    #[test]
    fn the_schema_uses_only_what_providers_accept() {
        assert_eq!(
            crate::pipeline::schema_problems(&schema()),
            Vec::<String>::new()
        );
        let bad = json!({"type": "object", "properties": {
            "maximum": {"type": "integer", "minimum": 0}}});
        assert_eq!(
            crate::pipeline::schema_problems(&bad),
            vec!["/properties/maximum/minimum".to_string()]
        );
    }

    #[test]
    fn an_analysis_becomes_the_harmony_layer() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let (out, requests) = run(doc.score(), &[&good()]);
        let out = out.unwrap();
        // The model saw the slices and the engine's readings.
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("bar 3 beat 3"), "{sent}");
        assert!(out.text.contains("A7  V7/ii in C major"), "{}", out.text);
        let mut d = Document::scratch(doc.score(), 0);
        d.apply(&out.transaction.unwrap()).unwrap();
        let spans = d.score().harmony_spans();
        assert_eq!(spans.len(), 7);
        let a7 = &spans[5].1.harmony;
        assert_eq!(a7.roman.as_deref(), Some("V7/ii"));
        assert_eq!(a7.confidence, Some(90));
        // The notes it explains: C#4 E4 G4 and A2.
        assert_eq!(a7.notes.len(), 4);
    }

    #[test]
    fn chords_already_written_in_are_not_shown() {
        let with = SCORE.replace(
            "p.1 1-4:",
            "harmony 1-4: | Bb:1 | Bb:1 | Bb:1 | Bb:1 |\np.1 1-4:",
        );
        let doc = playford_io::ptf::load(&with).unwrap();
        assert_eq!(doc.score().harmony_spans().len(), 4);
        let (out, requests) = run(doc.score(), &[&good()]);
        out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(!sent.contains("Bb:1"), "{sent}");
        assert!(!sent.contains("harmony spans"), "{sent}");
    }

    #[test]
    fn chords_that_do_not_sound_are_sent_back() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        // G7 over bar 3, where neither G's third (B) nor F sounds after beat 3.
        let bad = answer(vec![
            span(1, "1", "C", "I"),
            span(1, "3", "Am", "vi"),
            span(2, "1", "Dm7", "ii7"),
            span(2, "3", "G7", "V7"),
            span(3, "3", "Bb", "bVII"),
            span(4, "1", "Dm", "ii"),
        ]);
        let (out, requests) = run(doc.score(), &[&bad, &good()]);
        assert!(out.is_ok());
        let repair = serde_json::to_string(&requests[1]).unwrap();
        assert!(
            repair.contains("Bb and D do not sound in the span"),
            "{repair}"
        );
    }

    #[test]
    fn answers_are_checked() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let s = doc.score();
        let parse = |t: String| serde_json::from_str::<Answer>(&t).unwrap();
        let all = 0..4;
        assert!(build(s, all.clone(), &parse(good())).is_ok());
        let e = build(s, all.clone(), &parse(answer(vec![span(5, "1", "C", "I")]))).unwrap_err();
        assert!(e.contains("not in bars 1 to 4"), "{e}");
        let e = build(s, all.clone(), &parse(answer(vec![span(1, "2", "C", "I")]))).unwrap_err();
        assert!(e.contains("must start at bar 1, beat 1"), "{e}");
        let e = build(
            s,
            all.clone(),
            &parse(answer(vec![span(1, "1", "C", "I"), span(1, "1", "C", "I")])),
        )
        .unwrap_err();
        assert!(e.contains("time order"), "{e}");
        let e = build(
            s,
            all.clone(),
            &parse(answer(vec![span(1, "1", "C7#9", "I")])),
        )
        .unwrap_err();
        assert!(e.contains("cannot read"), "{e}");
        let e = build(s, all.clone(), &parse(answer(vec![span(1, "9", "C", "I")]))).unwrap_err();
        assert!(e.contains("not a beat"), "{e}");
        // An implied chord may lack tones, and no chord makes no span.
        let mut implied = span(1, "1", "G", "V");
        implied["implied"] = json!(true);
        let ok = build(
            s,
            all.clone(),
            &parse(answer(vec![
                span(1, "1", NO_CHORD, ""),
                span(2, "3", "G7", "V7"),
            ])),
        )
        .unwrap();
        let Command::ReplaceHarmony { spans, .. } = &ok.commands[0] else {
            panic!()
        };
        assert_eq!(spans.len(), 1);
        assert!(build(s, all, &parse(answer(vec![implied]))).is_ok());
    }
}
