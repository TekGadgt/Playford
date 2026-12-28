//! The command line shared by `playford shell` and the app: every shell command that
//! touches no files. Reading files (`run @FILE`, `apply FILE`), saving, exporting and
//! quitting stay with the caller, which passes text in.

use playford_core::{
    Command, DescribeOptions, PitchSpelling, PreviewId, Transaction, Verbosity, describe_diff,
    validate,
};
use playford_io::ptf::{self, IdMode, WriteOptions};

use crate::session::Session;
use crate::{Failure, bar_range, part_ids, report};

/// The commands [`Session::command`] takes, for a help screen. The caller adds its
/// own (saving, exporting, quitting) and [`crate::look::NAV_HELP`].
// The first line is not continued with `\`, which would drop its indent.
pub const COMMAND_HELP: &str =
    "  show [BARS] [PART]   print the score as PTF, e.g. `show`, `show 5-8`, `show 1 Flute`
  ids none|edit|full   which IDs `show` prints (now: {ids})
  run JSON             apply a command, a list of commands or a transaction
  preview JSON         like run, but open a preview instead of applying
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
  type KEYS            note entry at the caret, e.g. `type 5 c d e . f r`
                       (`help type` lists the keys)";

/// A command, a list of commands or a transaction, as JSON.
pub fn parse_transaction(text: &str, source: &str) -> Result<Transaction, Failure> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| Failure(format!("{source}: not valid JSON: {e}")))?;
    let fail = |e: serde_json::Error| Failure(format!("{source}: {e}"));
    if value.get("commands").is_some() {
        return serde_json::from_value(value).map_err(fail);
    }
    if value.is_array() {
        let commands: Vec<Command> = serde_json::from_value(value).map_err(fail)?;
        return Ok(Transaction::new("", commands));
    }
    let command: Command = serde_json::from_value(value).map_err(fail)?;
    Ok(Transaction::single(command))
}

impl Session {
    /// A command line, or `None` if its verb is not one of [`COMMAND_HELP`]'s, of
    /// [`crate::look::NAV_HELP`]'s, `voice` or `analyze`. Returns what to show.
    pub fn command(&mut self, line: &str) -> Option<Result<String, Failure>> {
        let line = line.trim();
        let (verb, arg) = match line.split_once(char::is_whitespace) {
            Some((v, a)) => (v, a.trim()),
            None => (line, ""),
        };
        if let Some(said) = self.work(verb, arg) {
            return Some(said);
        }
        if let Some(said) = self.step(verb, arg) {
            return Some(said);
        }
        Some(match verb {
            "show" => self.show(arg),
            "ids" => self.set_ids(arg),
            "run" | "preview" if !arg.is_empty() => self.run_text(verb, arg, verb),
            "previews" => Ok(self.previews()),
            "changes" => self.preview_changes(arg),
            "accept" => self.accept(arg),
            "reject" => self.reject(arg),
            "undo" => self.undo(),
            "redo" => self.redo(),
            "history" => Ok(self.history_text()),
            "check" => self.check(),
            "type" => crate::entry::parse_keys(arg).and_then(|keys| self.type_keys(&keys)),
            _ => return None,
        })
    }

    /// `run` (apply) or `preview` (open a preview) with JSON text read from `source`.
    pub fn run_text(&mut self, verb: &str, text: &str, source: &str) -> Result<String, Failure> {
        let tx = parse_transaction(text, source)?;
        if verb == "preview" {
            let id = self
                .doc_mut()
                .preview(&tx)
                .map_err(|e| Failure(report::command_error(&e)))?;
            Ok(self.preview_text(id))
        } else {
            self.apply(&tx)
        }
    }

    /// Opens a PTF chunk, read from `source`, as a preview and says what it would
    /// change.
    pub fn apply_chunk(&mut self, text: &str, source: &str) -> Result<String, Failure> {
        let ch = ptf::chunk(self.doc().score(), text).map_err(|errs| {
            Failure(
                errs.iter()
                    .map(|e| report::ptf_error(source, e))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })?;
        let id = self
            .doc_mut()
            .preview(&ch.transaction)
            .map_err(|e| Failure(report::ptf_error(source, &ch.locate(&e))))?;
        Ok(self.preview_text(id))
    }

    /// Which IDs `show` prints.
    pub fn ids(&self) -> IdMode {
        self.ids
    }

    fn set_ids(&mut self, arg: &str) -> Result<String, Failure> {
        self.ids = match arg {
            "none" => IdMode::None,
            "edit" => IdMode::Edit,
            "full" => IdMode::Full,
            _ => return Err(Failure("ids takes none, edit or full".into())),
        };
        Ok(String::new())
    }

    /// `COMMAND_HELP` with the current `ids` filled in.
    pub fn command_help(&self) -> String {
        let ids = match self.ids {
            IdMode::None => "none",
            IdMode::Edit => "edit",
            IdMode::Full => "full",
        };
        COMMAND_HELP.replace("{ids}", ids)
    }

    /// The score, or some bars or a part of it, as PTF.
    pub fn show(&self, arg: &str) -> Result<String, Failure> {
        let score = self.doc().score();
        let mut words = arg.split_whitespace().peekable();
        let bars = match words.peek() {
            Some(w) if w.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
                let w = words.next().expect("peeked");
                Some(bar_range(score, w)?)
            }
            _ => None,
        };
        let name = words.collect::<Vec<_>>().join(" ");
        let part = if name.is_empty() { vec![] } else { vec![name] };
        let opts = WriteOptions {
            ids: self.ids,
            parts: part_ids(score, &part)?,
            measures: bars,
            ..WriteOptions::default()
        };
        // The shell prints a line at a time; PTF ends in its own newline.
        Ok(ptf::write(score, &opts).trim_end_matches('\n').to_string())
    }

    fn previews(&self) -> String {
        let list: Vec<_> = self.doc().previews().collect();
        if list.is_empty() {
            return "no previews open".into();
        }
        list.iter()
            .map(|p| {
                let stale = if self.doc().is_current(p.id) {
                    ""
                } else {
                    " (out of date)"
                };
                format!("{}: {}{stale}", p.id.0, report::safe(&p.label))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn preview_changes(&self, arg: &str) -> Result<String, Failure> {
        let mut opts = DescribeOptions::default();
        let mut which = "";
        for word in arg.split_whitespace() {
            match word {
                "full" => opts.verbosity = Verbosity::Full,
                "brief" => opts.verbosity = Verbosity::Brief,
                "concert" => opts.pitch = PitchSpelling::Concert,
                "written" => opts.pitch = PitchSpelling::Written,
                n => which = n,
            }
        }
        let id = self.pick_preview(which)?;
        let p = self.doc().get_preview(id).expect("picked");
        let d = self.doc().diff_preview(id).expect("picked");
        Ok(report::safe(&describe_diff(
            self.doc().score(),
            &p.score,
            &d,
            opts,
        )))
    }

    fn accept(&mut self, arg: &str) -> Result<String, Failure> {
        let id = self.pick_preview(arg)?;
        let before = self.doc().score().clone();
        let applied = self
            .doc_mut()
            .accept_preview(id)
            .map_err(|e| Failure(report::command_error(&e)))?;
        Ok(format!(
            "accepted: {}\n{}",
            report::safe(&applied.label),
            self.changes(&before)
        ))
    }

    fn reject(&mut self, arg: &str) -> Result<String, Failure> {
        let id = self.pick_preview(arg)?;
        self.doc_mut()
            .reject_preview(id)
            .map_err(|e| Failure(report::command_error(&e)))?;
        Ok(format!("rejected preview {}", id.0))
    }

    fn history_text(&self) -> String {
        let done: Vec<&str> = self.doc().undo_labels().collect();
        let undone: Vec<&str> = self.doc().redo_labels().collect();
        if done.is_empty() && undone.is_empty() {
            return "no history yet".into();
        }
        done.iter()
            .enumerate()
            .map(|(i, l)| format!("{}. {}", i + 1, report::safe(l)))
            .chain(
                undone
                    .iter()
                    .map(|l| format!("   (undone) {}", report::safe(l))),
            )
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn check(&self) -> Result<String, Failure> {
        let s = self.doc().score();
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
        Ok(format!(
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
        ))
    }

    fn preview_text(&self, id: PreviewId) -> String {
        let p = self.doc().get_preview(id).expect("just opened");
        let d = self.doc().diff_preview(id).expect("just opened");
        let mut out = vec![format!("preview {}: {}", id.0, report::safe(&p.label))];
        out.extend(
            report::diff_lines(self.doc().score(), &p.score, &d)
                .into_iter()
                .map(|l| format!("  {l}")),
        );
        if d.is_empty() {
            out.push("  no changes".into());
        }
        out.push(format!(
            "`accept {}` to apply it, `reject {}` to discard it",
            id.0, id.0
        ));
        out.join("\n")
    }

    fn pick_preview(&self, arg: &str) -> Result<PreviewId, Failure> {
        if arg.is_empty() {
            return self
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
        if self.doc().get_preview(id).is_none() {
            return Err(Failure(format!("there is no preview {n}")));
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> Session {
        Session::new(
            ptf::load(
                "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1: | time 2/4 |\nfl 1: | C5:4 D5:4 |\n",
            )
            .unwrap(),
        )
    }

    fn say(w: &mut Session, line: &str) -> String {
        w.command(line).expect("a command").unwrap()
    }

    #[test]
    fn the_command_line_runs_previews_undoes_and_reads() {
        let mut w = work();
        assert!(!w.dirty());
        assert_eq!(say(&mut w, "ids edit"), "");
        assert!(say(&mut w, "show").contains("C5:4@e"));
        assert!(say(&mut w, "next").starts_with("D 5"));
        let opened = w
            .apply_chunk("part fl \"Flute\"\nfl 1: | E5:2 |\n", "chunk")
            .expect("chunk applies");
        assert!(opened.starts_with("preview 1:"), "{opened}");
        assert!(say(&mut w, "previews").starts_with("1: "));
        assert!(say(&mut w, "accept").starts_with("accepted: "));
        assert!(w.dirty());
        assert!(say(&mut w, "check").ends_with("; unsaved changes"));
        assert!(say(&mut w, "history").starts_with("1. "));
        assert!(say(&mut w, "undo").starts_with("undo: "));
        // Undoing back to what was saved still counts as a change, to be safe.
        assert!(w.dirty());
        w.mark_saved();
        assert!(!w.dirty());
        assert!(say(&mut w, "redo").starts_with("redo: "));
        assert!(w.dirty());
        assert!(w.command("save").is_none(), "saving is the caller's");
        assert!(
            w.command("run").is_none(),
            "run with a block is the caller's"
        );
        assert!(w.command("ids sideways").unwrap().is_err());
    }
}
