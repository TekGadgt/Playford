//! Part and full-score generation (DESIGN §7.3), in a score that has parts: the part
//! scope, one part written against the parts already there (a countermelody, a bass
//! line, a descant), either one the score has, rewritten in the bars chosen (or the
//! whole score), or a new one, added where its instrument goes in score order; and the
//! measure-range scope, the bars chosen written in the parts the score has (all, or
//! those named).
//!
//! The model writes the part's music as PTF music lines (`written`), some bars at a
//! time for a long stretch, seeing the score around them and the part's bars written so
//! far. Each answer must stay in the part and its bars, add up and keep to the
//! instrument's range; what the voice-leading checks find in the part goes back once,
//! and what the model keeps after that is reported.
//!
//! The result is one change. For a part the score has, it is the part's bars cleared and
//! written, as for a voicing. A new part is declared in a chunk by name, with no ID,
//! above the part it goes before, so the chunk adds it (its ID is only known when the
//! change runs); the music follows in the same chunk.

use std::cell::Cell;
use std::fmt::Write as _;
use std::ops::Range;

use playford_core::{Command, Document, PartId, PartRef, Score, StaffId, Transaction, instrument};
use playford_io::ptf::{self, IdMode, WriteOptions};

use crate::compose::{MAX_SECTION, Written, section_schema};
use crate::feature::{Context, Outcome, PREAMBLE, arg_bool, score_context};
use crate::provider::{AiError, Effort, Message, Request};
use crate::suggest::has_notes;
use crate::written::Sheet;

/// Bars of context before and after the bars being written.
const BEFORE: usize = 16;
const AFTER: usize = 8;

/// The bars split into pieces of at most `MAX_SECTION`, as even as fours allow.
fn pieces(range: &Range<usize>) -> Vec<Range<usize>> {
    let n = range.len();
    let max = MAX_SECTION as usize;
    let count = n.div_ceil(max);
    let size = n.div_ceil(count).div_ceil(4) * 4;
    let size = size.clamp(1, max);
    (0..)
        .map(|k| range.start + k * size)
        .take_while(|s| *s < range.end)
        .map(|s| s..(s + size).min(range.end))
        .collect()
}

fn text_arg<'a>(cx: &'a Context, name: &str) -> Option<&'a str> {
    cx.args[name]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Where a new part goes: above the first part whose instrument comes after its own
/// in the table's score order, or at the bottom.
fn place(score: &Score, ins: &instrument::Instrument) -> Option<PartId> {
    let order = |i: &instrument::Instrument| {
        instrument::INSTRUMENTS
            .iter()
            .position(|t| t.id == i.id)
            .unwrap_or(usize::MAX)
    };
    let mine = order(ins);
    score
        .parts()
        .find(|p| instrument::for_part(p).is_some_and(|i| order(i) > mine))
        .map(|p| p.id)
}

/// The written part's warnings and errors in some bars, a line each.
fn issues(score: &Score, staves: &[StaffId], range: &Range<usize>) -> (Vec<String>, Vec<String>) {
    let analysis = playford_theory::analyze(
        score,
        &playford_theory::Options {
            bars: Some(range.clone()),
            ..Default::default()
        },
    );
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for i in &analysis.issues {
        let mine = i.events.iter().any(|e| {
            score
                .event_loc(*e)
                .is_some_and(|l| staves.contains(&l.staff))
        });
        if !mine {
            continue;
        }
        let line = format!("bar {} beat {}: {}", i.at.bar, i.at.beat, i.message);
        match i.severity {
            playford_theory::Severity::Error => errors.push(line),
            playford_theory::Severity::Warning => warnings.push(line),
            _ => {}
        }
    }
    (errors, warnings)
}

/// A piece written and checked, or why not and whether only for voice leading.
fn check(
    so_far: &Score,
    sheet: &Sheet,
    staves: &[StaffId],
    range: &Range<usize>,
    w: &Written,
    strict: bool,
) -> Result<(Score, Vec<String>), (String, bool)> {
    let tx = sheet.music(so_far, &w.music).map_err(|e| (e, false))?;
    let mut doc = Document::scratch(so_far, 0);
    doc.apply(&tx).map_err(|e| {
        (
            format!("the music does not fit the score: {}", e.message),
            false,
        )
    })?;
    let (errors, warnings) = issues(doc.score(), staves, range);
    if !errors.is_empty() {
        return Err((errors.join(" "), false));
    }
    if strict && !warnings.is_empty() {
        return Err((
            format!(
                "the voice-leading checks found, against the other parts: {} Rewrite the part so they pass; if one is deliberate, keep it and say why in the description",
                warnings.join(" ")
            ),
            true,
        ));
    }
    Ok((doc.score().clone(), warnings))
}

pub(crate) fn run(cx: &Context) -> Result<Outcome, AiError> {
    let score = cx.score;
    let invalid = |m: String| Err(AiError::Invalid(m));
    for arg in ["stage", "plan"] {
        if !cx.args[arg].is_null() {
            return invalid(format!(
                "{arg} is for writing a whole piece into a score with no parts; this one has parts, so compose writes one part (part)"
            ));
        }
    }
    let name = text_arg(cx, "part");
    let named = text_arg(cx, "parts");
    if name.is_some() && named.is_some() {
        return invalid(
            "give part (one part, perhaps new) or parts (the parts to write in the bars chosen), not both".into(),
        );
    }
    if name.is_none() && cx.bars.is_none() {
        return invalid(
            "this score has parts already: say which part to write, in part (a new name adds a part), or choose bars to write in its parts".into(),
        );
    }
    let Some(prompt) = text_arg(cx, "prompt") else {
        return invalid("say what to write, in prompt".into());
    };
    if name.is_some_and(|n| n.chars().any(|c| c == '"' || c.is_control())) {
        return invalid("a part's name has no quotes or control characters".into());
    }
    let total = score.measure_count();
    if total == 0 {
        return invalid("the score has no bars to write into".into());
    }
    let range = cx.bars.clone().unwrap_or(0..total);

    // The parts: those the score has, or a new one added on a scratch copy.
    let mut doc = Document::scratch(score, 0);
    let replace = arg_bool(&cx.args, "replace")?.unwrap_or(false);
    let (targets, new) = match name {
        None => {
            for arg in ["instrument", "before"] {
                if text_arg(cx, arg).is_some() {
                    return invalid(format!("{arg} is for a new part, named in part"));
                }
            }
            let parts: Vec<&playford_core::Part> = match named {
                None => score.parts().collect(),
                Some(names) => names
                    .split(',')
                    .map(|n| {
                        score
                            .parts()
                            .find(|p| p.name.eq_ignore_ascii_case(n.trim()))
                            .ok_or_else(|| {
                                AiError::Invalid(format!("no part is named {:?}", n.trim()))
                            })
                    })
                    .collect::<Result<_, _>>()?,
            };
            let full: Vec<&str> = parts
                .iter()
                .filter(|p| {
                    let staves: Vec<StaffId> = p.staves.iter().copied().collect();
                    has_notes(score, &staves, &range)
                })
                .map(|p| p.name.as_str())
                .collect();
            if !replace && !full.is_empty() {
                return invalid(format!(
                    "{} {} notes in those bars; pass replace=true to rewrite them, or choose other bars or parts",
                    full.join(", "),
                    if full.len() == 1 { "has" } else { "have" }
                ));
            }
            let mut ids: Vec<PartId> = Vec::new();
            for p in parts {
                if !ids.contains(&p.id) {
                    ids.push(p.id);
                }
            }
            (ids, None)
        }
        Some(name) => match score.parts().find(|p| p.name.eq_ignore_ascii_case(name)) {
            Some(p) => {
                for arg in ["instrument", "before"] {
                    if text_arg(cx, arg).is_some() {
                        return invalid(format!(
                            "{} is in the score already, so {arg} is not used; it is for a new part",
                            p.name
                        ));
                    }
                }
                let staves: Vec<StaffId> = p.staves.iter().copied().collect();
                if !replace && has_notes(score, &staves, &range) {
                    return invalid(format!(
                        "{} has notes in those bars; pass replace=true to rewrite them, or choose other bars",
                        p.name
                    ));
                }
                (vec![p.id], None)
            }
            None => {
                let ins = match text_arg(cx, "instrument") {
                Some(i) => instrument::find(i).ok_or_else(|| {
                    AiError::Invalid(format!(
                        "{i:?} is not an instrument in Playford's table (`playford instruments`)"
                    ))
                })?,
                None => instrument::find(name).ok_or_else(|| {
                    AiError::Invalid(format!(
                        "no part is named {name:?}; to add it, say its instrument (instrument=cello)"
                    ))
                })?,
            };
                let before = match text_arg(cx, "before") {
                    Some(b) => Some(
                        score
                            .parts()
                            .find(|p| p.name.eq_ignore_ascii_case(b))
                            .map(|p| p.id)
                            .ok_or_else(|| AiError::Invalid(format!("no part is named {b:?}")))?,
                    ),
                    None => place(score, ins),
                };
                doc.apply(&Transaction::single(Command::AddPart {
                    name: name.to_string(),
                    instrument: Some(ins.id.to_string()),
                    staves: None,
                    transposition: None,
                    before: before.map(|id| PartRef::Id { id }),
                }))
                .map_err(|e| {
                    AiError::Invalid(format!("the part could not be added: {}", e.message))
                })?;
                let id = doc
                    .score()
                    .parts()
                    .find(|p| p.name == name)
                    .map(|p| p.id)
                    .expect("just added");
                (vec![id], Some(before))
            }
        },
    };
    let mut so_far = doc.score().clone();
    let shown_name = targets
        .iter()
        .filter_map(|t| so_far.part(*t))
        .map(|p| p.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    let staves: Vec<StaffId> = targets
        .iter()
        .filter_map(|t| so_far.part(*t))
        .flat_map(|p| p.staves.iter().copied())
        .collect();
    let one = targets.len() == 1;

    // The music, some bars at a time.
    let pieces = pieces(&range);
    let count = pieces.len();
    let mut written: Vec<String> = Vec::new();
    let mut report = String::new();
    for (k, piece) in pieces.iter().enumerate() {
        let sheet = Sheet::new(&so_far, &targets, piece);
        let (a, b) = sheet.bars();
        let heads = sheet
            .line_heads()
            .iter()
            .map(|h| format!("`{h} | ... |`"))
            .collect::<Vec<_>>()
            .join(", ");
        let system = format!(
            "{PREAMBLE}\n\n\
You are a composer writing {} into a score, against the music already there. Fit it to \
that music: its harmony (the harmony lines, if any, and Playford's analysis show the \
chords), its phrases, rhythm and character, and to the bars before and after, so it follows \
on and leads on. Give each part a line its player would enjoy and can play, and let a part \
rest where the music is better without it.\n\n\
Write `music` as PTF music lines without IDs for {} only, one line per staff and voice \
used, starting {heads}. {}. Every bar adds up to its length; a staff or voice you leave out \
rests, and whatever these staves hold in these bars now is replaced. Write every \
part's pitches as they sound, transposing parts too: PTF holds concert pitch, and a part \
line's `transpose` only says how the part is printed. PTF has no dynamics, articulations or ornaments yet: leave them out, and \
mention any that matter in the description. Playford checks \
the music and sends back what does not fit: bars that do not add up, notes outside a part's \
range, and once, what the common-practice voice-leading rules find (parallel fifths and \
octaves, crossing, unresolved tendency tones and the like); a style that breaks a rule on \
purpose may keep it, saying so in the description.",
            match (&new, one) {
                (Some(_), _) => "one new part",
                (None, true) => "one part, rewritten in some bars",
                (None, false) => "some bars of the parts named below",
            },
            if one { "this part" } else { "these parts" },
            sheet.part_words(&so_far),
        );
        let window = piece.start.saturating_sub(BEFORE)..(piece.end + AFTER).min(total);
        let mut user = format!(
            "{}\n\n<musician_request>\n{prompt}\n</musician_request>\n\nWrite bars {a} to {b} of {shown_name}.",
            score_context(&so_far, Some(window)),
        );
        if count > 1 {
            let _ = write!(
                user,
                " This is stretch {} of {count} (bars {} to {} in all); the bars before it are written already.",
                k + 1,
                score.measure_number(range.start),
                score.measure_number(range.end - 1)
            );
        }
        let mut r = Request::new(system, vec![Message::user(user)]);
        r.effort = Some(Effort::High);
        r.max_tokens = 32_000;
        let sent = Cell::new(false);
        let answer: Written =
            cx.session.structured(r, section_schema(), |w: &Written| {
                match check(&so_far, &sheet, &staves, piece, w, !sent.get()) {
                    Ok(_) => Ok(()),
                    Err((why, voice_leading)) => {
                        if voice_leading {
                            sent.set(true);
                        }
                        Err(why)
                    }
                }
            })?;
        let (after, kept) = check(&so_far, &sheet, &staves, piece, &answer, false)
            .map_err(|(why, _)| AiError::Unusable(why))?;
        let _ = writeln!(report, "\nBars {a} to {b}: {}", answer.description.trim());
        if kept.is_empty() {
            report.push_str("   The voice-leading checks found nothing.\n");
        } else {
            report.push_str("   The voice-leading checks found:\n");
            for f in &kept {
                let _ = writeln!(report, "     {f}");
            }
        }
        written.push(answer.music);
        so_far = after;
    }

    // One change, made on the score as it is.
    let music: String = written
        .iter()
        .map(|m| format!("{}\n", m.trim_end()))
        .collect();
    let unusable =
        |e: String| AiError::Unusable(format!("Playford could not put the music together: {e}"));
    let tx = match new {
        None => Sheet::new(score, &targets, &range)
            .music(score, &music)
            .map_err(unusable)?,
        Some(before) => {
            // The new part's line, as the model knew it, without IDs; the part it goes
            // above, with its ID, so the chunk adds the new one there; and the bars'
            // global lines, with their IDs.
            let line_of = |s: &Score, p: PartId, ids: IdMode| {
                ptf::write(
                    s,
                    &WriteOptions {
                        ids,
                        parts: Some(vec![p]),
                        measures: Some(range.clone()),
                        ..WriteOptions::default()
                    },
                )
            };
            let mut text = String::from("ptf 1\n");
            for line in line_of(&so_far, targets[0], IdMode::None).lines() {
                if line.starts_with("part ") {
                    text.push_str(line);
                    text.push('\n');
                }
            }
            let around = line_of(
                score,
                before.unwrap_or(score.parts().next().expect("has parts").id),
                IdMode::Edit,
            );
            for line in around.lines() {
                if line.starts_with("part ") && before.is_some() {
                    // Its own alias, so it cannot meet the new part's.
                    let rest = line.splitn(3, ' ').nth(2).unwrap_or("");
                    let _ = writeln!(text, "part zz_above {rest}");
                } else if line.starts_with("global ") {
                    text.push_str(line);
                    text.push('\n');
                }
            }
            text.push_str(&music);
            ptf::chunk(score, &text)
                .map_err(|e| {
                    unusable(
                        e.iter()
                            .map(|e| e.to_string())
                            .collect::<Vec<_>>()
                            .join("; "),
                    )
                })?
                .transaction
        }
    };
    let tx = Transaction {
        label: format!("Write {shown_name}"),
        commands: tx.commands,
    };
    // The change must make what was checked, whatever IDs it is given.
    let shown = |s: &Score| {
        ptf::write(
            s,
            &WriteOptions {
                ids: IdMode::None,
                ..WriteOptions::default()
            },
        )
    };
    let mut real = Document::scratch(score, score.max_id() + 1000);
    real.apply(&tx).map_err(|e| unusable(e.message))?;
    if shown(real.score()) != shown(&so_far) {
        return Err(unusable(
            "the change does not make the music that was checked".into(),
        ));
    }
    Ok(Outcome {
        text: format!(
            "{} {shown_name} in bars {} to {}:\n{report}",
            match (&new, replace) {
                (Some(_), _) => "Added",
                (None, true) => "Rewrote",
                (None, false) => "Wrote",
            },
            score.measure_number(range.start),
            score.measure_number(range.end - 1)
        ),
        transaction: Some(tx),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::Compose;
    use crate::feature::Feature;
    use crate::log::Log;
    use crate::mock::Scripted;
    use crate::pipeline::Session;
    use serde_json::{Value, json};

    const DUO: &str = r#"ptf 1
part vln "Violin"
part vc "Cello" instrument "cello" clefs bass
global 1-4: | time 4/4 key C major | | | |
vln 1-4: | E5:1 | F5:1 | D5:1 | E5:1 |
vc 1-4: | C3:1 | F2:1 | G2:1 | C3:1 |
"#;

    fn written(music: &str) -> String {
        json!({"description": "A line.", "music": music}).to_string()
    }

    fn run(
        bars: Option<Range<usize>>,
        args: Value,
        replies: &[&str],
    ) -> (Result<Outcome, AiError>, Vec<Request>, Score) {
        let doc = ptf::load(DUO).unwrap();
        let p = Scripted::texts(replies);
        let log = Log::off();
        let session = Session::new(&p, &log, "compose", None);
        let cx = Context {
            score: doc.score(),
            bars,
            args,
            session: &session,
        };
        (Compose.run(&cx), p.requests(), doc.score().clone())
    }

    fn after(score: &Score, tx: &Transaction) -> String {
        let mut d = Document::scratch(score, 9000);
        d.apply(tx).unwrap();
        ptf::write(d.score(), &Default::default())
    }

    #[test]
    fn long_stretches_are_written_some_bars_at_a_time() {
        assert_eq!(pieces(&(0..40)), [0..20, 20..40]);
        assert_eq!(pieces(&(0..33)), [0..20, 20..33]);
        assert_eq!(pieces(&(2..10)), vec![(2..10)]);
        assert_eq!(pieces(&(0..6)), vec![(0..6)]);
        assert_eq!(pieces(&(0..64)), [0..32, 32..64]);
    }

    #[test]
    fn a_new_part_goes_where_its_instrument_does() {
        let viola = written("viola 1-4: | G4:1 | A4:1 | B4:1 | C5:1 |");
        let (out, requests, score) = run(
            None,
            json!({"prompt": "an inner line", "part": "Viola"}),
            &[&viola, &viola],
        );
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("`viola 1-4: | ... |`"), "{sent}");
        assert!(sent.contains("an inner line"), "{sent}");
        assert!(sent.contains("Write bars 1 to 4 of Viola."), "{sent}");
        let text = after(&score, out.transaction.as_ref().unwrap());
        let parts: Vec<&str> = text.lines().filter(|l| l.starts_with("part ")).collect();
        assert_eq!(parts.len(), 3, "{text}");
        assert!(
            parts[1].contains("\"Viola\" instrument \"viola\" clefs alto"),
            "{text}"
        );
        assert!(text.contains("| G4:1 | A4:1 | B4:1 | C5:1 |"), "{text}");
        assert!(
            text.contains("vln 1-4:") || text.contains("violin 1-4:"),
            "{text}"
        );
        assert!(
            out.text.starts_with("Added Viola in bars 1 to 4:"),
            "{}",
            out.text
        );

        // Another violin, named for its instrument, goes after the first.
        let second = written("violin_2 1-4: | C5:1 | C5:1 | B4:1 | C5:1 |");
        let (out, requests, score) = run(
            None,
            json!({"prompt": "a second line", "part": "Violin 2", "instrument": "violin"}),
            &[&second, &second],
        );
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(sent.contains("`violin_2 1-4: | ... |`"), "{sent}");
        let text = after(&score, out.unwrap().transaction.as_ref().unwrap());
        let parts: Vec<&str> = text.lines().filter(|l| l.starts_with("part ")).collect();
        assert!(parts[1].contains("\"Violin 2\""), "{text}");

        // A double bass goes at the bottom.
        let bass = written("double_bass 1-4: | C3:1 | F2:1 | G2:1 | C2:1 |");
        let (out, _, score) = run(
            None,
            json!({"prompt": "double the cello", "part": "Double Bass"}),
            &[&bass, &bass],
        );
        let text = after(&score, out.unwrap().transaction.as_ref().unwrap());
        let parts: Vec<&str> = text.lines().filter(|l| l.starts_with("part ")).collect();
        assert!(parts[2].contains("\"Double Bass\""), "{text}");
    }

    #[test]
    fn a_part_is_rewritten_in_chosen_bars_when_asked() {
        // Bars with notes: refused before anything is spent, unless replace.
        let (out, requests, _) = run(Some(1..3), json!({"prompt": "x", "part": "cello"}), &[]);
        assert!(out.unwrap_err().to_string().contains("replace=true"));
        assert!(requests.is_empty());
        let bass = written("cello 2-3: | F2:2 A2:2 | G2:2 B2:2 |");
        let (out, _, score) = run(
            Some(1..3),
            json!({"prompt": "walk", "part": "Cello", "replace": true}),
            &[&bass, &bass],
        );
        let out = out.unwrap();
        let text = after(&score, out.transaction.as_ref().unwrap());
        assert!(
            text.contains("| C3:1 | F2:2 A2:2 | G2:2 B2:2 | C3:1 |"),
            "{text}"
        );
        assert!(
            out.text.starts_with("Rewrote Cello in bars 2 to 3:"),
            "{}",
            out.text
        );
        // Only the cello's bars changed.
        assert!(text.contains("| E5:1 | F5:1 | D5:1 | E5:1 |"), "{text}");
    }

    #[test]
    fn chosen_bars_are_written_in_the_parts() {
        // Bars with notes: refused before anything is spent, unless replace.
        let (out, requests, _) = run(Some(1..3), json!({"prompt": "x"}), &[]);
        let e = out.unwrap_err().to_string();
        assert!(e.contains("Violin, Cello have notes"), "{e}");
        assert!(requests.is_empty());

        let both =
            written("violin 2-3: | F5:2 A5:2 | G5:2 F5:2 |\ncello 2-3: | F2:2 A2:2 | G2:1 |");
        let (out, requests, score) = run(
            Some(1..3),
            json!({"prompt": "more movement", "replace": true}),
            &[&both, &both],
        );
        let out = out.unwrap();
        let sent = serde_json::to_string(&requests[0]).unwrap();
        assert!(
            sent.contains("`violin 2-3: | ... |`, `cello 2-3: | ... |`"),
            "{sent}"
        );
        assert!(
            sent.contains("some bars of the parts named below"),
            "{sent}"
        );
        let text = after(&score, out.transaction.as_ref().unwrap());
        assert!(
            text.contains("| E5:1 | F5:2 A5:2 | G5:2 F5:2 | E5:1 |"),
            "{text}"
        );
        assert!(
            text.contains("| C3:1 | F2:2 A2:2 | G2:1 | C3:1 |"),
            "{text}"
        );
        assert!(
            out.text
                .starts_with("Rewrote Violin, Cello in bars 2 to 3:"),
            "{}",
            out.text
        );

        // Only the parts named; a line for another goes back.
        let other = written("cello 2-3: | F2:2 A2:2 | G2:1 |");
        let violin = written("violin 2-3: | F5:2 A5:2 | G5:2 F5:2 |");
        let (out, requests, score) = run(
            Some(1..3),
            json!({"prompt": "x", "parts": "violin", "replace": true}),
            &[&other, &violin, &violin],
        );
        let out = out.unwrap();
        let back = serde_json::to_string(&requests[1].messages).unwrap();
        assert!(back.contains("music line 1"), "{back}");
        let text = after(&score, out.transaction.as_ref().unwrap());
        assert!(text.contains("| C3:1 | F2:1 | G2:1 | C3:1 |"), "{text}");
    }

    #[test]
    fn voice_leading_against_the_others_goes_back_once() {
        // Parallel fifths with the cello.
        let fifths = written("viola 1-4: | G3:1 | C4:1 | D4:1 | G3:1 |");
        let (out, requests, _) = run(
            None,
            json!({"prompt": "x", "part": "Viola"}),
            &[&fifths, &fifths],
        );
        let out = out.unwrap();
        assert_eq!(requests.len(), 2);
        let back = serde_json::to_string(&requests[1].messages).unwrap();
        assert!(
            back.contains("the voice-leading checks found, against the other parts"),
            "{back}"
        );
        assert!(back.contains("fifths"), "{back}");
        assert!(
            out.text.contains("The voice-leading checks found:"),
            "{}",
            out.text
        );
    }

    #[test]
    fn mistakes_are_refused_before_anything_is_spent() {
        for (args, says) in [
            (json!({"part": "Viola"}), "say what to write"),
            (json!({"prompt": "x"}), "say which part"),
            (
                json!({"prompt": "x", "part": "Kazoo"}),
                "say its instrument",
            ),
            (
                json!({"prompt": "x", "part": "Alto", "instrument": "kazoo"}),
                "not an instrument",
            ),
            (
                json!({"prompt": "x", "part": "Cello", "instrument": "cello"}),
                "for a new part",
            ),
            (
                json!({"prompt": "x", "part": "Viola", "before": "Oboe"}),
                "no part is named \"Oboe\"",
            ),
            (
                json!({"prompt": "x", "part": "Viola", "parts": "Cello"}),
                "not both",
            ),
            (json!({"prompt": "x", "parts": "Cello"}), "or choose bars"),
            (
                json!({"prompt": "x", "part": "Viola", "stage": "plan"}),
                "stage is for",
            ),
        ] {
            let (out, requests, _) = run(None, args, &[]);
            let e = out.unwrap_err().to_string();
            assert!(e.contains(says), "{says}: {e}");
            assert!(requests.is_empty());
        }
    }
}
