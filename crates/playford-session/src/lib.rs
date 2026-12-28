//! A score being worked on, and what Playford says about it: the text the command
//! line prints and the browser demo shows, built once so they match word for word.
//!
//! Nothing here reads or writes files, the network or the terminal, so it also
//! compiles to WebAssembly (`playford-wasm`). Text is returned, never printed.

use playford_core::{PartId, Score};
use playford_io::ptf::PtfError;

mod commands;
pub mod entry;
pub mod look;
pub mod report;
mod session;
pub mod voice;

pub use commands::{COMMAND_HELP, parse_transaction};
pub use session::Session;

/// What went wrong, already written for people.
#[derive(Debug)]
pub struct Failure(pub String);

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Failure(e.to_string())
    }
}

/// PTF errors, one a line, each with `name` as its place (see [`report::ptf_error`]).
pub fn ptf_errors(name: &str, errs: &[PtfError]) -> Failure {
    Failure(
        errs.iter()
            .map(|e| report::ptf_error(name, e))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// What `playford check` says about a score that loaded.
pub fn check_text(name: &str, score: &Score) -> String {
    format!(
        "{}: ok: {} part(s), {} staff(s), {} bar(s), {} event(s)",
        report::safe(name),
        score.part_count(),
        score.staves().count(),
        score.measure_count(),
        score.event_count()
    )
}

/// The score as MusicXML; `name` is for the message if it cannot be written.
pub fn musicxml(score: &Score, name: &str) -> Result<String, Failure> {
    playford_io::musicxml::export(score).map_err(|e| Failure(format!("{name}: cannot export: {e}")))
}

/// The score as a standard MIDI file.
pub fn midi(score: &Score) -> Vec<u8> {
    playford_io::midi::export(score)
}

/// Bars as written on the command line, "5" or "5-12", as a range of bar indices.
pub fn bar_range(score: &Score, spec: &str) -> Result<std::ops::Range<usize>, Failure> {
    let bad = || {
        Failure(format!(
            "--bars {spec:?}: write a bar number or a range such as 5-12"
        ))
    };
    let (a, b) = match spec.split_once('-') {
        Some((a, b)) => (
            a.trim().parse().map_err(|_| bad())?,
            b.trim().parse().map_err(|_| bad())?,
        ),
        None => {
            let n: i64 = spec.trim().parse().map_err(|_| bad())?;
            (n, n)
        }
    };
    let index = |n: i64| {
        score
            .measure_index_for_number(n)
            .ok_or_else(|| Failure(format!("bar {n} does not exist")))
    };
    let (a, b) = (index(a)?, index(b)?);
    if b < a {
        return Err(bad());
    }
    Ok(a..b + 1)
}

/// Parts by name, ignoring case; `None` when no names are given.
pub fn part_ids(score: &Score, names: &[String]) -> Result<Option<Vec<PartId>>, Failure> {
    if names.is_empty() {
        return Ok(None);
    }
    names
        .iter()
        .map(|n| {
            score
                .parts()
                .find(|p| p.name.eq_ignore_ascii_case(n.trim()))
                .map(|p| p.id)
                .ok_or_else(|| Failure(format!("no part is named {n:?}")))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// The README's examples, compiled and run as doctests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
