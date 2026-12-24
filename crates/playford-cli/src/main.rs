//! The Playford command-line tool. Scores are PTF files (docs/PTF.md); commands are
//! JSON (the same commands models use). Commands that change a score save it in place,
//! or to `--output`.

mod files;
mod look;
mod report;
mod shell;

use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use playford_core::{
    Document, PartId, Score, command_schema, diff, diff_schema, instrument, transaction_schema,
};
use playford_io::ptf::{self, IdMode, WriteOptions};

use files::Failure;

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
        /// Say everything: list every event of a range of bars, not just counts.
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
    },
    /// Voice the score's harmony spans as notes: in a two-staff part (a piano
    /// accompaniment, or with --style chorale two voices a staff), or in four parts,
    /// soprano first. What the voiced staves held in those bars is replaced. The
    /// voice-leading checks then run on the result.
    Voice {
        path: String,
        /// The part to voice into (a two-staff part), or four parts, soprano first.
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
        #[command(flatten)]
        out: Output,
    },
    /// Write a score as MusicXML 4.0, for other notation programs, or as a MIDI file.
    Export {
        path: String,
        /// Where to write it (- for standard output). The default is the score's
        /// name with the format's extension (.musicxml or .mid).
        #[arg(short, long)]
        output: Option<String>,
        /// MusicXML or MIDI. The default follows the output's extension (.mid or
        /// .midi for MIDI), or is MusicXML.
        #[arg(long, value_enum)]
        format: Option<files::Format>,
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

#[derive(clap::Args)]
struct Output {
    /// Save to this file instead of changing the original.
    #[arg(short, long)]
    output: Option<String>,
    /// Show what would change without saving.
    #[arg(long)]
    dry_run: bool,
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

fn main() -> ExitCode {
    let command = Cli::parse().command;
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
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure(msg)) => {
            eprintln!("{}", report::safe_lines(&msg));
            ExitCode::FAILURE
        }
    }
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A new score, written as PTF and loaded, so it is checked like any file.
fn new_score(
    parts: &[String],
    bars: u32,
    time: &str,
    key: &str,
    title: Option<&str>,
    composer: Option<&str>,
) -> Result<Document, Failure> {
    let mut text = String::from("ptf 1\n");
    if let Some(t) = title {
        text += &format!("title {}\n", quote(t));
    }
    if let Some(c) = composer {
        text += &format!("composer {}\n", quote(c));
    }
    for (i, p) in parts.iter().enumerate() {
        // A name the instrument table knows ("Clarinet in Bb", "Violin II") gives the
        // part that instrument, and its staves and transposition unless clefs are given.
        let (name, clefs) = match p.rsplit_once(':') {
            Some((n, c)) => (
                n.trim(),
                Some(c.split(',').map(str::trim).collect::<Vec<_>>().join(" ")),
            ),
            None => (p.trim(), None),
        };
        let probe = playford_core::Part {
            id: PartId(0),
            name: name.to_string(),
            instrument: None,
            transposition: Default::default(),
            staves: Default::default(),
        };
        let known = instrument::for_part(&probe);
        text += &format!("part p{} {}", i + 1, quote(name));
        if let Some(inst) = known {
            text += &format!(" instrument {}", quote(inst.id));
        }
        let clefs = clefs.unwrap_or_else(|| {
            known.map_or("treble".to_string(), |i| {
                i.clefs
                    .iter()
                    .map(|c| ptf::clef_name(*c))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        });
        text += &format!(" clefs {clefs}");
        if let Some(t) = known
            .map(|i| i.transposition)
            .filter(|t| *t != Default::default())
        {
            text += &format!(" transpose {}/{}", t.diatonic, t.chromatic);
        }
        text += "\n";
    }
    if bars == 0 {
        return Err(Failure("--bars must be at least 1".into()));
    }
    text += &format!("global 1: | time {time} key {key} |\n");
    if bars > 1 {
        text += &format!("global {bars}: | |\n");
    }
    ptf::load(&text).map_err(|errs| {
        Failure(
            errs.iter()
                .map(|e| format!("cannot create the score: {}", e.message))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    })
}

/// The instrument table as text: ID, name, sounding range, comfortable range, and
/// transposition, one instrument a line.
fn instruments_text() -> String {
    let pitch = |m: u8| {
        const NAMES: [&str; 12] = [
            "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        format!("{}{}", NAMES[m as usize % 12], m as i32 / 12 - 1)
    };
    let mut out = String::from(
        "ID               NAME                 RANGE (SOUNDING)  COMFORTABLE  WRITTEN\n",
    );
    for i in instrument::INSTRUMENTS {
        let t = i.transposition;
        let written = if t == Default::default() {
            "at pitch".to_string()
        } else {
            format!("{}/{}", t.diatonic, t.chromatic)
        };
        out += &format!(
            "{:<16} {:<20} {:<17} {:<12} {}\n",
            i.id,
            i.name,
            format!("{}-{}", pitch(i.range.0), pitch(i.range.1)),
            format!("{}-{}", pitch(i.comfortable.0), pitch(i.comfortable.1)),
            written
        );
    }
    out
}

pub(crate) fn bar_range(score: &Score, spec: &str) -> Result<std::ops::Range<usize>, Failure> {
    let bad = || {
        Failure(format!(
            "--bars {spec:?}: write a bar number or a range such as 5-12"
        ))
    };
    let (a, b) = match spec.split_once('-') {
        Some((a, b)) => (
            a.trim().parse().map_err(|_| bad())?,
            b.trim().parse().map_err(|_| bad())?,
        ),
        None => {
            let n: i64 = spec.trim().parse().map_err(|_| bad())?;
            (n, n)
        }
    };
    let index = |n: i64| {
        score
            .measure_index_for_number(n)
            .ok_or_else(|| Failure(format!("bar {n} does not exist")))
    };
    let (a, b) = (index(a)?, index(b)?);
    if b < a {
        return Err(bad());
    }
    Ok(a..b + 1)
}

pub(crate) fn part_ids(score: &Score, names: &[String]) -> Result<Option<Vec<PartId>>, Failure> {
    if names.is_empty() {
        return Ok(None);
    }
    names
        .iter()
        .map(|n| {
            score
                .parts()
                .find(|p| p.name.eq_ignore_ascii_case(n.trim()))
                .map(|p| p.id)
                .ok_or_else(|| Failure(format!("no part is named {n:?}")))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// Prints what changed, then saves unless this is a dry run.
fn finish(path: &str, before: &Score, doc: &Document, out: &Output) -> Result<(), Failure> {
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
            let doc = new_score(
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
        } => {
            let doc = files::load(&path)?;
            let out = files::export(&doc, &path, output.as_deref(), format)?;
            if out != "-" {
                println!("wrote {out}");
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
            let bytes = std::fs::read(&path)
                .map_err(|e| Failure(format!("{}: {e}", report::safe(&path))))?;
            let imported = playford_io::musicxml::import_bytes(&bytes).map_err(|e| {
                Failure(format!(
                    "{}: {}",
                    report::safe(&path),
                    report::safe(&e.to_string())
                ))
            })?;
            let losses = report::losses(&imported.losses, all);
            if strict && !imported.losses.is_empty() {
                return Err(Failure(format!(
                    "{}: not imported (--strict): {} thing(s) would be lost\n{losses}",
                    report::safe(&path),
                    imported.losses.len()
                )));
            }
            let s = imported.document.score();
            let summary = format!(
                "imported {}: {} part(s), {} bar(s), {} event(s)",
                report::safe(&path),
                s.part_count(),
                s.measure_count(),
                s.event_count()
            );
            let note = if losses.is_empty() {
                summary
            } else {
                format!("{summary}\n{losses}")
            };
            if out == "-" {
                print!("{}", ptf::save(&imported.document));
                eprintln!("{note}");
            } else {
                files::save(&imported.document, &out)?;
                println!("{note}\nwrote {}", report::safe(&out));
            }
            Ok(())
        }
        Cmd::Check { path } => {
            let doc = files::load(&path)?;
            let s = doc.score();
            let staves = s.staves().count();
            println!(
                "{path}: ok: {} part(s), {} staff(s), {} bar(s), {} event(s)",
                s.part_count(),
                staves,
                s.measure_count(),
                s.event_count()
            );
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
            slices,
            json,
            rules,
            write,
            output,
            dry_run,
        } => {
            use playford_theory::{Rule, Rules};
            if rules {
                for r in Rule::ALL {
                    println!("{:<26} {}", r.id(), r.description());
                }
                return Ok(());
            }
            let path = path.expect("clap requires a path");
            let mut doc = files::load(&path)?;
            let score = doc.score();
            let mut opts = playford_theory::Options {
                bars: bars.map(|b| bar_range(score, &b)).transpose()?,
                rules: Rules::all(),
                ..Default::default()
            };
            for name in &off {
                let rule = Rule::from_id(name).ok_or_else(|| {
                    Failure(format!(
                        "--off {name:?}: no such check (playford analyze --rules lists them)"
                    ))
                })?;
                opts.rules.turn_off(rule);
            }
            let analysis = playford_theory::analyze(score, &opts);
            if write {
                let Some(command) = analysis.harmony_command(score) else {
                    return Err(Failure("the score has no bars to analyze".into()));
                };
                let before = score.clone();
                doc.apply(&playford_core::Transaction {
                    label: "Write chords from analysis".into(),
                    commands: vec![command],
                })
                .map_err(|e| Failure(report::safe(&e.to_string())))?;
                let out = Output {
                    output,
                    dry_run,
                    json,
                    words: None,
                };
                return finish(&path, &before, &doc, &out);
            }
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
            out,
        } => {
            use playford_theory::{Rule, Rules, Texture};
            let mut doc = files::load(&path)?;
            let score = doc.score();
            let ids = part_ids(score, &parts)?.unwrap_or_default();
            let staves: Vec<Vec<playford_core::StaffId>> = ids
                .iter()
                .map(|p| {
                    score
                        .part(*p)
                        .expect("found")
                        .staves
                        .iter()
                        .copied()
                        .collect()
                })
                .collect();
            let texture = match staves.as_slice() {
                [s] if s.len() == 2 => {
                    let (upper, lower) = (s[0], s[1]);
                    match style {
                        Style::Keyboard => Texture::Keyboard { upper, lower },
                        Style::Chorale => Texture::Chorale { upper, lower },
                    }
                }
                [a, b, c, d] if [a, b, c, d].iter().all(|s| s.len() == 1) => {
                    Texture::Parts([a[0], b[0], c[0], d[0]])
                }
                _ => {
                    return Err(Failure(
                        "--part: name one part with two staves, or four one-staff parts (soprano first)"
                            .into(),
                    ));
                }
            };
            let mut rules = Rules::all();
            for name in &off {
                let rule = Rule::from_id(name).ok_or_else(|| {
                    Failure(format!(
                        "--off {name:?}: no such check (playford analyze --rules lists them)"
                    ))
                })?;
                rules.turn_off(rule);
            }
            let range = bars.map(|b| bar_range(score, &b)).transpose()?;
            let opts = playford_theory::VoiceOptions {
                bars: range.clone(),
                texture,
                weights: playford_theory::Weights::following(&rules),
            };
            let voiced =
                playford_theory::voice(score, &opts).map_err(|e| Failure(report::safe(&e)))?;
            let before = score.clone();
            doc.apply(&voiced.transaction)
                .map_err(|e| Failure(report::safe(&e.to_string())))?;
            finish(&path, &before, &doc, &out)?;
            if out.json {
                return Ok(());
            }
            for s in &voiced.skipped {
                eprintln!(
                    "bar {}: left {} as rests: {}",
                    s.bar,
                    report::safe(&s.symbol),
                    s.reason
                );
            }
            if voiced.moved > 0 {
                eprintln!(
                    "{} span(s) moved to the nearest sixteenth to be written",
                    voiced.moved
                );
            }
            let voiced_staves: Vec<_> = texture.lines().iter().map(|l| l.staff).collect();
            let analysis = playford_theory::analyze(
                doc.score(),
                &playford_theory::Options {
                    bars: range,
                    rules,
                    ..Default::default()
                },
            );
            for i in &analysis.issues {
                let ours = i.events.iter().any(|e| {
                    doc.score()
                        .event_loc(*e)
                        .is_some_and(|l| voiced_staves.contains(&l.staff))
                });
                if ours {
                    eprintln!(
                        "bar {} beat {}: {}",
                        i.at.bar,
                        i.at.beat,
                        report::safe(&i.message)
                    );
                }
            }
            Ok(())
        }
        Cmd::Shell { .. } => unreachable!("handled in main"),
        Cmd::Instruments { json } => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(instrument::INSTRUMENTS)
                        .expect("table serializes")
                );
            } else {
                print!("{}", instruments_text());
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
