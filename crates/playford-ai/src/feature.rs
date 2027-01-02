//! The AI features: each is a named, documented way of asking a model about a score
//! or for a change to it (DESIGN §7). Features see the model only through a
//! [`Session`], so every one is budgeted, logged and testable with mock providers.

use std::ops::Range;

use playford_core::{DescribeOptions, Score, Target, Transaction, describe};
use playford_io::ptf::{self, IdMode, WriteOptions};
use serde::Serialize;
use serde_json::{Value, json};

use crate::pipeline::Session;
use crate::provider::{AiError, Effort, Message, Request};

#[derive(Clone, Debug, Serialize)]
pub struct FeatureInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// JSON Schema for the feature's own arguments.
    pub args_schema: Value,
    /// Whether it proposes a change to the score (otherwise it only answers).
    pub changes_score: bool,
    /// Whether it offers several changes to choose from (`Outcome::alternatives`)
    /// rather than one.
    pub alternatives: bool,
}

/// What a feature gets to work with.
pub struct Context<'a> {
    pub score: &'a Score,
    /// The bars asked about (0-based measure indexes), or the whole score.
    pub bars: Option<Range<usize>>,
    pub args: Value,
    pub session: &'a Session<'a>,
}

/// What a feature gives back.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Outcome {
    pub text: String,
    /// A proposed change, to preview or apply.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transaction: Option<Transaction>,
    /// Changes to choose from, when the feature offers several (each one previewed;
    /// the musician accepts one or none).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<Alternative>,
    /// Anything else the feature gives back as data, such as compose's plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// One of several changes on offer.
#[derive(Clone, Debug, Serialize)]
pub struct Alternative {
    /// A few words: "Rising sequence".
    pub title: String,
    pub transaction: Transaction,
}

pub trait Feature {
    fn info(&self) -> FeatureInfo;
    fn run(&self, cx: &Context) -> Result<Outcome, AiError>;
}

/// A yes-or-no argument, given as JSON or as text (`-a voice=false` on the command
/// line gives text); `None` when absent, an error for anything else.
pub fn arg_bool(args: &Value, name: &str) -> Result<Option<bool>, AiError> {
    match &args[name] {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Ok(Some(true)),
            "false" | "no" | "off" | "0" => Ok(Some(false)),
            _ => Err(AiError::Invalid(format!(
                "{name} is true or false, not {s:?}"
            ))),
        },
        other => Err(AiError::Invalid(format!(
            "{name} is true or false, not {other}"
        ))),
    }
}

pub fn registry() -> Vec<Box<dyn Feature>> {
    vec![
        Box::new(Ask),
        Box::new(crate::harmony::AnalyzeHarmony),
        Box::new(crate::harmonize::Harmonize),
        Box::new(crate::suggest::Suggest),
        Box::new(crate::compose::Compose),
    ]
}

pub fn find(id: &str) -> Result<Box<dyn Feature>, AiError> {
    registry()
        .into_iter()
        .find(|f| f.info().id == id)
        .ok_or_else(|| {
            let ids: Vec<_> = registry().iter().map(|f| f.info().id).collect();
            AiError::Invalid(format!("\"{id}\" is not a feature ({})", ids.join(", ")))
        })
}

/// What every feature's system prompt starts with.
pub const PREAMBLE: &str = "\
You are working inside Playford, a music notation editor. Scores are given to you in \
PTF, Playford's text format: `part` lines name the parts, a `global` line carries \
meters, keys and tempo marks, and music lines hold one bar per cell between `|`. \
Pitches are absolute (C4 is middle C; F#5, Bb3). Every event states its value after a \
colon: C5:4 is a quarter, C5:4. a dotted quarter, r:8 an eighth rest, R a whole-bar \
rest, <C4 E4 G4>:2 a chord, ~ a tie, [3:2/8 ...] a tuplet. A tempo mark's beat is a \
note value, independent of the meter: `tempo 4.=60` is sixty dotted quarters a minute, \
which is how 6/8 is usually counted; `tempo 4=60` in 6/8 would be half as fast. Bar \
numbers count from 1, and a pickup is bar 0.";

/// The score as a model sees it: a description, the music as PTF, and Playford's
/// own harmonic analysis.
pub fn score_context(score: &Score, bars: Option<Range<usize>>) -> String {
    let about = describe(score, &Target::Score, DescribeOptions::default()).unwrap_or_default();
    let music = ptf::write(
        score,
        &WriteOptions {
            ids: IdMode::None,
            measures: bars.clone(),
            ..WriteOptions::default()
        },
    );
    let analysis = playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: bars.clone(),
            ..Default::default()
        },
    )
    .text(false);
    let scope = match &bars {
        Some(r) => format!(
            "The music below is bars {} to {} of the score.\n",
            score.measure_number(r.start),
            score.measure_number(r.end.saturating_sub(1).max(r.start))
        ),
        None => String::new(),
    };
    format!(
        "<score_description>\n{about}\n</score_description>\n\n{scope}<score ptf>\n{music}</score>\n\n\
         <analysis note=\"Playford's own harmonic analysis; it can be wrong\">\n{analysis}\n</analysis>"
    )
}

/// Answers a question about the score. Changes nothing.
pub struct Ask;

impl Feature for Ask {
    fn info(&self) -> FeatureInfo {
        FeatureInfo {
            id: "ask",
            title: "Ask about the score",
            description: "Answers a question about the score (or some bars of it): its harmony, form, voice leading, orchestration. Changes nothing.",
            args_schema: json!({
                "type": "object",
                "properties": {"question": {"type": "string", "description": "What to ask."}},
                "required": ["question"],
                "additionalProperties": false,
            }),
            changes_score: false,
            alternatives: false,
        }
    }

    fn run(&self, cx: &Context) -> Result<Outcome, AiError> {
        let question = cx.args["question"]
            .as_str()
            .filter(|q| !q.trim().is_empty())
            .ok_or_else(|| AiError::Invalid("ask needs a question".into()))?;
        let system = format!(
            "{PREAMBLE}\n\nAnswer the musician's question about their score. Be concrete: name bars, \
             beats, parts and pitches. Say so when the score does not settle the question. Plain \
             text, no Markdown headings; it may be read aloud by a screen reader."
        );
        let user = format!(
            "{}\n\n<question>\n{question}\n</question>",
            score_context(cx.score, cx.bars.clone())
        );
        let mut r = Request::new(system, vec![Message::user(user)]);
        r.effort = Some(Effort::Medium);
        r.max_tokens = 8000;
        Ok(Outcome {
            text: cx.session.text(&r)?,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_names_bars_as_people_number_them() {
        let plain = "ptf 1\npart fl \"Flute\" clefs treble\n\
                     global 1-4: | time 4/4 | | | |\nfl 1-4: | R | R | R | R |\n";
        let doc = ptf::load(plain).unwrap();
        assert!(score_context(doc.score(), Some(1..3)).contains("bars 2 to 3 of the score"));
        let pickup = "ptf 1\npart fl \"Flute\" clefs treble\n\
                      global 0-3: | pickup 1/4 time 4/4 | | | |\nfl 0-3: | r:4 | R | R | R |\n";
        let doc = ptf::load(pickup).unwrap();
        assert!(score_context(doc.score(), Some(1..3)).contains("bars 1 to 2 of the score"));
    }
}
