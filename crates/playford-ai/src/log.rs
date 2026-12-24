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
    let mut o = OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    let mut line = serde_json::to_string(entry).map_err(std::io::Error::other)?;
    line.push('\n');
    f.write_all(line.as_bytes())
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
    fn dates_are_utc() {
        assert_eq!(utc(0), ("1970-01-01".into(), "00:00:00".into()));
        assert_eq!(utc(1_798_117_509).0, "2026-12-24");
        assert_eq!(utc(951_782_400).0, "2000-02-29");
    }
}
