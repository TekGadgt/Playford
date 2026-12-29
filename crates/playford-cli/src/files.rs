//! Reading and writing score files and command input.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use playford_core::Document;
use playford_io::ptf;

/// The largest MusicXML file read (the importer's own limit).
pub const MAX_IMPORT: usize = 64 << 20;

pub use playford_session::Failure;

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
    ptf::load(&text).map_err(|errs| playford_session::ptf_errors(path, &errs))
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
    /// A picture of the score, drawn by Playford's own engraving.
    Svg,
    /// The score engraved on pages, ready to print.
    Pdf,
}

impl Format {
    /// The format an output file's extension asks for, if any.
    pub fn of_path(path: &str) -> Option<Format> {
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "mid" | "midi" => Some(Format::Midi),
            "musicxml" | "xml" => Some(Format::Musicxml),
            "svg" => Some(Format::Svg),
            "pdf" => Some(Format::Pdf),
            _ => None,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Format::Musicxml => "musicxml",
            Format::Midi => "mid",
            Format::Svg => "svg",
            Format::Pdf => "pdf",
        }
    }
}

/// Exports the score as MusicXML, MIDI, SVG or PDF: as `format` says, else as the output's
/// extension says, else MusicXML. Returns where it was written.
pub fn export(
    doc: &Document,
    path: &str,
    out: Option<&str>,
    format: Option<Format>,
    paper: Option<Paper>,
    part: Option<&str>,
) -> Result<String, Failure> {
    let format = format
        .or_else(|| out.and_then(Format::of_path))
        .unwrap_or(Format::Musicxml);
    let bytes = render(doc, path, format, paper, part)?;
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

/// The score as a file of this format; `path` is for messages. Engraving is on
/// `paper`, or the score's own paper when that is none.
pub fn render(
    doc: &Document,
    path: &str,
    format: Format,
    paper: Option<Paper>,
    part: Option<&str>,
) -> Result<Vec<u8>, Failure> {
    let part = part.map(|name| part_named(doc, name)).transpose()?;
    if part.is_some() && !matches!(format, Format::Svg | Format::Pdf) {
        return Err(Failure(
            "a part on its own is engraved: export it as .pdf or .svg".into(),
        ));
    }
    let view = playford_render::View {
        page: match paper {
            Some(p) => p.size(),
            None => Some(playford_render::PageSize::of(doc.score().metadata().paper)),
        },
        part,
    };
    Ok(match format {
        Format::Musicxml => playford_session::musicxml(doc.score(), path)?.into_bytes(),
        Format::Midi => playford_session::midi(doc.score()),
        Format::Svg => {
            let font = playford_render::Font::bravura();
            let display = playford_render::layout_view(doc.score(), &font, &view);
            playford_render::svg(&display, &font, playford_render::DEFAULT_SCALE).into_bytes()
        }
        Format::Pdf => {
            let font = playford_render::Font::bravura();
            // A strip is printed as one long page.
            let display = playford_render::layout_view(doc.score(), &font, &view);
            let mut title = title(doc, path);
            if let Some(p) = part.and_then(|p| doc.score().part(p)) {
                title = format!("{title} ({})", p.name);
            }
            let text = text_fonts(&display);
            playford_render::pdf(&display, &font, &title, &text)
        }
    })
}

/// Fonts for the display's text that the PDF's own font cannot show: from the
/// computer, or downloaded from Playford's font mirror and kept, saying so on
/// stderr. What no font has is said too; it is left out of the PDF.
fn text_fonts(display: &playford_render::Display) -> Vec<playford_render::TextFont> {
    let chars = playford_fonts::needed(display);
    if chars.is_empty() {
        return Vec::new();
    }
    let found = playford_fonts::get(&chars, &playford_fonts::Options::default(), |s| {
        eprintln!("playford: {s}")
    });
    if !found.missing.is_empty() {
        // By code, as a terminal has no font for them either.
        let mut shown: Vec<String> = found
            .missing
            .iter()
            .take(8)
            .map(|c| format!("U+{:04X}", *c as u32))
            .collect();
        if found.missing.len() > 8 {
            shown.push("…".into());
        }
        eprintln!(
            "playford: no font has {} of the text's characters ({}); they are printed as ?",
            found.missing.len(),
            shown.join(" "),
        );
    }
    found.fonts
}

/// The part with this name (case aside).
fn part_named(doc: &Document, name: &str) -> Result<playford_core::PartId, Failure> {
    let score = doc.score();
    score
        .parts()
        .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
        .map(|p| p.id)
        .ok_or_else(|| {
            let names: Vec<String> = score
                .parts()
                .map(|p| crate::report::safe(&p.name))
                .collect();
            Failure(format!(
                "no part is named {}; the parts are {}",
                crate::report::safe(name.trim()),
                names.join(", ")
            ))
        })
}

/// The score's title, or its file's name.
fn title(doc: &Document, path: &str) -> String {
    doc.score()
        .metadata()
        .title
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            Path::new(path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
}

/// The paper engraved music is laid out on, instead of the score's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Paper {
    /// US Letter, 8.5 by 11 inches.
    Letter,
    /// ISO A4.
    A4,
    /// No pages: one long line of music.
    Strip,
}

impl Paper {
    pub fn size(self) -> Option<playford_render::PageSize> {
        match self {
            Paper::Letter => Some(playford_render::PageSize::letter()),
            Paper::A4 => Some(playford_render::PageSize::a4()),
            Paper::Strip => None,
        }
    }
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

/// A name for a temporary file beside `name` that no one can predict.
fn temp_name(name: &str, attempt: u32) -> String {
    use std::hash::{BuildHasher, Hasher};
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
    format!(".{name}.{:016x}.tmp", h.finish())
}

/// Writes bytes atomically to `rel`, a path inside the folder `root` is open on.
/// Every step goes through that handle, so nothing done to the paths meanwhile (a
/// folder swapped for a link) can send the write outside it: cap-std refuses any
/// lookup that would leave the folder.
pub fn write_within(root: &cap_std::fs::Dir, rel: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let shown = rel.display();
    let name = rel
        .file_name()
        .ok_or_else(|| Failure(format!("{shown}: not a file path")))?;
    let fail = |e: io::Error| Failure(format!("{shown}: {e}"));
    let dir = match rel.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => root.open_dir(parent).map_err(fail)?,
        None => root.try_clone().map_err(fail)?,
    };
    let existing = dir.metadata(name).ok();
    let mut created = None;
    for attempt in 0..16u32 {
        let tmp = temp_name(&name.to_string_lossy(), attempt);
        let mut options = cap_std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if existing.is_some() {
            cap_std::fs::OpenOptionsExt::mode(&mut options, 0o600);
        }
        match dir.open_with(&tmp, &options) {
            Ok(f) => {
                created = Some((tmp, f));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(fail(e)),
        }
    }
    let (tmp, mut file) = created.ok_or_else(|| {
        Failure(format!(
            "{shown}: could not create a temporary file to save through"
        ))
    })?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| match &existing {
            Some(m) => file.set_permissions(m.permissions()),
            None => Ok(()),
        });
    drop(file);
    if let Err(e) = written.and_then(|()| dir.rename(&tmp, &dir, name)) {
        let _ = dir.remove_file(&tmp);
        return Err(fail(e));
    }
    Ok(())
}

/// A new file next to `target` with a name no one can predict, created exclusively.
fn create_temp(
    target: &Path,
    name: &str,
    private: bool,
) -> Result<(std::path::PathBuf, fs::File), Failure> {
    for attempt in 0..16u32 {
        let tmp = target.with_file_name(temp_name(name, attempt));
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

/// Where MCP sessions back files up: `playford/backups` in the user's local data
/// folder, or `PLAYFORD_BACKUP_DIR`; `PLAYFORD_BACKUP_DIR=off` keeps none.
pub fn backup_dir() -> Option<std::path::PathBuf> {
    match std::env::var("PLAYFORD_BACKUP_DIR") {
        Ok(v) if v == "off" => None,
        Ok(v) if !v.is_empty() => Some(v.into()),
        _ => dirs::data_local_dir().map(|d| d.join("playford").join("backups")),
    }
}

/// Copies `file` into a folder for today under `dir`, named for the time and `rel`
/// (its path as the user sees it), readable only by the user, and clears out days
/// more than 30 old. Returns where it went.
pub fn back_up(dir: &Path, file: &Path, rel: &Path) -> Result<std::path::PathBuf, Failure> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let (date, time) = playford_ai::log::utc(now.as_secs());
    let fail = |e: io::Error| Failure(format!("{}: {e}", dir.display()));
    prune_backups(dir, 30);
    let day = dir.join(&date);
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(&day).map_err(fail)?;
    let flat: String = rel
        .to_string_lossy()
        .chars()
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    let bytes = read_limited(file, ptf::MAX_DOCUMENT_BYTES).map_err(fail)?;
    for n in 0..100u32 {
        let name = match n {
            0 => format!("{}-{flat}", time.replace(':', "")),
            n => format!("{}-{n}-{flat}", time.replace(':', "")),
        };
        let to = day.join(name);
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        match o.open(&to) {
            Ok(mut f) => {
                f.write_all(&bytes).map_err(fail)?;
                return Ok(to);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(fail(e)),
        }
    }
    Err(Failure(format!(
        "{}: too many backups this second",
        day.display()
    )))
}

/// Removes the day folders (`YYYY-MM-DD`) under a backup folder more than `days` old,
/// and nothing else.
fn prune_backups(dir: &Path, days: u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (oldest, _) = playford_ai::log::utc(now.saturating_sub(days * 86_400));
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(date) = name.to_str() else { continue };
        let is_date = date.len() == 10
            && date.chars().enumerate().all(|(i, c)| {
                if i == 4 || i == 7 {
                    c == '-'
                } else {
                    c.is_ascii_digit()
                }
            });
        if is_date && date < oldest.as_str() && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// A transaction from JSON: a transaction object, one command, or a list of commands.
pub use playford_session::parse_transaction;

#[cfg(test)]
mod within {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_out_is_not_written_through() {
        let base = std::env::temp_dir().join(format!("playford-within-{}", std::process::id()));
        let (root, outside) = (base.join("root"), base.join("outside"));
        fs::create_dir_all(root.join("scores")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let dir = cap_std::fs::Dir::open_ambient_dir(&root, cap_std::ambient_authority()).unwrap();
        assert!(write_within(&dir, Path::new("scores/a.ptf"), b"one").is_ok());
        assert_eq!(fs::read(root.join("scores/a.ptf")).unwrap(), b"one");
        // Replaced, after a path check would have passed, by a link out of the root.
        fs::remove_dir_all(root.join("scores")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("scores")).unwrap();
        assert!(write_within(&dir, Path::new("scores/a.ptf"), b"two").is_err());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        // A link to a file outside is refused too.
        std::os::unix::fs::symlink(outside.join("b.ptf"), root.join("b.ptf")).unwrap();
        fs::write(outside.join("b.ptf"), b"theirs").unwrap();
        let _ = write_within(&dir, Path::new("b.ptf"), b"mine");
        assert_eq!(fs::read(outside.join("b.ptf")).unwrap(), b"theirs");
        fs::remove_dir_all(&base).unwrap();
    }
}
