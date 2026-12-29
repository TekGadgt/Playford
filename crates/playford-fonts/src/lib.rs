//! Fonts for Playford's text in any script.
//!
//! Text that the PDF's own font (the bundled Liberation Serif) cannot show, such as Arabic, Hebrew,
//! Devanagari or Chinese lyrics and part names, is set from other fonts. They are
//! looked for on the computer first; for what the computer has no font for, a
//! Noto font is downloaded once from Playford's font mirror
//! ([`MIRROR`], `fonts.playford.app`), checked, and kept in the app's data folder
//! with its license beside it.
//!
//! [`find`] looks without downloading and says what it would download;
//! [`fetch`] downloads that; [`get`] does both, as a command-line tool would.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use playford_render::{Display, TextFont};

pub mod mirror;
mod system;

pub use mirror::{KNOWN, Known, MIRROR};

/// Where fonts are kept, and whether they may be downloaded.
#[derive(Debug, Clone)]
pub struct Options {
    /// The folder downloaded fonts are kept in, or none to keep none.
    pub folder: Option<PathBuf>,
    /// Whether fonts may be downloaded from the mirror.
    pub download: bool,
}

impl Default for Options {
    /// The app's data folder (`playford/fonts` in it), downloading allowed unless
    /// `PLAYFORD_FONT_DOWNLOADS` is `0` or `off`.
    fn default() -> Options {
        let off = std::env::var("PLAYFORD_FONT_DOWNLOADS")
            .is_ok_and(|v| matches!(v.trim().to_lowercase().as_str(), "0" | "off" | "no"));
        Options {
            folder: mirror::folder(),
            download: !off,
        }
    }
}

/// The fonts found for some characters.
#[derive(Debug, Default)]
pub struct Found {
    /// The fonts, in the order they are tried.
    pub fonts: Vec<TextFont>,
    /// The characters none of them has.
    pub missing: BTreeSet<char>,
    /// The fonts on the mirror for those characters, not yet downloaded.
    pub wanted: Vec<&'static Known>,
}

/// The characters of `display`'s text that the PDF's own font cannot show.
pub fn needed(display: &Display) -> BTreeSet<char> {
    TextFont::needed(display)
}

/// Fonts for `chars`, from the computer and from those already downloaded into
/// `folder`, without downloading any. A font on the computer comes first.
pub fn find(chars: &BTreeSet<char>, folder: Option<&Path>) -> Found {
    let mut fonts = system::for_chars(chars);
    let mut missing: BTreeSet<char> = chars
        .iter()
        .copied()
        .filter(|c| !fonts.iter().any(|f| f.has(*c)))
        .collect();
    let mut wanted = Vec::new();
    if let Some(folder) = folder {
        for k in mirror::for_chars(&missing) {
            let font = mirror::kept(k, folder)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|data| TextFont::new(data, 0));
            match font {
                Some(f) => {
                    missing.retain(|c| !f.has(*c));
                    fonts.push(f);
                }
                None => wanted.push(k),
            }
        }
    }
    Found {
        fonts,
        missing,
        wanted,
    }
}

/// Downloads `wanted` into `folder`, saying what it fetches with `say`. Returns
/// what could not be fetched.
pub fn fetch(wanted: &[&Known], folder: &Path, mut say: impl FnMut(&str)) -> Vec<String> {
    let mut failed = Vec::new();
    for k in wanted {
        say(&format!(
            "downloading {} ({:.1} MB) from {}",
            k.name,
            k.bytes as f64 / 1_000_000.0,
            MIRROR.trim_end_matches('/'),
        ));
        if let Err(e) = mirror::download(k, folder) {
            failed.push(e);
        }
    }
    failed
}

/// Fonts for `chars`, downloading what is wanted if `options` allow it. What is
/// downloaded, and what could not be, is said with `say`.
pub fn get(chars: &BTreeSet<char>, options: &Options, mut say: impl FnMut(&str)) -> Found {
    let folder = options.folder.as_deref();
    let found = find(chars, folder);
    match folder {
        Some(folder) if options.download && !found.wanted.is_empty() => {
            for e in fetch(&found.wanted, folder, &mut say) {
                say(&format!("could not download a font: {e}"));
            }
            find(chars, Some(folder))
        }
        _ => found,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_downloaded_font_is_used_and_not_wanted_again() {
        let dir = tempfile::tempdir().unwrap();
        let k = KNOWN.iter().find(|k| k.file.contains("Ethiopic")).unwrap();
        let chars: BTreeSet<char> = "ሙዚቃ".chars().collect();
        let before = find(&chars, Some(dir.path()));
        // Wanted from the mirror, unless the computer has a font for it.
        assert!(before.missing.is_empty() || before.wanted == [k]);

        // Bravura stands in for the downloaded font: kept under the mirror's name
        // and at its size, it is loaded from the folder and not wanted again.
        let Ok(mut data) = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../playford-render/assets/Bravura.otf"
        )) else {
            return;
        };
        data.resize(k.bytes as usize, 0);
        std::fs::write(dir.path().join(k.file), &data).unwrap();
        let after = find(&chars, Some(dir.path()));
        assert!(after.wanted.is_empty());
        assert!(after.fonts.len() > before.fonts.len() || before.missing.is_empty());
    }

    #[test]
    fn nothing_is_downloaded_when_downloads_are_off() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options {
            folder: Some(dir.path().to_path_buf()),
            download: false,
        };
        let mut said = Vec::new();
        let chars: BTreeSet<char> = "ሙዚቃ".chars().collect();
        get(&chars, &options, |s| said.push(s.to_string()));
        assert!(said.is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
