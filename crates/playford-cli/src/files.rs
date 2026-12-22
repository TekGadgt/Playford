//! Reading and writing score files and command input.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use playford_core::{Command, Document, Transaction};
use playford_io::ptf;

use crate::report;

/// What went wrong, already formatted for the terminal.
pub struct Failure(pub String);

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Failure(e.to_string())
    }
}

/// Reads a file, or standard input for `-`.
pub fn read_text(path: &str) -> Result<String, Failure> {
    if path == "-" {
        let mut s = String::new();
        io::stdin().read_to_string(&mut s)?;
        return Ok(s);
    }
    fs::read_to_string(path).map_err(|e| Failure(format!("{path}: {e}")))
}

pub fn load(path: &str) -> Result<Document, Failure> {
    let text = read_text(path)?;
    ptf::load(&text).map_err(|errs| {
        Failure(
            errs.iter()
                .map(|e| report::ptf_error(path, e))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    })
}

/// Saves the whole document as PTF with every ID. Writes a temporary file next to the
/// target and renames it, so a failed write never leaves a half-written score.
pub fn save(doc: &Document, path: &str) -> Result<(), Failure> {
    let text = ptf::save(doc);
    if path == "-" {
        io::stdout().write_all(text.as_bytes())?;
        return Ok(());
    }
    let target = Path::new(path);
    let name = target
        .file_name()
        .ok_or_else(|| Failure(format!("{path}: not a file path")))?;
    let tmp = target.with_file_name(format!(".{}.playford-tmp", name.to_string_lossy()));
    fs::write(&tmp, text).map_err(|e| Failure(format!("{}: {e}", tmp.display())))?;
    fs::rename(&tmp, target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        Failure(format!("{path}: {e}"))
    })
}

/// A transaction from JSON: a transaction object, one command, or a list of commands.
pub fn parse_transaction(text: &str, source: &str) -> Result<Transaction, Failure> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| Failure(format!("{source}: not valid JSON: {e}")))?;
    let fail = |e: serde_json::Error| Failure(format!("{source}: {e}"));
    if value.get("commands").is_some() {
        return serde_json::from_value(value).map_err(fail);
    }
    if value.is_array() {
        let commands: Vec<Command> = serde_json::from_value(value).map_err(fail)?;
        return Ok(Transaction::new("", commands));
    }
    let command: Command = serde_json::from_value(value).map_err(fail)?;
    Ok(Transaction::single(command))
}
