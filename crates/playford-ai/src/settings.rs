//! Playford's settings: environment variables, then a per-user settings file.
//!
//! The file holds `NAME=VALUE` lines (as in a `.env` file) for the variables Playford
//! reads: its own `PLAYFORD_*` settings, `ANTHROPIC_API_KEY` and `OPENAI_API_KEY`. A
//! variable set in the environment wins over the file.
//!
//! It lives in the user's configuration folder (`~/Library/Application Support/playford/env`
//! on macOS, `~/.config/playford/env` on Linux), or at `PLAYFORD_ENV_FILE`
//! (`PLAYFORD_ENV_FILE=off` to read none). It is never read from the current folder: a
//! folder of scores someone sent should not be able to change where keys or logs go.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The variable that names the settings file.
pub const FILE_VAR: &str = "PLAYFORD_ENV_FILE";

/// The variables the file may set besides `PLAYFORD_*`.
const OTHERS: &[&str] = &["ANTHROPIC_API_KEY", "OPENAI_API_KEY"];

/// What was read from the settings file.
#[derive(Debug, Default)]
pub struct File {
    pub path: Option<PathBuf>,
    /// Whether the file exists and was read.
    pub found: bool,
    pub vars: HashMap<String, String>,
    /// Problems with the file, to show the user.
    pub warnings: Vec<String>,
}

/// The settings file's path, if one is to be read.
pub fn path() -> Option<PathBuf> {
    match std::env::var_os(FILE_VAR) {
        Some(p) if p == "off" || p.is_empty() => None,
        Some(p) => Some(PathBuf::from(p)),
        None => dirs::config_dir().map(|d| d.join("playford").join("env")),
    }
}

/// The settings file, read once.
pub fn file() -> &'static File {
    static FILE: OnceLock<File> = OnceLock::new();
    FILE.get_or_init(|| load(path()))
}

/// A setting: the environment variable, or else the file's. Empty values count as unset.
pub fn var(name: &str) -> Option<String> {
    lookup(name).map(|(v, _)| v)
}

/// A setting and whether it came from the file.
pub fn lookup(name: &str) -> Option<(String, bool)> {
    if let Ok(v) = std::env::var(name)
        && !v.trim().is_empty()
    {
        return Some((v, false));
    }
    file()
        .vars
        .get(name)
        .filter(|v| !v.trim().is_empty())
        .map(|v| (v.clone(), true))
}

fn allowed(name: &str) -> bool {
    (name.starts_with("PLAYFORD_") && name != FILE_VAR) || OTHERS.contains(&name)
}

/// Reads a settings file. A missing file is not a problem.
pub fn load(path: Option<PathBuf>) -> File {
    let mut file = File {
        path: path.clone(),
        ..File::default()
    };
    let Some(path) = path else { return file };
    let Ok(meta) = std::fs::metadata(&path) else {
        return file;
    };
    if !meta.is_file() || meta.len() > 64 * 1024 {
        file.warnings.push(format!(
            "{} is not a small file, so it was not read",
            path.display()
        ));
        return file;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            file.warnings.push(format!(
                "{} can be read by other users; run `chmod 600` on it",
                path.display()
            ));
        }
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            file.warnings
                .push(format!("{} could not be read: {e}", path.display()));
            return file;
        }
    };
    file.found = true;
    let (vars, problems) = parse(&text);
    for (name, value) in vars {
        if allowed(&name) {
            file.vars.insert(name, value);
        } else {
            file.warnings.push(format!(
                "{}: {name} is not a Playford setting, so it was ignored",
                path.display()
            ));
        }
    }
    for p in problems {
        file.warnings.push(format!("{}: {p}", path.display()));
    }
    file
}

/// Parses `NAME=VALUE` lines. Blank lines and `#` comments are skipped, `export ` is
/// allowed before a name, and a value may be in single or double quotes. Values are
/// taken as written (no `$` expansion). Returns the pairs and the lines that were not
/// understood (by number, never by content, since they may hold a key).
pub fn parse(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut vars = Vec::new();
    let mut problems = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else {
            problems.push(format!("line {} is not NAME=VALUE", i + 1));
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            problems.push(format!("line {} has no usable name", i + 1));
            continue;
        }
        let value = value.trim();
        let value = ['"', '\'']
            .iter()
            .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
            .unwrap_or(value);
        vars.push((name.to_string(), value.to_string()));
    }
    (vars, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_parsed_like_a_dotenv_file() {
        let (vars, problems) = parse(
            "# keys\nANTHROPIC_API_KEY=sk-ant-1\nexport OPENAI_API_KEY=\"sk 2\"\n\nPLAYFORD_MODEL='m'\nnonsense\n=x\n",
        );
        assert_eq!(
            vars,
            [
                ("ANTHROPIC_API_KEY".into(), "sk-ant-1".into()),
                ("OPENAI_API_KEY".into(), "sk 2".into()),
                ("PLAYFORD_MODEL".into(), "m".into()),
            ]
        );
        assert_eq!(
            problems,
            ["line 6 is not NAME=VALUE", "line 7 has no usable name"]
        );
    }

    #[test]
    fn only_playford_settings_are_kept() {
        let dir = std::env::temp_dir().join(format!("playford-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("env");
        std::fs::write(&p, "PLAYFORD_MODEL=m\nPATH=/evil\nPLAYFORD_ENV_FILE=/x\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let f = load(Some(p.clone()));
        assert!(f.found);
        assert_eq!(f.vars.len(), 1);
        assert_eq!(f.vars["PLAYFORD_MODEL"], "m");
        assert!(f.warnings.iter().any(|w| w.contains("PATH is not")));
        assert!(
            f.warnings
                .iter()
                .any(|w| w.contains("PLAYFORD_ENV_FILE is not"))
        );
        #[cfg(unix)]
        assert!(f.warnings.iter().any(|w| w.contains("chmod 600")));
        assert!(!load(Some(dir.join("missing"))).found);
        std::fs::remove_dir_all(dir).ok();
    }
}
