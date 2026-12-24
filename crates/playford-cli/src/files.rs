//! Reading and writing score files and command input.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use playford_core::{Command, Document, Transaction};
use playford_io::ptf;

use crate::report;

/// The largest MusicXML file read (the importer's own limit).
pub const MAX_IMPORT: usize = 64 << 20;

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
    let bytes = read_limited(Path::new(path), playford_io::ptf::MAX_DOCUMENT_BYTES)
        .map_err(|e| Failure(format!("{path}: {e}")))?;
    String::from_utf8(bytes).map_err(|_| Failure(format!("{path}: not UTF-8 text")))
}

/// Reads a regular file of at most `limit` bytes. Anything else (a folder, a pipe,
/// a device, a larger file) is refused before it is read.
pub fn read_limited(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let f = fs::File::open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    if meta.len() > limit as u64 {
        return Err(io::Error::other(format!(
            "{} bytes; the limit is {limit}",
            meta.len()
        )));
    }
    let mut out = Vec::new();
    f.take(limit as u64 + 1).read_to_end(&mut out)?;
    if out.len() > limit {
        return Err(io::Error::other(format!(
            "larger than the limit of {limit} bytes"
        )));
    }
    Ok(out)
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

/// Saves the whole document as PTF with every ID. Writes a new temporary file next to
/// the target and renames it over the target, so a failed write never leaves a
/// half-written score. The temporary file has an unpredictable name and is created
/// exclusively (never following a symlink), and it takes the target's permissions.
pub fn save(doc: &Document, path: &str) -> Result<(), Failure> {
    write_text(path, &ptf::save(doc))
}

/// The score as MusicXML, written to `out` (or, by default, next to `path` with a
/// `.musicxml` extension). Returns where it went. Refuses to write over the score.
/// What `playford export` writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Musicxml,
    Midi,
}

impl Format {
    /// The format an output file's extension asks for, if any.
    pub fn of_path(path: &str) -> Option<Format> {
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "mid" | "midi" => Some(Format::Midi),
            "musicxml" | "xml" => Some(Format::Musicxml),
            _ => None,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Format::Musicxml => "musicxml",
            Format::Midi => "mid",
        }
    }
}

/// Exports the score as MusicXML or MIDI: as `format` says, else as the output's
/// extension says, else MusicXML. Returns where it was written.
pub fn export(
    doc: &Document,
    path: &str,
    out: Option<&str>,
    format: Option<Format>,
) -> Result<String, Failure> {
    let format = format
        .or_else(|| out.and_then(Format::of_path))
        .unwrap_or(Format::Musicxml);
    let bytes = match format {
        Format::Musicxml => playford_io::musicxml::export(doc.score())
            .map_err(|e| Failure(format!("{path}: cannot export: {e}")))?
            .into_bytes(),
        Format::Midi => playford_io::midi::export(doc.score()),
    };
    let out = match out {
        Some(o) => o.to_string(),
        None => Path::new(path)
            .with_extension(format.extension())
            .to_string_lossy()
            .into_owned(),
    };
    let same = |a: &str, b: &str| {
        a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
    };
    if out != "-" && same(&out, path) {
        return Err(Failure(format!(
            "{out}: that is the score itself; choose another file with -o"
        )));
    }
    write_bytes(&out, &bytes)?;
    Ok(out)
}

/// Writes text to a file atomically (or to standard output for `-`).
pub fn write_text(path: &str, text: &str) -> Result<(), Failure> {
    write_bytes(path, text.as_bytes())
}

/// Writes bytes to a file atomically (or to standard output for `-`).
pub fn write_bytes(path: &str, bytes: &[u8]) -> Result<(), Failure> {
    if path == "-" {
        io::stdout().write_all(bytes)?;
        return Ok(());
    }
    let target = Path::new(path);
    let name = target
        .file_name()
        .ok_or_else(|| Failure(format!("{path}: not a file path")))?;
    let existing = fs::metadata(target).ok();
    let (tmp, mut file) = create_temp(target, &name.to_string_lossy(), existing.is_some())?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| match &existing {
            // Through the open handle, so nothing can swap the path in between.
            Some(m) => file.set_permissions(m.permissions()),
            None => Ok(()),
        });
    drop(file);
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, target)) {
        let _ = fs::remove_file(&tmp);
        return Err(Failure(format!("{path}: {e}")));
    }
    Ok(())
}

/// A new file next to `target` with a name no one can predict, created exclusively.
fn create_temp(
    target: &Path,
    name: &str,
    private: bool,
) -> Result<(std::path::PathBuf, fs::File), Failure> {
    use std::hash::{BuildHasher, Hasher};
    for attempt in 0..16u32 {
        // RandomState is seeded randomly per process; mixing in the time and attempt
        // makes each name different and unguessable.
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.write_u32(attempt);
        h.write_u32(std::process::id());
        let tmp = target.with_file_name(format!(".{name}.{:016x}.tmp", h.finish()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        // Replacing a file: private while it is written, then given that file's
        // permissions before the rename. A new file gets the ordinary default mode.
        #[cfg(unix)]
        if private {
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        match options.open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Failure(format!("{}: {e}", tmp.display()))),
        }
    }
    Err(Failure(format!(
        "{}: could not create a temporary file to save through",
        target.display()
    )))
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
