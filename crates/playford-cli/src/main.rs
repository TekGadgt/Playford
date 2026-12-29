//! The Playford command-line tool. Scores are PTF files (crates/playford-cli/docs/PTF.md); commands are
//! JSON (the same commands models use). Commands that change a score save it in place,
//! or to `--output`.

mod ai;
mod files;
mod mcp;
mod ops;
mod shell;

use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use playford_core::{
    Document, Score, command_schema, diff, diff_schema, instrument, transaction_schema,
};
use playford_io::ptf::{self, IdMode, WriteOptions};

use files::Failure;
use playford_session::{bar_range, look, part_ids, report};

#[derive(Parser)]
#[command(
    name = "playford",
    version,
    about = "Playford: a notation editor built around a validated command API"
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a new score.
    New {
        /// The file to create.
        path: String,
        /// A part, as "Name" or "Name:clef,clef" (clefs: treble, bass, alto, tenor,
        /// treble8vb, percussion). Repeat for more parts.
        #[arg(long = "part", value_name = "PART")]
        parts: Vec<String>,
        /// Number of bars.
        #[arg(long, default_value_t = 4)]
        bars: u32,
        /// Time signature, such as 3/4.
        #[arg(long, default_value = "4/4")]
        time: String,
        /// Key, such as "G major", "e minor", "2#" or "3b".
        #[arg(long, default_value = "C major")]
        key: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        composer: Option<String>,
        /// Replace the file if it exists.
        #[arg(long)]
        force: bool,
    },
    /// Print a score, or some of it, as PTF.
    Show {
        path: String,
        /// Bars to print, as bar numbers: 5 or 5-12.
        #[arg(long)]
        bars: Option<String>,
        /// Parts to print, by name. Repeat for more.
        #[arg(long = "part", value_name = "NAME")]
        parts: Vec<String>,
        /// Which IDs to write.
        #[arg(long, value_enum, default_value_t = Ids::None)]
        ids: Ids,
        /// Bars per line.
        #[arg(long, default_value_t = 8)]
        bars_per_line: usize,
    },
    /// Run commands from a JSON file (or - for standard input): a transaction, one
    /// command, or a list of commands. They succeed or fail together.
    Run {
        path: String,
        commands: String,
        #[command(flatten)]
        out: Output,
    },
    /// Apply a PTF chunk (some bars of some parts) to a score.
    Apply {
        path: String,
        /// The chunk file, or - for standard input.
        chunk: String,
        #[command(flatten)]
        out: Output,
    },
    /// Check that a score loads and is valid.
    Check { path: String },
    /// Describe a score in words: the whole score, some bars, an event or a note.
    /// Transposing parts are given at written pitch unless --concert is given.
    Describe {
        path: String,
        /// Bars to describe, as bar numbers: 5 or 5-12.
        #[arg(long)]
        bars: Option<String>,
        /// Parts to describe, by name (all bars if --bars is not given). Repeat for more.
        #[arg(long = "part", value_name = "NAME")]
        parts: Vec<String>,
        /// An event, by ID as `show --ids full` prints it (e12).
        #[arg(long, conflicts_with_all = ["bars", "parts", "note"])]
        event: Option<String>,
        /// A note, by ID (n12).
        #[arg(long, conflicts_with_all = ["bars", "parts"])]
        note: Option<String>,
        /// Say everything: every event, a bar to a line (of the whole score, if no bars
        /// or parts are given), not just counts.
        #[arg(long)]
        full: bool,
        /// Give concert pitch for transposing parts.
        #[arg(long)]
        concert: bool,
        /// Print JSON: an event's description taken apart, or {"text": ...}.
        #[arg(long)]
        json: bool,
    },
    /// Analyze a score: its key and key regions, the chord at each change, and
    /// voice-leading and range checks. Pitches are concert pitch.
    Analyze {
        /// The score. Not needed with --rules.
        #[arg(required_unless_present = "rules")]
        path: Option<String>,
        /// Bars to analyze, as bar numbers: 5 or 5-12.
        #[arg(long)]
        bars: Option<String>,
        /// Turn a check off, by its name (see --rules). Repeat for more.
        #[arg(long = "off", value_name = "RULE")]
        off: Vec<String>,
        /// Turn on a check that is off unless asked for, such as awkward_leap.
        /// Repeat for more.
        #[arg(long = "on", value_name = "RULE")]
        on: Vec<String>,
        /// List every slice (each change in what sounds), not just the chords.
        #[arg(long)]
        slices: bool,
        /// Print JSON, with every slice and the IDs of every note.
        #[arg(long)]
        json: bool,
        /// List the checks and what each one looks for.
        #[arg(long)]
        rules: bool,
        /// Save the chords into the score as harmony spans, replacing any harmony
        /// the analyzed bars had, and print what changed (as JSON with --json).
        #[arg(long, conflicts_with = "slices")]
        write: bool,
        /// With --write: save to this file instead of changing the original.
        #[arg(short, long, requires = "write")]
        output: Option<String>,
        /// With --write: show what would change without saving.
        #[arg(long, requires = "write")]
        dry_run: bool,
        /// With --output: replace that file if it is a score that already exists.
        #[arg(long, requires = "output")]
        force: bool,
    },
    /// Voice the score's harmony spans as notes in any parts (up to eight voices): a
    /// two-staff part takes four (a piano accompaniment, or with --style chorale two
    /// voices a staff), any other part one, in its instrument's range. Voices go
    /// under and around music in the other parts (a melody). What the voiced staves
    /// held in those bars is replaced. The voice-leading checks then run on the
    /// result.
    Voice {
        path: String,
        /// A part to voice into; repeat for several, highest first.
        #[arg(long = "part", value_name = "NAME", required = true)]
        parts: Vec<String>,
        /// For a two-staff part: keyboard (three voices as chords above the bass) or
        /// chorale (soprano and alto above, tenor and bass below).
        #[arg(long, value_enum, default_value_t = Style::Keyboard)]
        style: Style,
        /// Bars to voice, as bar numbers: 5 or 5-12.
        #[arg(long)]
        bars: Option<String>,
        /// Turn a voice-leading rule off, by its name (see analyze --rules).
        #[arg(long = "off", value_name = "RULE")]
        off: Vec<String>,
        /// A part that sits out for some bars, as "Part: bars" ("Oboe: 5-8"); repeat
        /// for more. The lowest part still playing takes the bass.
        #[arg(long = "rest", value_name = "PART: BARS")]
        rests: Vec<String>,
        /// How a part plays its chords, as "Part: pattern" or a pattern alone for
        /// every part: held, repeated 4, broken 8, broken down 16, alberti 8. Broken
        /// and Alberti figures need several voices in a staff (a piano's right hand).
        #[arg(long = "pattern", value_name = "PART: PATTERN")]
        patterns: Vec<String>,
        #[command(flatten)]
        out: Output,
    },
    /// Serve Playford's tools to AI agents over the Model Context Protocol, on
    /// standard input and output. Only files under the root folder can be read or
    /// written. Changes are saved as they are made.
    Mcp {
        /// The folder whose scores the tools can use. Defaults to the current folder.
        #[arg(long)]
        root: Option<String>,
        /// Offer the AI tools (ai_features, ai_run), which call a model with your
        /// key and so cost money. Off unless given.
        #[arg(long)]
        allow_ai: bool,
        /// With --allow-ai: most tokens the AI tools may use in all, for as long as
        /// the server runs.
        #[arg(long, requires = "allow_ai", default_value_t = 1_000_000)]
        ai_budget: u64,
    },
    /// Write a score as MusicXML 4.0, for other notation programs, as a MIDI file, or
    /// engraved by Playford: a PDF to print, or an SVG picture, on pages or as one
    /// long line of music.
    Export {
        path: String,
        /// Where to write it (- for standard output). The default is the score's
        /// name with the format's extension (.musicxml, .mid, .svg or .pdf).
        #[arg(short, long)]
        output: Option<String>,
        /// MusicXML, MIDI, SVG or PDF. The default follows the output's extension
        /// (.mid or .midi for MIDI, .svg for SVG, .pdf for PDF), or is MusicXML.
        #[arg(long, value_enum)]
        format: Option<files::Format>,
        /// For SVG and PDF: the paper to lay the music out on, or `strip` for one long
        /// line. The default is the score's own paper (`paper` in PTF; Letter when
        /// it says none).
        #[arg(long, value_enum)]
        paper: Option<files::Paper>,
        /// For SVG and PDF: one part on its own, by name, as its player reads it
        /// (bars of rest in a row joined into one). The default is the full score.
        #[arg(long)]
        part: Option<String>,
    },
    /// Read a MusicXML file (.musicxml or .xml) into a new score. What cannot be kept
    /// (dynamics, lyrics, grace notes and so on, for now) is listed; layout is not.
    Import {
        /// The MusicXML file.
        path: String,
        /// The score to write (- for standard output). The default is the file's
        /// name with a .ptf extension.
        #[arg(short, long)]
        output: Option<String>,
        /// Write nothing, and fail, if anything would be lost.
        #[arg(long)]
        strict: bool,
        /// List every place something was lost, not only the first few of each kind.
        #[arg(long)]
        all: bool,
        /// Replace the output file if it exists.
        #[arg(long)]
        force: bool,
    },
    /// Ask AI models about a score, run AI features, and manage provider keys. Calls
    /// are logged locally; see `playford ai status`.
    Ai {
        #[command(subcommand)]
        cmd: ai::AiCmd,
    },
    /// Edit a score interactively, with undo and previews. Also reads a script of
    /// shell commands from standard input. Type `help` inside for the commands.
    Shell { path: String },
    /// Print a JSON Schema.
    Schema {
        #[arg(value_enum, default_value_t = SchemaKind::Commands)]
        kind: SchemaKind,
    },
    /// List the instruments Playford knows, with their ranges and transpositions.
    Instruments {
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Args, Clone)]
struct Output {
    /// Save to this file instead of changing the original.
    #[arg(short, long)]
    output: Option<String>,
    /// Show what would change without saving.
    #[arg(long)]
    dry_run: bool,
    /// With --output: replace that file if it is a score that already exists.
    #[arg(long, requires = "output")]
    force: bool,
    /// Print the changes as JSON (the semantic diff) instead of text.
    #[arg(long)]
    json: bool,
    /// Say what changes in words, briefly or in full (for screen readers), instead of
    /// one line per change.
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "brief", value_name = "HOW")]
    words: Option<Words>,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Style {
    Keyboard,
    Chorale,
}

#[derive(Clone, Copy, ValueEnum)]
enum Words {
    Brief,
    Full,
}

#[derive(Clone, Copy, ValueEnum)]
enum Ids {
    /// No IDs.
    None,
    /// The IDs needed to edit the score.
    Edit,
    /// Every ID.
    Full,
}

#[derive(Clone, Copy, ValueEnum)]
enum SchemaKind {
    Commands,
    Transaction,
    Diff,
}

/// Exits quietly when stdout is closed under us (`playford analyze x.ptf | head`).
/// Rust ignores SIGPIPE, so `println!` panics instead; restoring the signal would
/// take `unsafe`. Every other panic goes to the default hook.
fn quiet_on_broken_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if text.starts_with("failed printing to stdout") && text.contains("Broken pipe") {
            std::process::exit(141); // as a shell reports death by SIGPIPE
        }
        default(info);
    }));
}

/// Playford's logo, the compact one (the P and the f), in half blocks: made from
/// the brand's SVG by `crates/playford-app/assets/icons/make.py`.
const LOGO: &str = include_str!("logo.txt");

/// Shows the logo above the version, for `playford --version` in a terminal that
/// takes Unicode. Not when the output goes to a file or another program, which
/// want the version alone, nor with `PLAYFORD_NO_LOGO` set (a screen reader reads
/// each block aloud).
fn logo_with_version() {
    use std::io::IsTerminal;
    let mut args = std::env::args_os().skip(1);
    let (Some(flag), None) = (args.next(), args.next()) else {
        return;
    };
    if flag != "--version" && flag != "-V" {
        return;
    }
    if !std::io::stdout().is_terminal() || std::env::var_os("PLAYFORD_NO_LOGO").is_some() {
        return;
    }
    // Windows's console takes Unicode as Rust writes it; elsewhere the locale
    // must say UTF-8.
    let unicode = cfg!(windows)
        || ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .find(|v| !v.is_empty())
            .is_some_and(|v| {
                let v = v.to_lowercase();
                v.contains("utf-8") || v.contains("utf8")
            });
    if unicode {
        println!("{LOGO}");
    }
}

fn main() -> ExitCode {
    quiet_on_broken_pipe();
    logo_with_version();
    let command = Cli::parse().command;
    if matches!(command, Cmd::Ai { .. } | Cmd::Mcp { .. }) {
        for w in &playford_ai::settings::file().warnings {
            eprintln!("warning: {}", report::safe(w));
        }
    }
    if let Cmd::Shell { path } = &command {
        return match shell::Session::open(path).map(shell::Session::run_stdin) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(Failure(msg)) => {
                eprintln!("{}", report::safe_lines(&msg));
                ExitCode::FAILURE
            }
        };
    }
    if let Cmd::Mcp {
        root,
        allow_ai,
        ai_budget,
    } = &command
    {
        let root = std::path::PathBuf::from(root.as_deref().unwrap_or("."));
        return match mcp::run(&root, allow_ai.then_some(*ai_budget)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(Failure(msg)) => {
                eprintln!("{}", report::safe_lines(&msg));
                ExitCode::FAILURE
            }
        };
    }
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure(msg)) => {
            eprintln!("{}", report::safe_lines(&msg));
            ExitCode::FAILURE
        }
    }
}

/// Prints what changed, then saves unless this is a dry run.
/// Refuses `--output` naming another score that exists, unless `--force`: a score is
/// someone's work. (Writing back to the score being changed is what the command is
/// for, and exports, made from a score, may be made again.)
fn check_output(path: &str, out: &Output) -> Result<(), Failure> {
    let Some(o) = out.output.as_deref() else {
        return Ok(());
    };
    let p = std::path::Path::new(o);
    let is_score = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ptf"));
    let same = o == path
        || matches!((std::fs::canonicalize(o), std::fs::canonicalize(path)), (Ok(a), Ok(b)) if a == b);
    if o != "-" && !out.force && !out.dry_run && is_score && !same && p.exists() {
        return Err(Failure(format!(
            "{} already exists (use --force to replace it, or choose another file)",
            report::safe(o)
        )));
    }
    Ok(())
}

fn finish(path: &str, before: &Score, doc: &Document, out: &Output) -> Result<(), Failure> {
    check_output(path, out)?;
    let d = diff(before, doc.score());
    if out.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&d).expect("diff serializes")
        );
    } else if let Some(words) = out.words {
        let opts = playford_core::DescribeOptions {
            verbosity: match words {
                Words::Brief => playford_core::Verbosity::Brief,
                Words::Full => playford_core::Verbosity::Full,
            },
            ..Default::default()
        };
        let text = playford_core::describe_diff(before, doc.score(), &d, opts);
        println!("{}", report::safe(&text));
    } else {
        println!("{}", report::diff_text(before, doc.score(), &d));
    }
    if out.dry_run {
        return Ok(());
    }
    files::save(doc, out.output.as_deref().unwrap_or(path))
}

fn run(cmd: Cmd) -> Result<(), Failure> {
    match cmd {
        Cmd::New {
            path,
            parts,
            bars,
            time,
            key,
            title,
            composer,
            force,
        } => {
            if !force && std::path::Path::new(&path).exists() {
                return Err(Failure(format!(
                    "{path} already exists (use --force to replace it)"
                )));
            }
            let doc = ops::new_score(
                &parts,
                bars,
                &time,
                &key,
                title.as_deref(),
                composer.as_deref(),
            )?;
            files::save(&doc, &path)
        }
        Cmd::Show {
            path,
            bars,
            parts,
            ids,
            bars_per_line,
        } => {
            let doc = files::load(&path)?;
            let score = doc.score();
            let opts = WriteOptions {
                ids: match ids {
                    Ids::None => IdMode::None,
                    Ids::Edit => IdMode::Edit,
                    Ids::Full => IdMode::Full,
                },
                bars_per_line,
                parts: part_ids(score, &parts)?,
                measures: bars.map(|b| bar_range(score, &b)).transpose()?,
            };
            print!("{}", ptf::write(score, &opts));
            Ok(())
        }
        Cmd::Run {
            path,
            commands,
            out,
        } => {
            let mut doc = files::load(&path)?;
            let text = files::read_text(&commands)?;
            let tx = files::parse_transaction(&text, &commands)?;
            let before = doc.score().clone();
            doc.apply(&tx)
                .map_err(|e| Failure(report::command_error(&e)))?;
            finish(&path, &before, &doc, &out)
        }
        Cmd::Apply { path, chunk, out } => {
            let mut doc = files::load(&path)?;
            let text = files::read_text(&chunk)?;
            let ch = ptf::chunk(doc.score(), &text).map_err(|errs| {
                Failure(
                    errs.iter()
                        .map(|e| report::ptf_error(&chunk, e))
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            })?;
            let before = doc.score().clone();
            doc.apply(&ch.transaction)
                .map_err(|e| Failure(report::ptf_error(&chunk, &ch.locate(&e))))?;
            finish(&path, &before, &doc, &out)
        }
        Cmd::Export {
            path,
            output,
            format,
            paper,
            part,
        } => {
            let doc = files::load(&path)?;
            let out = files::export(
                &doc,
                &path,
                output.as_deref(),
                format,
                paper,
                part.as_deref(),
            )?;
            if out != "-" {
                println!("wrote {}", report::safe(&out));
            }
            Ok(())
        }
        Cmd::Import {
            path,
            output,
            strict,
            all,
            force,
        } => {
            let out = output.unwrap_or_else(|| {
                std::path::Path::new(&path)
                    .with_extension("ptf")
                    .to_string_lossy()
                    .into_owned()
            });
            if out != "-" && !force && std::path::Path::new(&out).exists() {
                return Err(Failure(format!(
                    "{} already exists (use --force to replace it, or -o to choose another file)",
                    report::safe(&out)
                )));
            }
            let bytes = files::read_limited(std::path::Path::new(&path), files::MAX_IMPORT)
                .map_err(|e| Failure(format!("{}: {e}", report::safe(&path))))?;
            let (document, note, lost) = ops::import(&path, &bytes, all)?;
            if strict && lost > 0 {
                return Err(Failure(format!(
                    "{}: not imported (--strict): {lost} thing(s) would be lost\n{note}",
                    report::safe(&path)
                )));
            }
            if out == "-" {
                print!("{}", ptf::save(&document));
                eprintln!("{note}");
            } else {
                files::save(&document, &out)?;
                println!("{note}\nwrote {}", report::safe(&out));
            }
            Ok(())
        }
        Cmd::Check { path } => {
            let doc = files::load(&path)?;
            println!("{}", playford_session::check_text(&path, doc.score()));
            Ok(())
        }
        Cmd::Describe {
            path,
            bars,
            parts,
            event,
            note,
            full,
            concert,
            json,
        } => {
            let doc = files::load(&path)?;
            let score = doc.score();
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
                bars: bars.map(|b| bar_range(score, &b)).transpose()?,
                parts: part_ids(score, &parts)?,
                event,
                note,
                json,
            };
            println!(
                "{}",
                report::safe_lines(&look::describe_cmd(score, ask, opts)?)
            );
            Ok(())
        }
        Cmd::Analyze {
            path,
            bars,
            off,
            on,
            slices,
            json,
            rules,
            write,
            output,
            dry_run,
            force,
        } => {
            if rules {
                print!("{}", ops::rules_text());
                return Ok(());
            }
            let path = path.expect("clap requires a path");
            let mut doc = files::load(&path)?;
            let score = doc.score();
            let opts = playford_theory::Options {
                bars: bars.map(|b| bar_range(score, &b)).transpose()?,
                rules: ops::rules(&off, &on)?,
                ..Default::default()
            };
            if write {
                let tx = ops::write_chords(score, &opts)?;
                let before = score.clone();
                doc.apply(&tx)
                    .map_err(|e| Failure(report::command_error(&e)))?;
                let out = Output {
                    output,
                    dry_run,
                    force,
                    json,
                    words: None,
                };
                return finish(&path, &before, &doc, &out);
            }
            let analysis = playford_theory::analyze(score, &opts);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&analysis).expect("analysis serializes")
                );
            } else {
                print!("{}", report::safe_lines(&analysis.text(slices)));
            }
            Ok(())
        }
        Cmd::Voice {
            path,
            parts,
            style,
            bars,
            off,
            rests,
            patterns,
            out,
        } => {
            let mut doc = files::load(&path)?;
            let score = doc.score();
            let range = bars.map(|b| bar_range(score, &b)).transpose()?;
            let plan = ops::plan_voice(
                score,
                &parts,
                style == Style::Chorale,
                range,
                ops::rules(&off, &[])?,
                &rests,
                &patterns,
            )?;
            let before = score.clone();
            doc.apply(&plan.transaction)
                .map_err(|e| Failure(report::command_error(&e)))?;
            finish(&path, &before, &doc, &out)?;
            if !out.json {
                for line in plan
                    .notes
                    .iter()
                    .chain(&ops::voice_checks(doc.score(), &plan))
                {
                    eprintln!("{line}");
                }
            }
            Ok(())
        }
        Cmd::Ai { cmd } => ai::run(cmd),
        Cmd::Shell { .. } | Cmd::Mcp { .. } => unreachable!("handled in main"),
        Cmd::Instruments { json } => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(instrument::INSTRUMENTS)
                        .expect("table serializes")
                );
            } else {
                print!("{}", ops::instruments_text());
            }
            Ok(())
        }
        Cmd::Schema { kind } => {
            let schema = match kind {
                SchemaKind::Commands => command_schema(),
                SchemaKind::Transaction => transaction_schema(),
                SchemaKind::Diff => diff_schema(),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&schema).expect("schema serializes")
            );
            Ok(())
        }
    }
}
