//! `playford ai`: running AI features on scores, and managing provider keys.

use std::path::PathBuf;

use clap::Subcommand;
use playford_ai::{Kind, ProviderConfig, keys};
use serde_json::{Value, json};

use crate::files::{self, Failure};
use crate::{Output, bar_range, finish, ops, report};

#[derive(clap::Args)]
pub struct ProviderFlags {
    /// anthropic (the default) or openai. Also PLAYFORD_PROVIDER.
    #[arg(long)]
    provider: Option<String>,
    /// The model. Defaults: claude-opus-5-6, gpt-6.2-sol. Also PLAYFORD_MODEL.
    #[arg(long)]
    model: Option<String>,
    /// Another endpoint, such as a local OpenAI-compatible server
    /// (http://localhost:11434/v1 for Ollama). Also PLAYFORD_BASE_URL.
    #[arg(long)]
    base_url: Option<String>,
    /// Record every call and its answer to this file, to replay later.
    #[arg(long, value_name = "FILE")]
    record: Option<PathBuf>,
    /// Answer from a file made with --record instead of calling a model.
    #[arg(long, value_name = "FILE", conflicts_with = "record")]
    replay: Option<PathBuf>,
    /// Most tokens the run may use, in and out, over all its calls.
    #[arg(long, default_value_t = ops::DEFAULT_BUDGET)]
    max_tokens: u64,
    /// Show the run as it happens, on standard error: each call to the model, its
    /// thinking (summarized, for Claude) and its answer as they stream in, and
    /// answers sent back for repair, with why.
    #[arg(short, long)]
    verbose: bool,
}

impl ProviderFlags {
    fn build(&self) -> Result<Box<dyn playford_ai::Provider>, Failure> {
        let ai = |e: playford_ai::AiError| Failure(e.to_string());
        ProviderConfig {
            kind: self
                .provider
                .as_deref()
                .map(Kind::parse)
                .transpose()
                .map_err(ai)?,
            model: self.model.clone(),
            base_url: self.base_url.clone(),
            record: self.record.clone(),
            replay: self.replay.clone(),
        }
        .with_env()
        .map_err(ai)?
        .build()
        .map_err(ai)
    }
}

#[derive(Subcommand)]
pub enum AiCmd {
    /// List the AI features and their arguments.
    List {
        /// Print JSON, with each feature's argument schema.
        #[arg(long)]
        json: bool,
    },
    /// Ask a question about a score.
    Ask {
        path: String,
        /// The question.
        #[arg(required = true, num_args = 1..)]
        question: Vec<String>,
        /// Only these bars, as bar numbers: 5 or 5-12.
        #[arg(long)]
        bars: Option<String>,
        #[command(flatten)]
        provider: ProviderFlags,
    },
    /// Run an AI feature on a score. A feature that proposes a change only shows it,
    /// unless --apply is given.
    Run {
        feature: String,
        path: String,
        /// A feature argument, as name=value. Repeat for more. name=@FILE reads the
        /// value from a file (as JSON, when it holds a JSON object or list).
        #[arg(short = 'a', long = "arg", value_name = "NAME=VALUE")]
        args: Vec<String>,
        /// The feature's arguments as a JSON object (merged with --arg).
        #[arg(long, value_name = "JSON")]
        args_json: Option<String>,
        /// Only these bars, as bar numbers: 5 or 5-12.
        #[arg(long)]
        bars: Option<String>,
        /// Make the proposed change (saving the score, or --output).
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        /// Write the proposed change to this file, as a transaction that
        /// `playford run` can apply later. A feature that offers several writes each
        /// to its own file, numbered (FILE-1.json, FILE-2.json), unless --choose.
        #[arg(long, value_name = "FILE")]
        proposal: Option<String>,
        /// For a feature that offers several changes (suggest): the one to apply or
        /// keep, counting from 1.
        #[arg(long, value_name = "N")]
        choose: Option<usize>,
        /// Write what the feature gives back as data (compose's plan) to this file,
        /// as JSON.
        #[arg(long, value_name = "FILE")]
        data: Option<String>,
        #[command(flatten)]
        provider: ProviderFlags,
        #[command(flatten)]
        out: Output,
    },
    /// Keep an API key in the system keychain. The key is read from standard input
    /// (hidden when typed). For Claude, `ant auth login` also works, with no key.
    Login {
        /// anthropic or openai.
        provider: String,
    },
    /// Remove a key kept with `login`.
    Logout { provider: String },
    /// Which keys are found and where, the provider and model used by default, and
    /// where the logs are.
    Status,
}

/// `FILE` numbered: "out.json" and 2 give "out-2.json".
fn numbered(file: &str, n: usize) -> String {
    let p = std::path::Path::new(file);
    match (p.file_stem(), p.extension()) {
        (Some(stem), Some(ext)) => p
            .with_file_name(format!(
                "{}-{n}.{}",
                stem.to_string_lossy(),
                ext.to_string_lossy()
            ))
            .to_string_lossy()
            .into_owned(),
        _ => format!("{file}-{n}"),
    }
}

pub fn run(cmd: AiCmd) -> Result<(), Failure> {
    let ai = |e: playford_ai::AiError| Failure(e.to_string());
    match cmd {
        AiCmd::List { json } => {
            if json {
                let infos: Vec<_> = playford_ai::feature::registry()
                    .iter()
                    .map(|f| f.info())
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&infos).expect("serializes")
                );
            } else {
                print!("{}", ops::features_text());
            }
            Ok(())
        }
        AiCmd::Ask {
            path,
            question,
            bars,
            provider,
        } => {
            let doc = files::load(&path)?;
            let score = doc.score();
            let bars = bars.map(|b| bar_range(score, &b)).transpose()?;
            let p = provider.build()?;
            let args = json!({"question": question.join(" ")});
            let (outcome, usage) = ops::ai_run(
                p.as_ref(),
                score,
                "ask",
                args,
                bars,
                provider.max_tokens,
                &mut 0,
                provider.verbose,
            )?;
            println!("{}", report::safe_lines(&outcome.text));
            eprintln!("{usage}");
            Ok(())
        }
        AiCmd::Run {
            feature,
            path,
            args,
            args_json,
            bars,
            apply,
            proposal,
            choose,
            data,
            provider,
            out,
        } => {
            // Before anything is spent.
            let several = playford_ai::feature::find(&feature)
                .map_err(ai)?
                .info()
                .alternatives;
            if several && apply && choose.is_none() {
                return Err(Failure(format!(
                    "{feature} offers several changes: say which to apply with --choose N, or keep them all with --proposal and apply one later with `playford run`"
                )));
            }
            if !several && choose.is_some() {
                return Err(Failure(format!(
                    "{feature} offers one change, so there is nothing to --choose"
                )));
            }
            if choose == Some(0) {
                return Err(Failure("--choose counts from 1".into()));
            }
            if apply {
                crate::check_output(&path, &out)?;
            }
            let mut doc = files::load(&path)?;
            let score = doc.score();
            let bars = bars.map(|b| bar_range(score, &b)).transpose()?;
            let args = feature_args(&args, args_json.as_deref())?;
            let p = provider.build()?;
            let (outcome, usage) = ops::ai_run(
                p.as_ref(),
                score,
                &feature,
                args,
                bars,
                provider.max_tokens,
                &mut 0,
                provider.verbose,
            )?;
            if out.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&outcome).expect("serializes")
                );
            } else if !outcome.text.is_empty() {
                println!("{}", report::safe_lines(&outcome.text));
            }
            eprintln!("{usage}");
            if let (Some(file), Some(value)) = (&data, &outcome.data) {
                let text = serde_json::to_string_pretty(value).expect("serializes");
                files::write_text(file, &(text + "\n"))?;
                eprintln!("wrote the data to {file}");
            }
            let tx = if outcome.alternatives.is_empty() {
                outcome.transaction
            } else {
                let alts = &outcome.alternatives;
                if let Some(n) = choose
                    && n > alts.len()
                {
                    return Err(Failure(format!(
                        "--choose {n}, but there {} only {}",
                        if alts.len() == 1 { "is" } else { "are" },
                        alts.len()
                    )));
                }
                let chosen = choose.map(|n| alts[n - 1].transaction.clone());
                if let (Some(file), None) = (&proposal, &chosen) {
                    for (i, alt) in alts.iter().enumerate() {
                        let name = numbered(file, i + 1);
                        let text =
                            serde_json::to_string_pretty(&alt.transaction).expect("serializes");
                        files::write_text(&name, &(text + "\n"))?;
                        eprintln!("wrote suggestion {} to {name}", i + 1);
                    }
                }
                if !apply && !out.json {
                    for (i, alt) in alts.iter().enumerate() {
                        if choose.is_some_and(|n| n != i + 1) {
                            continue;
                        }
                        println!("\n{}. {}", i + 1, report::safe(&alt.title));
                        let mut d = doc.clone();
                        d.apply(&alt.transaction).map_err(|e| {
                            Failure(format!(
                                "the proposed change does not apply: {}",
                                report::command_error(&e)
                            ))
                        })?;
                        let show = Output {
                            dry_run: true,
                            json: false,
                            ..out.clone()
                        };
                        finish(&path, score, &d, &show)?;
                    }
                }
                if chosen.is_none() || !apply {
                    if let (Some(file), Some(tx)) = (&proposal, &chosen) {
                        let text = serde_json::to_string_pretty(tx).expect("serializes");
                        files::write_text(file, &(text + "\n"))?;
                        eprintln!("wrote the proposed change to {file}");
                    }
                    eprintln!(
                        "Nothing was saved: run again with --apply --choose N, or keep them with --proposal and apply one with `playford run`."
                    );
                    return Ok(());
                }
                chosen
            };
            let Some(tx) = tx else {
                return Ok(());
            };
            if let Some(file) = &proposal {
                let text = serde_json::to_string_pretty(&tx).expect("serializes");
                files::write_text(file, &(text + "\n"))?;
                eprintln!("wrote the proposed change to {file}");
            }
            let before = score.clone();
            doc.apply(&tx).map_err(|e| {
                Failure(format!(
                    "the proposed change does not apply: {}",
                    report::command_error(&e)
                ))
            })?;
            let show = Output {
                dry_run: out.dry_run || !apply,
                json: false,
                ..out
            };
            if !out.json {
                finish(&path, &before, &doc, &show)?;
            } else if apply {
                files::save(&doc, show.output.as_deref().unwrap_or(&path))?;
            }
            if !apply {
                eprintln!(
                    "Nothing was saved: run again with --apply to make the change, or keep it with --proposal and apply it with `playford run`."
                );
            }
            Ok(())
        }
        AiCmd::Login { provider } => {
            let kind = Kind::parse(&provider).map_err(ai)?;
            if kind == Kind::Anthropic {
                eprintln!(
                    "(For Claude you can also run `ant auth login` instead and keep no key.)"
                );
            }
            let key = read_key()?;
            keys::store(kind.id(), &key).map_err(ai)?;
            println!("kept the {} key in the system keychain", kind.id());
            Ok(())
        }
        AiCmd::Logout { provider } => {
            let kind = Kind::parse(&provider).map_err(ai)?;
            if keys::forget(kind.id()).map_err(ai)? {
                println!("removed the {} key from the system keychain", kind.id());
            } else {
                println!("no {} key was kept in the system keychain", kind.id());
            }
            Ok(())
        }
        AiCmd::Status => {
            print!("{}", status()?);
            Ok(())
        }
    }
}

fn status() -> Result<String, Failure> {
    let mut out = String::new();
    for kind in [Kind::Anthropic, Kind::OpenAi] {
        let found = match keys::find(kind.id()) {
            Some((_, source)) => format!("a key, from {source}"),
            None if kind == Kind::Anthropic => "no key (the Anthropic SDK also reads ANTHROPIC_AUTH_TOKEN and `ant auth login` profiles)".into(),
            None => "no key (set OPENAI_API_KEY or run `playford ai login openai`; a local server needs none)".into(),
        };
        out += &format!("{}: {found}\n", kind.id());
    }
    let cfg = ProviderConfig::default()
        .with_env()
        .map_err(|e| Failure(e.to_string()))?;
    out += &format!("default: {}, model {}", cfg.kind().id(), cfg.model());
    if let Some(u) = &cfg.base_url {
        out += &format!(", at {u}");
    }
    out += "\n";
    out += &format!(
        "keychain: {}\n",
        if keys::keychain_enabled() {
            "on"
        } else {
            "off (PLAYFORD_NO_KEYCHAIN)"
        }
    );
    let file = playford_ai::settings::file();
    out += &match (&file.path, file.found) {
        (Some(p), true) => format!("settings file: {} (read)\n", p.display()),
        (Some(p), false) => format!("settings file: {} (none there)\n", p.display()),
        (None, _) => "settings file: off (PLAYFORD_ENV_FILE=off)\n".into(),
    };
    out += &match playford_ai::Log::from_env().dir() {
        Some(d) => format!("logs: {} (PLAYFORD_LOG=off turns them off)\n", d.display()),
        None => "logs: off\n".into(),
    };
    Ok(report::safe_lines(&out))
}

fn feature_args(pairs: &[String], json_text: Option<&str>) -> Result<Value, Failure> {
    let mut args = match json_text {
        Some(t) => {
            serde_json::from_str::<Value>(t).map_err(|e| Failure(format!("--args-json: {e}")))?
        }
        None => json!({}),
    };
    let Some(map) = args.as_object_mut() else {
        return Err(Failure("--args-json must be a JSON object".into()));
    };
    for p in pairs {
        let (k, v) = p
            .split_once('=')
            .ok_or_else(|| Failure(format!("--arg {p:?}: write name=value")))?;
        // name=@FILE: the file's text, or its JSON when it is JSON (an edited plan).
        let value = match v.strip_prefix('@') {
            Some(file) => {
                let text = files::read_text(file)?;
                serde_json::from_str::<Value>(&text)
                    .ok()
                    .filter(|v| v.is_object() || v.is_array())
                    .unwrap_or(Value::String(text))
            }
            None => Value::String(v.to_string()),
        };
        map.insert(k.trim().to_string(), value);
    }
    Ok(args)
}

fn read_key() -> Result<String, Failure> {
    use std::io::{BufRead, IsTerminal};
    let tty = std::io::stdin().is_terminal();
    if tty {
        eprint!("Paste the key and press Enter (it is not shown): ");
        echo(false);
    }
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    if tty {
        echo(true);
        eprintln!();
    }
    read.map_err(|e| Failure(format!("could not read the key: {e}")))?;
    Ok(line.trim().to_string())
}

#[cfg(unix)]
fn echo(on: bool) {
    let _ = std::process::Command::new("stty")
        .arg(if on { "echo" } else { "-echo" })
        .stdin(std::process::Stdio::inherit())
        .status();
}

#[cfg(not(unix))]
fn echo(_on: bool) {}
