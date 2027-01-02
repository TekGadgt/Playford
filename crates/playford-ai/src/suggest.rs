//! Suggest a few measures (DESIGN §7.4): a writer's-block helper. The model reads the
//! music around a point and offers two or three ways to go on, each a few bars in the
//! existing parts and style, written as PTF music lines. Each one is checked like any
//! music the model writes (`written`): it must stay in its parts and bars, add up,
//! and keep to the instruments' ranges. What the voice-leading checks find is
//! reported with it, not sent back, since a suggestion's style is the music's own.
//!
//! By default the bars are new, added after the last bar or after `after`; with bars
//! chosen (`--bars`), they are written into those bars instead.

use std::fmt::Write as _;
use std::ops::Range;

use playford_core::{Document, PartId, Score, StaffId, Transaction};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::feature::{
    Alternative, Context, Feature, FeatureInfo, Outcome, PREAMBLE, arg_bool, score_context,
};
use crate::provider::{AiError, Effort, Message, Request};
use crate::written::Sheet;

/// Most bars one suggestion writes.
const MAX_BARS: usize = 8;
/// Bars of context before the point, and after it.
const BEFORE: usize = 16;
const AFTER: usize = 4;

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "alternatives": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "title": {"type": "string", "description": "Two to five words naming the idea: \"Rising sequence\", \"Turn to the relative minor\"."},
                        "description": {"type": "string", "description": "One or two plain sentences on what it does and how it follows on; it may be read aloud."},
                        "music": {"type": "string", "description": "PTF music lines for the bars, one line per staff and voice used, without IDs."}
                    },
                    "required": ["title", "description", "music"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["alternatives"],
        "additionalProperties": false
    })
}

#[derive(Clone, Debug, Deserialize)]
struct Answer {
    alternatives: Vec<Idea>,
}

#[derive(Clone, Debug, Deserialize)]
struct Idea {
    title: String,
    description: String,
    music: String,
}

/// A count argument, given as JSON or as text, within `1..=max`.
fn arg_count(args: &Value, name: &str, default: usize, max: usize) -> Result<usize, AiError> {
    let n = match &args[name] {
        Value::Null => return Ok(default),
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    match n {
        Some(n) if (1..=max as u64).contains(&n) => Ok(n as usize),
        _ => Err(AiError::Invalid(format!(
            "{name} is a number from 1 to {max}"
        ))),
    }
}

/// The parts to write: those named in `parts` ("Flute, Piano"), or every part.
fn parts(score: &Score, args: &Value) -> Result<Vec<PartId>, AiError> {
    match args["parts"].as_str().filter(|s| !s.trim().is_empty()) {
        None => Ok(score.parts().map(|p| p.id).collect()),
        Some(names) => names
            .split(',')
            .map(|n| {
                score
                    .parts()
                    .find(|p| p.name.eq_ignore_ascii_case(n.trim()))
                    .map(|p| p.id)
                    .ok_or_else(|| AiError::Invalid(format!("no part is named {:?}", n.trim())))
            })
            .collect(),
    }
}

/// Whether any of the staves has a note (not only rests) in the bars.
pub(crate) fn has_notes(score: &Score, staves: &[StaffId], range: &Range<usize>) -> bool {
    range.clone().any(|i| {
        let Some(m) = score.measure_id_at(i) else {
            return false;
        };
        staves.iter().any(|staff| {
            (1..=4u8).any(|v| {
                score.voice(*staff, m, v).is_some_and(|evs| {
                    evs.iter()
                        .any(|e| score.event(*e).is_some_and(|e| !e.is_rest()))
                })
            })
        })
    })
}

/// One idea as a change to the score, with what the checks find; or what is wrong.
fn build(
    score: &Score,
    sheet: &Sheet,
    staves: &[StaffId],
    idea: &Idea,
) -> Result<(Transaction, Vec<String>), String> {
    let tx = sheet.music(score, &idea.music)?;
    let mut after = Document::scratch(score, 0);
    after
        .apply(&tx)
        .map_err(|e| format!("the music does not fit the score: {}", e.message))?;
    let s = after.score();
    let (first, last) = sheet.bars();
    let range = s
        .measure_index_for_number(first)
        .zip(s.measure_index_for_number(last))
        .map(|(a, b)| a..b + 1)
        .ok_or("the bars are missing")?;
    let analysis = playford_theory::analyze(
        s,
        &playford_theory::Options {
            bars: Some(range),
            ..Default::default()
        },
    );
    let mut errors = Vec::new();
    let mut found = Vec::new();
    for i in &analysis.issues {
        let mine = i
            .events
            .iter()
            .any(|e| s.event_loc(*e).is_some_and(|l| staves.contains(&l.staff)));
        if !mine || i.severity == playford_theory::Severity::Info {
            continue;
        }
        let line = format!("bar {} beat {}: {}", i.at.bar, i.at.beat, i.message);
        if i.severity == playford_theory::Severity::Error {
            errors.push(line);
        } else {
            found.push(line);
        }
    }
    if !errors.is_empty() {
        return Err(errors.join(" "));
    }
    Ok((
        Transaction {
            label: format!("Suggestion: {}", idea.title.trim()),
            commands: tx.commands,
        },
        found,
    ))
}

/// Every idea, or what is wrong with any of them.
fn build_all(
    score: &Score,
    sheet: &Sheet,
    staves: &[StaffId],
    a: &Answer,
    wanted: usize,
) -> Result<Vec<(Transaction, Vec<String>)>, String> {
    if a.alternatives.len() != wanted {
        return Err(format!(
            "give exactly {wanted} alternative{}, not {}",
            if wanted == 1 { "" } else { "s" },
            a.alternatives.len()
        ));
    }
    let mut problems = Vec::new();
    let mut out = Vec::new();
    let squash = |m: &str| m.split_whitespace().collect::<Vec<_>>().join(" ");
    for (i, idea) in a.alternatives.iter().enumerate() {
        if let Some(j) = a.alternatives[..i]
            .iter()
            .position(|o| squash(&o.music) == squash(&idea.music))
        {
            problems.push(format!(
                "alternatives {} and {} are the same music; make each one different",
                j + 1,
                i + 1
            ));
            continue;
        }
        match build(score, sheet, staves, idea) {
            Ok(b) => out.push(b),
            Err(e) => problems.push(format!(
                "alternative {} ({}): {e}",
                i + 1,
                idea.title.trim()
            )),
        }
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems.join("; "))
    }
}

/// Offers a few bars that carry on from a point in the score.
pub struct Suggest;

impl Feature for Suggest {
    fn info(&self) -> FeatureInfo {
        FeatureInfo {
            id: "suggest",
            title: "Suggest a few bars",
            description: "Offers two or three ways to go on from a point in the score, each a few bars in the existing parts and style, to audition and accept one or none. By default the bars are added after the last bar (or after `after`); with bars chosen, they are written into those bars.",
            args_schema: json!({
                "type": "object",
                "properties": {
                    "after": {"type": "integer", "description": "Add the new bars after this bar number. By default after the last bar. Not used when bars are chosen."},
                    "count": {"type": "integer", "description": "How many new bars, 1 to 8 (default 4). Not used when bars are chosen."},
                    "alternatives": {"type": "integer", "description": "How many suggestions, 1 to 3 (default 3)."},
                    "parts": {"type": "string", "description": "The parts to write, by name, separated by commas (\"Flute, Piano\"). By default every part; the others rest in new bars and are kept in chosen ones."},
                    "replace": {"type": "boolean", "description": "Allow writing into chosen bars that already have notes in those parts, replacing them."},
                    "hint": {"type": "string", "description": "Which way to go: \"more energetic\", \"move toward the relative minor\", \"end the phrase\"."}
                },
                "additionalProperties": false,
            }),
            changes_score: true,
            alternatives: true,
        }
    }

    fn run(&self, cx: &Context) -> Result<Outcome, AiError> {
        let score = cx.score;
        let total = score.measure_count();
        if total == 0 {
            return Err(AiError::Invalid(
                "the score has no bars to go on from".into(),
            ));
        }
        let wanted = arg_count(&cx.args, "alternatives", 3, 3)?;
        let parts = parts(score, &cx.args)?;
        let staves: Vec<StaffId> = parts
            .iter()
            .filter_map(|p| score.part(*p))
            .flat_map(|p| p.staves.iter().copied())
            .collect();
        // Where: chosen bars, or new bars after a bar.
        let (sheet, window, place) = match &cx.bars {
            Some(range) => {
                if range.len() > MAX_BARS {
                    return Err(AiError::Invalid(format!(
                        "a suggestion writes at most {MAX_BARS} bars; choose fewer"
                    )));
                }
                let replace = arg_bool(&cx.args, "replace")?.unwrap_or(false);
                if !replace && has_notes(score, &staves, range) {
                    return Err(AiError::Invalid(
                        "those bars already have notes in the parts to write; pass replace=true to write over them, or choose empty bars".into(),
                    ));
                }
                let sheet = Sheet::new(score, &parts, range);
                let window = range.start.saturating_sub(BEFORE)..(range.end + AFTER).min(total);
                let (a, b) = sheet.bars();
                (
                    sheet,
                    window,
                    format!("Write bars {a} to {b}, in place of what is there now."),
                )
            }
            None => {
                let count = arg_count(&cx.args, "count", 4, MAX_BARS)?;
                let after = match &cx.args["after"] {
                    Value::Null => total - 1,
                    v => {
                        let n = v
                            .as_i64()
                            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                            .ok_or_else(|| AiError::Invalid("after is a bar number".into()))?;
                        score
                            .measure_index_for_number(n)
                            .ok_or_else(|| AiError::Invalid(format!("the score has no bar {n}")))?
                    }
                };
                let sheet = Sheet::adding(score, &parts, after, count);
                let window = (after + 1).saturating_sub(BEFORE)..(after + 1 + AFTER).min(total);
                let (a, b) = sheet.bars();
                let next = if after + 1 < total {
                    format!(
                        " They go between bar {} and the bar now numbered {}, which will follow them, so lead into it.",
                        score.measure_number(after),
                        score.measure_number(after + 1)
                    )
                } else {
                    " They come at the end of the score.".into()
                };
                (
                    sheet,
                    window,
                    format!(
                        "Write {count} new bar{}, numbered {a} to {b}, after bar {}.{next}",
                        if count == 1 { "" } else { "s" },
                        score.measure_number(after)
                    ),
                )
            }
        };
        let heads = sheet
            .line_heads()
            .iter()
            .map(|h| format!("`{h} | ... |`"))
            .collect::<Vec<_>>()
            .join(", ");
        let system = format!(
            "{PREAMBLE}\n\n\
You are a composer helping a musician past writer's block. Offer {wanted} way{} to go on \
from where the music is, each a few bars in the parts, style and texture already there, so \
that it follows on from the bars before it: its motifs, phrase lengths, harmonic rhythm and \
texture. Make the alternatives differ in a real way (a sequence, a contrasting idea, a turn \
to another key, a cadence), not in details.\n\n\
Write each one's `music` as PTF music lines without IDs, one line per staff and voice used, \
starting {heads}. {}. Every bar adds up to its length; a staff or voice you leave out rests. \
Keep each part in its range, and write pitches as they sound, as the score's own lines do (PTF holds \
concert pitch, transposing parts too). Playford checks each one and sends back what does not fit; it \
also reports what the common-practice voice-leading checks find, so follow them where the \
style does.",
            if wanted == 1 { "" } else { "s" },
            sheet.part_words(score),
        );
        let mut user = format!("{}\n\n{place}", score_context(score, Some(window)));
        if let Some(h) = cx.args["hint"].as_str().filter(|h| !h.trim().is_empty()) {
            let _ = write!(user, "\n\n<musician_hint>\n{h}\n</musician_hint>");
        }
        let mut r = Request::new(system, vec![Message::user(user)]);
        r.effort = Some(Effort::High);
        r.max_tokens = 32_000;
        let answer: Answer = cx.session.structured(r, schema(), |a: &Answer| {
            build_all(score, &sheet, &staves, a, wanted).map(|_| ())
        })?;
        let built =
            build_all(score, &sheet, &staves, &answer, wanted).map_err(AiError::Unusable)?;
        let (a, b) = sheet.bars();
        let mut text = format!(
            "{} suggestion{} for bars {a} to {b}:\n",
            built.len(),
            if built.len() == 1 { "" } else { "s" }
        );
        let mut alternatives = Vec::new();
        for (i, (idea, (tx, found))) in answer.alternatives.iter().zip(built).enumerate() {
            let _ = writeln!(
                text,
                "\n{}. {}: {}",
                i + 1,
                idea.title.trim(),
                idea.description.trim()
            );
            if found.is_empty() {
                text.push_str("   The voice-leading checks found nothing.\n");
            } else {
                text.push_str("   The voice-leading checks found:\n");
                for f in &found {
                    let _ = writeln!(text, "     {f}");
                }
            }
            alternatives.push(Alternative {
                title: idea.title.trim().to_string(),
                transaction: tx,
            });
        }
        Ok(Outcome {
            text,
            alternatives,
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
part vln "Violin"
part vc "Cello" clefs bass
global 1-2: | time 4/4 key C major | |
vln 1-2: | E5:2 D5:2 | C5:1 |
vc 1-2: | C3:2 G2:2 | C3:1 |
"#;

    fn idea(title: &str, music: &str) -> Value {
        json!({"title": title, "description": "It goes on.", "music": music})
    }

    fn answer(ideas: Vec<Value>) -> String {
        json!({"alternatives": ideas}).to_string()
    }

    fn two() -> String {
        answer(vec![
            idea(
                "Step up",
                "violin 3-4: | E5:2 F5:2 | G5:1 |\ncello 3-4: | C3:2 D3:2 | E3:1 |",
            ),
            idea(
                "Fall back",
                "violin 3-4: | G5:2 F5:2 | E5:1 |\ncello 3-4: | E3:2 D3:2 | C3:1 |",
            ),
        ])
    }

    fn run(
        score: &Score,
        bars: Option<Range<usize>>,
        args: Value,
        replies: &[&str],
    ) -> (Result<Outcome, AiError>, Vec<Request>) {
        let p = Scripted::texts(replies);
        let log = Log::off();
        let session = Session::new(&p, &log, "suggest", None);
        let cx = Context {
            score,
            bars,
            args,
            session: &session,
        };
        (Suggest.run(&cx), p.requests())
    }

    fn after(score: &Score, tx: &Transaction) -> String {
        let mut d = Document::scratch(score, 0);
        d.apply(tx).unwrap();
        playford_io::ptf::write(d.score(), &Default::default())
    }

    #[test]
    fn the_schema_uses_only_what_providers_accept() {
        assert_eq!(
            crate::pipeline::schema_problems(&schema()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn suggestions_add_bars_at_the_end() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let (out, requests) = run(
            doc.score(),
            None,
            json!({"count": 2, "alternatives": 2, "hint": "rise"}),
            &[&two()],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 1);
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(
            sent.contains("Write 2 new bars, numbered 3 to 4, after bar 2."),
            "{sent}"
        );
        assert!(sent.contains("`violin 3-4: | ... |`"), "{sent}");
        assert!(sent.contains("rise"));
        assert!(out.transaction.is_none());
        assert_eq!(out.alternatives.len(), 2);
        assert!(out.text.contains("1. Step up: It goes on."), "{}", out.text);
        let text = after(doc.score(), &out.alternatives[0].transaction);
        assert!(
            text.contains("violin 1-4: | E5:2 D5:2 | C5:1 | E5:2 F5:2 | G5:1 |"),
            "{text}"
        );
        let text = after(doc.score(), &out.alternatives[1].transaction);
        assert!(
            text.contains("cello 1-4:  | C3:2 G2:2 | C3:1 | E3:2 D3:2 | C3:1 |"),
            "{text}"
        );
    }

    #[test]
    fn suggestions_can_go_between_bars_and_into_chosen_bars() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let one = answer(vec![idea("Between", "violin 2: | F5:1 |")]);
        let (out, requests) = run(
            doc.score(),
            None,
            json!({"after": 1, "count": 1, "alternatives": 1, "parts": "Violin"}),
            &[&one],
        );
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("lead into it"), "{sent}");
        let text = after(doc.score(), &out.alternatives[0].transaction);
        assert!(
            text.contains("violin 1-3: | E5:2 D5:2 | F5:1 | C5:1 |"),
            "{text}"
        );
        assert!(
            text.contains("cello 1-3:  | C3:2 G2:2 | R | C3:1 |"),
            "{text}"
        );

        // Into bar 2, which has notes: refused before anything is spent, unless replace.
        let (out, requests) = run(doc.score(), Some(1..2), json!({"alternatives": 1}), &[]);
        assert!(out.unwrap_err().to_string().contains("replace=true"));
        assert!(requests.is_empty());
        let into = answer(vec![idea(
            "Instead",
            "violin 2: | G5:1 |\ncello 2: | E3:1 |",
        )]);
        let (out, _) = run(
            doc.score(),
            Some(1..2),
            json!({"alternatives": 1, "replace": true}),
            &[&into],
        );
        let text = after(doc.score(), &out.unwrap().alternatives[0].transaction);
        assert!(text.contains("violin 1-2: | E5:2 D5:2 | G5:1 |"), "{text}");
    }

    #[test]
    fn suggestions_that_do_not_fit_go_back() {
        let doc = playford_io::ptf::load(SCORE).unwrap();
        let ok = "violin 3-4: | E5:2 F5:2 | G5:1 |";
        for (reply, says) in [
            (
                answer(vec![idea("Only", ok)]),
                "give exactly 2 alternatives",
            ),
            (
                answer(vec![idea("A", ok), idea("B", &format!("{ok}\n"))]),
                "alternatives 1 and 2 are the same music",
            ),
            (
                answer(vec![
                    idea("A", ok),
                    idea("B", "violin 3-4: | E5:2 | G5:1 |"),
                ]),
                "alternative 2 (B): music line 1",
            ),
            (
                answer(vec![idea("A", ok), idea("B", "violin 1-2: | R | R |")]),
                "reach outside bars 3 to 4",
            ),
            (
                answer(vec![
                    idea("A", ok),
                    idea("B", "violin 3-4: | E9:2 F5:2 | G5:1 |"),
                ]),
                "range",
            ),
        ] {
            let (out, requests) = run(
                doc.score(),
                None,
                json!({"count": 2, "alternatives": 2}),
                &[&reply, &two()],
            );
            assert!(out.is_ok(), "{says}: {:?}", out.err());
            assert_eq!(requests.len(), 2, "{says}");
            let back = serde_json::to_string(&requests[1].messages).unwrap();
            assert!(back.contains(says), "{says}: {back}");
        }
    }
}
