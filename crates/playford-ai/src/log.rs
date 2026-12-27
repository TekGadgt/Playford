//! A local record of every AI call: one JSON line per request, in a file per day, so
//! a user can see exactly what was sent and what came back. Nothing leaves the
//! machine; keys are never in it (they travel in headers, which are not logged).
//!
//! The directory is `$PLAYFORD_LOG_DIR`, or `playford/logs` in the user's local data
//! directory. `PLAYFORD_LOG=off` turns logging off.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Log {
    dir: Option<PathBuf>,
}

impl Log {
    pub fn from_env() -> Log {
        if crate::settings::var("PLAYFORD_LOG").is_some_and(|v| v == "off" || v == "0") {
            return Log::off();
        }
        let dir = crate::settings::var("PLAYFORD_LOG_DIR")
            .map(PathBuf::from)
            .or_else(|| dirs::data_local_dir().map(|d| d.join("playford").join("logs")));
        Log { dir }
    }

    pub fn off() -> Log {
        Log { dir: None }
    }

    pub fn at(dir: impl Into<PathBuf>) -> Log {
        Log {
            dir: Some(dir.into()),
        }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Appends an entry, stamped with the time. A log that cannot be written warns
    /// on stderr; it never stops the work.
    pub fn write(&self, mut entry: Value) {
        let Some(dir) = &self.dir else { return };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let (date, time) = utc(now.as_secs());
        if let Value::Object(m) = &mut entry {
            m.insert("time".into(), Value::String(format!("{date}T{time}Z")));
        }
        let path = dir.join(format!("{date}.jsonl"));
        if let Err(e) = append(dir, &path, &entry) {
            eprintln!(
                "playford: could not write the AI log {}: {e}",
                path.display()
            );
        }
    }
}

fn append(dir: &Path, path: &Path, entry: &Value) -> std::io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)?;
    if !path.exists() {
        // The first entry of a day: a time to clear out old days.
        prune(dir, keep_days());
    }
    let mut line = serde_json::to_string(entry).map_err(std::io::Error::other)?;
    line.push('\n');
    open_private_append(path)?.write_all(line.as_bytes())
}

/// How many days of logs are kept: `PLAYFORD_LOG_DAYS`, or 30.
fn keep_days() -> u64 {
    crate::settings::var("PLAYFORD_LOG_DAYS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(30)
}

/// Removes the day files (`YYYY-MM-DD.jsonl`) in a log folder more than `days` old.
/// Nothing else in the folder is touched.
pub fn prune(dir: &Path, days: u64) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (oldest, _) = utc(now.saturating_sub(days * 86_400));
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(date) = name.to_str().and_then(|n| n.strip_suffix(".jsonl")) else {
            continue;
        };
        let is_date = date.len() == 10
            && date.chars().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == '-'
                } else {
                    c.is_ascii_digit()
                }
            });
        // Dates in this form sort as text.
        if is_date && date < oldest.as_str() {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Opens a file of Playford's own records (logs, cassettes) for appending, readable
/// only by the user. It refuses to write through a link, or to a file with other
/// names (a hard link), and makes a file it finds readable by others private.
pub fn open_private_append(path: &Path) -> std::io::Result<fs::File> {
    let refuse = |why: &str| std::io::Error::other(format!("{why}; not writing through it"));
    let mut o = OpenOptions::new();
    o.append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    // A new file is created exclusively, which never follows a link; an existing one
    // is looked at first and must be the very file then opened.
    let (f, before) = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => return Err(refuse("it is a link")),
        Ok(m) => (o.open(path)?, Some(m)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match o.clone().create_new(true).open(path) {
                Ok(f) => (f, None),
                // Made in between: look again rather than follow it blindly.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    return open_private_append_existing(path, &o, &refuse);
                }
                Err(e) => return Err(e),
            }
        }
        Err(e) => return Err(e),
    };
    check_opened(f, before.as_ref(), &refuse)
}

fn open_private_append_existing(
    path: &Path,
    o: &OpenOptions,
    refuse: &dyn Fn(&str) -> std::io::Error,
) -> std::io::Result<fs::File> {
    let m = fs::symlink_metadata(path)?;
    if m.file_type().is_symlink() {
        return Err(refuse("it is a link"));
    }
    check_opened(o.open(path)?, Some(&m), refuse)
}

/// The checks on a record file once open: a regular file, the one looked at, with no
/// other names, made private if others could read it.
fn check_opened(
    f: fs::File,
    before: Option<&fs::Metadata>,
    refuse: &dyn Fn(&str) -> std::io::Error,
) -> std::io::Result<fs::File> {
    let meta = f.metadata()?;
    if !meta.is_file() {
        return Err(refuse("it is not a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if let Some(b) = before
            && (b.ino() != meta.ino() || b.dev() != meta.dev())
        {
            return Err(refuse("it changed as it was opened"));
        }
        if meta.nlink() > 1 {
            return Err(refuse("it has other names (hard links)"));
        }
        if meta.mode() & 0o077 != 0 {
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    #[cfg(not(unix))]
    let _ = before;
    Ok(f)
}

/// A run's ID: unique enough to find its lines in a log.
pub fn run_id() -> String {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{:x}-{:x}", n, std::process::id())
}

/// Seconds since 1970 as a UTC date and time ("2026-12-24", "13:05:09").
pub fn utc(secs: u64) -> (String, String) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        format!("{y:04}-{m:02}-{d:02}"),
        format!("{:02}:{:02}:{:02}", rem / 3600, rem / 60 % 60, rem % 60),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_days_are_cleared_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("playford-prune-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let (today, _) = utc(now);
        let (old, _) = utc(now - 40 * 86_400);
        for name in [
            format!("{today}.jsonl"),
            format!("{old}.jsonl"),
            "notes.jsonl".into(),
        ] {
            fs::write(dir.join(name), "{}\n").unwrap();
        }
        prune(&dir, 30);
        assert!(dir.join(format!("{today}.jsonl")).exists());
        assert!(!dir.join(format!("{old}.jsonl")).exists());
        assert!(dir.join("notes.jsonl").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn records_are_private_and_never_written_through_links() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("playford-private-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let open = dir.join("open.jsonl");
        fs::write(&open, "").unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o644)).unwrap();
        open_private_append(&open).unwrap();
        let mode = fs::metadata(&open).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let target = dir.join("elsewhere");
        fs::write(&target, "").unwrap();
        std::os::unix::fs::symlink(&target, dir.join("link.jsonl")).unwrap();
        assert!(open_private_append(&dir.join("link.jsonl")).is_err());
        fs::hard_link(&target, dir.join("hard.jsonl")).unwrap();
        assert!(open_private_append(&dir.join("hard.jsonl")).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(utc(0), ("1970-01-01".into(), "00:00:00".into()));
        assert_eq!(utc(1_798_117_509).0, "2026-12-24");
        assert_eq!(utc(951_782_400).0, "2000-02-29");
    }
}
