//! What the command line and the MCP server both do, returning text instead of
//! printing it (the MCP server's standard output is its protocol).

use std::ops::Range;

use playford_core::{Document, PartId, Score, StaffId, Transaction, instrument};
use playford_io::ptf;
use playford_theory::{Rule, Rules, Texture};

use crate::files::Failure;
use crate::report;

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A new score, written as PTF and loaded, so it is checked like any file.
///
/// Each part is a name, optionally followed by `:` and clefs ("Piano:treble,bass").
/// A name the instrument table knows ("Clarinet in Bb", "Violin II") gives the part
/// that instrument, and its staves and transposition unless clefs are given.
pub fn new_score(
    parts: &[String],
    bars: u32,
    time: &str,
    key: &str,
    title: Option<&str>,
    composer: Option<&str>,
) -> Result<Document, Failure> {
    let mut text = String::from("ptf 1\n");
    if let Some(t) = title {
        text += &format!("title {}\n", quote(t));
    }
    if let Some(c) = composer {
        text += &format!("composer {}\n", quote(c));
    }
    for (i, p) in parts.iter().enumerate() {
        let (name, clefs) = match p.rsplit_once(':') {
            Some((n, c)) => (
                n.trim(),
                Some(c.split(',').map(str::trim).collect::<Vec<_>>().join(" ")),
            ),
            None => (p.trim(), None),
        };
        let probe = playford_core::Part {
            id: PartId(0),
            name: name.to_string(),
            instrument: None,
            transposition: Default::default(),
            staves: Default::default(),
        };
        let known = instrument::for_part(&probe);
        text += &format!("part p{} {}", i + 1, quote(name));
        if let Some(inst) = known {
            text += &format!(" instrument {}", quote(inst.id));
        }
        let clefs = clefs.unwrap_or_else(|| {
            known.map_or("treble".to_string(), |i| {
                i.clefs
                    .iter()
                    .map(|c| ptf::clef_name(*c))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        });
        text += &format!(" clefs {clefs}");
        if let Some(t) = known
            .map(|i| i.transposition)
            .filter(|t| *t != Default::default())
        {
            text += &format!(" transpose {}/{}", t.diatonic, t.chromatic);
        }
        text += "\n";
    }
    if bars == 0 {
        return Err(Failure("the score needs at least 1 bar".into()));
    }
    text += &format!("global 1: | time {time} key {key} |\n");
    if bars > 1 {
        text += &format!("global {bars}: | |\n");
    }
    ptf::load(&text).map_err(|errs| {
        Failure(
            errs.iter()
                .map(|e| format!("cannot create the score: {}", e.message))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    })
}

/// The instrument table as text: ID, name, sounding range, comfortable range, and
/// transposition, one instrument a line.
pub fn instruments_text() -> String {
    let pitch = |m: u8| {
        const NAMES: [&str; 12] = [
            "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        format!("{}{}", NAMES[m as usize % 12], m as i32 / 12 - 1)
    };
    let mut out = String::from(
        "ID               NAME                 RANGE (SOUNDING)  COMFORTABLE  WRITTEN\n",
    );
    for i in instrument::INSTRUMENTS {
        let t = i.transposition;
        let written = if t == Default::default() {
            "at pitch".to_string()
        } else {
            format!("{}/{}", t.diatonic, t.chromatic)
        };
        out += &format!(
            "{:<16} {:<20} {:<17} {:<12} {}\n",
            i.id,
            i.name,
            format!("{}-{}", pitch(i.range.0), pitch(i.range.1)),
            format!("{}-{}", pitch(i.comfortable.0), pitch(i.comfortable.1)),
            written
        );
    }
    out
}

/// Every check, one a line: its name and what it looks for.
pub fn rules_text() -> String {
    Rule::ALL
        .iter()
        .map(|r| format!("{:<26} {}\n", r.id(), r.description()))
        .collect()
}

/// All the checks but those named.
pub fn rules(off: &[String]) -> Result<Rules, Failure> {
    let mut rules = Rules::all();
    for name in off {
        let rule = Rule::from_id(name).ok_or_else(|| {
            Failure(format!(
                "{name:?} is not a check (`playford analyze --rules` lists them)"
            ))
        })?;
        rules.turn_off(rule);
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
}

/// Plans voicing the harmony into the named parts: one part with two staves
/// (`chorale` for two voices a staff, else a keyboard texture), or four one-staff
/// parts, soprano first.
pub fn plan_voice(
    score: &Score,
    parts: &[String],
    chorale: bool,
    range: Option<Range<usize>>,
    rules: Rules,
) -> Result<VoicePlan, Failure> {
    let ids = crate::part_ids(score, parts)?.unwrap_or_default();
    let staves: Vec<Vec<StaffId>> = ids
        .iter()
        .map(|p| {
            score
                .part(*p)
                .expect("found")
                .staves
                .iter()
                .copied()
                .collect()
        })
        .collect();
    let texture = match staves.as_slice() {
        [s] if s.len() == 2 => {
            let (upper, lower) = (s[0], s[1]);
            if chorale {
                Texture::Chorale { upper, lower }
            } else {
                Texture::Keyboard { upper, lower }
            }
        }
        [a, b, c, d] if [a, b, c, d].iter().all(|s| s.len() == 1) => {
            Texture::Parts([a[0], b[0], c[0], d[0]])
        }
        _ => {
            return Err(Failure(
                "name one part with two staves, or four one-staff parts (soprano first)".into(),
            ));
        }
    };
    let opts = playford_theory::VoiceOptions {
        bars: range.clone(),
        texture,
        weights: playford_theory::Weights::following(&rules),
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
    Ok(VoicePlan {
        transaction: voiced.transaction,
        texture,
        range,
        rules,
        notes,
    })
}

/// What the checks find in the voiced staves, once the plan is applied: one line each.
pub fn voice_checks(score: &Score, plan: &VoicePlan) -> Vec<String> {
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

/// A MusicXML file, read: the document, and a summary with what was lost.
pub fn import(path: &str, bytes: &[u8], all: bool) -> Result<(Document, String, usize), Failure> {
    let imported = playford_io::musicxml::import_bytes(bytes).map_err(|e| {
        Failure(format!(
            "{}: {}",
            report::safe(path),
            report::safe(&e.to_string())
        ))
    })?;
    let losses = report::losses(&imported.losses, all);
    let s = imported.document.score();
    let summary = format!(
        "imported {}: {} part(s), {} bar(s), {} event(s)",
        report::safe(path),
        s.part_count(),
        s.measure_count(),
        s.event_count()
    );
    let note = if losses.is_empty() {
        summary
    } else {
        format!("{summary}\n{losses}")
    };
    let lost = imported.losses.len();
    Ok((imported.document, note, lost))
}

/// Most tokens (in and out, every call together) one AI run may use, unless asked
/// otherwise.
pub const DEFAULT_BUDGET: u64 = 200_000;

/// The AI features, one to a line.
pub fn features_text() -> String {
    let mut out = String::new();
    for f in playford_ai::feature::registry() {
        let i = f.info();
        let kind = if i.changes_score {
            "proposes a change"
        } else {
            "answers only"
        };
        out += &format!("{:<12} {} ({kind}). {}\n", i.id, i.title, i.description);
        if let Some(props) = i.args_schema["properties"].as_object() {
            for (name, p) in props {
                out += &format!(
                    "{:<12}   {name}: {}\n",
                    "",
                    p["description"].as_str().unwrap_or_default()
                );
            }
        }
    }
    out
}

/// Runs an AI feature on a score. What it says, and a line on what the run used;
/// `spent` is set to the tokens used, whether the run succeeds or not.
pub fn ai_run(
    provider: &dyn playford_ai::Provider,
    score: &Score,
    feature: &str,
    args: serde_json::Value,
    bars: Option<Range<usize>>,
    budget: u64,
    spent: &mut u64,
) -> Result<(playford_ai::Outcome, String), Failure> {
    let ai = |e: playford_ai::AiError| Failure(e.to_string());
    let f = playford_ai::feature::find(feature).map_err(ai)?;
    if !args.is_object() {
        return Err(Failure(format!(
            "{feature}: its arguments must be a JSON object"
        )));
    }
    let log = playford_ai::Log::from_env();
    let session = playford_ai::Session::new(provider, &log, feature, Some(budget));
    let cx = playford_ai::Context {
        score,
        bars,
        args,
        session: &session,
    };
    let result = f.run(&cx);
    *spent = session.used().total();
    match &result {
        Ok(o) => session.finish(Ok(&serde_json::to_value(o).expect("outcomes serialize"))),
        Err(e) => session.finish(Err(e)),
    }
    let outcome = result.map_err(ai)?;
    let used = session.used();
    let calls = session.calls();
    let usage = format!(
        "({} {}: {calls} call{}, {} tokens in, {} out)",
        provider.id(),
        provider.model(),
        if calls == 1 { "" } else { "s" },
        used.input_tokens,
        used.output_tokens
    );
    Ok((outcome, usage))
}
