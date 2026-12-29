//! The fonts kept on Playford's font mirror: a Noto serif for each script that
//! needs one, under the SIL Open Font License, each beside its license
//! (`<file>.license.txt`). They come from the Noto project
//! (<https://github.com/notofonts>, and <https://github.com/notofonts/noto-cjk>
//! for Chinese, Japanese and Korean, whose regional subsets are used).
//!
//! A file is checked against its size and SHA-256 before it is kept. A new
//! version of a font goes up under a new name, as the files are cached as
//! unchanging.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use unicode_script::{Script, UnicodeScript};

/// Where the fonts are downloaded from.
pub const MIRROR: &str = "https://fonts.playford.app/";

/// A font on the mirror.
#[derive(Debug, PartialEq, Eq)]
pub struct Known {
    pub name: &'static str,
    /// Its file on the mirror, and the name it is kept under.
    pub file: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    /// The scripts it is fetched for.
    pub scripts: &'static [Script],
}

impl Known {
    /// Where it is downloaded from: on [`MIRROR`], or on the mirror named by
    /// `PLAYFORD_FONT_MIRROR` (a URL ending in `/`), such as one kept nearer.
    pub fn url(&self) -> String {
        let mirror = std::env::var("PLAYFORD_FONT_MIRROR")
            .ok()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| MIRROR.to_string());
        format!("{mirror}{}", self.file)
    }
}

macro_rules! known {
    ($name:literal, $file:literal, $bytes:literal, $sha:literal, [$($s:ident),*]) => {
        Known {
            name: $name,
            file: $file,
            bytes: $bytes,
            sha256: $sha,
            scripts: &[$(Script::$s),*],
        }
    };
}

/// The fonts on the mirror. Chinese characters are fetched in the Simplified
/// Chinese font unless the text has kana (Japanese), Hangul (Korean) or Bopomofo
/// (Traditional Chinese); see [`for_chars`].
pub const KNOWN: [Known; 25] = [
    known!(
        "Noto Serif",
        "NotoSerif-Regular.ttf",
        712_444,
        "19e72cd8d595fae5bd74a5206f5d938512e1183d4fed7abb1ec1be1d7efa5f88",
        [Latin, Greek, Cyrillic, Common, Inherited]
    ),
    known!(
        "Noto Naskh Arabic",
        "NotoNaskhArabic-Regular.ttf",
        247_336,
        "6f0a92031367b2f5a2078fe9d24f3433122b61a0bad57c423aad8f3c39aa2e6e",
        [Arabic]
    ),
    known!(
        "Noto Serif Hebrew",
        "NotoSerifHebrew-Regular.ttf",
        30_288,
        "dfd5a6aefe97a99f68fe43388342913d50bb9fbf6d3afc4d2c7725661bc4a2b1",
        [Hebrew]
    ),
    known!(
        "Noto Serif Armenian",
        "NotoSerifArmenian-Regular.ttf",
        31_040,
        "6dc71b17c55d398c7cc88edeec527292ba1e0573b033ac2136c636ab36c27d76",
        [Armenian]
    ),
    known!(
        "Noto Serif Georgian",
        "NotoSerifGeorgian-Regular.ttf",
        61_956,
        "e222862f34ad05bdf950de1049abf6149d250b9e27c1cc482dd645412afb64ff",
        [Georgian]
    ),
    known!(
        "Noto Serif Devanagari",
        "NotoSerifDevanagari-Regular.ttf",
        280_180,
        "e272d11d271c61a8d5d0f65764fd368ae53b9f9dabcce244a8941aa8f32ccc70",
        [Devanagari]
    ),
    known!(
        "Noto Serif Bengali",
        "NotoSerifBengali-Regular.ttf",
        324_020,
        "c1743dce480147e4563e479ddc31d5ff6544372437428622a54c7c867c50f55b",
        [Bengali]
    ),
    known!(
        "Noto Serif Gurmukhi",
        "NotoSerifGurmukhi-Regular.ttf",
        53_316,
        "5ef2d04a6d6fd22959989d14148dcf0ffbb970cc35e6316ba63cd5c146f32667",
        [Gurmukhi]
    ),
    known!(
        "Noto Serif Gujarati",
        "NotoSerifGujarati-Regular.ttf",
        146_056,
        "b8961ff6faf8e5561e3d0109953c4a9798e9bb8e8d48f66c3d1ef038fe45c940",
        [Gujarati]
    ),
    known!(
        "Noto Serif Oriya",
        "NotoSerifOriya-Regular.ttf",
        148_896,
        "c674ab8038d1e51e783fdd7192fd39ae8a2aa48701589955bdabd627c0c3eb13",
        [Oriya]
    ),
    known!(
        "Noto Serif Tamil",
        "NotoSerifTamil-Regular.ttf",
        79_476,
        "8a8cb015a3afec2998e01aabcb42fb365994132d95dbc2150208b4fefd8dc2e4",
        [Tamil]
    ),
    known!(
        "Noto Serif Telugu",
        "NotoSerifTelugu-Regular.ttf",
        311_724,
        "2b376e0351fb140f2edad9c54e8977f4f1effc4fe72443e152b3f6ad392c6f5f",
        [Telugu]
    ),
    known!(
        "Noto Serif Kannada",
        "NotoSerifKannada-Regular.ttf",
        194_376,
        "95a78c95359dc59b9ec56bdc5bdf8a9642394d2ef87ded945fb3885893b3eac6",
        [Kannada]
    ),
    known!(
        "Noto Serif Malayalam",
        "NotoSerifMalayalam-Regular.ttf",
        111_872,
        "45c34ac8c169a37a4fbb5b8fbf507def328bbf36180b08095726d460d577ec1d",
        [Malayalam]
    ),
    known!(
        "Noto Serif Sinhala",
        "NotoSerifSinhala-Regular.ttf",
        325_860,
        "0d5a63d34ed378e345ec96021d72385c8e288ecd0ea36511a329aed448ede375",
        [Sinhala]
    ),
    known!(
        "Noto Serif Thai",
        "NotoSerifThai-Regular.ttf",
        45_424,
        "747b5bb1fdd329850ddd3218d872a3d2a96ab0dd544f51e5300c6d1b12071b62",
        [Thai]
    ),
    known!(
        "Noto Serif Lao",
        "NotoSerifLao-Regular.ttf",
        42_880,
        "a8d38866520f3c96d0e0e43f079f16c72ae4963bbabdf21cae26092c7cb65ec7",
        [Lao]
    ),
    known!(
        "Noto Serif Khmer",
        "NotoSerifKhmer-Regular.ttf",
        154_372,
        "ef0612212c7417da732dd43c744abf66f4f62c45d4f8962e42c8553230e0da2a",
        [Khmer]
    ),
    known!(
        "Noto Serif Myanmar",
        "NotoSerifMyanmar-Regular.ttf",
        277_152,
        "fe1a5f1c9cafab515e89e20f884aee3681ccd9f3f2e7bf357c6758d9268535a5",
        [Myanmar]
    ),
    known!(
        "Noto Serif Tibetan",
        "NotoSerifTibetan-Regular.ttf",
        609_688,
        "ee97bf3dc56e813651db734c9f35f8f1d41e7e31acf5f7d893e64ad22b292446",
        [Tibetan]
    ),
    known!(
        "Noto Serif Ethiopic",
        "NotoSerifEthiopic-Regular.ttf",
        309_844,
        "4d14f10b7436e762d41ddd9486acdc708744bf377a575d855b81b847b9590779",
        [Ethiopic]
    ),
    known!(
        "Noto Serif SC",
        "NotoSerifSC-Regular.otf",
        11_625_800,
        "e8f396decc1f0963a016a989c3d8852e863d1350996f573860a80767c83a1cd3",
        [Han]
    ),
    known!(
        "Noto Serif TC",
        "NotoSerifTC-Regular.otf",
        7_936_104,
        "63515eb0622d589a2f4062e8757c598b3da3bffd053f69abd181c210158ef10c",
        [Bopomofo]
    ),
    known!(
        "Noto Serif JP",
        "NotoSerifJP-Regular.otf",
        6_210_492,
        "2c9a12dbd4f2408c4610c7ee84a108b62d7236c3775baed618c64d9cb44b2f04",
        [Hiragana, Katakana]
    ),
    known!(
        "Noto Serif KR",
        "NotoSerifKR-Regular.otf",
        7_669_020,
        "5ea012e15cb7eacc1f680aee1703f3b164791b1443ea3e52b65080cca5d179cf",
        [Hangul]
    ),
];

fn named(file: &str) -> &'static Known {
    KNOWN.iter().find(|k| k.file == file).expect("a known font")
}

/// The fonts on the mirror for `chars`, by their scripts. Chinese characters go
/// with the Japanese font when there is kana, the Korean one when there is
/// Hangul, the Traditional Chinese one when there is Bopomofo, and the Simplified
/// one otherwise; each of those fonts has the Chinese characters too. Characters
/// shared between scripts, such as spaces and punctuation, fetch the Latin, Greek
/// and Cyrillic font only when there is nothing else.
pub fn for_chars(chars: &BTreeSet<char>) -> Vec<&'static Known> {
    let mut scripts: Vec<Script> = Vec::new();
    for s in chars.iter().map(|c| c.script()) {
        if !scripts.contains(&s) {
            scripts.push(s);
        }
    }
    let han = if scripts.contains(&Script::Hiragana) || scripts.contains(&Script::Katakana) {
        named("NotoSerifJP-Regular.otf")
    } else if scripts.contains(&Script::Hangul) {
        named("NotoSerifKR-Regular.otf")
    } else if scripts.contains(&Script::Bopomofo) {
        named("NotoSerifTC-Regular.otf")
    } else {
        named("NotoSerifSC-Regular.otf")
    };
    // Spaces, punctuation and marks shared between scripts come with the font of
    // the script they are written with, so they fetch a font only on their own.
    if scripts
        .iter()
        .any(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown))
    {
        scripts.retain(|s| !matches!(s, Script::Common | Script::Inherited));
    }
    let mut out: Vec<&'static Known> = Vec::new();
    for s in scripts {
        let k = if s == Script::Han {
            Some(han)
        } else {
            KNOWN.iter().find(|k| k.scripts.contains(&s))
        };
        if let Some(k) = k
            && !out.contains(&k)
        {
            out.push(k);
        }
    }
    out
}

/// Where the fonts are kept: the app's data folder, `fonts` in it.
pub fn folder() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("playford").join("fonts"))
}

/// The font kept in `folder`, if it is there whole.
pub fn kept(k: &Known, folder: &Path) -> Option<PathBuf> {
    let path = folder.join(k.file);
    let len = std::fs::metadata(&path).ok()?.len();
    (len == k.bytes).then_some(path)
}

/// Downloads a font from the mirror into `folder`, with its license beside it,
/// checking its size and SHA-256 before it is kept. Returns where it is.
pub fn download(k: &Known, folder: &Path) -> Result<PathBuf, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", k.url());
    std::fs::create_dir_all(folder).map_err(|e| fail(&e))?;
    let body = get(&k.url(), k.bytes)?;
    if body.len() as u64 != k.bytes {
        return Err(format!(
            "{}: {} bytes, not the {} expected",
            k.url(),
            body.len(),
            k.bytes
        ));
    }
    if hex(&Sha256::digest(&body)) != k.sha256 {
        return Err(format!(
            "{}: not the file expected (its checksum differs)",
            k.url()
        ));
    }
    let license = get(&format!("{}.license.txt", k.url()), 64 * 1024)?;
    write(&folder.join(format!("{}.license.txt", k.file)), &license).map_err(|e| fail(&e))?;
    let path = folder.join(k.file);
    write(&path, &body).map_err(|e| fail(&e))?;
    Ok(path)
}

/// The body at `url`, read up to `limit` bytes.
fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .into();
    let response = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut body = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok(body)
}

/// Writes a file whole or not at all: to a temporary file beside it, then renamed.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("part");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(text: &str) -> Vec<&'static str> {
        for_chars(&text.chars().collect())
            .iter()
            .map(|k| k.file)
            .collect()
    }

    #[test]
    fn each_script_has_its_font() {
        assert_eq!(files("مرحبا"), ["NotoNaskhArabic-Regular.ttf"]);
        assert_eq!(files("संगीत"), ["NotoSerifDevanagari-Regular.ttf"]);
        assert_eq!(files("Ωμέγα"), ["NotoSerif-Regular.ttf"]);
        // Chinese characters follow the rest of the text.
        assert_eq!(files("海"), ["NotoSerifSC-Regular.otf"]);
        assert_eq!(files("春の海"), ["NotoSerifJP-Regular.otf"]);
        assert_eq!(files("바다海"), ["NotoSerifKR-Regular.otf"]);
        assert_eq!(files("ㄅ海"), ["NotoSerifTC-Regular.otf"]);
        // A space or a mark of punctuation goes with the script around it.
        assert_eq!(files("שלום, עולם"), ["NotoSerifHebrew-Regular.ttf"]);
        assert_eq!(files("“…”"), ["NotoSerif-Regular.ttf"]);
        // The files are told apart, and each script is fetched one way.
        let names: BTreeSet<&str> = KNOWN.iter().map(|k| k.file).collect();
        assert_eq!(names.len(), KNOWN.len());
        let mut scripts = Vec::new();
        for k in &KNOWN {
            for s in k.scripts {
                assert!(!scripts.contains(s), "{s:?} twice");
                scripts.push(*s);
            }
        }
    }

    #[test]
    fn a_kept_font_is_found_only_whole() {
        let dir = tempfile::tempdir().unwrap();
        let k = named("NotoSerifHebrew-Regular.ttf");
        assert!(kept(k, dir.path()).is_none());
        std::fs::write(dir.path().join(k.file), b"part of it").unwrap();
        assert!(kept(k, dir.path()).is_none());
        std::fs::write(dir.path().join(k.file), vec![0u8; k.bytes as usize]).unwrap();
        assert!(kept(k, dir.path()).is_some());
    }

    /// The mirror has every font, as listed. Run by hand after uploading:
    /// `cargo test -p playford-fonts known_fonts_are_there -- --ignored`.
    #[test]
    #[ignore = "reaches the network"]
    fn known_fonts_are_there() {
        let dir = tempfile::tempdir().unwrap();
        for k in &KNOWN {
            download(k, dir.path()).unwrap_or_else(|e| panic!("{e}"));
        }
    }
}
