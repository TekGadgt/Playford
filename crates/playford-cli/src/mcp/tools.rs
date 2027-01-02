//! Playford's tools for MCP clients (DESIGN §7.7): reading, describing, editing and
//! analyzing scores in PTF files under one folder.
//!
//! Each score a tool names is opened once and kept, with its undo history and
//! previews, for the rest of the session. Every change is saved to the file as soon
//! as it is made; previews are saved only when accepted. A file changed on disk by
//! anyone else is read again (and its history starts again) the next time a tool
//! names it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Component, Path, PathBuf};

use playford_core::{
    AnyId, DescribeOptions, Document, EventId, Move, PitchSpelling, PreviewId, Score, Transaction,
    Verbosity, describe_event, diff, navigate,
};
use playford_io::ptf::{self, IdMode, WriteOptions};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::protocol::{Server, ToolInfo, ToolResult};
use crate::files::{self, Failure};
use crate::{look, ops, report};

const PTF_GUIDE: &str = include_str!("../../docs/PTF.md");

const INSTRUCTIONS: &str = "\
Playford is a music notation editor. Scores are PTF files (a plain-text music format) \
in the folder this server was started in; paths are relative to it. Read the guide \
first (tool `guide`, topic `workflow`, then `ptf`). Every change is saved at once and \
can be undone; `preview: true` shows a change before making it. Describe tools say the \
music in words; analyze and voice work with harmony.";

const WORKFLOW: &str = "\
# Working on a score with Playford

Scores are PTF files: one line of music per part (or staff, or voice) per range of
bars, with every note's value written out (`C4:4` is a quarter-note middle C, `r:2` a
half rest, `<C4 E4 G4>:2` a chord). The `ptf` topic is the full format.

## Reading
- `show_score` prints the score (or some bars and parts) as PTF. With `ids: \"edit\"`
  (the default) it writes the IDs that edits need: `@e12` on events, `@m3` on bars.
- `describe` says the score, some bars, an event or a note in words. `navigate` moves
  from an event (next, previous, next_bar, staff_down, ...) and says where it lands.
- `check_score` validates the score and lists the undo history and open previews.

## Changing
- `apply_chunk` takes PTF for some bars of some parts (as `show_score` prints them)
  and makes those bars say exactly that. This is the easiest way to write music:
  show the bars, change the text, apply it. Keep the `@` IDs of what you keep.
- `edit` runs JSON commands (topic `commands` has their schema): one command, a list,
  or a transaction `{\"label\": ..., \"commands\": [...]}`. They succeed or fail
  together; a refused edit changes nothing and says why.
- Both take `preview: true`, which shows what would change without changing it; then
  `previews` with `accept` or `reject`.
- `undo` steps back (or forward, with `redo: true`). Every change is one step.

## Harmony
- `analyze` gives the key, key regions, the chord at each change and voice-leading
  checks; `write: true` saves its chords into the score as harmony spans.
- Harmony spans are written in PTF harmony lines: `harmony 1-2: | C=I:2 G7=V7:2 | C:1 |`.
- `voice` realizes the harmony spans as notes in any parts, up to eight voices: a
  two-staff part takes four (piano chords over a bass, or `style: \"chorale\"` for two
  voices a staff), any other part one, in its instrument's range, highest part
  first. Voices go under and around music in the other parts (a melody). It
  replaces what those staves held in those bars.

## Things that are easy to get wrong
- Every bar must add up to its time signature exactly; tuplets are written
  `[3:2/8 C5:8 D5:8 E5:8]` with written values inside.
- Pitches are concert pitch (as they sound) everywhere, in commands and in PTF,
  transposing parts too: a part line's `transpose` only says how the part is printed.
  `describe` says written pitch for transposing parts unless `concert` is set.
- A tempo's beat is a note value, independent of the meter: in 6/8, a dotted quarter
  at 60 is `4.=60`, not `4=60`.
- Bars are numbered as people number them; a pickup is bar 0.

## Other files
- `export` writes MusicXML (for other notation programs), MIDI, or SVG or PDF pages
  next to the score.
- `import_musicxml` reads a MusicXML file into a new PTF score and lists what could
  not be kept.
";

/// Added to the workflow when the AI tools are offered (`--allow-ai`).
const AI_WORKFLOW: &str = "
## AI features
- `ai_features` lists features that ask a model (Claude or GPT, configured where this
  server runs) about the score; `ai_run` runs one. `ask` answers a question; `harmony`
  proposes an analyst's harmony layer (chords, numerals, cadences, reasons);
  `harmonize` writes a progression for a melody or bass and voices it into a piano or
  any ensemble (args `into`, `texture`, `voice`, `replace`, `style`, and `realize:
  \"model\"` to have the model write the notes itself); `suggest` offers two or three
  ways to go on from a point, a few bars each (args `after`, `count`, `parts`, `hint`;
  with `bars`, it writes into those bars); `compose` writes a new piece into a score
  with no parts from a `prompt`: with `stage: \"plan\"` it gives back its plan (parts,
  meter, key, tempo, sections with chords) as JSON, which can be edited and passed
  back as `plan` to write the music (`sections: \"1\"` for some sections; run again
  with the same plan on that score for the rest); in a score with parts it writes one `part`
  (new or rewritten, `replace` for bars with notes) against the others, or, with
  `bars` and no `part`, those bars in its parts (all, or `parts`). Calls are logged on that machine, cost the
  person running the server money, and are kept to a token budget. A feature that
  proposes a change opens it as a preview unless `apply: true`; one that offers
  several opens a preview for each (accept one, reject the others), or applies the one
  given as `choose`.
";

/// A score being worked on.
struct Open {
    doc: Document,
    /// A hash of the file as last read or written, to notice changes made elsewhere.
    stamp: u64,
}

/// The tools, and the scores they have opened.
pub struct Playford {
    root: PathBuf,
    /// The root, open: every write goes through it (see [`files::write_within`]).
    root_dir: cap_std::fs::Dir,
    open: HashMap<PathBuf, Open>,
    /// The AI provider, made when a tool first needs one.
    provider: Option<Box<dyn playford_ai::Provider>>,
    /// Tokens the AI tools may still use this session; `None` when they are off.
    ai_left: Option<u64>,
    /// Where each file saved this session was backed up first, as it was before.
    backups: HashMap<PathBuf, Option<PathBuf>>,
    /// Folder for those backups; `None` keeps none.
    backup_dir: Option<PathBuf>,
    /// Said once with the next tool result: where a backup was made.
    notes: Vec<String>,
}

fn stamp(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn fail(e: &playford_core::CommandError) -> Failure {
    Failure(report::command_error(e))
}

impl Playford {
    /// Tools for the files under `root`, which must be a folder. The AI tools are
    /// offered only with a token budget for the session.
    pub fn new(root: &Path, ai_budget: Option<u64>) -> Result<Playford, Failure> {
        let root = root
            .canonicalize()
            .map_err(|e| Failure(format!("{}: {e}", root.display())))?;
        if !root.is_dir() {
            return Err(Failure(format!("{} is not a folder", root.display())));
        }
        let root_dir = cap_std::fs::Dir::open_ambient_dir(&root, cap_std::ambient_authority())
            .map_err(|e| Failure(format!("{}: {e}", root.display())))?;
        Ok(Playford {
            root,
            root_dir,
            open: HashMap::new(),
            provider: None,
            ai_left: ai_budget,
            backups: HashMap::new(),
            backup_dir: files::backup_dir(),
            notes: Vec::new(),
        })
    }

    /// A path inside the root with one of the given extensions. The file need not
    /// exist, but its folder must.
    fn resolve(&self, path: &str, extensions: &[&str]) -> Result<PathBuf, Failure> {
        let given = Path::new(path.trim());
        if path.trim().is_empty() || given.file_name().is_none() {
            return Err(Failure(format!("{path:?} is not a file path")));
        }
        if given
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(Failure(format!(
                "{path:?}: paths may not go up out of the folder (..)"
            )));
        }
        let ext = given
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !extensions.contains(&ext.as_str()) {
            return Err(Failure(format!(
                "{path:?}: expected a .{} file",
                extensions.join(" or .")
            )));
        }
        let full = self.root.join(given);
        let real = match full.canonicalize() {
            Ok(p) => p,
            Err(_) => {
                // Not there yet. A link that leads nowhere is refused rather than
                // followed later.
                if full.symlink_metadata().is_ok() {
                    return Err(Failure(format!(
                        "{path:?} is a link to a file that does not exist"
                    )));
                }
                let parent = full.parent().unwrap_or(&self.root);
                let parent = parent
                    .canonicalize()
                    .map_err(|_| Failure(format!("{path:?}: its folder does not exist")))?;
                parent.join(full.file_name().expect("checked"))
            }
        };
        if !real.starts_with(&self.root) {
            return Err(Failure(format!(
                "{path:?} is outside the folder Playford works in ({})",
                self.root.display()
            )));
        }
        // A link inside the folder must lead to the same kind of file, so a score
        // name cannot be used to read or replace some other file.
        let real_ext = real
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !extensions.contains(&real_ext.as_str()) {
            return Err(Failure(format!(
                "{path:?} is a link to a file that is not a .{} file",
                extensions.join(" or .")
            )));
        }
        if real.exists() && !real.is_file() {
            return Err(Failure(format!("{path:?} is not a file")));
        }
        Ok(real)
    }

    /// Before a file's first save this session, copies it as it is to the backup
    /// folder: edits save at once and undo ends with the session, so this is the way
    /// back. A backup that cannot be made is said, and the save goes on.
    fn back_up(&mut self, p: &Path) {
        if self.backups.contains_key(p) {
            return;
        }
        let made = match (&self.backup_dir, p.exists()) {
            (Some(dir), true) => {
                let rel = p.strip_prefix(&self.root).unwrap_or(p);
                match files::back_up(dir, p, rel) {
                    Ok(to) => {
                        self.notes.push(format!(
                            "(the file as it was before this session is kept at {})",
                            report::safe(&to.display().to_string())
                        ));
                        Some(to)
                    }
                    Err(Failure(e)) => {
                        self.notes.push(format!("(no backup was made: {e})"));
                        None
                    }
                }
            }
            _ => None,
        };
        self.backups.insert(p.to_path_buf(), made);
    }

    /// Writes a file `resolve` gave, through the open root.
    fn write(&self, p: &Path, bytes: &[u8]) -> Result<(), Failure> {
        let rel = p
            .strip_prefix(&self.root)
            .map_err(|_| Failure(format!("{} is outside the folder", self.shown(p))))?;
        files::write_within(&self.root_dir, rel, bytes)
    }

    /// The path as the user sees it: relative to the root.
    fn shown(&self, p: &Path) -> String {
        report::safe(
            &p.strip_prefix(&self.root)
                .unwrap_or(p)
                .display()
                .to_string(),
        )
    }

    /// Opens a score (or notices it changed on disk), returning its path and a note
    /// if it was read again.
    fn load(&mut self, path: &str) -> Result<(PathBuf, Option<String>), Failure> {
        let p = self.resolve(path, &["ptf"])?;
        let bytes = files::read_limited(&p, ptf::MAX_DOCUMENT_BYTES)
            .map_err(|e| Failure(format!("{}: {e}", self.shown(&p))))?;
        let s = stamp(&bytes);
        if self.open.get(&p).is_some_and(|o| o.stamp == s) {
            return Ok((p, None));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| Failure(format!("{}: not UTF-8 text", self.shown(&p))))?;
        let doc = ptf::load(&text).map_err(|errs| {
            Failure(
                errs.iter()
                    .map(|e| report::ptf_error(&self.shown(&p), e))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })?;
        let note = self.open.contains_key(&p).then(|| {
            format!(
                "({} changed on disk, so it was read again; its undo history starts again)",
                self.shown(&p)
            )
        });
        self.open.insert(p.clone(), Open { doc, stamp: s });
        Ok((p, note))
    }

    fn doc(&self, p: &Path) -> &Document {
        &self.open[p].doc
    }

    fn save(&mut self, p: &Path) -> Result<(), Failure> {
        let text = ptf::save(&self.open[p].doc);
        self.back_up(p);
        self.write(p, text.as_bytes())?;
        self.open.get_mut(p).expect("open").stamp = stamp(text.as_bytes());
        Ok(())
    }

    /// Applies a transaction to an open score, or opens it as a preview, and says what
    /// changed. `locate` turns a refusal into a message.
    fn change(
        &mut self,
        p: &Path,
        note: Option<String>,
        tx: &Transaction,
        preview: bool,
        locate: impl Fn(&playford_core::CommandError) -> Failure,
        extra: impl FnOnce(&Score) -> Vec<String>,
    ) -> Result<String, Failure> {
        let mut out: Vec<String> = note.into_iter().collect();
        let doc = &mut self.open.get_mut(p).expect("open").doc;
        if preview {
            let id = doc.preview(tx).map_err(|e| locate(&e))?;
            out.push(preview_text(doc, id));
            return Ok(out.join("\n"));
        }
        let before = doc.score().clone();
        let applied = doc.apply(tx).map_err(|e| locate(&e))?;
        out.push(changes_text(&before, doc.score()));
        out.push(created_text(&applied.outputs));
        out.extend(extra(doc.score()));
        self.save(p)?;
        out.push(format!("saved {}", self.shown(p)));
        Ok(out
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

fn changes_text(before: &Score, after: &Score) -> String {
    let d = diff(before, after);
    if d.is_empty() {
        "no changes".into()
    } else {
        report::diff_text(before, after, &d)
    }
}

fn created_text(outputs: &[playford_core::CommandOutput]) -> String {
    let ids: Vec<String> = outputs
        .iter()
        .flat_map(|o| &o.created)
        .map(AnyId::to_string)
        .collect();
    if ids.is_empty() {
        String::new()
    } else {
        format!("created: {}", ids.join(" "))
    }
}

fn preview_text(doc: &Document, id: PreviewId) -> String {
    let p = doc.get_preview(id).expect("open");
    let d = doc.diff_preview(id).expect("open");
    let mut out = format!("preview {}: {}\n", id.0, report::safe(&p.label));
    let lines = report::diff_lines(doc.score(), &p.score, &d);
    if lines.is_empty() {
        out += "  no changes\n";
    }
    for l in lines {
        out += &format!("  {l}\n");
    }
    out += &format!(
        "Nothing is changed yet: use `previews` with action accept (preview {0}) to make the change, or reject to drop it.",
        id.0
    );
    out
}

fn describe_options(full: bool, concert: bool) -> DescribeOptions {
    DescribeOptions {
        verbosity: if full {
            Verbosity::Full
        } else {
            Verbosity::Brief
        },
        pitch: if concert {
            PitchSpelling::Concert
        } else {
            PitchSpelling::Written
        },
    }
}

fn bars(score: &Score, bars: &Option<String>) -> Result<Option<std::ops::Range<usize>>, Failure> {
    bars.as_deref()
        .map(|b| crate::bar_range(score, b))
        .transpose()
}

// ---------------------------------------------------------------------------
// Arguments
// ---------------------------------------------------------------------------

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Topic {
    /// How to work on a score with these tools. Start here.
    Workflow,
    /// The PTF text format, in full.
    Ptf,
    /// The JSON Schema of the commands `edit` runs.
    Commands,
    /// The voice-leading and range checks, by name (for `off`).
    Rules,
    /// The instrument table: IDs, ranges and transpositions.
    Instruments,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GuideArgs {
    topic: Topic,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewArgs {
    /// The score file to create, ending in .ptf.
    path: String,
    /// Part names, top to bottom. A name the instrument table knows ("Flute",
    /// "Clarinet in Bb", "Piano") gets its staves and transposition; add clefs after a
    /// colon to choose them ("Organ:treble,bass,bass").
    parts: Vec<String>,
    /// How many bars. Defaults to 4.
    #[serde(default)]
    bars: Option<u32>,
    /// The time signature, like "3/4". Defaults to 4/4.
    #[serde(default)]
    time: Option<String>,
    /// The key, like "D major" or "F# minor". Defaults to C major.
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    composer: Option<String>,
    /// Replace the file if it exists.
    #[serde(default)]
    overwrite: bool,
}

#[derive(Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Ids {
    /// No IDs: easiest to read.
    None,
    /// The IDs edits need (the default).
    #[default]
    Edit,
    /// Every ID.
    Full,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShowArgs {
    /// The score file (.ptf).
    path: String,
    /// Bars to show, as bar numbers: "5" or "5-12". All bars when left out.
    #[serde(default)]
    bars: Option<String>,
    /// Parts to show, by name. All parts when left out.
    #[serde(default)]
    parts: Vec<String>,
    #[serde(default)]
    ids: Ids,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DescribeArgs {
    /// The score file (.ptf).
    path: String,
    /// Bars to describe: "5" or "5-12". With neither bars, parts, event nor note, the
    /// whole score is described.
    #[serde(default)]
    bars: Option<String>,
    /// Parts to describe, by name.
    #[serde(default)]
    parts: Vec<String>,
    /// An event, by ID ("e12").
    #[serde(default)]
    event: Option<String>,
    /// A note, by ID ("n13").
    #[serde(default)]
    note: Option<String>,
    /// Say everything, not just what is needed to follow along.
    #[serde(default)]
    full: bool,
    /// Concert pitch for transposing parts, instead of written pitch.
    #[serde(default)]
    concert: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NavigateArgs {
    /// The score file (.ptf).
    path: String,
    /// The event to start from ("e12"). Leave out to start at the first event.
    #[serde(default)]
    from: Option<String>,
    /// Moves to make, in order.
    moves: Vec<Move>,
    #[serde(default)]
    full: bool,
    #[serde(default)]
    concert: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditArgs {
    /// The score file (.ptf).
    path: String,
    /// A command, a list of commands, or a transaction {"label", "commands"} (guide
    /// topic `commands` has the schema).
    commands: Value,
    /// Show what would change, without changing anything.
    #[serde(default)]
    preview: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChunkArgs {
    /// The score file (.ptf).
    path: String,
    /// PTF for some bars of some parts, as `show_score` writes them: those bars of
    /// those parts become exactly this.
    chunk: String,
    #[serde(default)]
    preview: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum PreviewAction {
    /// The open previews.
    List,
    /// What a preview would change, in words.
    Show,
    /// Make the change (the other previews are dropped).
    Accept,
    /// Drop it.
    Reject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PreviewArgs {
    /// The score file (.ptf).
    path: String,
    action: PreviewAction,
    /// The preview's number. Defaults to the latest.
    #[serde(default)]
    preview: Option<u64>,
    /// With show: say everything.
    #[serde(default)]
    full: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UndoArgs {
    /// The score file (.ptf).
    path: String,
    /// Redo instead of undo.
    #[serde(default)]
    redo: bool,
    /// How many steps. Defaults to 1.
    #[serde(default)]
    steps: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PathArgs {
    /// The score file (.ptf).
    path: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AiRunArgs {
    /// The score file (.ptf).
    path: String,
    /// The feature to run (see ai_features), such as "ask".
    feature: String,
    /// The feature's arguments, such as {"question": "..."} for ask.
    #[serde(default)]
    args: Option<serde_json::Map<String, Value>>,
    /// Only these bars: "5" or "5-12". All bars when left out.
    #[serde(default)]
    bars: Option<String>,
    /// For a feature that proposes a change: make it at once instead of opening a
    /// preview. A feature that offers several (suggest) needs `choose` with it.
    #[serde(default)]
    apply: bool,
    /// For a feature that offers several changes: the one to apply, from 1. Without
    /// `apply`, each one opens as a preview to compare; accept one and reject the
    /// others.
    #[serde(default)]
    choose: Option<usize>,
    /// Most tokens the run may use, in and out (default 200000).
    #[serde(default)]
    max_tokens: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AnalyzeArgs {
    /// The score file (.ptf).
    path: String,
    /// Bars to analyze: "5" or "5-12". All bars when left out.
    #[serde(default)]
    bars: Option<String>,
    /// Checks to turn off, by name (guide topic `rules`).
    #[serde(default)]
    off: Vec<String>,
    /// Checks to turn on that are off unless asked for, such as `awkward_leap`.
    #[serde(default)]
    on: Vec<String>,
    /// List every slice (each change in what sounds), not just the chords.
    #[serde(default)]
    slices: bool,
    /// Give JSON, with every slice and the IDs of every note.
    #[serde(default)]
    json: bool,
    /// Save the chords into the score as harmony spans, replacing the harmony those
    /// bars had (spans that agree are kept as they are).
    #[serde(default)]
    write: bool,
    /// With write: show what would change, without changing anything.
    #[serde(default)]
    preview: bool,
}

#[derive(Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Style {
    /// Three voices as chords in the upper staff, the bass in the lower.
    #[default]
    Keyboard,
    /// Soprano and alto in the upper staff, tenor and bass in the lower.
    Chorale,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct VoiceArgs {
    /// The score file (.ptf).
    path: String,
    /// The parts to voice into, highest first: two-staff parts take four voices,
    /// others one, up to eight in all.
    parts: Vec<String>,
    /// For a two-staff part.
    #[serde(default)]
    style: Style,
    /// Bars to voice: "5" or "5-12". All bars when left out.
    #[serde(default)]
    bars: Option<String>,
    /// Voice-leading rules to ignore, by name (guide topic `rules`).
    #[serde(default)]
    off: Vec<String>,
    /// Parts that sit out for some bars, each "Part: bars" ("Oboe: 5-8"). The lowest
    /// part still playing takes the bass.
    #[serde(default)]
    rests: Vec<String>,
    /// How parts play their chords: "Piano: alberti 8", "Horn: repeated 4", or a
    /// pattern alone for every part. Patterns: held (the default), repeated, broken,
    /// broken down, alberti, each with a note value. Broken and Alberti figures need
    /// a part with several voices (a piano's right hand); a one-voice part holds.
    #[serde(default)]
    patterns: Vec<String>,
    #[serde(default)]
    preview: bool,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Format {
    Musicxml,
    Midi,
    /// A picture of the score, engraved on Letter pages.
    Svg,
    /// The score engraved on Letter pages, ready to print.
    Pdf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportArgs {
    /// The score file (.ptf).
    path: String,
    /// The file to write (.musicxml, .xml, .mid, .midi, .svg or .pdf; SVG and PDF
    /// are engraved on Letter pages). Defaults to the score's
    /// name with the format's extension.
    #[serde(default)]
    output: Option<String>,
    /// Defaults to what the output's extension says, else MusicXML.
    #[serde(default)]
    format: Option<Format>,
    /// Replace the output file if it exists.
    #[serde(default)]
    overwrite: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportArgs {
    /// The MusicXML file (.musicxml or .xml).
    path: String,
    /// The score to write (.ptf). Defaults to the file's name with .ptf.
    #[serde(default)]
    output: Option<String>,
    /// Replace the output if it exists.
    #[serde(default)]
    overwrite: bool,
    /// List every loss, not just a summary of each kind.
    #[serde(default)]
    all: bool,
}

fn schema<T: JsonSchema>() -> Value {
    let mut v = serde_json::to_value(schemars::schema_for!(T)).expect("schema serializes");
    if let Some(o) = v.as_object_mut() {
        o.remove("$schema");
        o.remove("title");
    }
    v
}

fn args<T: DeserializeOwned>(v: Value) -> Result<T, Failure> {
    serde_json::from_value(v).map_err(|e| Failure(format!("bad arguments: {e}")))
}

// ---------------------------------------------------------------------------
// The tools
// ---------------------------------------------------------------------------

impl Playford {
    fn guide(&mut self, a: GuideArgs) -> Result<String, Failure> {
        Ok(match a.topic {
            Topic::Workflow if self.ai_left.is_some() => format!("{WORKFLOW}{AI_WORKFLOW}"),
            Topic::Workflow => WORKFLOW.to_string(),
            Topic::Ptf => PTF_GUIDE.to_string(),
            // Compact: the schema is for the agent, and indenting it added some 40%.
            Topic::Commands => serde_json::to_string(&playford_core::transaction_schema())
                .expect("schema serializes"),
            Topic::Rules => ops::rules_text(),
            Topic::Instruments => ops::instruments_text(),
        })
    }

    fn new_score(&mut self, a: NewArgs) -> Result<String, Failure> {
        let p = self.resolve(&a.path, &["ptf"])?;
        if p.exists() && !a.overwrite {
            return Err(Failure(format!(
                "{} already exists (set overwrite to replace it)",
                self.shown(&p)
            )));
        }
        let doc = ops::new_score(
            &a.parts,
            a.bars.unwrap_or(4),
            a.time.as_deref().unwrap_or("4/4"),
            a.key.as_deref().unwrap_or("C major"),
            a.title.as_deref(),
            a.composer.as_deref(),
        )?;
        let text = ptf::write(doc.score(), &WriteOptions::default());
        self.open.insert(p.clone(), Open { doc, stamp: 0 });
        self.save(&p)?;
        Ok(format!("created {}:\n{text}", self.shown(&p)))
    }

    fn show(&mut self, a: ShowArgs) -> Result<String, Failure> {
        let (p, note) = self.load(&a.path)?;
        let score = self.doc(&p).score();
        let opts = WriteOptions {
            ids: match a.ids {
                Ids::None => IdMode::None,
                Ids::Edit => IdMode::Edit,
                Ids::Full => IdMode::Full,
            },
            parts: crate::part_ids(score, &a.parts)?,
            measures: bars(score, &a.bars)?,
            ..WriteOptions::default()
        };
        let text = ptf::write(score, &opts);
        Ok(note.map_or(text.clone(), |n| format!("{n}\n{text}")))
    }

    fn describe(&mut self, a: DescribeArgs) -> Result<String, Failure> {
        let (p, _) = self.load(&a.path)?;
        let score = self.doc(&p).score();
        let ask = look::Ask {
            bars: bars(score, &a.bars)?,
            parts: crate::part_ids(score, &a.parts)?,
            event: a.event,
            note: a.note,
            json: false,
        };
        look::describe_cmd(score, ask, describe_options(a.full, a.concert))
    }

    fn navigate(&mut self, a: NavigateArgs) -> Result<String, Failure> {
        let (p, _) = self.load(&a.path)?;
        let score = self.doc(&p).score();
        let opts = describe_options(a.full, a.concert);
        let mut at = match &a.from {
            Some(e) => {
                let id = EventId(look::parse_id(e, 'e')?);
                score
                    .event(id)
                    .map(|_| id)
                    .ok_or_else(|| Failure(format!("event {e} does not exist")))?
            }
            None => (0..score.measure_count())
                .find_map(|i| {
                    let m = score.measure_id_at(i)?;
                    score
                        .staves()
                        .find_map(|s| score.voice(s.id, m, 1).and_then(|v| v.front().copied()))
                })
                .ok_or_else(|| Failure("the score has no music".into()))?,
        };
        let mut out = Vec::new();
        for (i, m) in a.moves.iter().enumerate() {
            match navigate(score, at, *m) {
                Some(next) => at = next,
                None => {
                    out.push(format!(
                        "move {} ({}) goes nowhere from here; stopped",
                        i + 1,
                        serde_json::to_value(m).expect("serializes")
                    ));
                    break;
                }
            }
        }
        let d = describe_event(score, at, opts).expect("exists");
        out.push(format!("{at}: {}", d.text(opts.verbosity, None)));
        Ok(out.join("\n"))
    }

    fn edit(&mut self, a: EditArgs) -> Result<String, Failure> {
        let tx = files::parse_transaction(&a.commands.to_string(), "commands")?;
        let (p, note) = self.load(&a.path)?;
        self.change(&p, note, &tx, a.preview, fail, |_| Vec::new())
    }

    fn apply_chunk(&mut self, a: ChunkArgs) -> Result<String, Failure> {
        let (p, note) = self.load(&a.path)?;
        let ch = ptf::chunk(self.doc(&p).score(), &a.chunk).map_err(|errs| {
            Failure(
                errs.iter()
                    .map(|e| report::ptf_error("chunk", e))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })?;
        let locate =
            |e: &playford_core::CommandError| Failure(report::ptf_error("chunk", &ch.locate(e)));
        self.change(&p, note, &ch.transaction, a.preview, locate, |_| Vec::new())
    }

    fn previews(&mut self, a: PreviewArgs) -> Result<String, Failure> {
        let (p, note) = self.load(&a.path)?;
        let mut out: Vec<String> = note.into_iter().collect();
        let doc = &self.open[&p].doc;
        let pick = |n: Option<u64>| -> Result<PreviewId, Failure> {
            match n {
                Some(n) => doc
                    .get_preview(PreviewId(n))
                    .map(|p| p.id)
                    .ok_or_else(|| Failure(format!("there is no preview {n}"))),
                None => doc
                    .previews()
                    .map(|p| p.id)
                    .max()
                    .ok_or_else(|| Failure("no previews are open".into())),
            }
        };
        match a.action {
            PreviewAction::List => {
                let list: Vec<_> = doc.previews().collect();
                if list.is_empty() {
                    out.push("no previews are open".into());
                }
                for pr in list {
                    let stale = if doc.is_current(pr.id) {
                        ""
                    } else {
                        " (out of date: the score changed since)"
                    };
                    out.push(format!("{}: {}{stale}", pr.id.0, report::safe(&pr.label)));
                }
            }
            PreviewAction::Show => {
                let id = pick(a.preview)?;
                let pr = doc.get_preview(id).expect("picked");
                let d = doc.diff_preview(id).expect("picked");
                let opts = describe_options(a.full, false);
                out.push(report::safe(&playford_core::describe_diff(
                    doc.score(),
                    &pr.score,
                    &d,
                    opts,
                )));
            }
            PreviewAction::Accept => {
                let id = pick(a.preview)?;
                let doc = &mut self.open.get_mut(&p).expect("open").doc;
                let before = doc.score().clone();
                let applied = doc.accept_preview(id).map_err(|e| fail(&e))?;
                out.push(format!("accepted: {}", report::safe(&applied.label)));
                out.push(changes_text(&before, doc.score()));
                out.push(created_text(&applied.outputs));
                self.save(&p)?;
                out.push(format!("saved {}", self.shown(&p)));
            }
            PreviewAction::Reject => {
                let id = pick(a.preview)?;
                let doc = &mut self.open.get_mut(&p).expect("open").doc;
                doc.reject_preview(id).map_err(|e| fail(&e))?;
                out.push(format!("rejected preview {}", id.0));
            }
        }
        Ok(out
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn undo(&mut self, a: UndoArgs) -> Result<String, Failure> {
        let (p, note) = self.load(&a.path)?;
        let mut out: Vec<String> = note.into_iter().collect();
        let doc = &mut self.open.get_mut(&p).expect("open").doc;
        let before = doc.score().clone();
        let verb = if a.redo { "redo" } else { "undo" };
        for _ in 0..a.steps.unwrap_or(1).max(1) {
            let step = if a.redo { doc.redo() } else { doc.undo() };
            match step {
                Ok(label) => out.push(format!("{verb}: {}", report::safe(&label))),
                Err(e) if out.is_empty() => return Err(fail(&e)),
                Err(_) => break,
            }
        }
        out.push(changes_text(&before, doc.score()));
        self.save(&p)?;
        out.push(format!("saved {}", self.shown(&p)));
        Ok(out.join("\n"))
    }

    fn check(&mut self, a: PathArgs) -> Result<String, Failure> {
        let (p, note) = self.load(&a.path)?;
        let doc = self.doc(&p);
        let s = doc.score();
        let mut out: Vec<String> = note.into_iter().collect();
        let problems = playford_core::validate(s);
        if problems.is_empty() {
            out.push(format!(
                "{}: ok: {} part(s), {} staff(s), {} bar(s), {} event(s)",
                self.shown(&p),
                s.part_count(),
                s.staves().count(),
                s.measure_count(),
                s.event_count()
            ));
        }
        for v in problems {
            out.push(format!("invalid: {}", report::safe(&v.message)));
        }
        let done: Vec<&str> = doc.undo_labels().collect();
        let undone: Vec<&str> = doc.redo_labels().collect();
        if !done.is_empty() || !undone.is_empty() {
            out.push("history (oldest first):".into());
        }
        for (i, l) in done.iter().enumerate() {
            out.push(format!("  {}. {}", i + 1, report::safe(l)));
        }
        for l in undone {
            out.push(format!("  (undone) {}", report::safe(l)));
        }
        let previews = doc.previews().count();
        if previews > 0 {
            out.push(format!("{previews} preview(s) open"));
        }
        Ok(out.join("\n"))
    }

    fn analyze(&mut self, a: AnalyzeArgs) -> Result<String, Failure> {
        let (p, _) = self.load(&a.path)?;
        let score = self.doc(&p).score();
        let opts = playford_theory::Options {
            bars: bars(score, &a.bars)?,
            rules: ops::rules(&a.off, &a.on)?,
            ..Default::default()
        };
        if a.write {
            let tx = ops::write_chords(score, &opts)?;
            return self.change(&p, None, &tx, a.preview, fail, |_| Vec::new());
        }
        let analysis = playford_theory::analyze(score, &opts);
        Ok(if a.json {
            serde_json::to_string_pretty(&analysis).expect("analysis serializes")
        } else {
            report::safe_lines(&analysis.text(a.slices))
        })
    }

    fn voice(&mut self, a: VoiceArgs) -> Result<String, Failure> {
        let (p, _) = self.load(&a.path)?;
        let score = self.doc(&p).score();
        let range = bars(score, &a.bars)?;
        let plan = ops::plan_voice(
            score,
            &a.parts,
            matches!(a.style, Style::Chorale),
            range,
            ops::rules(&a.off, &[])?,
            &a.rests,
            &a.patterns,
        )?;
        let tx = plan.transaction.clone();
        let mut text = self.change(&p, None, &tx, a.preview, fail, |after| {
            ops::voice_checks(after, &plan)
        })?;
        for n in &plan.notes {
            text += &format!("\n{n}");
        }
        Ok(text)
    }

    fn export(&mut self, a: ExportArgs) -> Result<String, Failure> {
        let (p, _) = self.load(&a.path)?;
        let format = a.format.map(|f| match f {
            Format::Musicxml => files::Format::Musicxml,
            Format::Midi => files::Format::Midi,
            Format::Svg => files::Format::Svg,
            Format::Pdf => files::Format::Pdf,
        });
        let out = match &a.output {
            Some(o) => self.resolve(o, &["musicxml", "xml", "mid", "midi", "svg", "pdf"])?,
            None => {
                let ext = match format {
                    Some(files::Format::Midi) => "mid",
                    Some(files::Format::Svg) => "svg",
                    Some(files::Format::Pdf) => "pdf",
                    _ => "musicxml",
                };
                let derived = p.with_extension(ext);
                self.resolve(&derived.to_string_lossy(), &[ext])?
            }
        };
        if out.exists() && !a.overwrite {
            return Err(Failure(format!(
                "{} already exists (set overwrite to replace it, or choose another output)",
                self.shown(&out)
            )));
        }
        let format = format
            .or_else(|| files::Format::of_path(&out.to_string_lossy()))
            .unwrap_or(files::Format::Musicxml);
        if out == p {
            return Err(Failure(format!(
                "{}: that is the score itself; choose another output",
                self.shown(&out)
            )));
        }
        let bytes = files::render(self.doc(&p), &self.shown(&p), format, None, None)?;
        self.write(&out, &bytes)?;
        Ok(format!("wrote {}", self.shown(&out)))
    }

    fn ai_features(&mut self, _: NoArgs) -> Result<String, Failure> {
        Ok(ops::features_text())
    }

    fn ai_run(&mut self, a: AiRunArgs) -> Result<String, Failure> {
        let left = self.ai_left.unwrap_or(0);
        if left == 0 {
            return Err(Failure(
                "this session's AI token budget is used up (restart the server, or raise --ai-budget)".into(),
            ));
        }
        let several = playford_ai::feature::find(&a.feature)
            .map_err(|e| Failure(e.to_string()))?
            .info()
            .alternatives;
        if several && a.apply && a.choose.is_none() {
            return Err(Failure(format!(
                "{} offers several changes: give choose with apply, or leave apply out to open each as a preview",
                a.feature
            )));
        }
        if a.choose == Some(0) {
            return Err(Failure("choose counts from 1".into()));
        }
        let (p, note) = self.load(&a.path)?;
        let range = bars(self.doc(&p).score(), &a.bars)?;
        if self.provider.is_none() {
            let built = playford_ai::ProviderConfig::default()
                .with_env()
                .and_then(|c| c.build())
                .map_err(|e| Failure(e.to_string()))?;
            self.provider = Some(built);
        }
        let provider = self.provider.as_deref().expect("made above");
        let args = Value::Object(a.args.unwrap_or_default());
        let mut spent = 0;
        let run = ops::ai_run(
            provider,
            self.doc(&p).score(),
            &a.feature,
            args,
            range,
            a.max_tokens.unwrap_or(ops::DEFAULT_BUDGET).min(left),
            &mut spent,
            false,
        );
        self.ai_left = Some(left.saturating_sub(spent));
        let (outcome, usage) = run?;
        let mut text = report::safe_lines(&outcome.text);
        if let Some(data) = &outcome.data
            && outcome.transaction.is_none()
        {
            // Compose's plan, to edit and pass back as an argument.
            text += &format!(
                "\n\nAs data:\n{}",
                serde_json::to_string_pretty(data).expect("serializes")
            );
        }
        let mut note = note;
        if let Some(tx) = &outcome.transaction {
            text += "\n";
            text += &self.change(&p, note.take(), tx, !a.apply, fail, |_| Vec::new())?;
        }
        let alts = &outcome.alternatives;
        if let Some(n) = a.choose.filter(|_| !alts.is_empty()) {
            let alt = alts.get(n - 1).ok_or_else(|| {
                Failure(format!("choose is {n}, but there are only {}", alts.len()))
            })?;
            text += "\n";
            text += &self.change(&p, note.take(), &alt.transaction, !a.apply, fail, |_| {
                Vec::new()
            })?;
        } else if !alts.is_empty() {
            for (i, alt) in alts.iter().enumerate() {
                text += &format!("\n{}. {}\n", i + 1, report::safe(&alt.title));
                text += &self.change(&p, note.take(), &alt.transaction, true, fail, |_| {
                    Vec::new()
                })?;
            }
            text += "\nAccept one of these previews and reject the others.";
        }
        Ok(format!("{}\n{usage}", text.trim_end()))
    }

    fn import(&mut self, a: ImportArgs) -> Result<String, Failure> {
        let src = self.resolve(&a.path, &["musicxml", "xml"])?;
        let out = match &a.output {
            Some(o) => self.resolve(o, &["ptf"])?,
            None => self.resolve(&src.with_extension("ptf").to_string_lossy(), &["ptf"])?,
        };
        if out.exists() && !a.overwrite {
            return Err(Failure(format!(
                "{} already exists (set overwrite to replace it, or choose another output)",
                self.shown(&out)
            )));
        }
        let bytes = files::read_limited(&src, files::MAX_IMPORT)
            .map_err(|e| Failure(format!("{}: {e}", self.shown(&src))))?;
        let (doc, note, _) = ops::import(&self.shown(&src), &bytes, a.all)?;
        self.open.insert(out.clone(), Open { doc, stamp: 0 });
        self.save(&out)?;
        Ok(format!("{note}\nwrote {}", self.shown(&out)))
    }
}

/// One tool: its listing, and how to run it.
struct Tool {
    info: ToolInfo,
    run: fn(&mut Playford, Value) -> Result<String, Failure>,
}

macro_rules! tool {
    ($name:literal, $title:literal, $args:ty, $method:ident, read_only: $ro:expr, destructive: $de:expr, $desc:expr) => {
        Tool {
            info: ToolInfo {
                name: $name,
                title: $title,
                description: $desc.to_string(),
                input_schema: schema::<$args>(),
                read_only: $ro,
                destructive: $de,
                // A model, or (for a PDF) Playford's font mirror.
                open_world: matches!($name, "ai_run" | "export"),
            },
            run: |p, v| p.$method(args::<$args>(v)?),
        }
    };
}

fn tools() -> Vec<Tool> {
    vec![
        tool!("guide", "Guide", GuideArgs, guide, read_only: true, destructive: false,
            "How to use these tools (topic workflow: start here), the PTF music format, the JSON schema of edit commands, the checks, and the instrument table."),
        tool!("new_score", "New score", NewArgs, new_score, read_only: false, destructive: true,
            "Create a score file with parts, bars, a time signature and a key, all rests."),
        tool!("show_score", "Show score", ShowArgs, show, read_only: true, destructive: false,
            "Print a score, or some bars and parts of it, as PTF text, with the IDs edits need."),
        tool!("describe", "Describe", DescribeArgs, describe, read_only: true, destructive: false,
            "Say a score, some bars, an event or a note in words, as a screen reader would."),
        tool!("navigate", "Navigate", NavigateArgs, navigate, read_only: true, destructive: false,
            "Move from an event (next, previous, next_bar, staff_down, part_up, ...) and say the event it lands on, with its ID."),
        tool!("edit", "Edit", EditArgs, edit, read_only: false, destructive: true,
            "Run JSON edit commands on a score, together as one undoable step, and say what changed. Saved at once; preview: true only shows."),
        tool!("apply_chunk", "Apply PTF chunk", ChunkArgs, apply_chunk, read_only: false, destructive: true,
            "Make some bars of some parts say exactly what a PTF chunk says (as show_score writes it). The easiest way to write or rewrite music."),
        tool!("previews", "Previews", PreviewArgs, previews, read_only: false, destructive: true,
            "List, show, accept or reject the previews made with preview: true."),
        tool!("undo", "Undo", UndoArgs, undo, read_only: false, destructive: true,
            "Undo (or redo) the last changes made in this session."),
        tool!("check_score", "Check score", PathArgs, check, read_only: true, destructive: false,
            "Validate a score, count what is in it, and list its undo history and open previews."),
        tool!("analyze", "Analyze", AnalyzeArgs, analyze, read_only: false, destructive: true,
            "The key and key regions, the chord at each change (symbol and Roman numeral), and voice-leading and range checks. write: true saves the chords as harmony spans."),
        tool!("voice", "Voice harmony", VoiceArgs, voice, read_only: false, destructive: true,
            "Realize the score's harmony spans as notes in any parts, up to eight voices: a two-staff part takes four (chords over a bass, or chorale style), others one in their instrument's range, under and around a melody in other parts. Replaces what those staves held in those bars."),
        tool!("export", "Export", ExportArgs, export, read_only: false, destructive: true,
            "Write the score as MusicXML (for other notation programs), as a MIDI file, or engraved on Letter pages as SVG or PDF. For text in a script the computer has no font for, a PDF may download the Noto font for it from Playford's font mirror (fonts.playford.app) once; PLAYFORD_FONT_DOWNLOADS=0 turns that off."),
        tool!("ai_features", "AI features", NoArgs, ai_features, read_only: true, destructive: false,
            "List the AI features ai_run can run, and their arguments."),
        tool!("ai_run", "Run AI feature", AiRunArgs, ai_run, read_only: false, destructive: true,
            "Run an AI feature on a score (ai_features lists them and their arguments): it asks a language model, with the score and Playford's analysis as context. `ask` answers a question (args: {question}); others analyze, harmonize, suggest bars or compose. Changes are previews unless apply: true."),
        tool!("import_musicxml", "Import MusicXML", ImportArgs, import, read_only: false, destructive: true,
            "Read a MusicXML file into a new PTF score, listing what could not be kept."),
    ]
}

impl Playford {
    fn offered(&self) -> Vec<Tool> {
        tools()
            .into_iter()
            .filter(|t| self.ai_left.is_some() || !t.info.name.starts_with("ai_"))
            .collect()
    }
}

impl Server for Playford {
    fn name(&self) -> &str {
        "playford"
    }

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn instructions(&self) -> String {
        INSTRUCTIONS.to_string()
    }

    fn tools(&self) -> Vec<ToolInfo> {
        self.offered().into_iter().map(|t| t.info).collect()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Option<ToolResult> {
        let tool = self.offered().into_iter().find(|t| t.info.name == name)?;
        let result = (tool.run)(self, arguments);
        let notes: String = self.notes.drain(..).map(|n| format!("\n{n}")).collect();
        Some(match result {
            Ok(text) => ToolResult::ok(text + &notes),
            Err(Failure(msg)) => ToolResult::error(msg + &notes),
        })
    }
}
