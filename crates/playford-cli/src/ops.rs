//! What the command line and the MCP server both do, returning text instead of
//! printing it (the MCP server's standard output is its protocol).

use std::ops::Range;

use playford_core::{Document, PartId, Score, instrument};
use playford_io::ptf;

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
    // Time, key and clefs go into the PTF text as words, so each must be one: a
    // newline or `|` in one would add lines or cells of its own.
    plain_words("time signature", time, |c| c.is_ascii_digit() || c == '/')?;
    plain_words("key", key, |c| c.is_alphanumeric() || "#♯♭".contains(c))?;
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
        if let Some(c) = &clefs {
            plain_words("clef", c, |c| c.is_ascii_alphanumeric())?;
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

/// Refuses text that is not words of the given characters, separated by spaces.
fn plain_words(what: &str, text: &str, ok: impl Fn(char) -> bool) -> Result<(), Failure> {
    let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
    if words.is_empty() || words.iter().any(|w| !w.chars().all(&ok)) {
        return Err(Failure(format!(
            "{:?} is not a {what}",
            crate::report::safe(text)
        )));
    }
    Ok(())
}

/// Refuses a change from an AI feature that does more than rewrite chords and notes
/// in the bars it was given. The features build their own commands, but where they
/// land comes from the model's answer, and over MCP a change may be applied unseen.
/// A score with no parts holds no music to lose, so a new piece (compose) may build
/// it: bars, parts, signatures, tempo, title and check groups.
fn within(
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

pub use playford_session::voice::{plan_voice, rules, rules_text, voice_checks, write_chords};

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
/// Prints a run as it happens, on standard error: each call, the model's thinking
/// and answer as they stream in, and answers sent back for repair. Model text is
/// made safe for the terminal first.
fn show_progress() -> impl FnMut(playford_ai::Event) {
    use playford_ai::{Delta, Event};
    use std::io::Write as _;
    // What is being printed: thinking (true) or the answer (false).
    let mut now: Option<bool> = None;
    move |e| {
        let mut err = std::io::stderr().lock();
        let _ = match e {
            Event::Call { number, model } => {
                now = None;
                writeln!(err, "\n--- call {number} to {} ---", report::safe(model))
            }
            Event::Delta(d) => {
                let (thinking, text) = match d {
                    Delta::Thinking(t) => (true, t),
                    Delta::Text(t) => (false, t),
                };
                if now != Some(thinking) {
                    let _ = writeln!(
                        err,
                        "{}[{}]",
                        if now.is_some() { "\n" } else { "" },
                        if thinking { "thinking" } else { "answer" }
                    );
                    now = Some(thinking);
                }
                write!(err, "{}", report::safe_lines(text))
            }
            Event::Done(u) => writeln!(
                err,
                "\n--- {} tokens in, {} out ---",
                u.input_tokens, u.output_tokens
            ),
            Event::Repair(why) => {
                writeln!(err, "Sent back for repair: {}", report::safe_lines(why))
            }
        };
        let _ = err.flush();
    }
}

#[allow(clippy::too_many_arguments)]
pub fn ai_run(
    provider: &dyn playford_ai::Provider,
    score: &Score,
    feature: &str,
    args: serde_json::Value,
    bars: Option<Range<usize>>,
    budget: u64,
    spent: &mut u64,
    verbose: bool,
) -> Result<(playford_ai::Outcome, String), Failure> {
    let ai = |e: playford_ai::AiError| Failure(e.to_string());
    let f = playford_ai::feature::find(feature).map_err(ai)?;
    if !args.is_object() {
        return Err(Failure(format!(
            "{feature}: its arguments must be a JSON object"
        )));
    }
    let log = playford_ai::Log::from_env();
    let mut session = playford_ai::Session::new(provider, &log, feature, Some(budget));
    if verbose {
        session = session.watched(show_progress());
    }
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
    if let Some(tx) = &outcome.transaction {
        let range = cx.bars.clone().unwrap_or(0..score.measure_count());
        within(score, tx, &range)
            .map_err(|m| Failure(format!("{feature}: {m}; nothing was changed")))?;
    }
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
