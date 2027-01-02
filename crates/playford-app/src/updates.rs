//! Help → Check for Updates: asks GitHub for the newest release of Playford
//! and says whether it is newer than this one, with a link to download it.
//! Nothing is asked unless the item is chosen, and nothing is installed.

use std::cmp::Ordering;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, RichText};

use crate::theme;

/// Where the packages are, for people to download.
pub const RELEASES: &str = "https://github.com/TekGadgt/Playford/releases";
/// The newest published release (drafts and pre-releases are not counted).
const LATEST: &str = "https://api.github.com/repos/TekGadgt/Playford/releases/latest";

/// What the check found.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// A newer version, and the page to get it from.
    Newer { version: String, page: String },
    /// This is the newest version.
    UpToDate,
    /// The check couldn't be made.
    Failed(String),
}

impl Found {
    /// The sentence that says it, shown and spoken.
    pub fn say(&self) -> String {
        let here = env!("CARGO_PKG_VERSION");
        match self {
            Found::Newer { version, .. } => {
                format!("Playford {version} is out: this is version {here}")
            }
            Found::UpToDate => format!("Playford {here} is the newest version"),
            Found::Failed(why) => format!("could not check for updates: {why}"),
        }
    }
}

/// A check under way, or done.
pub struct Check {
    rx: Receiver<Found>,
    pub found: Option<Found>,
}

impl Check {
    /// Starts asking GitHub, on a thread of its own; `wake` is called when the
    /// answer comes.
    pub fn start(wake: impl Fn() + Send + 'static) -> Check {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(ask());
            wake();
        });
        Check { rx, found: None }
    }

    /// The answer, the first time it is here (to be said once).
    pub fn poll(&mut self) -> Option<&Found> {
        if self.found.is_none()
            && let Ok(found) = self.rx.try_recv()
        {
            self.found = Some(found);
            return self.found.as_ref();
        }
        None
    }
}

/// Asks GitHub for the newest release and compares it with this version.
fn ask() -> Found {
    match latest() {
        Ok((tag, page)) => found(env!("CARGO_PKG_VERSION"), &tag, page),
        Err(why) => Found::Failed(why),
    }
}

/// The newest release's tag and page.
fn latest() -> Result<(String, String), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .user_agent(concat!("Playford/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .build()
        .into();
    let mut response = agent
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let body: serde_json::Value = response.body_mut().read_json().map_err(|e| e.to_string())?;
    let tag = body["tag_name"]
        .as_str()
        .ok_or("GitHub's answer has no version")?;
    Ok((tag.to_string(), release_page(body["html_url"].as_str())))
}

/// The release page to link to: the one GitHub gives, if it is one of Playford's
/// release pages, else the list of releases. The link is opened by the system, so
/// a reply that pointed it elsewhere (another site, or a `file:` URL) is not
/// passed on.
fn release_page(given: Option<&str>) -> String {
    const PAGES: &str = "https://github.com/TekGadgt/Playford/releases/";
    given
        .filter(|p| {
            p.strip_prefix(PAGES).is_some_and(|rest| {
                !rest.is_empty()
                    && !rest.contains("..")
                    && rest
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~/%+".contains(&b))
            })
        })
        .map_or_else(|| RELEASES.to_string(), str::to_string)
}

/// What a release tagged `tag` is to version `here`.
fn found(here: &str, tag: &str, page: String) -> Found {
    let version = tag.trim_start_matches('v');
    match (parse(version), parse(here)) {
        (Some(theirs), Some(ours)) if newer(&theirs, &ours) == Ordering::Greater => Found::Newer {
            version: version.to_string(),
            page,
        },
        (Some(_), Some(_)) => Found::UpToDate,
        _ => Found::Failed(format!(
            "the newest release's version, {tag}, is not one I know"
        )),
    }
}

/// A version's numbers, and whether it is a pre-release (`1.0.0-beta.1`).
fn parse(v: &str) -> Option<(Vec<u64>, bool)> {
    let (core, pre) = match v.split_once('-') {
        Some((core, _)) => (core, true),
        None => (v, false),
    };
    let core = core.split_once('+').map_or(core, |(c, _)| c);
    let nums: Option<Vec<u64>> = core.split('.').map(|n| n.parse().ok()).collect();
    nums.filter(|n| !n.is_empty()).map(|n| (n, pre))
}

/// Orders two versions: by their numbers, then a release after its
/// pre-releases.
fn newer(a: &(Vec<u64>, bool), b: &(Vec<u64>, bool)) -> Ordering {
    let len = a.0.len().max(b.0.len());
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..len)
        .map(|i| at(&a.0, i).cmp(&at(&b.0, i)))
        .find(|o| o.is_ne())
        .unwrap_or_else(|| b.1.cmp(&a.1))
}

/// Draws the window while `check` is open; it closes with its button (Escape
/// is the app's). Returns whether it was closed this frame.
pub fn ui(ctx: &egui::Context, check: &mut Option<Check>) -> bool {
    let Some(c) = check.as_ref() else {
        return false;
    };
    let mut still = true;
    egui::Window::new("Check for Updates")
        .open(&mut still)
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| match &c.found {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Asking GitHub for the newest version…");
                });
            }
            Some(found) => {
                ui.label(format!("{}.", capitalized(&found.say())));
                let accent = theme::palette(ctx).accent;
                let (text, url) = match found {
                    Found::Newer { page, .. } => ("Open the download page", page.as_str()),
                    _ => ("All releases", RELEASES),
                };
                ui.add_space(6.0);
                ui.hyperlink_to(RichText::new(text).underline().color(accent), url);
            }
        });
    if !still {
        *check = None;
        return true;
    }
    false
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> String {
        "https://example.invalid/r".into()
    }

    #[test]
    fn a_newer_release_is_found_and_an_older_or_equal_one_is_not() {
        assert_eq!(
            found("0.2.0", "v0.3.0", page()),
            Found::Newer {
                version: "0.3.0".into(),
                page: page()
            }
        );
        assert!(matches!(
            found("0.2.0", "v0.10.0", page()),
            Found::Newer { .. }
        ));
        assert!(matches!(
            found("0.2.0", "v1.0", page()),
            Found::Newer { .. }
        ));
        assert_eq!(found("0.2.0", "v0.2.0", page()), Found::UpToDate);
        assert_eq!(found("0.3.0", "v0.2.9", page()), Found::UpToDate);
        // A release is newer than its pre-releases, and not the other way.
        assert!(matches!(
            found("1.0.0-beta.1", "v1.0.0", page()),
            Found::Newer { .. }
        ));
        assert_eq!(found("1.0.0", "v1.0.0-rc.1", page()), Found::UpToDate);
        assert!(matches!(
            found("0.2.0", "nightly", page()),
            Found::Failed(_)
        ));
    }

    #[test]
    fn only_playfords_release_pages_are_linked() {
        let ok = "https://github.com/TekGadgt/Playford/releases/tag/v0.2.1";
        assert_eq!(release_page(Some(ok)), ok);
        for bad in [
            None,
            Some("https://evil.example/TekGadgt/Playford/releases/tag/v1"),
            Some("https://github.com/TekGadgt/Playford/releases/"),
            Some("https://github.com/TekGadgt/Playford/releases/../../other"),
            Some("https://github.com/TekGadgt/Playford/releases/tag/v1 x"),
            Some("https://github.com/TekGadgt/Playford/releases/tag/v1@evil.example"),
            Some("http://github.com/TekGadgt/Playford/releases/tag/v1"),
            Some("file:///etc/passwd"),
        ] {
            assert_eq!(release_page(bad), RELEASES, "{bad:?}");
        }
    }

    #[test]
    fn what_it_says() {
        let here = env!("CARGO_PKG_VERSION");
        assert_eq!(
            Found::UpToDate.say(),
            format!("Playford {here} is the newest version")
        );
        assert_eq!(capitalized("could not"), "Could not");
    }
}
