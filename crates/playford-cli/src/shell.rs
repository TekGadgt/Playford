//! `playford shell`: an interactive session on one score that keeps undo history and
//! previews between steps. One command per line; it also reads a script from standard
//! input, so it can be driven by other programs and tests.

use std::io::{self, BufRead, IsTerminal, Write};

use crate::files::{self, Failure};
use crate::look;
use crate::report;
use playford_session::Session as Work;

const HELP: &str = "\
Commands:
{commands}
  run @FILE            run, with the JSON from a file
  run                  the same, from the following lines up to a line with only `.`
  preview @FILE        preview, with the JSON from a file
  apply FILE           open a PTF chunk as a preview and print what it would change
  apply                the same, from the following lines up to a line with only `.`
  save [FILE]          save (to FILE, which becomes the file being edited)
  export [FILE]        write the score as MusicXML, MIDI for a .mid file, or SVG for
                       a .svg file (default: its name, .musicxml)
  quit                 leave; asks again if there are unsaved changes
  help                 this list

{nav}";

pub struct Session {
    path: String,
    work: Work,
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
            work: Work::new(doc),
            quit_warned: false,
        })
    }

    fn dirty(&self) -> bool {
        self.work.dirty()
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
        match verb {
            "help" | "?" if arg == "type" => println!("{}", playford_session::entry::TYPE_HELP),
            "help" | "?" => {
                println!(
                    "{}",
                    HELP.replace("{commands}", &self.work.command_help())
                        .replace("{nav}", look::NAV_HELP)
                );
            }
            "run" | "preview" if arg.is_empty() || arg.starts_with('@') => {
                let text = self.json_arg(arg, input)?;
                say(self.work.run_text(verb, &text, verb)?);
            }
            "apply" => {
                let (text, source) = if arg.is_empty() {
                    (input.block(), "chunk".to_string())
                } else {
                    (files::read_text(arg)?, arg.to_string())
                };
                say(self.work.apply_chunk(&text, &source)?);
            }
            "save" => {
                if !arg.is_empty() {
                    self.path = arg.to_string();
                }
                files::save(self.work.doc(), &self.path)?;
                self.work.mark_saved();
                println!("saved {}", report::safe(&self.path));
            }
            "export" => {
                let out = (!arg.is_empty()).then_some(arg);
                let out = files::export(
                    self.work.doc(),
                    &self.path,
                    out,
                    None,
                    files::Paper::Letter,
                    None,
                )?;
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
            _ => match self.work.command(line) {
                Some(said) => say(said?),
                None => {
                    return Err(Failure(format!(
                        "unknown command {verb:?}; type `help` for the list"
                    )));
                }
            },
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
}

/// Prints what a command said; commands that say nothing (`ids`) print nothing.
fn say(text: String) {
    if !text.is_empty() {
        println!("{text}");
    }
}
