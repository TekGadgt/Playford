//! The SoundFonts Playford knows: General MIDI sets, each with where to get it, its
//! checksum and its license, offered in Play → SoundFont and downloaded when chosen.
//! Each is checked against its size and SHA-256 before it is kept, and its license
//! is saved beside it.
//!
//! Which ones are here, and why (sources, licenses, and those left out): see
//! `docs/DESIGN.md`, M4 phase F. SoundFonts of one instrument (a piano, say) wait
//! for a SoundFont per part, in M5.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use sha2::{Digest, Sha256};

/// A SoundFont Playford can download.
pub struct Known {
    pub name: &'static str,
    /// The file it is kept as, in the app's data folder.
    pub file: &'static str,
    /// What it is, in a sentence or two.
    pub about: &'static str,
    pub license_name: &'static str,
    /// The license and notices, saved beside it.
    pub license: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    /// About how much memory it takes while loaded, in MB.
    pub memory_mb: u32,
}

/// Where the SoundFonts are downloaded from: copies kept on Playford's own site,
/// each beside its license (`<file>.license.txt`). GeneralUser GS's author asks
/// that his files not be linked to directly, MuseScore General HQ has no official
/// home, and MuseScore General's own server is kept as one place it can also be
/// found (<https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/>).
macro_rules! mirror {
    ($file:literal) => {
        concat!("https://sounds.playford.app/", $file)
    };
}

/// The SoundFonts Playford knows, the default first.
pub const KNOWN: [Known; 3] = [
    Known {
        name: "GeneralUser GS",
        file: "GeneralUser-GS.sf2",
        about: "S. Christian Collins's General MIDI and Roland GS set, version 2.0.3: \
                small, with a sound of its own. The default.",
        license_name: "GeneralUser GS License 2.0 (free to use, also commercially)",
        license: include_str!("../licenses/GeneralUser-GS.txt"),
        url: mirror!("GeneralUser-GS.sf2"),
        sha256: "9575028c7a1f589f5770fccc8cff2734566af40cd26ed836944e9a5152688cfe",
        bytes: 32_319_396,
        memory_mb: 31,
    },
    Known {
        name: "MuseScore General",
        file: "MuseScore_General.sf3",
        about: "MuseScore's General MIDI set, version 0.2, built on FluidR3. Its pianos \
                sound muffled here for now: they need the SoundFont's own modulators, \
                which Playford's synth does not follow yet.",
        license_name: "MIT",
        license: include_str!("../licenses/MuseScore_General.md"),
        url: mirror!("MuseScore_General.sf3"),
        sha256: "5b85b6c2c61d10b2b91cddd41efcce7b25cd31c8271d511c73afafbef20b6fa3",
        bytes: 39_900_972,
        memory_mb: 205,
    },
    Known {
        name: "MuseScore General HQ",
        file: "MuseScore_General_HQ.sf3",
        about: "The full MuseScore General, with its larger instruments (among them the \
                Splendid Grand piano and strings from VSCO 2), as Debian packages it.",
        license_name: "MIT, some parts public domain or CC0",
        license: include_str!("../licenses/MuseScore_General_HQ.txt"),
        url: mirror!("MuseScore_General_HQ.sf3"),
        sha256: "f9a37b36655f23e167c66ec91bef6097c8e99be29286219a54062919eb41aeae",
        bytes: 85_967_114,
        memory_mb: 466,
    },
];

impl Known {
    /// Where it is kept, if it has been downloaded.
    pub fn installed(&self, dir: &Path) -> Option<PathBuf> {
        let p = dir.join(self.file);
        p.is_file().then_some(p)
    }

    /// The download's size in MB, rounded.
    pub fn megabytes(&self) -> u64 {
        (self.bytes + (1 << 19)) >> 20
    }

    /// The host it comes from, to say.
    pub fn host(&self) -> &str {
        self.url
            .split("://")
            .nth(1)
            .and_then(|r| r.split('/').next())
            .unwrap_or(self.url)
    }
}

/// How a download is going.
#[derive(Debug, PartialEq)]
pub enum Progress {
    /// Still going; a whole quarter more done since the last time, to say.
    Working(Option<u8>),
    /// Downloaded and checked, kept here; or why not.
    Done(Result<PathBuf, String>),
}

/// A SoundFont being downloaded on another thread.
pub struct Download {
    pub known: &'static Known,
    done: Arc<AtomicU64>,
    rx: Receiver<Result<PathBuf, String>>,
    said: u8,
}

impl Download {
    /// Starts downloading into `dir`.
    pub fn start(known: &'static Known, dir: PathBuf) -> Download {
        let done = Arc::new(AtomicU64::new(0));
        let (tx, rx) = channel();
        let counter = done.clone();
        std::thread::spawn(move || {
            let r = fetch(known, &dir, &counter);
            if r.is_err() {
                let _ = std::fs::remove_file(part(known, &dir));
            }
            let _ = tx.send(r);
        });
        Download {
            known,
            done,
            rx,
            said: 0,
        }
    }

    /// The share downloaded so far, from 0 to 1.
    pub fn fraction(&self) -> f64 {
        self.done.load(Ordering::Relaxed) as f64 / self.known.bytes.max(1) as f64
    }

    /// How it is going, once a frame.
    pub fn poll(&mut self) -> Progress {
        match self.rx.try_recv() {
            Ok(r) => Progress::Done(r),
            Err(TryRecvError::Disconnected) => Progress::Done(Err("the download stopped".into())),
            Err(TryRecvError::Empty) => {
                let quarter = (self.fraction() * 4.0).floor().min(3.0) as u8;
                if quarter > self.said {
                    self.said = quarter;
                    Progress::Working(Some(quarter * 25))
                } else {
                    Progress::Working(None)
                }
            }
        }
    }
}

fn part(known: &Known, dir: &Path) -> PathBuf {
    dir.join(format!("{}.part", known.file))
}

/// The license kept beside a SoundFont.
pub fn license_file(known: &Known, dir: &Path) -> PathBuf {
    dir.join(format!("{}.license.txt", known.file))
}

/// Downloads into a `.part` file, counting the bytes, refusing more than expected,
/// and keeps it under its name only if its size and checksum are right.
fn fetch(known: &Known, dir: &Path, done: &AtomicU64) -> Result<PathBuf, String> {
    let failed = |e: &dyn std::fmt::Display| format!("could not download {}: {e}", known.name);
    std::fs::create_dir_all(dir).map_err(|e| failed(&e))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(15)))
        // A stalled download gives up rather than hang: each read may wait a
        // minute, however long the whole file takes on a slow line.
        .timeout_per_read(Some(std::time::Duration::from_secs(60)))
        .build()
        .into();
    let response = agent.get(known.url).call().map_err(|e| failed(&e))?;
    let mut body = response.into_body().into_reader();
    let part = part(known, dir);
    let mut file = std::fs::File::create(&part).map_err(|e| failed(&e))?;
    let mut hash = Sha256::new();
    let mut total = 0u64;
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = body.read(&mut buf).map_err(|e| failed(&e))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > known.bytes {
            return Err(failed(&"it is larger than it should be"));
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| failed(&e))?;
        done.store(total, Ordering::Relaxed);
    }
    if total != known.bytes {
        return Err(failed(&format!(
            "it ended after {total} of {} bytes",
            known.bytes
        )));
    }
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if hex != known.sha256 {
        return Err(failed(
            &"it is not the file expected (its checksum differs)",
        ));
    }
    file.sync_all().map_err(|e| failed(&e))?;
    drop(file);
    std::fs::write(license_file(known, dir), known.license).map_err(|e| failed(&e))?;
    let path = dir.join(known.file);
    std::fs::rename(&part, &path).map_err(|e| failed(&e))?;
    Ok(path)
}

/// Orders SoundFonts found in a folder: the known ones first, in their order, then
/// the rest by name.
pub fn rank(path: &Path) -> (usize, PathBuf) {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let i = KNOWN
        .iter()
        .position(|k| k.file.eq_ignore_ascii_case(name))
        .unwrap_or(KNOWN.len());
    (i, path.to_path_buf())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::TcpListener;

    pub(crate) const SINE: &[u8] = include_bytes!("../../playford-audio/tests/data/sine.sf3");

    /// Serves `body` once over HTTP on a local port, returning its URL.
    pub(crate) fn serve(body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/sine.sf3", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut req = [0; 2048];
                let _ = s.read(&mut req);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body);
            }
        });
        url
    }

    pub(crate) fn known(url: String, sha256: String, bytes: u64) -> &'static Known {
        Box::leak(Box::new(Known {
            name: "Sine",
            file: "sine.sf3",
            about: "",
            license_name: "MIT",
            license: "the license",
            url: Box::leak(url.into_boxed_str()),
            sha256: Box::leak(sha256.into_boxed_str()),
            bytes,
            memory_mb: 1,
        }))
    }

    fn finish(d: &mut Download) -> Result<PathBuf, String> {
        let start = std::time::Instant::now();
        loop {
            if let Progress::Done(r) = d.poll() {
                return r;
            }
            assert!(start.elapsed().as_secs() < 30, "it finishes");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub(crate) fn sha(b: &[u8]) -> String {
        Sha256::digest(b)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn a_download_is_kept_with_its_license_only_if_it_checks_out() {
        let dir = tempfile::tempdir().unwrap();
        let good = known(serve(SINE), sha(SINE), SINE.len() as u64);
        assert_eq!(good.installed(dir.path()), None);
        let mut d = Download::start(good, dir.path().to_path_buf());
        let path = finish(&mut d).unwrap();
        assert_eq!(path, dir.path().join("sine.sf3"));
        assert_eq!(std::fs::read(&path).unwrap(), SINE);
        assert_eq!(good.installed(dir.path()), Some(path));
        assert_eq!(
            std::fs::read_to_string(license_file(good, dir.path())).unwrap(),
            "the license"
        );
        assert!(!part(good, dir.path()).exists());

        // The wrong checksum, the wrong size: nothing is kept.
        let other = tempfile::tempdir().unwrap();
        for (k, said) in [
            (
                known(serve(SINE), sha(b"else"), SINE.len() as u64),
                "checksum differs",
            ),
            (
                known(serve(SINE), sha(SINE), 100),
                "larger than it should be",
            ),
            (
                known(serve(SINE), sha(SINE), SINE.len() as u64 + 1),
                "it ended after",
            ),
        ] {
            let e = finish(&mut Download::start(k, other.path().to_path_buf())).unwrap_err();
            assert!(
                e.starts_with("could not download Sine: ") && e.contains(said),
                "{e}"
            );
            assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0, "{e}");
        }
    }

    #[test]
    fn the_known_soundfonts_are_listed_default_first_and_found_in_that_order() {
        assert_eq!(KNOWN[0].name, "GeneralUser GS");
        for k in &KNOWN {
            assert!(k.url.ends_with(k.file), "{}", k.url);
            assert_eq!(k.sha256.len(), 64);
            assert!(k.license.len() > 1000, "{}: the whole license", k.name);
        }
        assert_eq!(KNOWN[0].megabytes(), 31);
        assert_eq!(KNOWN[0].host(), "sounds.playford.app");
        let mut found = [
            PathBuf::from("a/Zebra.sf2"),
            PathBuf::from("a/GeneralUser-GS.sf2"),
            PathBuf::from("a/Alpha.sf2"),
            PathBuf::from("a/MuseScore_General.sf3"),
        ];
        found.sort_by_key(|p| rank(p));
        let names: Vec<_> = found.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(
            names,
            [
                "GeneralUser-GS.sf2",
                "MuseScore_General.sf3",
                "Alpha.sf2",
                "Zebra.sf2"
            ]
        );
    }
}

/// Checks that each known SoundFont is where its URL says, at its size. Needs the
/// network, so it runs only when asked:
/// `cargo test -p playford-app known_soundfonts_are_there -- --ignored`
#[cfg(test)]
#[test]
#[ignore = "needs the network"]
fn known_soundfonts_are_there() {
    let mut missing = Vec::new();
    for k in &KNOWN {
        match ureq::head(k.url).call() {
            Ok(r) => {
                let len = r
                    .headers()
                    .get("content-length")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok());
                if len != Some(k.bytes) {
                    missing.push(format!("{}: {len:?} bytes, not {}", k.name, k.bytes));
                }
            }
            Err(e) => missing.push(format!("{}: {e}", k.name)),
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}
