//! Reading and writing scores, and the list of recent files.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use playford_core::Document;
use playford_io::ptf;
use playford_session::{Failure, report};

/// The largest file read: PTF's own limit, and the MusicXML importer's.
const MAX_PTF: usize = ptf::MAX_DOCUMENT_BYTES;
const MAX_MUSICXML: usize = 64 << 20;

/// How many recent files are remembered.
const RECENT: usize = 10;

/// What a file holds, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ptf,
    Musicxml,
    Midi,
    Svg,
    Pdf,
}

impl Kind {
    pub fn of(path: &Path) -> Option<Kind> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "ptf" => Kind::Ptf,
            "musicxml" | "xml" => Kind::Musicxml,
            "mid" | "midi" => Kind::Midi,
            "svg" => Kind::Svg,
            "pdf" => Kind::Pdf,
            _ => return None,
        })
    }
}

/// A score opened from a file: the document, whether it was imported (and so is
/// saved elsewhere, as PTF), and what to tell the user about it.
pub struct Opened {
    pub doc: Document,
    pub imported: bool,
    pub note: String,
}

/// Opens a PTF file, or imports a MusicXML one.
pub fn open(path: &Path) -> Result<Opened, Failure> {
    let name = path.display().to_string();
    match Kind::of(path) {
        Some(Kind::Musicxml) => {
            let bytes = read_limited(path, MAX_MUSICXML)?;
            let imported = playford_io::musicxml::import_bytes(&bytes).map_err(|e| {
                Failure(format!(
                    "{}: {}",
                    report::safe(&name),
                    report::safe(&e.to_string())
                ))
            })?;
            let losses = report::losses(&imported.losses, false);
            let mut note = format!("imported {}", report::safe(&name));
            if !losses.is_empty() {
                note = format!("{note}\n{losses}");
            }
            Ok(Opened {
                doc: imported.document,
                imported: true,
                note,
            })
        }
        Some(Kind::Ptf) | None => {
            let bytes = read_limited(path, MAX_PTF)?;
            let text = String::from_utf8(bytes)
                .map_err(|_| Failure(format!("{}: not UTF-8 text", report::safe(&name))))?;
            let doc =
                ptf::load(&text).map_err(|errs| playford_session::ptf_errors(&name, &errs))?;
            Ok(Opened {
                doc,
                imported: false,
                note: format!("opened {}", report::safe(&name)),
            })
        }
        Some(Kind::Midi | Kind::Svg | Kind::Pdf) => Err(Failure(format!(
            "{}: Playford writes MIDI, SVG and PDF but does not read them; open a .ptf or MusicXML file",
            report::safe(&name)
        ))),
    }
}

/// Saves the document as PTF, with every ID.
pub fn save(doc: &Document, path: &Path) -> Result<(), Failure> {
    write(path, ptf::save(doc).as_bytes())
}

/// Writes the score as MusicXML, MIDI, SVG or PDF, by the path's extension. SVG
/// follows the view (the full score or a part, on pages or as one long line); PDF
/// is always on pages, on `paper` when the view has none.
pub fn export(
    doc: &Document,
    path: &Path,
    view: playford_render::View,
    paper: playford_render::PageSize,
) -> Result<(), Failure> {
    let name = path.display().to_string();
    let bytes = match Kind::of(path) {
        Some(Kind::Musicxml) => playford_session::musicxml(doc.score(), &name)?.into_bytes(),
        Some(Kind::Midi) => playford_session::midi(doc.score()),
        Some(Kind::Svg) => {
            let font = playford_render::Font::bravura();
            let display = playford_render::layout_view(doc.score(), &font, &view);
            playford_render::svg(&display, &font, playford_render::DEFAULT_SCALE).into_bytes()
        }
        Some(Kind::Pdf) => {
            let font = playford_render::Font::bravura();
            let view = playford_render::View {
                page: Some(view.page.unwrap_or(paper)),
                ..view
            };
            let display = playford_render::layout_view(doc.score(), &font, &view);
            let mut title = doc
                .score()
                .metadata()
                .title
                .clone()
                .filter(|t| !t.is_empty())
                .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_default();
            if let Some(p) = view.part.and_then(|p| doc.score().part(p)) {
                title = format!("{title} ({})", p.name);
            }
            let text = playford_render::TextFont::for_display(&display);
            playford_render::pdf(&display, &font, &title, &text)
        }
        _ => {
            return Err(Failure(format!(
                "{}: export to a .musicxml, .mid, .svg or .pdf file",
                report::safe(&name)
            )));
        }
    };
    write(path, &bytes)
}

fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, Failure> {
    let fail = |e: std::io::Error| {
        Failure(format!(
            "{}: {e}",
            report::safe(&path.display().to_string())
        ))
    };
    let f = fs::File::open(path).map_err(fail)?;
    let meta = f.metadata().map_err(fail)?;
    if !meta.is_file() {
        return Err(fail(std::io::Error::other("not a regular file")));
    }
    let mut out = Vec::new();
    f.take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(fail)?;
    if out.len() > limit {
        return Err(fail(std::io::Error::other(format!(
            "larger than the limit of {limit} bytes"
        ))));
    }
    Ok(out)
}

/// Writes a new file beside the target and renames it over the target, so a failed
/// write never leaves half a score. The new file keeps the old one's permissions.
fn write(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let fail = |e: std::io::Error| {
        Failure(format!(
            "{}: {e}",
            report::safe(&path.display().to_string())
        ))
    };
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(fail)?;
    tmp.write_all(bytes).map_err(fail)?;
    tmp.as_file().sync_all().map_err(fail)?;
    if let Ok(meta) = fs::metadata(path) {
        tmp.as_file()
            .set_permissions(meta.permissions())
            .map_err(fail)?;
    }
    tmp.persist(path).map_err(|e| fail(e.error))?;
    Ok(())
}

/// Which panels are shown around the score, remembered between runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct View {
    /// The tools, on the left.
    pub tools: bool,
    /// The AI panel, on the right.
    pub ai: bool,
    /// The command line and its output, at the bottom.
    pub bottom: bool,
    /// The score on pages, rather than as one long line.
    pub pages: bool,
    /// The paper for pages and PDFs.
    pub paper: Paper,
}

/// The paper sizes the app offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paper {
    /// US Letter, the default.
    #[default]
    Letter,
    /// ISO A4.
    A4,
}

impl Paper {
    pub const ALL: [Paper; 2] = [Paper::Letter, Paper::A4];

    pub fn size(self) -> playford_render::PageSize {
        match self {
            Paper::Letter => playford_render::PageSize::letter(),
            Paper::A4 => playford_render::PageSize::a4(),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Paper::Letter => "Letter",
            Paper::A4 => "A4",
        }
    }
}

impl Default for View {
    fn default() -> Self {
        View {
            tools: true,
            ai: false,
            bottom: true,
            pages: false,
            paper: Paper::Letter,
        }
    }
}

fn view_file() -> Option<PathBuf> {
    // Tests never touch the user's choice.
    if cfg!(test) {
        return None;
    }
    Some(dirs::config_dir()?.join("playford").join("view.json"))
}

/// The panels shown when the app last ran.
pub fn view() -> View {
    view_file()
        .and_then(|f| fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Remembers which panels are shown.
pub fn remember_view(v: &View) {
    let Some(file) = view_file() else { return };
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = write(
        &file,
        &serde_json::to_vec_pretty(v).expect("views serialize"),
    );
}

/// Where the recent files are listed: a JSON array of paths.
fn recent_file() -> Option<PathBuf> {
    // Tests never touch the user's list.
    if cfg!(test) {
        return None;
    }
    if let Some(p) = std::env::var_os("PLAYFORD_RECENT_FILE") {
        return Some(PathBuf::from(p));
    }
    Some(dirs::config_dir()?.join("playford").join("recent.json"))
}

/// The recent files, most recent first.
pub fn recent() -> Vec<PathBuf> {
    recent_file()
        .and_then(|f| fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<Vec<PathBuf>>(&b).ok())
        .unwrap_or_default()
}

/// Puts a file at the top of the recent files.
pub fn remember(path: &Path) {
    let Some(file) = recent_file() else { return };
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut list = recent();
    list.retain(|p| p != &path);
    list.insert(0, path);
    list.truncate(RECENT);
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    // Losing the list is not worth an error.
    let _ = write(
        &file,
        &serde_json::to_vec_pretty(&list).expect("paths serialize"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_and_opening_and_exporting_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let doc = ptf::load(
            "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1: | time 2/4 |\nfl 1: | C5:4 D5:4 |\n",
        )
        .unwrap();
        let score = dir.path().join("a.ptf");
        save(&doc, &score).unwrap();
        let again = open(&score).unwrap();
        assert!(!again.imported);
        assert_eq!(ptf::save(&again.doc), ptf::save(&doc));
        for ext in ["musicxml", "mid", "svg", "pdf"] {
            export(
                &doc,
                &dir.path().join(format!("a.{ext}")),
                playford_render::View::default(),
                playford_render::PageSize::a4(),
            )
            .unwrap();
        }
        let pdf = fs::read(dir.path().join("a.pdf")).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        // On the paper chosen, though the view is one long line.
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 595.276 841.89]"));
        assert!(open(&dir.path().join("a.pdf")).is_err());
        let back = open(&dir.path().join("a.musicxml")).unwrap();
        assert!(back.imported);
        assert_eq!(back.doc.score().event_count(), doc.score().event_count());
        assert!(open(&dir.path().join("a.mid")).is_err());
        assert!(
            export(
                &doc,
                &dir.path().join("a.txt"),
                playford_render::View::default(),
                playford_render::PageSize::letter(),
            )
            .is_err()
        );
    }
}
