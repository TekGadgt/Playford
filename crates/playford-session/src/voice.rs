//! Voicing a score's harmony, and the checks: what `playford voice` and
//! `playford analyze` do, returning text.

use std::ops::Range;

use playford_core::{Score, StaffId, Transaction};
use playford_theory::{Rule, Rules, Texture};

use crate::{Failure, report};

/// Every check, one a line: its name and what it looks for.
pub fn rules_text() -> String {
    Rule::ALL
        .iter()
        .map(|r| format!("{:<26} {}\n", r.id(), r.description()))
        .collect()
}

/// The checks on by default, with those in `on` turned on and those in `off` off.
pub fn rules(off: &[String], on: &[String]) -> Result<Rules, Failure> {
    let rule = |name: &String| {
        Rule::from_id(name).ok_or_else(|| {
            Failure(format!(
                "{name:?} is not a check (`playford analyze --rules` lists them)"
            ))
        })
    };
    let mut rules = Rules::default();
    for name in on {
        rules.turn_on(rule(name)?);
    }
    for name in off {
        rules.turn_off(rule(name)?);
    }
    Ok(rules)
}

/// The transaction that writes an analysis's chords as harmony spans.
pub fn write_chords(
    score: &Score,
    opts: &playford_theory::Options,
) -> Result<Transaction, Failure> {
    let analysis = playford_theory::analyze(score, opts);
    let command = analysis
        .harmony_command(score)
        .ok_or_else(|| Failure("the score has no bars to analyze".into()))?;
    Ok(Transaction {
        label: "Write chords from analysis".into(),
        commands: vec![command],
    })
}

/// What the voicer will do: its transaction, and what it could not do.
pub struct VoicePlan {
    pub transaction: Transaction,
    texture: Texture,
    range: Option<Range<usize>>,
    rules: Rules,
    /// Spans left as rests, and spans moved to a sixteenth.
    pub notes: Vec<String>,
    /// The voicings held, to check when patterns break the chords into figures.
    held: Option<Transaction>,
}

/// Plans voicing the harmony into the named parts (see `Texture::for_parts`), with
/// some of them resting for some bars ("Oboe: 5-8") and playing in patterns
/// ("Piano: alberti 8").
pub fn plan_voice(
    score: &Score,
    parts: &[String],
    chorale: bool,
    range: Option<Range<usize>>,
    rules: Rules,
    rests: &[String],
    patterns: &[String],
) -> Result<VoicePlan, Failure> {
    let ids = crate::part_ids(score, parts)?.unwrap_or_default();
    let texture = Texture::for_parts(score, &ids, chorale).map_err(Failure)?;
    let rests = rests
        .iter()
        .map(|r| playford_theory::Rest::parse(score, r).map_err(|e| Failure(report::safe(&e))))
        .collect::<Result<Vec<_>, _>>()?;
    let patterns = patterns
        .iter()
        .map(|p| {
            playford_theory::PartPattern::parse(score, p).map_err(|e| Failure(report::safe(&e)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let opts = playford_theory::VoiceOptions {
        bars: range.clone(),
        texture: texture.clone(),
        weights: playford_theory::Weights::following(&rules),
        around: None,
        rests,
        patterns,
    };
    let voiced = playford_theory::voice(score, &opts).map_err(|e| Failure(report::safe(&e)))?;
    let mut notes: Vec<String> = voiced
        .skipped
        .iter()
        .map(|s| {
            format!(
                "bar {}: left {} as rests: {}",
                s.bar,
                report::safe(&s.symbol),
                s.reason
            )
        })
        .collect();
    if voiced.moved > 0 {
        notes.push(format!(
            "{} span(s) moved to the nearest sixteenth to be written",
            voiced.moved
        ));
    }
    if voiced.held.is_some() {
        notes.push(
            "the checks read broken and Alberti figures as the chords under them, held".into(),
        );
    }
    Ok(VoicePlan {
        transaction: voiced.transaction,
        texture,
        range,
        rules,
        notes,
        held: voiced.held,
    })
}

/// What the checks find in the voiced staves, once the plan is applied: one line each.
pub fn voice_checks(score: &Score, plan: &VoicePlan) -> Vec<String> {
    // Figures are judged by the chords under them: the same staves, held.
    let held;
    let score = match &plan.held {
        Some(tx) => {
            let mut d = playford_core::Document::scratch(score, 0);
            if d.apply(tx).is_err() {
                return Vec::new();
            }
            held = d.score().clone();
            &held
        }
        None => score,
    };
    let staves: Vec<StaffId> = plan.texture.lines().iter().map(|l| l.staff).collect();
    let analysis = playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: plan.range.clone(),
            rules: plan.rules.clone(),
            ..Default::default()
        },
    );
    analysis
        .issues
        .iter()
        .filter(|i| {
            i.events.iter().any(|e| {
                score
                    .event_loc(*e)
                    .is_some_and(|l| staves.contains(&l.staff))
            })
        })
        .map(|i| {
            format!(
                "bar {} beat {}: {}",
                i.at.bar,
                i.at.beat,
                report::safe(&i.message)
            )
        })
        .collect()
}
