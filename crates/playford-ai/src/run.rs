//! One feature's run, made the same way wherever it is asked for (the command line,
//! the MCP server, the app): within a token budget, logged, optionally watched and
//! cancellable, and with any change it proposes kept to the bars it was given.

use std::ops::Range;

use playford_core::Score;
use serde_json::Value;

use crate::feature::{Context, Outcome, find};
use crate::log::Log;
use crate::pipeline::{Cancel, Event, Session};
use crate::provider::{AiError, Provider, Usage};

/// Most tokens (in and out, every call together) one run may use, unless asked
/// otherwise.
pub const DEFAULT_BUDGET: u64 = 200_000;

/// Something told what happens in a run as it happens.
pub type Watcher = Box<dyn for<'e> FnMut(Event<'e>)>;

/// How a run is made.
pub struct RunOptions {
    /// Most tokens the run may use.
    pub budget: u64,
    /// Told what happens as it happens.
    pub watch: Option<Watcher>,
    /// Stops the run when cancelled.
    pub cancel: Option<Cancel>,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            budget: DEFAULT_BUDGET,
            watch: None,
            cancel: None,
        }
    }
}

/// A finished run, whether it worked or not, and what it used.
#[derive(Debug)]
pub struct Ran {
    pub result: Result<Outcome, AiError>,
    pub used: Usage,
    pub calls: u32,
    pub provider: String,
    pub model: String,
}

impl Ran {
    /// "(anthropic claude-opus-5-6: 2 calls, 1200 tokens in, 340 out)".
    pub fn usage_line(&self) -> String {
        format!(
            "({} {}: {} call{}, {} tokens in, {} out)",
            self.provider,
            self.model,
            self.calls,
            if self.calls == 1 { "" } else { "s" },
            self.used.input_tokens,
            self.used.output_tokens
        )
    }
}

/// Runs a feature on a score (or the bars `bars` of it), logging the run under
/// [`Log::from_env`]. A single change it proposes that reaches outside those bars,
/// or that does more than AI features may, is refused here, after the run, so
/// nothing is ever applied from it.
pub fn run(
    provider: &dyn Provider,
    score: &Score,
    feature: &str,
    args: Value,
    bars: Option<Range<usize>>,
    options: RunOptions,
) -> Ran {
    let done = |result, used, calls| Ran {
        result,
        used,
        calls,
        provider: provider.id().to_string(),
        model: provider.model().to_string(),
    };
    let f = match find(feature) {
        Ok(f) => f,
        Err(e) => return done(Err(e), Usage::default(), 0),
    };
    if !args.is_object() {
        return done(
            Err(AiError::Invalid(format!(
                "{feature}: its arguments must be a JSON object"
            ))),
            Usage::default(),
            0,
        );
    }
    let log = Log::from_env();
    let mut session = Session::new(provider, &log, feature, Some(options.budget));
    if let Some(w) = options.watch {
        session = session.watched(w);
    }
    if let Some(c) = options.cancel {
        session = session.cancellable(c);
    }
    let cx = Context {
        score,
        bars,
        args,
        session: &session,
    };
    let mut result = f.run(&cx);
    match &result {
        Ok(o) => session.finish(Ok(&serde_json::to_value(o).expect("outcomes serialize"))),
        Err(e) => session.finish(Err(e)),
    }
    // Suggestions (alternatives) add bars after the ones given, so only a single
    // proposed change is held to them.
    if let Ok(Outcome {
        transaction: Some(tx),
        ..
    }) = &result
    {
        let range = cx.bars.clone().unwrap_or(0..score.measure_count());
        if let Err(m) = within(score, tx, &range) {
            result = Err(AiError::Invalid(format!(
                "{feature}: {m}; nothing was changed"
            )));
        }
    }
    done(result, session.used(), session.calls())
}

/// Refuses a change from an AI feature that does more than rewrite chords and notes
/// in the bars it was given. The features build their own commands, but where they
/// land comes from the model's answer, and over MCP a change may be applied unseen.
/// A score with no parts holds no music to lose, so a new piece (compose) may build
/// it: bars, parts, signatures, tempo, title and check groups.
pub fn within(
    score: &Score,
    tx: &playford_core::Transaction,
    range: &Range<usize>,
) -> Result<(), String> {
    use playford_core::{Command, MeasureRef};
    if score.parts().next().is_none() {
        return match tx.commands.iter().find(|c| {
            !matches!(
                c,
                Command::RemoveMeasures { .. }
                    | Command::InsertMeasures { .. }
                    | Command::AddPart { .. }
                    | Command::SetTimeSignature { .. }
                    | Command::SetKeySignature { .. }
                    | Command::SetTempo { .. }
                    | Command::SetMeasureKind { .. }
                    | Command::SetMetadata { .. }
                    | Command::SetCheckGroups { .. }
                    | Command::ReplaceBars { .. }
                    | Command::ReplaceClefs { .. }
                    | Command::ReplaceSlurs { .. }
                    | Command::ReplaceHarmony { .. }
            )
        }) {
            Some(c) => Err(format!(
                "the change includes a {} command, which AI features may not make",
                c.name()
            )),
            None => Ok(()),
        };
    }
    let reach = reaching(score, range);
    for c in &tx.commands {
        let reaches: Vec<(&MeasureRef, usize)> = match c {
            Command::ReplaceHarmony { from, count, .. } => vec![(from, *count as usize)],
            Command::ReplaceBars { from, bars, .. } => vec![(from, bars.len())],
            Command::ReplaceClefs { from, count, .. } => vec![(from, *count as usize)],
            Command::ReplaceSlurs { regions, .. } => regions
                .iter()
                .map(|r| (&r.from, r.count as usize))
                .collect(),
            // Adding a part changes nothing already there (compose's part scope).
            Command::AddPart { .. } => Vec::new(),
            other => {
                return Err(format!(
                    "the change includes a {} command, which AI features may not make",
                    other.name()
                ));
            }
        };
        for (from, count) in reaches {
            reach(from, count)?;
        }
    }
    Ok(())
}

/// The part of [`within`] that checks one stretch of bars.
fn reaching<'a>(
    score: &'a Score,
    range: &'a Range<usize>,
) -> impl Fn(&playford_core::MeasureRef, usize) -> Result<(), String> + 'a {
    use playford_core::MeasureRef;
    let index = move |m: &MeasureRef| match m {
        MeasureRef::Id { id } => score.measure_index(*id),
        MeasureRef::Number { number } => score.measure_index_for_number(*number),
    };
    let shown = |i: usize| score.measure_number(i);
    move |from, count| {
        let start = index(from).ok_or("the change names a bar the score does not have")?;
        if start < range.start || start + count > range.end {
            return Err(format!(
                "the change reaches bars {} to {}, outside bars {} to {} it was given",
                shown(start),
                shown(start + count.max(1) - 1),
                shown(range.start),
                shown(range.end.max(range.start + 1) - 1),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod guard {
    use super::*;
    use playford_core::{Command, MeasureRef, Transaction};

    #[test]
    fn ai_changes_stay_in_their_bars() {
        let doc = playford_io::ptf::load(
            "ptf 1\npart p \"Piano\" clefs treble bass\nglobal 1-4: | time 4/4 | | | |\n",
        )
        .unwrap();
        let s = doc.score();
        let harmony = |n, count| Command::ReplaceHarmony {
            from: MeasureRef::Number { number: n },
            count,
            spans: Vec::new(),
        };
        let tx = |c| Transaction::single(c);
        assert!(within(s, &tx(harmony(2, 2)), &(1..3)).is_ok());
        let err = within(s, &tx(harmony(2, 3)), &(1..3)).unwrap_err();
        assert!(err.contains("bars 2 to 4, outside bars 2 to 3"), "{err}");
        let err = within(
            s,
            &tx(Command::RemoveMeasures {
                from: MeasureRef::Number { number: 1 },
                count: 1,
            }),
            &(0..4),
        )
        .unwrap_err();
        assert!(err.contains("remove_measures"), "{err}");

        // Clef changes stay in the bars too; adding a part touches nothing there.
        let clefs = |n, count| Command::ReplaceClefs {
            staff: playford_core::StaffRef::InPart {
                part: playford_core::PartRef::Name {
                    name: "Piano".into(),
                },
                staff: None,
            },
            from: MeasureRef::Number { number: n },
            count,
            changes: Vec::new(),
        };
        assert!(within(s, &tx(clefs(2, 2)), &(1..3)).is_ok());
        assert!(within(s, &tx(clefs(3, 2)), &(1..3)).is_err());
        let add = Command::AddPart {
            name: "Viola".into(),
            instrument: Some("viola".into()),
            staves: None,
            transposition: None,
            before: None,
        };
        assert!(within(s, &tx(add), &(1..3)).is_ok());

        // A score with no parts may be built (compose), but nothing else.
        let empty = playford_io::ptf::load("ptf 1\nglobal 1-4: | time 4/4 | | | |\n").unwrap();
        let s = empty.score();
        let remove = Command::RemoveMeasures {
            from: MeasureRef::Number { number: 1 },
            count: 4,
        };
        assert!(within(s, &tx(remove), &(0..4)).is_ok());
        let err = within(
            s,
            &tx(Command::RemovePart {
                part: playford_core::PartRef::Name { name: "x".into() },
            }),
            &(0..4),
        )
        .unwrap_err();
        assert!(err.contains("remove_part"), "{err}");
    }
}
