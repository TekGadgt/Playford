//! Playford's engine as WebAssembly, for the "Try it" demo on playford.app.
//!
//! One score at a time, in memory: load PTF text, then read, analyze, voice, move
//! through it, undo and redo, and export it. Every method returns the text the
//! command line prints for the same thing, word for word, because both get it from
//! `playford-session`:
//!
//! | Method | Command line |
//! |---|---|
//! | `new Playford(text, name)` | `playford check NAME` |
//! | `show()` | `playford show NAME` |
//! | `describe(bars, part, full, concert)` | `playford describe NAME [--bars B] [--part P] [--full] [--concert]` |
//! | `analyze(bars)` | `playford analyze NAME [--bars B]`, or `analyze [B]` in `playford shell` |
//! | `voice(parts, chorale, bars)` | `voice [chorale] [B] P, P` in `playford shell` |
//! | `move(command)` | `where`, `next`, `prev`, `next bar`, `prev bar`, `up`, `down` (and the shell's other moves) |
//! | `undo()`, `redo()` | `undo`, `redo` in `playford shell` |
//! | `musicxml()`, `midi()` | `playford export NAME` (`-o NAME.mid` for MIDI) |
//!
//! `show`, `describe` and the first `analyze` match the one-shot commands on the
//! file as loaded; after a change they describe the score as changed, as the shell
//! does. Errors are thrown as a [`Problem`]: the text the CLI prints, and for PTF
//! errors each one's line, column and bar.
//!
//! Nothing may panic, since a panic in WebAssembly cannot be caught and stops the
//! engine: every input is checked and comes back as an error. PTF text is limited to
//! [`MAX_TEXT`].

use playford_io::ptf::{self, PtfError, WriteOptions};
use playford_session::{Failure, Session, check_text, look, part_ids, report};
use wasm_bindgen::prelude::*;

/// The most PTF text the demo loads: 1 MiB, thousands of bars, well past any score
/// typed into a web page, while keeping memory and the time each step takes small.
pub const MAX_TEXT: usize = 1 << 20;

/// What went wrong: `text` as the CLI prints it, and for PTF errors, each one on its
/// own so a page can point at the line.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Problem {
    text: String,
    errors: Vec<PtfProblem>,
}

#[wasm_bindgen]
impl Problem {
    /// The whole message, as the CLI prints it (several lines for several errors).
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        self.text.clone()
    }

    /// Each PTF error on its own (empty for other problems).
    #[wasm_bindgen(getter)]
    pub fn errors(&self) -> Vec<PtfProblem> {
        self.errors.clone()
    }
}

impl From<Failure> for Problem {
    fn from(Failure(msg): Failure) -> Problem {
        Problem {
            text: report::safe_lines(&msg),
            errors: Vec::new(),
        }
    }
}

/// One error in PTF text.
#[wasm_bindgen]
#[derive(Clone, Debug)]
pub struct PtfProblem {
    line: Option<u32>,
    column: Option<u32>,
    bar: Option<i32>,
    message: String,
    hint: Option<String>,
    text: String,
}

#[wasm_bindgen]
impl PtfProblem {
    /// 1-based line, if the error has one place.
    #[wasm_bindgen(getter)]
    pub fn line(&self) -> Option<u32> {
        self.line
    }

    /// 1-based column, in characters.
    #[wasm_bindgen(getter)]
    pub fn column(&self) -> Option<u32> {
        self.column
    }

    /// The bar number, for errors in the music.
    #[wasm_bindgen(getter)]
    pub fn bar(&self) -> Option<i32> {
        self.bar
    }

    #[wasm_bindgen(getter)]
    pub fn message(&self) -> String {
        self.message.clone()
    }

    /// How to fix it, when there is a hint.
    #[wasm_bindgen(getter)]
    pub fn hint(&self) -> Option<String> {
        self.hint.clone()
    }

    /// The error as the CLI prints it: `NAME:LINE:COLUMN: bar N: message`, then the
    /// hint.
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        self.text.clone()
    }
}

fn ptf_problems(name: &str, errs: &[PtfError]) -> Problem {
    let Failure(text) = playford_session::ptf_errors(name, errs);
    let small = |n: Option<usize>| n.and_then(|n| u32::try_from(n).ok());
    Problem {
        text: report::safe_lines(&text),
        errors: errs
            .iter()
            .map(|e| PtfProblem {
                line: small(e.line),
                column: small(e.column),
                bar: e.bar.and_then(|b| i32::try_from(b).ok()),
                message: report::safe(&e.message),
                hint: e.hint.as_deref().map(report::safe),
                text: report::safe_lines(&report::ptf_error(name, e)),
            })
            .collect(),
    }
}

/// One score being worked on.
#[wasm_bindgen]
pub struct Playford {
    work: Session,
    name: String,
}

#[wasm_bindgen]
impl Playford {
    /// Loads PTF text. `name` is what messages call it (default `score.ptf`).
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str, name: Option<String>) -> Result<Playford, Problem> {
        let name = name.unwrap_or_else(|| "score.ptf".into());
        if text.len() > MAX_TEXT {
            return Err(Failure(format!(
                "{}: the score is {} bytes; this demo takes up to {MAX_TEXT} (1 MiB)",
                report::safe(&name),
                text.len()
            ))
            .into());
        }
        let doc = ptf::load(text).map_err(|errs| ptf_problems(&name, &errs))?;
        Ok(Playford {
            work: Session::new(doc),
            name,
        })
    }

    /// What `playford check` says: the parts, staves, bars and events.
    pub fn check(&self) -> String {
        check_text(&self.name, self.work.doc().score())
    }

    /// The score as PTF without IDs.
    pub fn show(&self) -> String {
        ptf::write(self.work.doc().score(), &WriteOptions::default())
    }

    /// The score, some bars ("5" or "5-12") or a part, in words; in full, a bar to a
    /// line. Transposing parts at written pitch unless `concert`.
    pub fn describe(
        &self,
        bars: Option<String>,
        part: Option<String>,
        full: bool,
        concert: bool,
    ) -> Result<String, Problem> {
        let score = self.work.doc().score();
        let opts = playford_core::DescribeOptions {
            verbosity: if full {
                playford_core::Verbosity::Full
            } else {
                playford_core::Verbosity::Brief
            },
            pitch: if concert {
                playford_core::PitchSpelling::Concert
            } else {
                playford_core::PitchSpelling::Written
            },
        };
        let ask = look::Ask {
            bars: bars
                .map(|b| playford_session::bar_range(score, &b))
                .transpose()?,
            parts: part_ids(score, &part.into_iter().collect::<Vec<_>>())?,
            event: None,
            note: None,
            json: false,
        };
        Ok(report::safe_lines(&look::describe_cmd(score, ask, opts)?))
    }

    /// The key, chords and checks, in some bars ("5" or "5-12") or all.
    pub fn analyze(&self, bars: Option<String>) -> Result<String, Problem> {
        Ok(self.work.analyze(bars.as_deref())?)
    }

    /// Voices the harmony into the parts named, highest first: what changed, then
    /// a line for anything the voicer could not do and anything the checks found.
    /// `chorale` voices a two-staff part in four parts instead of as a keyboard
    /// accompaniment.
    pub fn voice(
        &mut self,
        parts: Vec<String>,
        chorale: bool,
        bars: Option<String>,
    ) -> Result<String, Problem> {
        let (changes, notes) = self.work.voice(&parts, chorale, bars.as_deref())?;
        Ok(std::iter::once(changes)
            .chain(notes)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Moves or reads, as `playford shell` does: `where`, `next`, `prev`,
    /// `next bar`, `prev bar`, `up`, `down`, and the shell's other moves (`go 3`,
    /// `start`, `next part`, ...). Says where it lands.
    #[wasm_bindgen(js_name = "move")]
    pub fn move_(&mut self, command: &str) -> Result<String, Problem> {
        let line = command.trim();
        let (verb, arg) = match line.split_once(char::is_whitespace) {
            Some((v, a)) => (v, a.trim()),
            None => (line, ""),
        };
        match self.work.step(verb, arg) {
            Some(said) => Ok(said?),
            None => Err(Failure(format!(
                "{:?} is not a move; try where, next, prev, next bar, prev bar, up or down",
                report::safe(line)
            ))
            .into()),
        }
    }

    /// Steps back: "undo: LABEL", then what changed.
    pub fn undo(&mut self) -> Result<String, Problem> {
        Ok(self.work.undo()?)
    }

    /// Steps forward again: "redo: LABEL", then what changed.
    pub fn redo(&mut self) -> Result<String, Problem> {
        Ok(self.work.redo()?)
    }

    /// Whether there is a step to undo.
    #[wasm_bindgen(getter, js_name = "canUndo")]
    pub fn can_undo(&self) -> bool {
        self.work.doc().undo_labels().next().is_some()
    }

    /// Whether there is a step to redo.
    #[wasm_bindgen(getter, js_name = "canRedo")]
    pub fn can_redo(&self) -> bool {
        self.work.doc().redo_labels().next().is_some()
    }

    /// The score as MusicXML 4.0.
    pub fn musicxml(&self) -> Result<String, Problem> {
        Ok(playford_session::musicxml(
            self.work.doc().score(),
            &self.name,
        )?)
    }

    /// The score as a standard MIDI file.
    pub fn midi(&self) -> Vec<u8> {
        playford_session::midi(self.work.doc().score())
    }
}
