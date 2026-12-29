//! The AI panel: a feature chosen from the list, its arguments as fields made from
//! its schema, and a run on a worker thread, with what the model writes shown as it
//! comes and a way to stop it. A run is made by [`playford_ai::run`], as on the
//! command line: the same keys, budget, log and guard. What it proposes goes to the
//! editor as previews ([`crate::editor::Editor::offer`]), accepted or rejected here
//! or by key.

use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use playford_ai::{
    AiError, Cancel, Delta, Event, FeatureInfo, Kind, Provider, ProviderConfig, Ran, RunOptions,
};
use playford_core::Score;
use serde_json::{Map, Value};

use crate::editor::Offer;
use crate::keys::{self, Action};

/// Makes the provider a run talks to, on the run's own thread.
pub type MakeProvider = Arc<dyn Fn() -> Result<Box<dyn Provider>, AiError> + Send + Sync>;

/// The provider the command line would use: from `PLAYFORD_PROVIDER`,
/// `PLAYFORD_MODEL` and the settings file, with keys from the environment, the
/// settings file or the keychain.
pub fn configured() -> MakeProvider {
    Arc::new(|| ProviderConfig::default().with_env()?.build())
}

/// Argument names whose answers run to sentences.
const LONG: &[&str] = &["question", "prompt", "notes", "hint"];

/// How an argument is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Line,
    Lines,
    Number,
    /// The feature's default, yes or no.
    YesNo,
    /// The feature's default, or one of these.
    OneOf(Vec<String>),
    /// Text a line each.
    List,
}

/// One argument's field.
#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub about: String,
    pub kind: FieldKind,
    pub needed: bool,
    pub text: String,
    /// For a choice: 0 is the feature's default.
    pub choice: usize,
}

impl Field {
    fn label(&self) -> String {
        keys::capital(&self.name)
    }
}

/// The fields for a feature's arguments, from its schema. An argument the panel
/// cannot ask for well (compose's plan, an object) is left out; the command line
/// takes it.
pub fn fields(info: &FeatureInfo) -> Vec<Field> {
    let schema = &info.args_schema;
    let needed: Vec<&str> = schema["required"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(props) = schema["properties"].as_object() else {
        return Vec::new();
    };
    props
        .iter()
        .filter_map(|(name, p)| {
            let kind = match (p["type"].as_str(), p["enum"].as_array()) {
                (_, Some(choices)) => FieldKind::OneOf(
                    choices
                        .iter()
                        .filter_map(|c| c.as_str().map(String::from))
                        .collect(),
                ),
                (Some("string"), _) if LONG.contains(&name.as_str()) => FieldKind::Lines,
                (Some("string"), _) => FieldKind::Line,
                (Some("integer"), _) => FieldKind::Number,
                (Some("boolean"), _) => FieldKind::YesNo,
                (Some("array"), _) if p["items"]["type"] == "string" => FieldKind::List,
                _ => return None,
            };
            Some(Field {
                name: name.clone(),
                about: p["description"].as_str().unwrap_or_default().to_string(),
                kind,
                needed: needed.contains(&name.as_str()),
                text: String::new(),
                choice: 0,
            })
        })
        .collect()
}

/// The arguments the fields give, as the feature takes them: only those filled in.
pub fn args(fields: &[Field]) -> Result<Value, String> {
    let mut m = Map::new();
    for f in fields {
        let text = f.text.trim();
        let v = match &f.kind {
            FieldKind::Line | FieldKind::Lines if !text.is_empty() => Value::from(text),
            FieldKind::Number if !text.is_empty() => Value::from(
                text.parse::<i64>()
                    .map_err(|_| format!("{} is a whole number", f.label()))?,
            ),
            FieldKind::YesNo if f.choice > 0 => Value::from(f.choice == 1),
            FieldKind::OneOf(c) if f.choice > 0 => Value::from(c[f.choice - 1].clone()),
            FieldKind::List if !text.is_empty() => Value::from(
                text.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>(),
            ),
            _ if f.needed => return Err(format!("{} is needed", f.label())),
            _ => continue,
        };
        m.insert(f.name.clone(), v);
    }
    Ok(Value::Object(m))
}

/// What the run's thread tells the window.
enum Msg {
    Call(u32, String),
    Thinking(String),
    Text(String),
    Done(u64, u64),
    Repair(String),
    Finished(Box<Ran>),
}

/// A run under way.
pub struct Job {
    /// The feature's name.
    pub title: String,
    /// The document's version when the run began: what it proposes is for that.
    pub version: u64,
    cancel: Cancel,
    rx: Receiver<Msg>,
    /// Where the run is, in a few words.
    pub status: String,
    /// What the model has written, thinking and answer, as it came.
    pub stream: String,
    /// What is being written into `stream` now: thinking or the answer.
    now: Option<bool>,
    /// Whether it has been told to stop.
    pub stopping: bool,
}

/// What a run gave, for the window.
pub enum Finished {
    /// Something to say only (a wait, or a failure).
    Said(String),
    /// An outcome to offer, and the line on what it used.
    Outcome(playford_ai::Outcome, String),
}

/// Most characters of a run's stream kept on screen.
const STREAM: usize = 200_000;

impl Job {
    /// Starts a run of `feature` on a copy of the score, on a thread of its own.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        make: MakeProvider,
        score: Score,
        version: u64,
        info: &FeatureInfo,
        args: Value,
        bars: Option<Range<usize>>,
        budget: u64,
        ctx: Option<egui::Context>,
    ) -> Job {
        let (tx, rx) = channel();
        let cancel = Cancel::new();
        let stop = cancel.clone();
        let id = info.id.to_string();
        std::thread::spawn(move || {
            let wake = move || {
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            };
            let finished = |ran: Ran| {
                let _ = tx.send(Msg::Finished(Box::new(ran)));
                wake();
            };
            let provider = match make() {
                Ok(p) => p,
                Err(e) => {
                    return finished(Ran {
                        result: Err(e),
                        used: Default::default(),
                        calls: 0,
                        provider: String::new(),
                        model: String::new(),
                    });
                }
            };
            let watch_tx = tx.clone();
            let watch_wake = wake.clone();
            let watch: playford_ai::Watcher = Box::new(move |e| {
                let msg = match e {
                    Event::Call { number, model } => Msg::Call(number, model.to_string()),
                    Event::Delta(Delta::Thinking(t)) => Msg::Thinking(t.to_string()),
                    Event::Delta(Delta::Text(t)) => Msg::Text(t.to_string()),
                    Event::Done(u) => Msg::Done(u.input_tokens, u.output_tokens),
                    Event::Repair(why) => Msg::Repair(why.to_string()),
                };
                let _ = watch_tx.send(msg);
                watch_wake();
            });
            let ran = playford_ai::run(
                provider.as_ref(),
                &score,
                &id,
                args,
                bars,
                RunOptions {
                    budget,
                    watch: Some(watch),
                    cancel: Some(stop),
                },
            );
            finished(ran);
        });
        Job {
            title: info.title.to_string(),
            version,
            cancel,
            rx,
            status: "starting".into(),
            stream: String::new(),
            now: None,
            stopping: false,
        }
    }

    /// Tells the run to stop: it makes no more calls, and the reply coming in is
    /// dropped.
    pub fn stop(&mut self) {
        self.cancel.cancel();
        self.stopping = true;
        self.status = "stopping".into();
    }

    fn write(&mut self, thinking: bool, text: &str) {
        if self.now != Some(thinking) {
            if self.now.is_some() {
                self.stream.push('\n');
            }
            self.stream += if thinking {
                "[thinking]\n"
            } else {
                "[answer]\n"
            };
            self.now = Some(thinking);
        }
        self.stream += &playford_session::report::safe_lines(text);
        if self.stream.len() > STREAM {
            let cut = self.stream.len() - STREAM;
            let cut = (cut..self.stream.len())
                .find(|i| self.stream.is_char_boundary(*i))
                .unwrap_or(cut);
            self.stream.drain(..cut);
        }
    }

    /// Takes in what the run has said since; what it gave, once it has finished,
    /// and anything to say on the way (a repair).
    pub fn poll(&mut self) -> (Option<Finished>, Vec<String>) {
        let mut say = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Call(n, model) => {
                    self.now = None;
                    if !self.stream.is_empty() {
                        self.stream.push_str("\n\n");
                    }
                    let model = playford_session::report::safe(&model);
                    self.stream += &format!("--- call {n} to {model} ---\n");
                    if !self.stopping {
                        self.status = format!("call {n} to {model}");
                    }
                }
                Msg::Thinking(t) => self.write(true, &t),
                Msg::Text(t) => self.write(false, &t),
                Msg::Done(i, o) => {
                    self.stream += &format!("\n--- {i} tokens in, {o} out ---");
                }
                Msg::Repair(why) => {
                    let why = playford_session::report::safe_lines(&why);
                    self.stream += &format!("\nSent back for repair: {why}");
                    say.push(format!("the answer went back for repair: {why}"));
                }
                Msg::Finished(ran) => {
                    let usage = ran.usage_line();
                    let done = match ran.result {
                        Ok(o) => Finished::Outcome(o, usage),
                        Err(AiError::Cancelled) => Finished::Said(format!(
                            "{}: stopped; nothing was changed {usage}",
                            self.title
                        )),
                        Err(e) => Finished::Said(format!(
                            "{}: {}",
                            self.title,
                            playford_session::report::safe(&e.to_string())
                        )),
                    };
                    return (Some(done), say);
                }
            }
        }
        (None, say)
    }
}

/// What was done in the panel.
#[derive(Debug, PartialEq)]
pub enum Used {
    Run,
    Action(Action),
    /// Keep this key in the system keychain for the provider.
    KeepKey(Kind, String),
}

/// The provider in use and whether it has a key, read when the panel is first
/// shown, and again after a key is kept.
pub struct Provided {
    pub kind: Kind,
    pub line: String,
    /// Whether a key is wanted and none was found.
    pub keyless: bool,
}

pub fn provided() -> Provided {
    let cfg = ProviderConfig::default().with_env();
    let Ok(cfg) = cfg else {
        let e = cfg.err().map(|e| e.to_string()).unwrap_or_default();
        return Provided {
            kind: Kind::Anthropic,
            line: playford_session::report::safe(&e),
            keyless: false,
        };
    };
    let kind = cfg.kind();
    let local = cfg.base_url.is_some();
    let found = playford_ai::keys::find(kind.id());
    let mut line = format!("{}, {}", kind.id(), cfg.model());
    if let Some(u) = &cfg.base_url {
        line += &format!(", at {u}");
    }
    line += &match &found {
        Some((_, source)) => format!(" (a key from {source})"),
        None if local => String::new(),
        None if kind == Kind::Anthropic => {
            " (no key kept; `ant auth login` also works)".to_string()
        }
        None => " (no key kept)".to_string(),
    };
    Provided {
        kind,
        line: playford_session::report::safe(&line),
        keyless: found.is_none() && !local,
    }
}

/// The panel's state.
pub struct Panel {
    pub features: Vec<FeatureInfo>,
    /// The feature chosen.
    pub at: usize,
    pub forms: Vec<Vec<Field>>,
    /// Whether to run on the selected bars only, when there is a selection.
    pub only_selection: bool,
    /// Most tokens a run may use, as typed.
    pub budget: String,
    /// A key being typed, to keep.
    pub key: String,
    pub job: Option<Job>,
    /// The last run's words.
    pub answer: String,
    /// The provider, once the panel has been shown.
    pub provided: Option<Provided>,
    pub make: MakeProvider,
}

impl Panel {
    pub fn new(make: MakeProvider) -> Panel {
        let features: Vec<FeatureInfo> = playford_ai::feature::registry()
            .iter()
            .map(|f| f.info())
            .collect();
        let forms = features.iter().map(fields).collect();
        Panel {
            features,
            at: 0,
            forms,
            only_selection: true,
            budget: playford_ai::DEFAULT_BUDGET.to_string(),
            key: String::new(),
            job: None,
            answer: String::new(),
            provided: None,
            make,
        }
    }

    pub fn feature(&self) -> &FeatureInfo {
        &self.features[self.at]
    }

    pub fn budget(&self) -> Result<u64, String> {
        self.budget
            .trim()
            .replace([',', '_'], "")
            .parse::<u64>()
            .ok()
            .filter(|b| *b > 0)
            .ok_or_else(|| "the most tokens is a whole number, such as 200000".into())
    }
}

/// What the panel is drawn from, besides its own state.
pub struct Shown<'a> {
    pub offer: Option<&'a Offer>,
    /// The bars selected, as bar numbers to show ("3 to 5").
    pub selection: Option<String>,
}

/// Draws the panel. `ids` gets its controls, first to last.
pub fn ui(ui: &mut egui::Ui, p: &mut Panel, s: &Shown, ids: &mut Vec<egui::Id>) -> Option<Used> {
    let mut used = None;
    if p.provided.is_none() {
        p.provided = Some(provided());
    }
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.heading("AI");
            if let Some(pr) = &p.provided {
                ui.label(egui::RichText::new(&pr.line).weak())
                    .on_hover_text(
                        "Chosen as on the command line: PLAYFORD_PROVIDER, PLAYFORD_MODEL and PLAYFORD_BASE_URL, or the settings file (playford ai status says where).",
                    );
                if pr.keyless {
                    ui.horizontal(|ui| {
                        let label = ui.label("Key");
                        let r = ui
                            .add(
                                egui::TextEdit::singleline(&mut p.key)
                                    .password(true)
                                    .desired_width(160.0),
                            )
                            .labelled_by(label.id)
                            .on_hover_text("Kept in the system keychain, as `playford ai login` does.");
                        ids.push(r.id);
                        let keep = ui.button("Keep");
                        ids.push(keep.id);
                        if keep.clicked() && !p.key.trim().is_empty() {
                            used = Some(Used::KeepKey(pr.kind, std::mem::take(&mut p.key)));
                        }
                    });
                }
            }
            ui.add_space(6.0);

            let running = p.job.is_some();
            ui.add_enabled_ui(!running, |ui| {
                let label = ui.label("Feature");
                let r = egui::ComboBox::from_id_salt("ai feature")
                    .selected_text(p.feature().title)
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for (i, f) in p.features.iter().enumerate() {
                            ui.selectable_value(&mut p.at, i, f.title);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ids.push(r.id);
                ui.label(egui::RichText::new(p.feature().description).weak());
                ui.add_space(4.0);
                let at = p.at;
                for f in &mut p.forms[at] {
                    field(ui, f, ids);
                }
                ui.add_space(4.0);
                match &s.selection {
                    Some(bars) => {
                        let r = ui.checkbox(
                            &mut p.only_selection,
                            format!("Only the selected bars ({bars})"),
                        );
                        ids.push(r.id);
                    }
                    None => {
                        ui.label("On the whole score (select bars to work on some)");
                    }
                }
                ui.horizontal(|ui| {
                    let label = ui.label("Most tokens");
                    let r = ui
                        .add(egui::TextEdit::singleline(&mut p.budget).desired_width(90.0))
                        .labelled_by(label.id)
                        .on_hover_text("The most the run may use, in and out, over all its calls.");
                    ids.push(r.id);
                });
            });
            ui.add_space(6.0);

            match &p.job {
                None => {
                    let r = ui.add(egui::Button::new("Run").min_size(egui::vec2(80.0, 28.0)));
                    ids.push(r.id);
                    if r.clicked() {
                        used = Some(Used::Run);
                    }
                }
                Some(job) => {
                    ui.horizontal(|ui| {
                        let r = ui
                            .add_enabled(
                                !job.stopping,
                                egui::Button::new("Stop").min_size(egui::vec2(80.0, 28.0)),
                            )
                            .on_hover_text(format!(
                                "{} ({})",
                                keys::name(Action::StopAi),
                                keys::shortcut_for(Action::StopAi).unwrap_or_default()
                            ));
                        ids.push(r.id);
                        if r.clicked() {
                            used = Some(Used::Action(Action::StopAi));
                        }
                        ui.spinner();
                        ui.label(format!("{}: {}", job.title, job.status));
                    });
                }
            }
            if let Some(job) = &p.job {
                stream(ui, "What the model is writing", &job.stream, ids);
            }

            if let Some(o) = s.offer {
                ui.separator();
                let (name, _) = &o.choices[o.at];
                let which = if o.choices.len() > 1 {
                    format!("On show: {} of {}, {name}", o.at + 1, o.choices.len())
                } else {
                    format!("On show: {name}")
                };
                ui.label(egui::RichText::new(which).strong());
                ui.horizontal_wrapped(|ui| {
                    let mut button = |ui: &mut egui::Ui, a: Action| {
                        let r = ui.button(keys::name(a)).on_hover_text(format!(
                            "{} ({})",
                            keys::capital(&keys::what(a)),
                            keys::shortcut_for(a).unwrap_or_default()
                        ));
                        ids.push(r.id);
                        if r.clicked() {
                            used = Some(Used::Action(a));
                        }
                    };
                    if o.choices.len() > 1 {
                        button(ui, Action::PrevChoice);
                        button(ui, Action::NextChoice);
                    }
                    button(ui, Action::PlayChoice);
                    button(ui, Action::Accept);
                    button(ui, Action::Reject);
                });
                ui.label(
                    egui::RichText::new("Added in green, changed in purple, taken away in red.")
                        .weak(),
                );
            }

            if !p.answer.is_empty() {
                ui.separator();
                let label = ui.label("Answer");
                let r = ui
                    .add(
                        egui::TextEdit::multiline(&mut p.answer.as_str())
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                ids.push(r.id);
            }
        });
    used
}

/// The model's writing, read-only, in a box that keeps to its end.
fn stream(ui: &mut egui::Ui, title: &str, text: &str, ids: &mut Vec<egui::Id>) {
    let r = egui::CollapsingHeader::new(title)
        .default_open(true)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("ai stream")
                .max_height(260.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut text.to_string().as_str())
                            .desired_width(f32::INFINITY)
                            .font(egui::TextStyle::Monospace),
                    );
                    ids.push(r.id);
                });
        });
    ids.push(r.header_response.id);
}

/// One argument's control, labelled with its name and described by its schema's
/// words.
fn field(ui: &mut egui::Ui, f: &mut Field, ids: &mut Vec<egui::Id>) {
    let name = if f.needed {
        format!("{} (needed)", f.label())
    } else {
        f.label()
    };
    let label = ui.label(name);
    let about = f.about.clone();
    let r = match &f.kind {
        FieldKind::Line | FieldKind::Number => {
            ui.add(egui::TextEdit::singleline(&mut f.text).desired_width(f32::INFINITY))
        }
        FieldKind::Lines => ui.add(
            egui::TextEdit::multiline(&mut f.text)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        ),
        FieldKind::List => ui.add(
            egui::TextEdit::multiline(&mut f.text)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("one a line"),
        ),
        FieldKind::YesNo | FieldKind::OneOf(_) => {
            let names: Vec<String> = match &f.kind {
                FieldKind::OneOf(c) => c.clone(),
                _ => vec!["yes".into(), "no".into()],
            };
            let shown = |i: usize| {
                if i == 0 {
                    "as the feature chooses".to_string()
                } else {
                    names[i - 1].clone()
                }
            };
            egui::ComboBox::from_id_salt(("ai arg", &f.name))
                .selected_text(shown(f.choice))
                .width(200.0)
                .show_ui(ui, |ui| {
                    for i in 0..=names.len() {
                        ui.selectable_value(&mut f.choice, i, shown(i));
                    }
                })
                .response
        }
    };
    let r = r.labelled_by(label.id).on_hover_text(&about);
    let ctx = ui.ctx().clone();
    ctx.accesskit_node_builder(r.id, |n| n.set_description(about));
    ids.push(r.id);
    ui.add_space(2.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fields_come_from_each_feature_s_schema_and_give_its_arguments() {
        let infos: Vec<FeatureInfo> = playford_ai::feature::registry()
            .iter()
            .map(|f| f.info())
            .collect();
        let find = |id: &str| infos.iter().find(|i| i.id == id).unwrap();

        let mut ask = fields(find("ask"));
        assert_eq!(ask.len(), 1);
        assert_eq!(ask[0].kind, FieldKind::Lines);
        assert!(ask[0].needed);
        assert_eq!(args(&ask).unwrap_err(), "Question is needed");
        ask[0].text = " What key is it in? ".into();
        assert_eq!(
            args(&ask).unwrap(),
            json!({"question": "What key is it in?"})
        );

        let mut h = fields(find("harmonize"));
        let get = |h: &mut Vec<Field>, n: &str| h.iter_mut().position(|f| f.name == n).unwrap();
        let t = get(&mut h, "texture");
        assert_eq!(
            h[t].kind,
            FieldKind::OneOf(vec!["keyboard".into(), "chorale".into()])
        );
        h[t].choice = 2;
        let v = get(&mut h, "voice");
        assert_eq!(h[v].kind, FieldKind::YesNo);
        h[v].choice = 2;
        let pat = get(&mut h, "patterns");
        assert_eq!(h[pat].kind, FieldKind::List);
        h[pat].text = "Piano: alberti 8\n\n Horn: repeated 4 ".into();
        assert_eq!(
            args(&h).unwrap(),
            json!({"texture": "chorale", "voice": false,
                   "patterns": ["Piano: alberti 8", "Horn: repeated 4"]})
        );

        let mut s = fields(find("suggest"));
        let c = s.iter().position(|f| f.name == "count").unwrap();
        s[c].text = "two".into();
        assert_eq!(args(&s).unwrap_err(), "Count is a whole number");
        s[c].text = "2".into();
        assert_eq!(args(&s).unwrap(), json!({"count": 2}));

        // Compose's plan is an object: left to the command line.
        assert!(fields(find("compose")).iter().all(|f| f.name != "plan"));
    }
}
