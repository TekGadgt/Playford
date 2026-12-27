//! `playford shell`: an interactive session on one score that keeps undo history and
//! previews between steps. One command per line; it also reads a script from standard
//! input, so it can be driven by other programs and tests.

use std::io::{self, BufRead, IsTerminal, Write};

use playford_core::{PreviewId, Score, Transaction, validate};
use playford_io::ptf::{self, IdMode, WriteOptions};

use crate::files::{self, Failure};
use crate::look;
use crate::report;
use playford_session::Session as Work;

const HELP: &str = "\
Commands:
  show [BARS] [PART]   print the score as PTF, e.g. `show`, `show 5-8`, `show 1 Flute`
  ids none|edit|full   which IDs `show` prints (now: {ids})
  run JSON             apply a command, a list of commands or a transaction
  run @FILE            the same, from a JSON file
  run                  the same, from the following lines up to a line with only `.`
  preview JSON|@FILE   like run, but open a preview instead of applying
  apply FILE           open a PTF chunk as a preview and print what it would change
  apply                the same, from the following lines up to a line with only `.`
  previews             list open previews
  changes [N] [full] [concert]
                       say in words what preview N (default: the latest) would change
  accept [N]           apply preview N (default: the latest); the others are discarded
  reject [N]           discard preview N (default: the latest)
  voice [chorale] [BARS] PART[, PART]
                       voice the harmony into the parts, as `playford voice` does,
                       e.g. `voice Piano`, `voice chorale 1-4 Piano`
  analyze [BARS]       the key, chords and checks, as `playford analyze` prints them
  undo, redo           step back or forward
  history              list the steps that can be undone and redone
  check                validate the score and count what is in it
  save [FILE]          save (to FILE, which becomes the file being edited)
  export [FILE]        write the score as MusicXML, or MIDI for a .mid file
                       (default: its name, .musicxml)
  quit                 leave; asks again if there are unsaved changes
  help                 this list

{nav}";

pub struct Session {
    path: String,
    work: Work,
    saved_version: u64,
    ids: IdMode,
    quit_warned: bool,
}

/// Where the session reads lines from: blocks after `run` and `apply` come from the same
/// input.
struct Input<R: BufRead> {
    lines: io::Lines<R>,
    interactive: bool,
}

impl<R: BufRead> Input<R> {
    fn line(&mut self, prompt: &str) -> Option<String> {
        if self.interactive {
            print!("{prompt}");
            let _ = io::stdout().flush();
        }
        self.lines.next().and_then(Result::ok)
    }

    /// Lines up to (not including) a line holding only `.`.
    fn block(&mut self) -> String {
        let mut out = String::new();
        while let Some(l) = self.line("... ") {
            if l.trim() == "." {
                break;
            }
            out.push_str(&l);
            out.push('\n');
        }
        out
    }
}

enum Flow {
    Continue,
    Quit,
}

impl Session {
    pub fn open(path: &str) -> Result<Self, Failure> {
        let doc = files::load(path)?;
        Ok(Session {
            path: path.to_string(),
            saved_version: doc.version(),
            work: Work::new(doc),
            ids: IdMode::None,
            quit_warned: false,
        })
    }

    fn dirty(&self) -> bool {
        self.work.doc().version() != self.saved_version
    }

    /// Runs the session over standard input. Returns whether every command succeeded.
    pub fn run_stdin(mut self) -> bool {
        let stdin = io::stdin();
        let interactive = stdin.is_terminal();
        let mut input = Input {
            lines: stdin.lock().lines(),
            interactive,
        };
        if interactive {
            println!(
                "Editing {}. Type `help` for commands, `quit` to leave.",
                report::safe(&self.path)
            );
        }
        let mut ok = true;
        while let Some(line) = input.line("> ") {
            match self.step(&line, &mut input) {
                Ok(Flow::Continue) => {}
                Ok(Flow::Quit) => return ok,
                Err(Failure(msg)) => {
                    eprintln!("{}", report::safe_lines(&msg));
                    ok = false;
                }
            }
        }
        if self.dirty() {
            eprintln!(
                "note: {} has unsaved changes, which were not saved",
                report::safe(&self.path)
            );
        }
        ok
    }

    fn step<R: BufRead>(&mut self, line: &str, input: &mut Input<R>) -> Result<Flow, Failure> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return Ok(Flow::Continue);
        }
        let (verb, arg) = match line.split_once(char::is_whitespace) {
            Some((v, a)) => (v, a.trim()),
            None => (line, ""),
        };
        if verb != "quit" && verb != "exit" {
            self.quit_warned = false;
        }
        if let Some(said) = self.work.work(verb, arg) {
            println!("{}", said?);
            return Ok(Flow::Continue);
        }
        if let Some(said) = self.work.step(verb, arg) {
            println!("{}", said?);
            return Ok(Flow::Continue);
        }
        match verb {
            "help" | "?" => {
                let ids = match self.ids {
                    IdMode::None => "none",
                    IdMode::Edit => "edit",
                    IdMode::Full => "full",
                };
                println!(
                    "{}",
                    HELP.replace("{ids}", ids).replace("{nav}", look::NAV_HELP)
                );
            }
            "show" => self.show(arg)?,
            "ids" => {
                self.ids = match arg {
                    "none" => IdMode::None,
                    "edit" => IdMode::Edit,
                    "full" => IdMode::Full,
                    _ => return Err(Failure("ids takes none, edit or full".into())),
                }
            }
            "run" | "preview" => {
                let text = self.json_arg(arg, input)?;
                let tx = files::parse_transaction(&text, verb)?;
                if verb == "run" {
                    self.apply(&tx)?;
                } else {
                    let id = self
                        .work
                        .doc_mut()
                        .preview(&tx)
                        .map_err(|e| Failure(report::command_error(&e)))?;
                    self.print_preview(id);
                }
            }
            "apply" => {
                let (text, source) = if arg.is_empty() {
                    (input.block(), "chunk".to_string())
                } else {
                    (files::read_text(arg)?, arg.to_string())
                };
                let ch = ptf::chunk(self.work.doc().score(), &text).map_err(|errs| {
                    Failure(
                        errs.iter()
                            .map(|e| report::ptf_error(&source, e))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )
                })?;
                let id = self
                    .work
                    .doc_mut()
                    .preview(&ch.transaction)
                    .map_err(|e| Failure(report::ptf_error(&source, &ch.locate(&e))))?;
                self.print_preview(id);
            }
            "previews" => {
                let list: Vec<_> = self.work.doc().previews().collect();
                if list.is_empty() {
                    println!("no previews open");
                }
                for p in list {
                    let stale = if self.work.doc().is_current(p.id) {
                        ""
                    } else {
                        " (out of date)"
                    };
                    println!("{}: {}{stale}", p.id.0, report::safe(&p.label));
                }
            }
            "changes" => {
                let mut opts = playford_core::DescribeOptions::default();
                let mut which = "";
                for word in arg.split_whitespace() {
                    match word {
                        "full" => opts.verbosity = playford_core::Verbosity::Full,
                        "brief" => opts.verbosity = playford_core::Verbosity::Brief,
                        "concert" => opts.pitch = playford_core::PitchSpelling::Concert,
                        "written" => opts.pitch = playford_core::PitchSpelling::Written,
                        n => which = n,
                    }
                }
                let id = self.pick_preview(which)?;
                let p = self.work.doc().get_preview(id).expect("picked");
                let d = self.work.doc().diff_preview(id).expect("picked");
                let text =
                    playford_core::describe_diff(self.work.doc().score(), &p.score, &d, opts);
                println!("{}", report::safe(&text));
            }
            "accept" | "reject" => {
                let id = self.pick_preview(arg)?;
                if verb == "accept" {
                    let before = self.work.doc().score().clone();
                    let applied = self
                        .work
                        .doc_mut()
                        .accept_preview(id)
                        .map_err(|e| Failure(report::command_error(&e)))?;
                    println!("accepted: {}", report::safe(&applied.label));
                    self.print_diff(&before);
                } else {
                    self.work
                        .doc_mut()
                        .reject_preview(id)
                        .map_err(|e| Failure(report::command_error(&e)))?;
                    println!("rejected preview {}", id.0);
                }
            }
            "undo" | "redo" => {
                let said = if verb == "undo" {
                    self.work.undo()
                } else {
                    self.work.redo()
                }?;
                println!("{said}");
            }
            "history" => {
                let done: Vec<&str> = self.work.doc().undo_labels().collect();
                let undone: Vec<&str> = self.work.doc().redo_labels().collect();
                if done.is_empty() && undone.is_empty() {
                    println!("no history yet");
                }
                for (i, l) in done.iter().enumerate() {
                    println!("{}. {}", i + 1, report::safe(l));
                }
                for l in undone {
                    println!("   (undone) {}", report::safe(l));
                }
            }
            "check" => {
                let s = self.work.doc().score();
                let problems = validate(s);
                if !problems.is_empty() {
                    return Err(Failure(
                        problems
                            .iter()
                            .map(|p| format!("invalid: {}", p.message))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ));
                }
                println!(
                    "ok: {} part(s), {} staff(s), {} bar(s), {} event(s){}",
                    s.part_count(),
                    s.staves().count(),
                    s.measure_count(),
                    s.event_count(),
                    if self.dirty() {
                        "; unsaved changes"
                    } else {
                        ""
                    }
                );
            }
            "save" => {
                if !arg.is_empty() {
                    self.path = arg.to_string();
                }
                files::save(self.work.doc(), &self.path)?;
                self.saved_version = self.work.doc().version();
                println!("saved {}", report::safe(&self.path));
            }
            "export" => {
                let out = (!arg.is_empty()).then_some(arg);
                let out = files::export(self.work.doc(), &self.path, out, None)?;
                println!("wrote {}", report::safe(&out));
            }
            "quit" | "exit" | "q" => {
                if self.dirty() && !self.quit_warned && input.interactive {
                    self.quit_warned = true;
                    println!(
                        "{} has unsaved changes; `save` first, or `quit` again to leave without saving",
                        self.path
                    );
                    return Ok(Flow::Continue);
                }
                return Ok(Flow::Quit);
            }
            _ => {
                return Err(Failure(format!(
                    "unknown command {verb:?}; type `help` for the list"
                )));
            }
        }
        Ok(Flow::Continue)
    }

    fn json_arg<R: BufRead>(&self, arg: &str, input: &mut Input<R>) -> Result<String, Failure> {
        if arg.is_empty() {
            Ok(input.block())
        } else if let Some(file) = arg.strip_prefix('@') {
            files::read_text(file)
        } else {
            Ok(arg.to_string())
        }
    }

    fn show(&self, arg: &str) -> Result<(), Failure> {
        let score = self.work.doc().score();
        let mut words = arg.split_whitespace().peekable();
        let bars = match words.peek() {
            Some(w) if w.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
                let w = words.next().expect("peeked");
                Some(crate::bar_range(score, w)?)
            }
            _ => None,
        };
        let part: Vec<String> = {
            let name = words.collect::<Vec<_>>().join(" ");
            if name.is_empty() {
                Vec::new()
            } else {
                vec![name]
            }
        };
        let opts = WriteOptions {
            ids: self.ids,
            parts: crate::part_ids(score, &part)?,
            measures: bars,
            ..WriteOptions::default()
        };
        print!("{}", ptf::write(score, &opts));
        Ok(())
    }

    fn apply(&mut self, tx: &Transaction) -> Result<(), Failure> {
        println!("{}", self.work.apply(tx)?);
        Ok(())
    }

    fn print_diff(&self, before: &Score) {
        println!("{}", self.work.changes(before));
    }

    fn print_preview(&self, id: PreviewId) {
        let p = self.work.doc().get_preview(id).expect("just opened");
        let d = self.work.doc().diff_preview(id).expect("just opened");
        println!("preview {}: {}", id.0, report::safe(&p.label));
        for l in report::diff_lines(self.work.doc().score(), &p.score, &d) {
            println!("  {l}");
        }
        if d.is_empty() {
            println!("  no changes");
        }
        println!(
            "`accept {}` to apply it, `reject {}` to discard it",
            id.0, id.0
        );
    }

    fn pick_preview(&self, arg: &str) -> Result<PreviewId, Failure> {
        if arg.is_empty() {
            return self
                .work
                .doc()
                .previews()
                .map(|p| p.id)
                .max()
                .ok_or_else(|| Failure("no previews are open".into()));
        }
        let n: u64 = arg
            .parse()
            .map_err(|_| Failure(format!("{arg:?} is not a preview number")))?;
        let id = PreviewId(n);
        if self.work.doc().get_preview(id).is_none() {
            return Err(Failure(format!("there is no preview {n}")));
        }
        Ok(id)
    }
}
