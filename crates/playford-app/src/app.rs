//! The window: menus, the score, the command line and what is said, around an
//! [`Editor`].

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align2, Event, EventFilter, FontId, Key, Mesh, Rect, Sense, Shape, Stroke, Vec2,
    accesskit,
};
use playford_core::PartId;
use playford_render::Anchor;
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

use crate::editor::{Ask, Editor, HelpPage};
use crate::help::{self, Help};
use crate::keys::{self, Action};
use crate::mesh::Mark;
use crate::sound::{Output, Sound, Tick};
use crate::soundfonts::{Download, KNOWN, Known, Progress};
use crate::theme;
use playford_audio::KeyEvent;
use playford_session::entry::Key as EntryKey;

/// Pixels to a staff space at actual size.
const ZOOM: f32 = 10.0;
/// The smallest zoom, pixels to a staff space: a spread of pages on a small
/// screen.
const MIN_ZOOM: f32 = 1.0;
/// Room around the score, in staff spaces.
const MARGIN: f32 = 2.0;

pub struct App {
    editor: Editor,
    /// The appearance egui has been given.
    themed: Option<theme::Appearance>,
    /// Which change of the editor's text fonts egui has been given.
    fonts_installed: Option<u64>,
    zoom: f32,
    cmd: String,
    /// Where keys go next frame.
    focus: Focus,
    /// The part of the score on screen, in staff spaces, as of the last frame.
    seen: playford_render::Rect,
    /// Set once the user has said the window may close.
    closing: bool,
    title: String,
    help: Help,
    sound: Sound,
    /// The MIDI keyboard listened to, by port name.
    midi_in: Option<(String, playford_audio::MidiIn)>,
    /// Keys from it, sent from MIDI's thread.
    keys_tx: std::sync::mpsc::Sender<KeyEvent>,
    keys_rx: std::sync::mpsc::Receiver<KeyEvent>,
    /// Files the system asks to open while the app runs (the Finder, on macOS).
    opened: Option<std::sync::mpsc::Receiver<PathBuf>>,
    /// The MIDI keys held down now: a key pressed while others are held joins
    /// their chord.
    held: std::collections::BTreeSet<u8>,
    /// The MIDI inputs, and when they were last asked for.
    inputs: Option<(std::time::Instant, Vec<String>)>,
    /// A known SoundFont being downloaded.
    download: Option<Download>,
    /// Which panels are shown around the score.
    view: crate::files::View,
    /// The panels Score Only hid, to bring back.
    hidden: Option<crate::files::View>,
    /// The sidebar's tools as of the last frame, to know when it has the keyboard.
    tool_ids: Vec<egui::Id>,
    /// What is being typed into the sidebar's properties.
    fields: crate::sidebar::Fields,
    /// The sidebar's glyphs.
    icons: crate::sidebar::Icons,
    ai: crate::ai::Panel,
    /// The logo, tessellated once.
    logo: crate::logo::Logo,
    /// Help → Check for Updates, while its window is open.
    updates: Option<crate::updates::Check>,
    /// Whether the About window is open.
    about: bool,
    /// The playback event last scrolled to, so the score scrolls once per move.
    shown_head: Option<playford_core::EventId>,
    /// A fit asked for, made when the score is next drawn: two pages (`true`)
    /// or one.
    fit: Option<bool>,
    /// The AI panel's controls as of the last frame.
    ai_ids: Vec<egui::Id>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Score,
    Sidebar,
    Ai,
    CommandLine,
    Unchanged,
}

impl App {
    pub fn new(mut editor: Editor) -> App {
        let (keys_tx, keys_rx) = std::sync::mpsc::channel();
        let view = crate::files::view();
        editor.set_pages(view.pages);
        App {
            editor,
            themed: None,
            fonts_installed: None,
            zoom: ZOOM,
            cmd: String::new(),
            focus: Focus::Score,
            seen: playford_render::Rect::default(),
            closing: false,
            title: String::new(),
            help: Help::new(),
            sound: Sound::new(),
            midi_in: None,
            keys_tx,
            keys_rx,
            opened: None,
            held: Default::default(),
            inputs: None,
            download: None,
            view,
            hidden: None,
            tool_ids: Vec::new(),
            fields: Default::default(),
            icons: crate::sidebar::Icons::new(playford_render::Font::bravura()),
            ai: crate::ai::Panel::new(crate::ai::configured()),
            ai_ids: Vec::new(),
            logo: crate::logo::Logo::new(),
            about: false,
            updates: None,
            shown_head: None,
            fit: None,
        }
    }

    /// The app, opening the files that come from here too.
    pub fn with_opened(mut self, opened: std::sync::mpsc::Receiver<PathBuf>) -> App {
        self.opened = Some(opened);
        self
    }

    /// The app, running AI features with this provider instead of the one
    /// configured.
    #[cfg(test)]
    pub fn with_provider(mut self, make: crate::ai::MakeProvider) -> App {
        self.ai = crate::ai::Panel::new(make);
        self
    }

    /// Starts the chosen feature on the score, or on the selected bars.
    fn run_ai(&mut self, ctx: &egui::Context) {
        if self.ai.job.is_some() {
            self.editor.say("an AI run is already under way".into());
            return;
        }
        let at = self.ai.at;
        let args = match crate::ai::args(&self.ai.forms[at]) {
            Ok(a) => a,
            Err(e) => return self.editor.say(e),
        };
        let budget = match self.ai.budget() {
            Ok(b) => b,
            Err(e) => return self.editor.say(e),
        };
        let bars = if self.ai.only_selection {
            self.editor.selected_bars()
        } else {
            None
        };
        let info = self.ai.feature().clone();
        let score = self.editor.score().clone();
        let version = self.editor.doc().version();
        self.ai.answer.clear();
        self.ai.job = Some(crate::ai::Job::start(
            self.ai.make.clone(),
            score,
            version,
            &info,
            args,
            bars,
            budget,
            Some(ctx.clone()),
        ));
        self.editor.say(format!("{}: running", info.title));
    }

    /// Takes in what the AI run has done since the last frame.
    fn ai_progress(&mut self) {
        let Some(job) = &mut self.ai.job else {
            return;
        };
        let (finished, said) = job.poll();
        for s in said {
            self.editor.say(s);
        }
        let Some(finished) = finished else {
            return;
        };
        let job = self.ai.job.take().expect("polled");
        use crate::ai::Finished;
        match finished {
            Finished::Said(s) => {
                self.editor.output.push(s.clone());
                self.editor.say(s);
            }
            Finished::Outcome(o, usage) => {
                self.ai.answer = playford_session::report::safe_lines(o.text.trim());
                self.editor.output.push(format!("{} {usage}", job.title));
                if self.editor.doc().version() != job.version
                    && (o.transaction.is_some() || !o.alternatives.is_empty())
                {
                    let s = format!(
                        "{}: the score changed while the model worked, so its change was set aside; run it again",
                        job.title
                    );
                    self.editor.output.push(s.clone());
                    self.editor.say(s);
                } else {
                    self.editor.offer(&job.title, o);
                }
            }
        }
    }

    /// Shows the AI panel and gives it the keyboard, or, when it has the keyboard,
    /// hides it.
    fn toggle_ai(&mut self, ctx: &egui::Context) {
        if self.view.ai && self.pane(ctx) == Focus::Ai {
            self.view.ai = false;
            self.focus = Focus::Score;
            self.editor.say("AI panel hidden".into());
        } else {
            self.view.ai = true;
            self.focus = Focus::Ai;
            self.editor.say("AI panel".into());
        }
        crate::files::remember_view(&self.view);
    }

    /// Shows or hides a panel, or (Score Only) all of them, and says what changed.
    /// A panel that goes takes the keyboard back to the score.
    fn toggle_panel(&mut self, action: Action, ctx: &egui::Context) {
        use crate::files::View;
        let before = self.view;
        match action {
            Action::ToggleTools => self.view.tools = !self.view.tools,
            Action::ToggleAiPanel => self.view.ai = !self.view.ai,
            Action::ToggleBottom => self.view.bottom = !self.view.bottom,
            Action::PageView => {
                self.view.pages = !self.view.pages;
                self.editor.set_pages(self.view.pages);
                crate::files::remember_view(&self.view);
                self.editor.say(
                    if self.view.pages {
                        "page view"
                    } else {
                        "one long line"
                    }
                    .into(),
                );
                return;
            }
            Action::ScoreOnly => {
                let none = View {
                    tools: false,
                    ai: false,
                    bottom: false,
                    pages: self.view.pages,
                    appearance: self.view.appearance,
                };
                self.view = match self.hidden.take() {
                    // The panels come back; how the score is shown stays.
                    Some(v) => View {
                        pages: self.view.pages,
                        appearance: self.view.appearance,
                        ..v
                    },
                    None if self.view == none => View {
                        pages: self.view.pages,
                        appearance: self.view.appearance,
                        ..View::default()
                    },
                    None => {
                        self.hidden = Some(self.view);
                        none
                    }
                };
            }
            _ => return,
        }
        if action != Action::ScoreOnly {
            self.hidden = None;
        }
        self.editor.set_pages(self.view.pages);
        let gone = match self.pane(ctx) {
            Focus::Sidebar => !self.view.tools,
            Focus::Ai => !self.view.ai,
            Focus::CommandLine => !self.view.bottom,
            _ => false,
        };
        if gone {
            self.focus = Focus::Score;
        }
        crate::files::remember_view(&self.view);
        let said: Vec<String> = [
            ("tools", before.tools, self.view.tools),
            ("AI panel", before.ai, self.view.ai),
            ("command line", before.bottom, self.view.bottom),
        ]
        .iter()
        .filter(|(_, b, a)| b != a)
        .map(|(name, _, on)| format!("{name} {}", if *on { "shown" } else { "hidden" }))
        .collect();
        if !said.is_empty() {
            self.editor.say(said.join(", "));
        }
    }

    /// The pane that has the keyboard: the score when nothing else has.
    fn pane(&self, ctx: &egui::Context) -> Focus {
        match ctx.memory(|m| m.focused()) {
            Some(id) if id == command_line_id() => Focus::CommandLine,
            Some(id) if self.tool_ids.contains(&id) => Focus::Sidebar,
            Some(id) if self.ai_ids.contains(&id) => Focus::Ai,
            _ => Focus::Score,
        }
    }

    /// Gives the keyboard to the next pane, or the one before: the score, the
    /// sidebar (when shown) and the command line, round.
    fn next_pane(&mut self, ctx: &egui::Context, forward: bool) {
        let mut panes = vec![Focus::Score];
        if self.view.tools {
            panes.push(Focus::Sidebar);
        }
        if self.view.ai {
            panes.push(Focus::Ai);
        }
        if self.view.bottom {
            panes.push(Focus::CommandLine);
        }
        let now = self.pane(ctx);
        let i = panes.iter().position(|p| *p == now).unwrap_or(0);
        let n = panes.len();
        self.focus = panes[if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }];
    }

    fn handle(&mut self, ask: Ask, ctx: &egui::Context) {
        match ask {
            Ask::Done => {}
            Ask::New => new_window(None),
            Ask::Open(path) => {
                let path = path.or_else(|| {
                    FileDialog::new()
                        .set_title("Open a score")
                        .add_filter("Scores", &["ptf", "musicxml", "xml"])
                        .pick_file()
                });
                if let Some(p) = path {
                    self.open(&p);
                }
                self.focus = Focus::Score;
            }
            Ask::Save(path) => {
                self.save(path);
                self.focus = Focus::Score;
            }
            Ask::Export(path) => {
                let path = path.or_else(|| {
                    let stem = self.stem();
                    FileDialog::new()
                        .set_title("Export")
                        .set_file_name(format!("{stem}.musicxml"))
                        .add_filter("MusicXML", &["musicxml"])
                        .add_filter("MIDI", &["mid"])
                        .add_filter("PDF", &["pdf"])
                        .add_filter("SVG picture", &["svg"])
                        .save_file()
                });
                if let Some(p) = path
                    && let Err(e) = self.editor.export(&p)
                {
                    self.editor.fail(e);
                }
                self.focus = Focus::Score;
            }
            Ask::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Ask::Pane(forward) => self.next_pane(ctx, forward),
            Ask::Ai => self.toggle_ai(ctx),
            Ask::Panel(a) => self.toggle_panel(a, ctx),
            Ask::PlayChoice => {
                if self.sound.playing() {
                    self.stop("stopped");
                } else if self.editor.offer.is_none() {
                    self.editor.say("no AI changes on offer".into());
                } else if let Some(span) = self.editor.offer_span() {
                    match self.sound.play(self.editor.shown_score(), &span) {
                        Ok(()) => self.editor.say("playing the change".into()),
                        Err(e) => self.editor.fail(playford_session::Failure(e)),
                    }
                } else {
                    self.editor.say(
                        "the change on show writes no notes; Play plays the score with it".into(),
                    );
                }
            }
            Ask::StopAi => match &mut self.ai.job {
                Some(job) if !job.stopping => {
                    job.stop();
                    self.editor.say("stopping the AI run".into());
                }
                Some(_) => self.editor.say("the AI run is stopping".into()),
                None => self.editor.say("no AI run under way".into()),
            },
            Ask::CommandLine => {
                if !self.view.bottom {
                    self.view.bottom = true;
                    crate::files::remember_view(&self.view);
                }
                self.focus = Focus::CommandLine;
            }
            Ask::Play => self.play_or_stop(),
            Ask::PlayFromStart => self.play_from_start(),
            Ask::Mute | Ask::Solo => {
                if let Some(part) = self.editor.caret_part() {
                    self.toggle_mix(part, ask == Ask::Solo);
                }
            }
            Ask::Help(page) => {
                let said = self.help.show_page(page);
                self.editor.say(said);
            }
            Ask::ReadScreen => self.editor.read_screen(self.seen),
            Ask::Zoom(f) => {
                self.zoom = if f == 0.0 {
                    ZOOM
                } else {
                    (self.zoom * f).clamp(MIN_ZOOM, 60.0)
                };
                self.editor.follow = true;
            }
            Ask::Fit(spread) => {
                // Pages first, if the score is on one long line.
                if !self.view.pages {
                    self.view.pages = true;
                    self.editor.set_pages(true);
                    crate::files::remember_view(&self.view);
                }
                self.fit = Some(spread);
            }
        }
    }

    fn play_or_stop(&mut self) {
        if self.sound.playing() {
            self.stop("stopped");
            return;
        }
        let Some(span) = self.editor.play_span() else {
            self.editor.say("nothing to play here".into());
            return;
        };
        // With an AI change on show, it is what is heard.
        match self.sound.play(self.editor.shown_score(), &span) {
            Ok(()) => self.editor.say("playing".into()),
            Err(e) => self.editor.fail(playford_session::Failure(e)),
        }
    }

    /// Plays the whole score from its start, from wherever playback is.
    fn play_from_start(&mut self) {
        let Some(span) = self.editor.whole_span() else {
            self.editor.say("nothing to play".into());
            return;
        };
        match self.sound.play(self.editor.shown_score(), &span) {
            Ok(()) => self.editor.say("playing from the start".into()),
            Err(e) => self.editor.fail(playford_session::Failure(e)),
        }
    }

    /// Mutes or solos a part, or undoes that, and says what is heard now. It takes
    /// effect from the next play.
    fn toggle_mix(&mut self, part: PartId, solo: bool) {
        let mix = &mut self.sound.mix;
        let set = if solo { &mut mix.solo } else { &mut mix.muted };
        if !set.remove(&part) {
            set.insert(part);
        }
        let score = self.editor.doc().score();
        let name = score.part(part).map_or("the part", |p| p.name.as_str());
        let state = match (mix.solo.contains(&part), mix.muted.contains(&part)) {
            (true, _) => "solo",
            (false, _) if !mix.solo.is_empty() => "not heard, another part is solo",
            (false, true) => "muted",
            (false, false) => "heard",
        };
        let mut said = format!("{name} {state}");
        if self.sound.playing() {
            said += ", from the next play";
        }
        self.editor.say(said);
    }

    /// The MIDI inputs, asked of the system at most once a second. Tests see none.
    fn midi_inputs(&mut self) -> Vec<String> {
        let stale = self
            .inputs
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed().as_secs_f64() > 1.0);
        if stale {
            let ports = if cfg!(test) {
                Vec::new()
            } else {
                playford_audio::midi_inputs()
            };
            self.inputs = Some((std::time::Instant::now(), ports));
        }
        self.inputs.as_ref().expect("just set").1.clone()
    }

    /// Listens to a MIDI input, or to none.
    fn listen(&mut self, port: Option<String>, ctx: &egui::Context) {
        self.midi_in = None;
        self.held.clear();
        let Some(port) = port else {
            self.editor.say("no MIDI input".into());
            return;
        };
        let tx = self.keys_tx.clone();
        let ctx = ctx.clone();
        match playford_audio::MidiIn::open(&port, move |k| {
            let _ = tx.send(k);
            ctx.request_repaint();
        }) {
            Ok(input) => {
                self.editor.say(format!(
                    "listening to MIDI input {port}; in note entry, its keys write notes"
                ));
                self.midi_in = Some((port, input));
            }
            Err(e) => self.editor.fail(playford_session::Failure(e)),
        }
    }

    /// Keys from the MIDI keyboard: in note entry each writes a note, or joins the
    /// chord of keys held with it; otherwise it is only heard.
    fn midi_keys(&mut self) {
        while let Ok(k) = self.keys_rx.try_recv() {
            match k {
                KeyEvent::On { key, .. } => {
                    if self.editor.entry_on {
                        let held = !self.held.is_empty();
                        if self.editor.enter_midi(key, held) {
                            self.sound_entered();
                        }
                    } else if let Some(staff) = self.editor.caret_staff() {
                        self.sound
                            .sound_keys(self.editor.doc().score(), staff, &[key]);
                    }
                    self.held.insert(key);
                }
                KeyEvent::Off { key } => {
                    self.held.remove(&key);
                }
            }
        }
    }

    /// Sounds the note just entered, if notes sound as they are entered.
    fn sound_entered(&mut self) {
        if self.sound.sound_entry
            && self.editor.entry_ok
            && let Some(e) = self.editor.last_entered()
        {
            self.sound.sound_event(self.editor.doc().score(), e);
        }
    }

    /// Stops playback and says where the caret is.
    fn stop(&mut self, why: &str) {
        self.sound.stop();
        let here = self.editor.here.clone();
        self.editor.say(format!("{why}, {here}"));
    }

    /// Opens a file here if this window holds an untouched new score, else in a
    /// window of its own.
    fn open(&mut self, path: &Path) {
        if !self.editor.is_blank() {
            new_window(Some(path));
            return;
        }
        match Editor::open(path) {
            Ok(e) => self.editor = e,
            Err(e) => self.editor.fail(e),
        }
    }

    /// Asks for a SoundFont and starts loading it; the window says when it is ready.
    fn choose_soundfont(&mut self) {
        let mut dialog = FileDialog::new()
            .set_title("Choose a SoundFont")
            .add_filter("SoundFont", &["sf2", "sf3"]);
        if let Some(dir) = crate::sound::soundfont_dir().filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.editor.say(format!(
                "loading the SoundFont {}",
                crate::sound::soundfont_name(&path)
            ));
            self.sound.choose(path);
        }
    }

    /// Asks whether to download a known SoundFont, saying what it is, its size,
    /// where it comes from and its license, and starts the download.
    fn offer_soundfont(&mut self, known: &'static Known) {
        let Some(dir) = crate::sound::soundfont_dir() else {
            self.editor.fail(playford_session::Failure(
                "no data folder to keep it in".into(),
            ));
            return;
        };
        let asked = MessageDialog::new()
            .set_level(MessageLevel::Info)
            .set_title(format!("Download {}?", known.name))
            .set_description(format!(
                "{}\n\nDownload {} MB from {}? It takes about {} MB of memory while \
                 playing.\n\nLicense: {}. Its terms are saved beside it.",
                known.about,
                known.megabytes(),
                known.host(),
                known.memory_mb,
                known.license_name
            ))
            .set_buttons(MessageButtons::YesNo)
            .show();
        if asked == MessageDialogResult::Yes {
            self.download = Some(Download::start(known, dir));
            self.editor.say(format!(
                "downloading {}, {} MB",
                known.name,
                known.megabytes()
            ));
        }
    }

    /// Says how a download is going, and loads the SoundFont when it is done.
    fn download_progress(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.download else { return };
        let name = d.known.name;
        match d.poll() {
            Progress::Working(None) => {}
            Progress::Working(Some(percent)) => {
                self.editor.say(format!("{name}: {percent}% downloaded"));
            }
            Progress::Done(r) => {
                self.download = None;
                match r {
                    Ok(path) => {
                        self.editor.say(format!("downloaded {name}; loading it"));
                        self.sound.choose(path);
                    }
                    Err(e) => self.editor.fail(playford_session::Failure(e)),
                }
            }
        }
        if self.download.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    /// The SoundFont menu: the known SoundFonts, to use or download, and any file.
    fn soundfont_menu(&mut self, ui: &mut egui::Ui) {
        let dir = crate::sound::soundfont_dir();
        let now = self.sound.soundfont().map(Path::to_path_buf);
        let mut offer = None;
        for known in &KNOWN {
            match dir.as_deref().and_then(|d| known.installed(d)) {
                Some(path) => {
                    if ui.radio(now.as_ref() == Some(&path), known.name).clicked()
                        && now.as_ref() != Some(&path)
                    {
                        self.editor
                            .say(format!("loading the SoundFont {}", known.name));
                        self.sound.choose(path);
                    }
                }
                None => match &self.download {
                    Some(d) if std::ptr::eq(d.known, known) => {
                        ui.label(format!(
                            "{}: downloading, {:.0}%",
                            known.name,
                            d.fraction() * 100.0
                        ));
                    }
                    _ => {
                        let label = format!("{} (download, {} MB)…", known.name, known.megabytes());
                        if ui
                            .add_enabled(self.download.is_none(), egui::Button::new(label))
                            .clicked()
                        {
                            offer = Some(known);
                        }
                    }
                },
            }
        }
        ui.separator();
        if ui.button("Choose File…").clicked() {
            self.choose_soundfont();
        }
        let font = now
            .as_deref()
            .map_or_else(|| "none".into(), crate::sound::soundfont_name);
        ui.weak(format!("In use: {font}"));
        if let Some(known) = offer {
            ui.close();
            self.offer_soundfont(known);
        }
    }

    /// Says when a chosen SoundFont has loaded, or why it could not.
    fn soundfont_chosen(&mut self) {
        match self.sound.chosen() {
            None => {}
            Some(Ok(name)) => {
                let later = if self.sound.playing() {
                    ", from the next play"
                } else {
                    ""
                };
                self.editor
                    .say(format!("playing with the SoundFont {name}{later}"));
            }
            Some(Err(e)) => self.editor.fail(playford_session::Failure(e)),
        }
    }

    fn stem(&self) -> String {
        Path::new(&self.editor.name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "score".into())
    }

    /// Saves, asking where if needed. Returns whether it saved.
    fn save(&mut self, path: Option<PathBuf>) -> bool {
        let path = path.or_else(|| {
            FileDialog::new()
                .set_title("Save the score")
                .set_file_name(format!("{}.ptf", self.stem()))
                .add_filter("Playford score", &["ptf"])
                .save_file()
        });
        let Some(path) = path else { return false };
        match self.editor.save(&path) {
            Ok(()) => true,
            Err(e) => {
                self.editor.fail(e);
                false
            }
        }
    }

    /// Asks what to do with unsaved changes. Returns whether to go on closing.
    fn may_close(&mut self) -> bool {
        if !self.editor.dirty() {
            return true;
        }
        let answer = MessageDialog::new()
            .set_level(MessageLevel::Warning)
            .set_title("Unsaved changes")
            .set_description(format!(
                "Save the changes to {} before closing?",
                self.editor.name
            ))
            .set_buttons(MessageButtons::YesNoCancelCustom(
                "Save".into(),
                "Don't Save".into(),
                "Cancel".into(),
            ))
            .show();
        match answer {
            MessageDialogResult::Custom(s) if s == "Save" => self.save(self.editor.path.clone()),
            MessageDialogResult::Yes => self.save(self.editor.path.clone()),
            MessageDialogResult::Custom(s) if s == "Don't Save" => true,
            MessageDialogResult::No => true,
            _ => false,
        }
    }

    fn menus(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut chosen = None;
        egui::MenuBar::new().ui(ui, |ui| {
            // The small logo, the P, as the brand guide gives it under 24 pixels.
            self.logo.show(ui, 14.0);
            ui.menu_button("File", |ui| {
                for action in [
                    Action::New,
                    Action::Open,
                    Action::Save,
                    Action::SaveAs,
                    Action::Export,
                    Action::Close,
                ] {
                    if menu_item(ui, action) {
                        chosen = Some(action);
                    }
                }
                ui.menu_button("Open Recent", |ui| {
                    let recent = crate::files::recent();
                    if recent.is_empty() {
                        ui.label("No recent files");
                    }
                    for p in recent {
                        if ui.button(p.display().to_string()).clicked() {
                            self.open(&p);
                        }
                    }
                });
            });
            ui.menu_button("Edit", |ui| {
                for action in [Action::Undo, Action::Redo] {
                    if menu_item(ui, action) {
                        chosen = Some(action);
                    }
                }
            });
            ui.menu_button("View", |ui| {
                for action in [
                    Action::ZoomIn,
                    Action::ZoomOut,
                    Action::ZoomReset,
                    Action::FitPage,
                    Action::FitSpread,
                    Action::ReadScreen,
                    Action::SayAll,
                    Action::CommandLine,
                    Action::NextPane,
                    Action::PageView,
                    Action::NextPartView,
                    Action::PrevPartView,
                ] {
                    if menu_item(ui, action) {
                        chosen = Some(action);
                    }
                }
                // The full score, or one part on its own.
                ui.menu_button("Part", |ui| {
                    let mut views: Vec<(Option<playford_core::PartId>, String)> =
                        vec![(None, "Full Score".into())];
                    views.extend(
                        self.editor
                            .doc()
                            .score()
                            .parts()
                            .map(|p| (Some(p.id), p.name.clone())),
                    );
                    for (view, name) in views {
                        if ui.radio(self.editor.part == view, name).clicked() {
                            self.editor.set_part_view(view);
                            ui.close();
                        }
                    }
                });
                // The score's paper, for pages and PDFs: a change to the score.
                ui.menu_button("Paper", |ui| {
                    let now = self.editor.doc().score().metadata().paper;
                    for paper in playford_core::Paper::ALL {
                        if ui.radio(now == paper, paper.name()).clicked() {
                            self.editor.set_paper(paper);
                            ui.close();
                        }
                    }
                });
                // The window's colours; the score is black on white in either.
                ui.menu_button("Appearance", |ui| {
                    for a in theme::Appearance::ALL {
                        if ui.radio(self.view.appearance == a, a.name()).clicked() {
                            self.view.appearance = a;
                            crate::files::remember_view(&self.view);
                            self.editor
                                .say(format!("appearance: {}", a.name().to_lowercase()));
                            ui.close();
                        }
                    }
                });
            });
            ui.menu_button("Play", |ui| {
                let label = if self.sound.playing() {
                    "Stop".to_string()
                } else {
                    keys::name(Action::Play)
                };
                if menu_item_named(ui, label, Action::Play) {
                    chosen = Some(Action::Play);
                }
                if menu_item(ui, Action::PlayFromStart) {
                    chosen = Some(Action::PlayFromStart);
                }
                ui.menu_button("Output", |ui| {
                    let mut choice = None;
                    let now = self.sound.output().clone();
                    if ui
                        .radio(now == Output::Synth, "Built-in synth (SoundFont)")
                        .clicked()
                    {
                        choice = Some(Output::Synth);
                    }
                    let ports = self.sound.midi_ports().to_vec();
                    if ports.is_empty() {
                        ui.label("No MIDI outputs");
                    }
                    for port in ports {
                        let this = Output::Midi(port.clone());
                        if ui.radio(now == this, format!("MIDI: {port}")).clicked() {
                            choice = Some(this);
                        }
                    }
                    if let Some(c) = choice {
                        let said = match &c {
                            Output::Synth => "playing through the built-in synth".to_string(),
                            Output::Midi(p) => format!("playing to MIDI output {p}"),
                        };
                        self.sound.set_output(c);
                        self.editor.say(said);
                    }
                });
                ui.menu_button("SoundFont", |ui| self.soundfont_menu(ui));
                ui.separator();
                ui.menu_button("MIDI Input", |ui| {
                    let now = self.midi_in.as_ref().map(|(p, _)| p.clone());
                    let mut choice = None;
                    if ui.radio(now.is_none(), "None").clicked() {
                        choice = Some(None);
                    }
                    let ports = self.midi_inputs();
                    if ports.is_empty() {
                        ui.label("No MIDI inputs");
                    }
                    for port in ports {
                        if ui.radio(now.as_ref() == Some(&port), &port).clicked() {
                            choice = Some(Some(port));
                        }
                    }
                    if let Some(c) = choice {
                        let ctx = ui.ctx().clone();
                        self.listen(c, &ctx);
                    }
                });
                if ui
                    .checkbox(
                        &mut self.sound.sound_entry,
                        "Sound Notes as They Are Entered",
                    )
                    .changed()
                {
                    let on = if self.sound.sound_entry { "on" } else { "off" };
                    self.editor
                        .say(format!("sounding notes as they are entered {on}"));
                }
                ui.separator();
                let parts: Vec<(PartId, String)> = self
                    .editor
                    .doc()
                    .score()
                    .parts()
                    .map(|p| (p.id, p.name.clone()))
                    .collect();
                let mut toggled = None;
                for (id, name) in parts {
                    let mix = &self.sound.mix;
                    let (mut muted, mut solo) = (mix.muted.contains(&id), mix.solo.contains(&id));
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut muted, format!("Mute {name}")).changed() {
                            toggled = Some((id, false));
                        }
                        if ui.checkbox(&mut solo, format!("Solo {name}")).changed() {
                            toggled = Some((id, true));
                        }
                    });
                }
                if let Some((id, solo)) = toggled {
                    self.toggle_mix(id, solo);
                }
            });
            ui.menu_button("AI", |ui| {
                for (i, f) in self.ai.features.iter().enumerate() {
                    if ui.button(format!("{}…", f.title)).clicked() {
                        self.ai.at = i;
                        self.view.ai = true;
                        self.focus = Focus::Ai;
                        self.editor.say(format!("AI panel, {}", f.title));
                    }
                }
                ui.separator();
                for action in [
                    Action::Ai,
                    Action::StopAi,
                    Action::Accept,
                    Action::Reject,
                    Action::NextChoice,
                    Action::PrevChoice,
                ] {
                    if menu_item(ui, action) {
                        chosen = Some(action);
                    }
                }
            });
            ui.menu_button("Help", |ui| {
                if menu_item(ui, Action::Keys) {
                    chosen = Some(Action::Keys);
                }
                if ui.button("Commands").clicked() {
                    let said = self.help.show_page(HelpPage::Commands);
                    self.editor.say(said);
                }
                ui.separator();
                if ui.button("Check for Updates").clicked() {
                    let ctx = ui.ctx().clone();
                    self.updates =
                        Some(crate::updates::Check::start(move || ctx.request_repaint()));
                    self.editor.say("checking for updates".into());
                }
                if ui.button("About Playford").clicked() {
                    self.about = true;
                    self.editor.say(format!(
                        "About Playford, version {}. Escape closes.",
                        env!("CARGO_PKG_VERSION")
                    ));
                }
            });
            // The panels' switches, at the far right, right to left.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (action, on) in [
                    (Action::ToggleAiPanel, self.view.ai),
                    (Action::ToggleBottom, self.view.bottom),
                    (Action::ToggleTools, self.view.tools),
                ] {
                    if panel_switch(ui, action, on) {
                        chosen = Some(action);
                    }
                }
            });
        });
        chosen
    }

    /// The keys pressed this frame, as actions: all of them when the score has the
    /// keyboard, only those that are not about the score's text otherwise.
    fn keys(&self, ui: &egui::Ui, score_focused: bool) -> Vec<Action> {
        ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        modifiers,
                        ..
                    } => keys::find(*key, *physical_key, *modifiers, self.editor.entry_on),
                    _ => None,
                })
                .filter(|a| score_focused || keys::global(*a))
                .collect()
        })
    }

    /// Makes a fit asked for, when the score is on pages: zooms so the page with
    /// the caret, or the two pages of the opening it is in (the first page on
    /// its own, then 2 and 3, 4 and 5, as a printed score opens), fit `area`,
    /// and says so. Gives the pages to scroll to, in staff spaces.
    fn fit_pages(&mut self, area: Vec2) -> Option<playford_render::Rect> {
        let spread = self.fit?;
        let pages = self.editor.display.pages.clone();
        let first = *pages.first()?;
        self.fit = None;
        let x = self
            .editor
            .caret_band()
            .map(|b| (b.x0 + b.x1) / 2.0)
            .or_else(|| self.editor.entry_line().map(|l| l.0));
        let at = x
            .and_then(|x| pages.iter().position(|p| p.x0 <= x && x <= p.x1))
            .unwrap_or(0);
        let shown: Vec<usize> = if !spread {
            vec![at]
        } else if at == 0 {
            vec![0]
        } else {
            let left = at - (1 - at % 2);
            (left..=left + 1).filter(|i| *i < pages.len()).collect()
        };
        let mut r = pages[shown[0]];
        for i in &shown[1..] {
            r = r.union(pages[*i]);
        }
        let (w, h) = if spread {
            (
                2.0 * first.width() + playford_render::PAGE_GAP,
                first.height(),
            )
        } else {
            (first.width(), first.height())
        };
        // A little room for the scroll bars.
        let room = area - Vec2::splat(16.0);
        self.zoom = (room.x / (w + 2.0 * MARGIN))
            .min(room.y / (h + 2.0 * MARGIN))
            .clamp(MIN_ZOOM, 60.0);
        self.editor.follow = false;
        let numbers: Vec<String> = shown.iter().map(|i| (i + 1).to_string()).collect();
        self.editor.say(match numbers.as_slice() {
            [one] => format!("page {one} fits the window"),
            _ => format!("pages {} fit the window", numbers.join(" and ")),
        });
        Some(r)
    }

    fn score(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let fitted = self.fit_pages(ui.available_size());
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let sp = self.zoom;
            let d = &self.editor.display;
            let size = Vec2::new(d.width + 2.0 * MARGIN, d.height + 2.0 * MARGIN) * sp;
            let pages = d.pages.clone();
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let id = score_id();
            let resp = ui.interact(rect, id, Sense::click() | Sense::FOCUSABLE);
            let origin = rect.min + Vec2::splat(MARGIN * sp);
            if self.focus == Focus::Score {
                resp.request_focus();
                self.focus = Focus::Unchanged;
            }
            if resp.clicked() {
                resp.request_focus();
                if let Some(p) = resp.interact_pointer_pos() {
                    let q = (p - origin) / sp;
                    self.editor.click(q.x, q.y);
                }
            }
            if resp.has_focus() {
                ctx.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        id,
                        EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: true,
                            ..Default::default()
                        },
                    )
                });
            }
            // The score is one accessible node: a document whose value is where the
            // caret is.
            let value = self.editor.here.clone();
            let part = self
                .editor
                .part
                .and_then(|p| self.editor.doc().score().part(p))
                .map_or(String::new(), |p| format!(", {} part", p.name));
            let label = if self.editor.entry_on {
                format!("Score: {}{part}, note entry", self.editor.name)
            } else {
                format!("Score: {}{part}", self.editor.name)
            };
            ctx.accesskit_node_builder(id, |n| {
                n.set_role(accesskit::Role::Document);
                n.set_label(label);
                n.set_value(value);
            });

            let clip = ui.clip_rect();
            self.seen = playford_render::Rect::new(
                (clip.min.x - origin.x) / sp,
                (clip.min.y - origin.y) / sp,
                (clip.max.x - origin.x) / sp,
                (clip.max.y - origin.y) / sp,
            );
            let painter = ui.painter_at(clip);
            let at = |x: f32, y: f32| origin + Vec2::new(x, y) * sp;
            if let Some(r) = fitted {
                let r = Rect::from_min_max(at(r.x0, r.y0), at(r.x1, r.y1));
                ui.scroll_to_rect(r, Some(egui::Align::Center));
            }
            // The score is black on white in either theme, edged in the theme's
            // secondary colour so white stands apart from ivory.
            let edge = Stroke::new(1.0, crate::theme::palette(&ctx).secondary);
            if pages.is_empty() {
                painter.rect_filled(rect, 0.0, theme::score::PAPER);
                painter.rect_stroke(rect, 0.0, edge, egui::StrokeKind::Inside);
            } else {
                for p in &pages {
                    let r = Rect::from_min_max(at(p.x0, p.y0), at(p.x1, p.y1));
                    painter.rect_filled(r, 0.0, theme::score::PAPER);
                    painter.rect_stroke(r, 0.0, edge, egui::StrokeKind::Outside);
                }
            }
            let ink = theme::score::NOTES;
            let to_screen = |b: playford_render::Rect| {
                Rect::from_min_max(at(b.x0 - 0.3, b.y0), at(b.x1 + 0.3, b.y1))
            };
            // The marks go under the ink: a tint for the selection and the caret,
            // whose band is the staff's full height, so a whole rest and a
            // sixteenth are highlighted alike.
            if let Some(sel) = self.editor.selection_box() {
                painter.rect_filled(to_screen(sel), 3.0, theme::score::SELECTION);
            }
            // The caret's band, outlined so it can be told from the paper.
            let (tint, tint_edge) = if resp.has_focus() {
                (theme::score::CARET, theme::score::CARET_EDGE)
            } else {
                (theme::score::CARET_IDLE, theme::score::CARET_IDLE_EDGE)
            };
            let mut entry_line = None;
            if let Some((x, y0, y1)) = self.editor.entry_line() {
                entry_line = Some((x, y0, y1));
                if self.editor.follow {
                    let r = Rect::from_min_max(at(x, y0), at(x, y1));
                    ui.scroll_to_rect(r.expand(6.0 * sp), None);
                    self.editor.follow = false;
                }
            } else if let Some(b) = self.sound.head().and_then(|e| self.editor.playhead_band(e)) {
                // Playing: one band over every part, where the music is; the
                // caret moves quietly with its own part beneath and shows again
                // when playback stops.
                let r = to_screen(b);
                painter.rect(
                    r,
                    3.0,
                    tint,
                    Stroke::new(1.5, tint_edge),
                    egui::StrokeKind::Inside,
                );
                if self.sound.head() != self.shown_head {
                    self.shown_head = self.sound.head();
                    ui.scroll_to_rect(r.expand(4.0 * sp), None);
                }
                self.editor.follow = false;
            } else if let Some(b) = self.editor.caret_band() {
                let r = to_screen(b);
                painter.rect(
                    r,
                    3.0,
                    tint,
                    Stroke::new(1.5, tint_edge),
                    egui::StrokeKind::Inside,
                );
                if self.editor.follow {
                    ui.scroll_to_rect(r.expand(4.0 * sp), None);
                    self.editor.follow = false;
                }
            }
            // Where a change on offer takes events away: a red band under the ink.
            for r in &self.editor.removed {
                painter.rect_filled(to_screen(*r), 3.0, theme::score::REMOVED_BAND);
            }
            // Under what it adds, a line; under what it changes, a dashed one: the
            // change shows without its colour too.
            for (r, m) in &self.editor.marked {
                let r = to_screen(*r);
                let y = r.bottom() + 0.5 * sp;
                let stroke = Stroke::new((0.15 * sp).max(1.5), mark_colour(*m));
                let (a, b) = (egui::pos2(r.left(), y), egui::pos2(r.right(), y));
                match m {
                    Mark::Changed => {
                        painter.extend(Shape::dashed_line(&[a, b], stroke, 0.6 * sp, 0.4 * sp));
                    }
                    _ => {
                        painter.line_segment([a, b], stroke);
                    }
                }
            }
            let mark = |m: Mark| match m {
                Mark::Ink => ink,
                m => mark_colour(m),
            };
            let mut mesh = Mesh::default();
            for strip in self.editor.mesh.visible(self.seen.grow(1.0)) {
                let base = mesh.vertices.len() as u32;
                for (v, m) in strip.tris.vertices.iter().zip(&strip.marks) {
                    mesh.colored_vertex(at(v[0], v[1]), mark(*m));
                }
                mesh.indices
                    .extend(strip.tris.indices.iter().map(|i| i + base));
                for t in &strip.texts {
                    let align = match t.anchor {
                        Anchor::Start => Align2::LEFT_BOTTOM,
                        Anchor::Middle => Align2::CENTER_BOTTOM,
                        Anchor::End => Align2::RIGHT_BOTTOM,
                    };
                    // Text sits on its baseline; the bottom of egui's text box is a
                    // little below it.
                    // In the PDF's typeface, at the PDF's widths.
                    let font = FontId::new(t.size * sp, theme::score_text());
                    let pos = at(t.x, t.y + t.size * 0.22);
                    let ink = mark(t.mark);
                    if t.italic {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            &t.text,
                            0.0,
                            egui::TextFormat {
                                font_id: font,
                                color: ink,
                                italics: true,
                                ..Default::default()
                            },
                        );
                        let galley = painter.layout_job(job);
                        let r = align.anchor_size(pos, galley.size());
                        painter.galley(r.min, galley, ink);
                    } else {
                        painter.text(pos, align, &t.text, font, ink);
                    }
                }
            }
            painter.add(Shape::mesh(mesh));

            if let Some((x, y0, y1)) = entry_line {
                // Entry: a bar where the next note goes, over the ink.
                let color = if resp.has_focus() {
                    theme::score::CARET_EDGE
                } else {
                    theme::score::CARET_IDLE_EDGE
                };
                painter.line_segment([at(x, y0), at(x, y1)], Stroke::new(2.5, color));
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.themed != Some(self.view.appearance) {
            self.themed = Some(self.view.appearance);
            theme::install(&ctx, self.view.appearance);
        }
        self.editor.refresh();
        let opened: Vec<PathBuf> = self.opened.iter().flat_map(|o| o.try_iter()).collect();
        for path in opened {
            self.open(&path);
        }
        if self.fonts_installed != Some(self.editor.text_fonts_changed) {
            self.fonts_installed = Some(self.editor.text_fonts_changed);
            ctx.set_fonts(theme::fonts(self.editor.text_fonts()));
        }
        if self.editor.downloading_fonts() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            if self.may_close() {
                self.closing = true;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        let title = format!(
            "{}{} — Playford",
            self.editor.name,
            if self.editor.dirty() { " (edited)" } else { "" }
        );
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        let mut actions = Vec::new();
        egui::Panel::top("menus").show(ui, |ui| {
            actions.extend(self.menus(ui));
        });

        // Playback: the caret follows the music; Escape stops it, and does
        // nothing else.
        self.midi_keys();
        self.download_progress(&ctx);
        self.soundfont_chosen();
        self.ai_progress();
        if self.sound.choosing() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        match self.sound.tick() {
            Tick::Nothing => {}
            Tick::Moved(e) => self.editor.follow_playback(e),
            Tick::Ended => {
                let here = self.editor.here.clone();
                self.editor.say(format!("end of playback, {here}"));
            }
        }
        if self.sound.playing() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            if !self.help.open
                && !self.about
                && self.updates.is_none()
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
            {
                self.stop("stopped");
            }
        }

        if let Some(found) = self.updates.as_mut().and_then(|c| c.poll()) {
            let said = found.say();
            self.editor.say(said);
        }
        // Escape closes the updates window, then About, then the help window, whatever has the
        // keyboard, and the score gets it back; the key does nothing else.
        if self.updates.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            self.updates = None;
            self.focus = Focus::Score;
            self.editor.say("updates closed".into());
        }
        if self.about && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.about = false;
            self.focus = Focus::Score;
            self.editor.say("About closed".into());
        }
        if self.help.open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.help.close();
            self.focus = Focus::Score;
            self.editor.say("help closed".into());
        }

        let cmd_id = command_line_id();
        // The score has the keys when it has focus, or when nothing has, but not
        // while a window is open over it (About, Check for Updates, Help): keys
        // there would otherwise edit or play a score the musician cannot see.
        // Shortcuts that work from anywhere (save, open) still do.
        let window_open = self.help.open || self.about || self.updates.is_some();
        let score_focused =
            !window_open && ctx.memory(|m| m.focused().is_none_or(|f| f == score_id()));
        // Say All reads a bar at a time; any key stops it and does nothing else.
        if self.editor.reading() {
            let pressed = ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::Key { pressed: true, .. }))
            });
            if pressed {
                self.editor.stop_reading();
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. })));
            } else {
                let now = ctx.input(|i| i.time);
                if let Some(next) = self.editor.tick_reading(now) {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                        (next - now).max(0.0),
                    ));
                }
            }
        }
        actions.extend(self.keys(ui, score_focused));

        // The status bar, always at the bottom: what is said, which is where the
        // screen reader hears it, and note entry's state.
        egui::Panel::bottom("status")
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(2.0);
                // The announcement: a polite live region, read without moving focus.
                // Every other announcement ends in a no-break space, so the same words
                // twice are still a change, and read again.
                if let Some(status) = self.editor.entry_status() {
                    ui.label(egui::RichText::new(status).strong());
                }
                // One line on screen, however long the answer: a list or a reading
                // would grow the bar past the window. The live region below still
                // carries all of it, and the command line's output keeps it.
                let r = ui.add(egui::Label::new(one_line(&self.editor.said)).truncate());
                let mut said = self.editor.said.clone();
                if self.editor.said_count % 2 == 1 {
                    said.push('\u{a0}');
                }
                ctx.accesskit_node_builder(r.id.with("live"), |n| {
                    n.set_role(accesskit::Role::Status);
                    n.set_live(accesskit::Live::Polite);
                    n.set_label(said);
                });
            });

        let bottom = self.view.bottom;
        // The command line and its output, above the status bar, resized by its
        // top edge.
        if bottom {
            egui::Panel::bottom("said")
                .resizable(true)
                .default_size(130.0)
                .min_size(80.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let label = ui.label("Command:");
                        let r = ui
                            .add(
                                egui::TextEdit::singleline(&mut self.cmd)
                                    .id(cmd_id)
                                    .hint_text(
                                        "a shell command, e.g. go 12, describe, undo; help lists them",
                                    )
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(label.id);
                        if self.focus == Focus::CommandLine {
                            r.request_focus();
                            self.focus = Focus::Unchanged;
                        }
                        if r.lost_focus() {
                            if ui.input(|i| i.key_pressed(Key::Enter)) {
                                let line = std::mem::take(&mut self.cmd);
                                let ask = self.editor.command(&line);
                                self.handle(ask, &ctx);
                                // Stay on the command line for the next command.
                                if self.focus == Focus::Unchanged {
                                    self.focus = Focus::CommandLine;
                                }
                            } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                                self.focus = Focus::Score;
                            }
                        }
                    });
                    // The latest output, readable by screen readers line by line.
                    let shown: String = {
                        let tail = self.editor.output.len().saturating_sub(40);
                        self.editor.output[tail..].join("\n")
                    };
                    egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let r = ui.add(
                                egui::TextEdit::multiline(&mut shown.as_str())
                                    .desired_width(f32::INFINITY)
                                    .font(egui::TextStyle::Monospace),
                            );
                            ui.ctx()
                                .accesskit_node_builder(r.id, |n| n.set_label("Output"));
                        });
                });
        }

        let mut ids = Vec::new();
        if self.view.tools {
            egui::Panel::left("tools")
                .resizable(true)
                .default_size(372.0)
                .show(ui, |ui| {
                    let part = self.editor.caret_part();
                    let mix = &self.sound.mix;
                    let (muted, soloed) = part.map_or((false, false), |p| {
                        (mix.muted.contains(&p), mix.solo.contains(&p))
                    });
                    let playing = self.sound.playing();
                    let props = self.editor.props();
                    let entry = self.editor.entry();
                    let state = crate::sidebar::State {
                        entry_on: self.editor.entry_on,
                        entry,
                        voice: entry.caret().map_or(1, |c| c.voice),
                        playing,
                        muted,
                        soloed,
                    };
                    use crate::sidebar::Used;
                    match crate::sidebar::ui(
                        ui,
                        &state,
                        props.as_ref(),
                        &mut self.fields,
                        &mut self.icons,
                        &mut ids,
                    ) {
                        None => {}
                        Some(Used::Tool(a)) => {
                            // A tool of entry turns entry on first; either way the
                            // keyboard goes back to the score.
                            if matches!(a, Action::Entry(_)) && !self.editor.entry_on {
                                actions.push(Action::ToggleEntry);
                            }
                            actions.push(a);
                            self.focus = Focus::Score;
                        }
                        Some(Used::Change(c)) => {
                            self.editor.change(c);
                            self.focus = Focus::Score;
                        }
                        Some(Used::Say(s)) => self.editor.say(s),
                    }
                });
            if self.focus == Focus::Sidebar {
                if let Some(first) = ids.first() {
                    ctx.memory_mut(|m| m.request_focus(*first));
                }
                self.focus = Focus::Unchanged;
            }
        } else if self.focus == Focus::Sidebar {
            self.focus = Focus::Score;
        }
        self.tool_ids = ids;

        let mut ai_ids = Vec::new();
        if self.view.ai {
            let selection = self.editor.selected_bars().map(|r| {
                let s = self.editor.score();
                let (a, b) = (s.measure_number(r.start), s.measure_number(r.end - 1));
                if a == b {
                    format!("bar {a}")
                } else {
                    format!("bars {a} to {b}")
                }
            });
            let shown = crate::ai::Shown {
                offer: self.editor.offer.as_ref(),
                selection,
            };
            let mut used = None;
            egui::Panel::right("ai")
                .resizable(true)
                .default_size(380.0)
                .show(ui, |ui| {
                    used = crate::ai::ui(ui, &mut self.ai, &shown, &mut ai_ids);
                });
            use crate::ai::Used;
            match used {
                None => {}
                Some(Used::Run) => self.run_ai(&ctx),
                Some(Used::Action(a)) => actions.push(a),
                Some(Used::KeepKey(kind, key)) => {
                    let said = match playford_ai::keys::store(kind.id(), key.trim()) {
                        Ok(()) => format!("kept the {} key in the system keychain", kind.id()),
                        Err(e) => format!("could not keep the key: {e}"),
                    };
                    self.ai.provided = None;
                    self.editor.say(said);
                }
            }
            if self.focus == Focus::Ai {
                if let Some(first) = ai_ids.first() {
                    ctx.memory_mut(|m| m.request_focus(*first));
                }
                self.focus = Focus::Unchanged;
            }
        } else if self.focus == Focus::Ai {
            self.focus = Focus::Score;
        }
        self.ai_ids = ai_ids;

        egui::CentralPanel::default().show(ui, |ui| self.score(ui));

        let commands = if self.help.page == HelpPage::Commands {
            self.editor.help_text()
        } else {
            String::new()
        };
        if crate::updates::ui(&ctx, &mut self.updates) {
            self.focus = Focus::Score;
        }
        if crate::about::ui(&ctx, &mut self.about, &self.logo) {
            self.focus = Focus::Score;
        }
        match self.help.ui(&ctx, &commands) {
            help::Done::Nothing => {}
            help::Done::Closed => self.focus = Focus::Score,
            help::Done::Say(said) => self.editor.say(said),
        }

        for a in actions {
            let ask = self.editor.act(a);
            if self.editor.reading() {
                ctx.request_repaint();
            }
            self.handle(ask, &ctx);
            if let Action::Entry(
                EntryKey::Letter(_)
                | EntryKey::Interval(_)
                | EntryKey::Sharp
                | EntryKey::Flat
                | EntryKey::Natural
                | EntryKey::OctaveUp
                | EntryKey::OctaveDown,
            ) = a
            {
                self.sound_entered();
            }
        }
    }
}

/// A switch for a panel, at the right of the menu bar: a small window drawn with
/// the panel's side filled in while it is shown. Read as a checkbox, with its key.
/// Returns whether it was pressed.
fn panel_switch(ui: &mut egui::Ui, action: Action, on: bool) -> bool {
    let name = keys::name(action);
    let key = keys::shortcut_for(action);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(26.0, 20.0), Sense::click());
    let v = ui.style().interact_selectable(&r, on);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if r.hovered() || r.has_focus() {
            painter.rect_filled(rect, 3.0, v.weak_bg_fill);
        }
        if r.has_focus() {
            painter.rect_stroke(
                rect.expand(1.0),
                3.0,
                ui.visuals().widgets.active.bg_stroke,
                egui::StrokeKind::Outside,
            );
        }
        let ink = v.text_color();
        let frame = Rect::from_center_size(rect.center(), Vec2::new(18.0, 13.0));
        let side = match action {
            Action::ToggleTools => {
                Rect::from_min_max(frame.min, egui::pos2(frame.min.x + 6.0, frame.max.y))
            }
            Action::ToggleAiPanel => {
                Rect::from_min_max(egui::pos2(frame.max.x - 6.0, frame.min.y), frame.max)
            }
            _ => Rect::from_min_max(egui::pos2(frame.min.x, frame.max.y - 4.5), frame.max),
        };
        if on {
            painter.rect_filled(side, 1.5, ink);
        } else {
            painter.rect_stroke(
                side,
                1.5,
                Stroke::new(1.0, ink.gamma_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
        }
        painter.rect_stroke(frame, 2.0, Stroke::new(1.3, ink), egui::StrokeKind::Inside);
    }
    let hover = match &key {
        Some(k) => format!("{} {name} ({k})", if on { "Hide" } else { "Show" }),
        None => name.clone(),
    };
    let r = r.on_hover_text(hover);
    r.widget_info(|| egui::WidgetInfo::selected(accesskit::Role::CheckBox, true, on, &name));
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_role(accesskit::Role::CheckBox);
        n.set_label(name);
        n.set_description(keys::what(action));
        if let Some(k) = key {
            n.set_keyboard_shortcut(k);
        }
        n.set_toggled(if on {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        });
    });
    r.clicked()
}

/// A menu item, named and showing its first key from the action list. Returns
/// whether it was chosen.
fn menu_item(ui: &mut egui::Ui, action: Action) -> bool {
    menu_item_named(ui, keys::name(action), action)
}

/// A menu item under another name (Stop for Play while playing).
fn menu_item_named(ui: &mut egui::Ui, label: String, action: Action) -> bool {
    let button = egui::Button::new(label);
    let button = match keys::shortcut_for(action) {
        Some(k) => button.shortcut_text(k),
        None => button,
    };
    ui.add(button).clicked()
}

/// The first line of `text`, and how many lines follow it in the output.
fn one_line(text: &str) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("");
    match lines.count() {
        0 => first.to_string(),
        1 => format!("{first} (1 more line in the output)"),
        n => format!("{first} ({n} more lines in the output)"),
    }
}

fn score_id() -> egui::Id {
    egui::Id::unique("score")
}

fn command_line_id() -> egui::Id {
    egui::Id::unique("command line")
}

/// Opens a score (or a new one) in a window of its own: a new process, so each
/// window has its own accessibility tree.
fn new_window(path: Option<&Path>) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    if let Some(p) = path {
        cmd.arg(p);
    }
    let _ = cmd.spawn();
}

/// The colour of what a change on show adds or changes.
fn mark_colour(m: Mark) -> egui::Color32 {
    match m {
        Mark::Changed => theme::score::CHANGED,
        _ => theme::score::ADDED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn harness() -> Harness<'static, App> {
        let doc = playford_io::ptf::load(
            "ptf 1\ntitle \"Test\"\npart fl \"Flute\" clefs treble\npart pno \"Piano\" clefs treble bass\nglobal 1-2: | time 3/4 key F major tempo 4=72 | |\nharmony 1-2: | F:2. | C7:2. |\nfl 1-2: | A5:8( G5:8 F5:4 C6:4) | [3:2/8 Bb5:8 A5:8 G5:8] F5:2 |\npno.1 1-2: | <F4 A4 C5>:2. | <E4 G4 Bb4 C5>:2. |\npno.2 1-2: | F3:4 C3:4 A2:4 | C3:2. |\n",
        )
        .unwrap();
        let editor = Editor::new(doc, None, "test.ptf".into());
        let mut h = Harness::builder()
            .with_size(Vec2::new(900.0, 600.0))
            .build_eframe(|_| App::new(editor));
        h.run_ok();
        h
    }

    #[test]
    fn the_window_takes_the_appearance_chosen() {
        let mut h = harness();
        for (name, theme) in [("Light", egui::Theme::Light), ("Dark", egui::Theme::Dark)] {
            h.get_by_label("View").click();
            h.run_ok();
            h.get_by_label("Appearance").click();
            h.run_ok();
            h.get_by_label(name).click();
            h.run_ok();
            h.run_ok();
            assert_eq!(said(&h), format!("appearance: {}", name.to_lowercase()));
            assert_eq!(h.ctx.theme(), theme);
            assert_eq!(
                h.ctx.global_style().visuals.panel_fill,
                crate::theme::palette(&h.ctx).bg
            );
            if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
                let image = h.render().expect("renders");
                image
                    .save(std::path::Path::new(&dir).join(format!("{name}.png").to_lowercase()))
                    .unwrap();
            }
        }
    }

    #[test]
    fn about_shows_the_logo_and_the_version_and_escape_closes_it() {
        let mut h = harness();
        h.get_by_label("Help").click();
        h.run_ok();
        h.get_by_label("About Playford").click();
        h.run_ok();
        h.run_ok();
        assert!(said(&h).starts_with("About Playford, version "));
        assert!(
            h.query_by_label(&format!("Version {}", env!("CARGO_PKG_VERSION")))
                .is_some()
        );
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            for (name, theme) in [
                ("about-dark", egui::Theme::Dark),
                ("about-light", egui::Theme::Light),
            ] {
                h.ctx.set_theme(theme);
                h.run_ok();
                let image = h.render().expect("renders");
                image
                    .save(std::path::Path::new(&dir).join(format!("{name}.png")))
                    .unwrap();
            }
        }
        // Keys for the score do nothing while About is over it.
        for key in [Key::ArrowRight, Key::N, Key::Space] {
            h.key_press(key);
            h.run_ok();
            assert!(said(&h).starts_with("About Playford, version "), "{key:?}");
        }
        assert!(!h.state().editor.entry_on);
        h.key_press(Key::Escape);
        h.run_ok();
        assert_eq!(said(&h), "About closed");
        assert!(h.query_by_label("About Playford").is_none());
    }

    #[test]
    fn any_key_stops_say_all_and_does_nothing_else() {
        let mut h = harness();
        h.state_mut().editor.act(crate::keys::Action::SayAll);
        h.run_ok();
        h.run_ok();
        assert!(h.state().editor.reading());
        assert!(said(&h).starts_with("Bar 1"), "{}", said(&h));
        let here = h.state().editor.here.clone();
        h.key_press(Key::ArrowRight);
        h.run_ok();
        assert!(!h.state().editor.reading());
        assert!(said(&h).starts_with("stopped reading"), "{}", said(&h));
        assert_eq!(
            h.state().editor.here,
            here,
            "the key only stopped the reading"
        );
    }

    #[test]
    fn a_page_or_two_pages_fit_the_window() {
        // Enough bars for three pages.
        let mut ptf =
            String::from("ptf 1\npart fl \"Flute\" clefs treble\nglobal 1: | time 4/4 |\n");
        for b in 1..=120 {
            ptf.push_str(&format!(
                "fl {b}: | C5:8 D5:8 E5:8 F5:8 G5:8 A5:8 B5:8 C6:8 |\n"
            ));
        }
        let editor = Editor::new(
            playford_io::ptf::load(&ptf).unwrap(),
            None,
            "fit.ptf".into(),
        );
        let mut h = Harness::builder()
            .with_size(Vec2::new(1000.0, 700.0))
            .build_eframe(|_| App::new(editor));
        h.run_ok();
        let cmd = egui::Modifiers::COMMAND;
        // Fit Page turns page view on, and the first page is seen whole.
        h.key_press_modifiers(cmd, Key::Num9);
        h.run_ok();
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "page 1 fits the window");
        let pages = h.state().editor.display.pages.clone();
        assert!(pages.len() >= 3, "{} pages", pages.len());
        let seen = h.state().seen;
        let whole = |r: playford_render::Rect| {
            seen.x0 <= r.x0 + 0.01
                && r.x1 <= seen.x1 + 0.01
                && seen.y0 <= r.y0 + 0.01
                && r.y1 <= seen.y1 + 0.01
        };
        assert!(whole(pages[0]), "{seen:?} shows {:?}", pages[0]);
        assert!(!whole(pages[1]));
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("fit-page.png"))
                .unwrap();
        }
        // On to the second page: the opening of pages 2 and 3 fits.
        let head = h
            .state()
            .editor
            .display
            .items
            .iter()
            .find(|i| {
                matches!(i.owner, playford_render::Owner::Note(..))
                    && i.bounds.x0 > pages[1].x0
                    && i.bounds.x1 < pages[1].x1
            })
            .map(|i| i.bounds)
            .unwrap();
        h.state_mut()
            .editor
            .click((head.x0 + head.x1) / 2.0, (head.y0 + head.y1) / 2.0);
        h.run_ok();
        h.key_press_modifiers(cmd, Key::Num8);
        h.run_ok();
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "pages 2 and 3 fit the window");
        let seen = h.state().seen;
        let whole = |r: playford_render::Rect| {
            seen.x0 <= r.x0 + 0.01
                && r.x1 <= seen.x1 + 0.01
                && seen.y0 <= r.y0 + 0.01
                && r.y1 <= seen.y1 + 0.01
        };
        assert!(whole(pages[1]) && whole(pages[2]), "{seen:?}");
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("fit-spread.png"))
                .unwrap();
        }
    }

    fn said(h: &Harness<'_, App>) -> String {
        h.get_by_role(accesskit::Role::Status)
            .accesskit_node()
            .label()
            .unwrap_or_default()
            .trim_end_matches('\u{a0}')
            .to_string()
    }

    #[test]
    fn the_score_is_one_node_that_says_where_the_caret_is() {
        let mut h = harness();
        let score = h.get_by_label("Score: test.ptf");
        assert_eq!(score.accesskit_node().role(), accesskit::Role::Document);
        assert!(
            score.is_focused(),
            "the score has the keyboard at the start"
        );
        assert!(
            score.value().unwrap().starts_with("A 5"),
            "{:?}",
            score.value()
        );
        assert!(said(&h).starts_with("test.ptf. A 5"), "{}", said(&h));

        h.key_press(Key::ArrowRight);
        h.run_ok();
        assert!(said(&h).starts_with("G 5"), "{}", said(&h));
        let value = h.get_by_label("Score: test.ptf").value().unwrap();
        assert!(value.starts_with("G 5"), "{value}");

        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::ArrowRight);
        h.run_ok();
        assert!(said(&h).contains("bar 2"), "{}", said(&h));

        h.key_press(Key::ArrowDown);
        h.run_ok();
        assert!(said(&h).contains("Piano"), "{}", said(&h));

        // The same words again are still a change, so they are read again.
        h.key_press(Key::W);
        h.run_ok();
        let first = h
            .get_by_role(accesskit::Role::Status)
            .accesskit_node()
            .label()
            .unwrap();
        h.key_press(Key::W);
        h.run_ok();
        let second = h
            .get_by_role(accesskit::Role::Status)
            .accesskit_node()
            .label()
            .unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn the_command_line_takes_shell_commands_and_escape_comes_back() {
        let mut h = harness();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::L);
        h.run_ok();
        let line = h.get_by_label("Command:");
        assert!(line.is_focused());
        line.type_text("go 2");
        h.run_ok();
        h.key_press(Key::Enter);
        h.run_ok();
        assert!(said(&h).contains("bar 2"), "{}", said(&h));
        assert!(
            h.get_by_label("Command:").is_focused(),
            "ready for the next"
        );
        h.key_press(Key::Escape);
        h.run_ok();
        assert!(h.get_by_label("Score: test.ptf").is_focused());
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::R);
        h.run_ok();
        assert!(said(&h).starts_with("Bar 1"), "{}", said(&h));
    }

    #[test]
    fn note_entry_writes_and_says_each_note() {
        let mut h = harness();
        h.key_press(Key::N);
        h.run_ok();
        assert!(
            said(&h).starts_with("note entry, quarter, at bar 1, beat 1"),
            "{}",
            said(&h)
        );
        assert!(h.query_by_label("Score: test.ptf, note entry").is_some());
        for k in [Key::Num4, Key::G, Key::A] {
            h.key_press(k);
            h.run_ok();
        }
        assert!(said(&h).starts_with("A 4, eighth"), "{}", said(&h));
        h.key_press_modifiers(egui::Modifiers::SHIFT, Key::Num3);
        h.run_ok();
        assert!(
            said(&h).starts_with("3 eighths in the time of 2"),
            "{}",
            said(&h)
        );
        h.key_press(Key::Equals);
        h.run_ok();
        assert!(said(&h).starts_with("A sharp 4"), "{}", said(&h));
        let value = h
            .get_by_label("Score: test.ptf, note entry")
            .value()
            .unwrap();
        assert!(value.starts_with("entry at bar 1, beat 2"), "{value}");
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("entry.png"))
                .unwrap();
        }
        h.key_press(Key::Escape);
        h.run_ok();
        assert_eq!(said(&h), "note entry off");
        // Undo takes back the sharp, then the A, one key each.
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_ok();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_ok();
        assert!(
            said(&h).starts_with("undo: Start a triplet"),
            "{}",
            said(&h)
        );
    }

    #[test]
    fn a_long_answer_keeps_the_command_line_on_screen() {
        let mut h = harness();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::L);
        h.run_ok();
        h.get_by_label("Command:").type_text("help");
        h.run_ok();
        h.key_press(Key::Enter);
        h.run_ok();
        // The whole list is said, and the command line is still to be seen.
        assert!(said(&h).lines().count() > 20, "{}", said(&h));
        let line = h.get_by_label("Command:");
        let bounds = line.accesskit_node().raw_bounds().expect("laid out");
        // The panel stays at the foot of the window: grown too tall, it once
        // put the command line under the score, out of sight.
        assert!(bounds.y0 > 400.0 && bounds.y1 <= 600.0, "{bounds:?}");
        assert!(one_line("a\nb\nc").ends_with("(2 more lines in the output)"));
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("keys.png"))
                .unwrap();
        }
    }

    #[test]
    fn the_shortcuts_guide_opens_filters_and_closes() {
        let mut h = harness();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Slash);
        h.run_ok();
        assert!(said(&h).starts_with("Keyboard shortcuts"), "{}", said(&h));
        let filter = h.get_by_label("Filter:");
        assert!(filter.is_focused(), "typing goes to the filter");
        let cmd = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        assert!(h.query_by_label(&format!("{cmd}+S: save")).is_some());
        assert!(
            h.get_by_label("Note entry: tuplets")
                .accesskit_node()
                .role()
                == accesskit::Role::Heading
        );
        filter.type_text("tuplet");
        h.run_ok();
        assert_eq!(said(&h), "7 shortcuts");
        assert!(h.query_by_label("Shift+3: triplet").is_some());
        assert!(
            h.query_by_label(&format!("{cmd}+S: save")).is_none(),
            "filtered out"
        );
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("help.png"))
                .unwrap();
        }
        // Escape closes it and gives the score the keyboard; it clears nothing else.
        h.key_press(Key::Escape);
        h.run_ok();
        assert_eq!(said(&h), "help closed");
        assert!(h.query_by_label("Filter:").is_none());
        h.run_ok();
        assert!(h.get_by_label("Score: test.ptf").is_focused());
    }

    #[test]
    fn space_plays_and_says_why_it_cannot_without_a_soundfont() {
        let mut h = harness();
        h.key_press(Key::Space);
        h.run_ok();
        assert!(said(&h).starts_with("error: no SoundFont"), "{}", said(&h));
        assert!(said(&h).contains("PLAYFORD_SOUNDFONT"), "{}", said(&h));
    }

    #[test]
    fn a_downloaded_soundfont_is_said_to_come_in_and_then_played_with() {
        use crate::soundfonts::tests::{SINE, known, serve, sha};
        let dir = tempfile::tempdir().unwrap();
        let mut h = harness();
        let k = known(serve(SINE), sha(SINE), SINE.len() as u64);
        h.state_mut().download = Some(Download::start(k, dir.path().to_path_buf()));
        let t = std::time::Instant::now();
        let mut heard = Vec::new();
        while !said(&h).starts_with("playing with") {
            assert!(t.elapsed().as_secs() < 30, "heard {heard:?}");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.run_ok();
            if heard.last() != Some(&said(&h)) {
                heard.push(said(&h));
            }
        }
        // Progress in quarters, then the download done.
        // "downloaded Sine; loading it" comes first, unless so small a SoundFont
        // has loaded by the same frame, when only the news that it plays is said.
        assert!(
            heard
                .iter()
                .all(|s| s.ends_with("% downloaded") || !s.contains('%')),
            "{heard:?}"
        );
        assert_eq!(said(&h), "playing with the SoundFont sine.sf3");
        assert_eq!(
            h.state().sound.soundfont(),
            Some(dir.path().join("sine.sf3").as_path())
        );

        // A download that fails says why.
        let bad = known(serve(SINE), sha(b"else"), SINE.len() as u64);
        h.state_mut().download = Some(Download::start(bad, dir.path().to_path_buf()));
        while h.state().download.is_some() {
            assert!(t.elapsed().as_secs() < 30, "it ends");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.run_ok();
        }
        assert!(
            said(&h).starts_with("error: could not download Sine: "),
            "{}",
            said(&h)
        );
    }

    #[test]
    #[ignore = "needs PLAYFORD_SOUNDFONT and an audio device"]
    fn playback_moves_the_caret_with_the_music_and_escape_stops_it() {
        let path = std::env::var_os("PLAYFORD_SOUNDFONT").expect("PLAYFORD_SOUNDFONT");
        let mut h = harness();
        h.state_mut().sound = Sound::with(std::path::Path::new(&path));
        h.key_press(Key::Space);
        h.run_ok();
        assert_eq!(said(&h), "playing");
        let value = |h: &Harness<'_, App>| {
            h.get_by_label("Score: test.ptf")
                .value()
                .unwrap_or_default()
        };
        let start = value(&h);
        // Bar 1 is three quarters at 72: 2.5 s. Wait into bar 2.
        let t = std::time::Instant::now();
        while !value(&h).contains("bar 2") {
            assert!(t.elapsed().as_secs() < 6, "the caret stayed at {start}");
            std::thread::sleep(std::time::Duration::from_millis(50));
            h.run_ok();
        }
        h.key_press(Key::Escape);
        h.run_ok();
        assert!(said(&h).starts_with("stopped, "), "{}", said(&h));
        assert!(said(&h).contains("bar 2"), "{}", said(&h));
    }

    #[test]
    fn m_and_s_mute_and_solo_the_caret_s_part() {
        let mut h = harness();
        h.key_press(Key::M);
        h.run_ok();
        assert_eq!(said(&h), "Flute muted");
        h.key_press(Key::S);
        h.run_ok();
        assert_eq!(said(&h), "Flute solo");
        h.key_press(Key::ArrowDown);
        h.run_ok();
        h.key_press(Key::M);
        h.run_ok();
        assert_eq!(said(&h), "Piano not heard, another part is solo");
        let flute = h.state().editor.doc().score().parts().next().unwrap().id;
        assert!(h.state().sound.mix.audible(flute));
        h.key_press(Key::ArrowUp);
        h.run_ok();
        h.key_press(Key::S);
        h.run_ok();
        assert_eq!(said(&h), "Flute muted", "the mute is kept under the solo");
        assert!(!h.state().sound.mix.audible(flute));
    }

    #[test]
    fn midi_keys_write_notes_in_entry_and_held_keys_make_chords() {
        let mut h = harness();
        h.key_press(Key::N);
        h.run_ok();
        let tx = h.state().keys_tx.clone();
        let mut key = |k: KeyEvent| {
            tx.send(k).unwrap();
            h.run_ok();
            said(&h)
        };
        // F major: A sharp's key is B flat. C and E together are a chord.
        assert!(
            key(KeyEvent::On {
                key: 70,
                velocity: 90
            })
            .starts_with("B flat 4")
        );
        key(KeyEvent::Off { key: 70 });
        assert!(
            key(KeyEvent::On {
                key: 72,
                velocity: 90
            })
            .starts_with("C 5")
        );
        assert_eq!(
            key(KeyEvent::On {
                key: 76,
                velocity: 90
            }),
            "added E 5"
        );
        key(KeyEvent::Off { key: 72 });
        key(KeyEvent::Off { key: 76 });
        assert!(
            key(KeyEvent::On {
                key: 69,
                velocity: 90
            })
            .starts_with("A 4")
        );
        drop(key);
        let doc = h.state().editor.doc();
        let flute = playford_io::ptf::write(doc.score(), &Default::default());
        assert!(flute.contains("Bb4:4( <C5 E5>:4 A4:4)"), "{flute}");
        // Out of entry, keys write nothing.
        h.key_press(Key::Escape);
        h.run_ok();
        h.state()
            .keys_tx
            .send(KeyEvent::On {
                key: 60,
                velocity: 90,
            })
            .unwrap();
        h.run_ok();
        assert_eq!(said(&h), "note entry off");
    }

    /// A window on `ptf`, its AI runs answered by `make`.
    fn harness_ai(ptf: &str, make: crate::ai::MakeProvider) -> Harness<'static, App> {
        let doc = playford_io::ptf::load(ptf).unwrap();
        let editor = Editor::new(doc, None, "test.ptf".into());
        let mut h = Harness::builder()
            .with_size(Vec2::new(1200.0, 800.0))
            .build_eframe(move |_| {
                let mut app = App::new(editor).with_provider(make);
                app.ai.provided = Some(crate::ai::Provided {
                    kind: playford_ai::Kind::Anthropic,
                    line: "mock".into(),
                    keyless: false,
                });
                app
            });
        h.run_ok();
        h
    }

    /// Runs frames until `done`, or fails after a few seconds.
    fn until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
        for _ in 0..500 {
            h.run_ok();
            if done(h.state()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never {what}; said {:?}", h.state().editor.said);
    }

    const CHORALE: &str = r#"ptf 1
part p "Piano" clefs treble bass
global 1-4: | time 4/4 key C major | | | |
p.1 1-4: | <C4 E4 G4>:2 <C4 E4 A4>:2 | <C4 F4 A4>:2 <B3 F4 G4>:2 | <B3 E4 G4>:2 <C#4 E4 G4>:2 | <A3 D4 F4>:1 |
p.2 1-4: | C3:2 A2:2 | D3:2 G3:2 | E3:2 A2:2 | D3:1 |
"#;

    #[test]
    fn an_ai_change_is_shown_marked_said_and_accepted_as_one_undo_step() {
        let span = |bar: i64, beat: &str, symbol: &str, roman: &str| {
            serde_json::json!({"bar": bar, "beat": beat, "symbol": symbol, "roman": roman,
                "key": "C major", "confidence": 90, "rationale": "Because."})
        };
        let answer = serde_json::json!({"summary": "C major throughout.", "spans": [
            span(1, "1", "C", "I"), span(1, "3", "Am", "vi"), span(2, "1", "Dm7", "ii7"),
            span(2, "3", "G7", "V7"), span(3, "1", "Em", "iii"), span(3, "3", "A7", "V7/ii"),
            span(4, "1", "Dm", "ii")]})
        .to_string();
        let make: crate::ai::MakeProvider = std::sync::Arc::new(move || {
            Ok(Box::new(playford_ai::mock::Scripted::texts(&[&answer]))
                as Box<dyn playford_ai::Provider>)
        });
        let mut h = harness_ai(CHORALE, make);
        h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::A);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "AI panel");
        assert!(
            h.get_by_label("Feature").is_focused(),
            "the panel has the keyboard"
        );
        let at = h.state().ai.features.iter().position(|f| f.id == "harmony");
        h.state_mut().ai.at = at.unwrap();
        h.run_ok();
        h.get_by_label("Run").click_accesskit();
        until(&mut h, "offered the change", |a| a.editor.offer.is_some());
        let app = h.state();
        assert!(app.ai.job.is_none());
        assert!(app.ai.answer.contains("A7"), "{}", app.ai.answer);
        assert!(
            app.editor.said.starts_with("Analyze the harmony, on show:"),
            "{}",
            app.editor.said
        );
        let marked = app
            .editor
            .mesh
            .strips
            .iter()
            .flat_map(|s| s.texts.iter())
            .filter(|t| t.mark == Mark::Added)
            .count();
        assert_eq!(marked, 7, "each new chord symbol is marked");
        assert!(
            app.editor.score().harmony_spans().is_empty(),
            "not yet accepted"
        );
        h.run_ok();
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("ai.png"))
                .unwrap();
        }
        h.get_by_label("Accept").click_accesskit();
        h.run_ok();
        let app = h.state();
        assert!(
            app.editor.said.starts_with("accepted"),
            "{}",
            app.editor.said
        );
        assert_eq!(app.editor.score().harmony_spans().len(), 7);
        assert_eq!(app.editor.doc().undo_labels().count(), 1, "one undo step");
    }

    /// A model that writes until it is told to stop.
    struct Endless(std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl playford_ai::Provider for Endless {
        fn id(&self) -> &str {
            "mock"
        }
        fn model(&self) -> &str {
            "endless"
        }
        fn complete(
            &self,
            _: &playford_ai::Request,
        ) -> Result<playford_ai::Response, playford_ai::AiError> {
            unreachable!("runs from the app are watched")
        }
        fn complete_watched(
            &self,
            _: &playford_ai::Request,
            watch: &mut playford_ai::OnDelta<'_>,
        ) -> Result<playford_ai::Response, playford_ai::AiError> {
            loop {
                if watch(playford_ai::Delta::Text("la ")).is_break() {
                    self.0.store(true, std::sync::atomic::Ordering::Relaxed);
                    return Err(playford_ai::AiError::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn an_ai_run_shows_what_the_model_writes_and_stops_when_asked() {
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = dropped.clone();
        let make: crate::ai::MakeProvider = std::sync::Arc::new(move || {
            Ok(Box::new(Endless(seen.clone())) as Box<dyn playford_ai::Provider>)
        });
        let mut h = harness_ai(CHORALE, make);
        h.state_mut().view.ai = true;
        h.run_ok();
        // Ask is first, and needs its question.
        h.get_by_label("Run").click_accesskit();
        h.run_ok();
        assert_eq!(said(&h), "Question is needed");
        h.state_mut().ai.forms[0][0].text = "What key is it in?".into();
        h.get_by_label("Run").click_accesskit();
        until(&mut h, "streamed", |a| {
            a.ai.job
                .as_ref()
                .is_some_and(|j| j.stream.contains("la la"))
        });
        let job = h.state().ai.job.as_ref().unwrap();
        assert!(
            job.stream
                .starts_with("--- call 1 to endless ---\n[answer]\nla ")
        );
        assert_eq!(job.status, "call 1 to endless");
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Period);
        until(&mut h, "stopped", |a| a.ai.job.is_none());
        assert!(
            dropped.load(std::sync::atomic::Ordering::Relaxed),
            "the reply was dropped"
        );
        assert!(
            said(&h).starts_with("Ask about the score: stopped; nothing was changed"),
            "{}",
            said(&h)
        );
        assert!(h.state().editor.offer.is_none());
    }

    #[test]
    fn each_part_is_shown_on_its_own_and_the_caret_goes_with_it() {
        let mut h = harness();
        let cmd_alt = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        let staves = |h: &Harness<'_, App>| h.state().editor.display.systems[0].staves.len();
        assert_eq!(staves(&h), 3);
        h.key_press_modifiers(cmd_alt, Key::CloseBracket);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "Flute part");
        assert_eq!(staves(&h), 1);
        assert!(h.query_by_label("Score: test.ptf, Flute part").is_some());
        // The piano's part takes the caret to the piano, in the same bar.
        h.key_press_modifiers(cmd_alt, Key::CloseBracket);
        h.run_ok();
        h.run_ok();
        assert!(said(&h).starts_with("Piano part, chord"), "{}", said(&h));
        assert_eq!(staves(&h), 2);
        assert!(h.state_mut().editor.caret_band().is_some());
        // Down from the piano's lower staff stays in the part; up from its upper
        // staff would leave it, and does not.
        h.key_press(Key::ArrowDown);
        h.run_ok();
        assert!(said(&h).contains("staff 2"), "{}", said(&h));
        h.key_press(Key::ArrowUp);
        h.run_ok();
        h.key_press(Key::ArrowUp);
        h.run_ok();
        assert_eq!(said(&h), "the top of the Piano part");
        assert_eq!(h.state_mut().editor.caret_part(), h.state().editor.part);
        // Back in the flute's part, down would leave it.
        h.key_press_modifiers(cmd_alt, Key::OpenBracket);
        h.run_ok();
        h.run_ok();
        h.key_press(Key::ArrowDown);
        h.run_ok();
        assert_eq!(said(&h), "the bottom of the Flute part");
        // A command that goes elsewhere brings back the full score.
        h.state_mut().editor.command("down");
        h.run_ok();
        assert!(h.state().editor.part.is_none());
        h.key_press_modifiers(cmd_alt, Key::CloseBracket);
        h.run_ok();
        h.key_press_modifiers(cmd_alt, Key::CloseBracket);
        h.run_ok();
        h.run_ok();
        assert!(said(&h).starts_with("Piano part"), "{}", said(&h));
        h.key_press_modifiers(cmd_alt, Key::CloseBracket);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "full score");
        assert_eq!(staves(&h), 3);
        h.key_press_modifiers(cmd_alt, Key::OpenBracket);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "Piano part");
    }

    #[test]
    fn text_in_any_script_is_drawn_with_the_score() {
        let doc = playford_io::ptf::load(
            "ptf 1\ntitle \"موسيقى الليل — 春の海\"\ncomposer \"संगीत\"\npart q \"春の海\" clefs treble\npart p \"Скрипка\" clefs treble\nglobal 1-2: | time 4/4 | |\nq 1-2: | C5:1 | D5:1 |\np 1-2: | C5:1 | D5:1 |\n",
        )
        .unwrap();
        let editor = Editor::new(doc, None, "test.ptf".into());
        let mut h = Harness::builder()
            .with_size(Vec2::new(1500.0, 600.0))
            .build_eframe(|_| App::new(editor));
        h.run_ok();
        h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::ALT, Key::P);
        h.run_ok();
        h.run_ok();
        // Text the toolkit's fonts are not trusted with is not left to them, when
        // the computer has a font for it.
        let texts: Vec<String> = h
            .state()
            .editor
            .mesh
            .strips
            .iter()
            .flat_map(|s| &s.texts)
            .map(|t| t.text.clone())
            .collect();
        if !h.state().editor.text_fonts().is_empty() {
            assert!(texts.iter().all(|t| crate::mesh::latin1(t)), "{texts:?}");
        }
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("scripts.png"))
                .unwrap();
        }
    }

    #[test]
    fn the_score_is_shown_on_pages_or_as_one_long_line() {
        let mut h = harness();
        let pages = |h: &Harness<'_, App>| h.state().editor.display.pages.len();
        assert_eq!(pages(&h), 0, "one long line to start with");
        let cmd_alt = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        h.key_press_modifiers(cmd_alt, Key::P);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "page view");
        assert_eq!(pages(&h), 1);
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("pages.png"))
                .unwrap();
        }
        // Letter to start with; View → Paper → A4 makes the page narrower and taller.
        let page = |h: &Harness<'_, App>| h.state().editor.display.pages[0];
        let letter = page(&h);
        let size = playford_render::PageSize::letter();
        assert!((letter.x1 - letter.x0 - size.width).abs() < 0.01);
        h.get_by_label("View").click();
        h.run_ok();
        h.get_by_label("Paper").click();
        h.run_ok();
        h.get_by_label("A4").click();
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "A4 paper");
        let paper = |h: &Harness<'_, App>| h.state().editor.doc().score().metadata().paper;
        assert_eq!(paper(&h), playford_core::Paper::A4);
        let a4 = page(&h);
        let size = playford_render::PageSize::a4();
        assert!((a4.x1 - a4.x0 - size.width).abs() < 0.01);
        assert!((a4.y1 - a4.y0 - size.height).abs() < 0.01);
        // It is a change to the score: saved with it, and undone like any other.
        assert!(
            playford_io::ptf::save(h.state().editor.doc())
                .lines()
                .any(|l| l == "paper a4")
        );
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run_ok();
        h.run_ok();
        assert_eq!(paper(&h), playford_core::Paper::Letter);
        assert!((page(&h).x1 - page(&h).x0 - letter.width()).abs() < 0.01);
        // The caret is where it was, and moves on, in either view.
        h.key_press(Key::ArrowRight);
        h.run_ok();
        assert!(said(&h).starts_with("G 5"), "{}", said(&h));
        h.key_press_modifiers(cmd_alt, Key::P);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "one long line");
        assert_eq!(pages(&h), 0);
        assert!(h.state_mut().editor.caret_band().is_some());
    }

    #[test]
    fn the_panels_are_switched_from_the_menu_bar_and_by_key() {
        let mut h = harness();
        let toggled =
            |h: &Harness<'_, App>, name: &str| h.get_by_label(name).accesskit_node().toggled();
        let (on, off) = (
            Some(accesskit::Toggled::True),
            Some(accesskit::Toggled::False),
        );
        assert_eq!(toggled(&h, "Tools"), on);
        assert_eq!(toggled(&h, "AI Panel"), off);
        assert_eq!(toggled(&h, "Command Line and Output"), on);

        h.get_by_label("Tools").click();
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "tools hidden");
        assert_eq!(toggled(&h, "Tools"), off);
        assert!(
            h.query_by_label("Note entry").is_none(),
            "the sidebar is gone"
        );

        h.get_by_label("AI Panel").click();
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "AI panel shown");
        assert!(h.query_by_label("Feature").is_some());

        // Score Only hides what is left, and brings it all back.
        let cmd_alt = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        h.key_press_modifiers(cmd_alt, Key::Num0);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "AI panel hidden, command line hidden");
        assert!(h.query_by_label("Command:").is_none());
        // What is said is still heard with the bottom panel hidden.
        h.key_press(Key::ArrowRight);
        h.run_ok();
        assert!(said(&h).starts_with("G 5"), "{}", said(&h));
        h.key_press_modifiers(cmd_alt, Key::Num0);
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "AI panel shown, command line shown");
        assert_eq!(toggled(&h, "Tools"), off, "it was hidden before");

        // The command line brings its panel back.
        h.key_press_modifiers(cmd_alt, Key::Num3);
        h.run_ok();
        assert!(h.query_by_label("Command:").is_none());
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::L);
        h.run_ok();
        h.run_ok();
        assert!(h.query_by_label("Command:").is_some());
    }

    #[test]
    fn the_sidebar_s_tools_turn_entry_on_write_and_give_the_keyboard_back() {
        let mut h = harness();
        let toggled =
            |h: &Harness<'_, App>, name: &str| h.get_by_label(name).accesskit_node().toggled();
        let off = Some(accesskit::Toggled::False);
        let on = Some(accesskit::Toggled::True);
        assert_eq!(toggled(&h, "Note Entry"), off);
        assert_eq!(toggled(&h, "Quarter"), on, "the value entry would use");
        let eighth = h.get_by_label("Eighth");
        assert_eq!(eighth.accesskit_node().role(), accesskit::Role::RadioButton);
        assert_eq!(
            eighth.accesskit_node().description().as_deref(),
            Some("eighth")
        );
        eighth.click_accesskit();
        h.run_ok();
        assert!(said(&h).starts_with("eighth"), "{}", said(&h));
        assert_eq!(toggled(&h, "Note Entry"), on, "a tool turns entry on");
        assert_eq!(toggled(&h, "Eighth"), on);
        assert_eq!(toggled(&h, "Quarter"), off);
        h.run_ok();
        assert!(
            h.get_by_label("Score: test.ptf, note entry").is_focused(),
            "the keyboard is back in the score"
        );
        h.get_by_label("Dot").click_accesskit();
        h.run_ok();
        assert_eq!(toggled(&h, "Dot"), on);
        h.get_by_label("C").click_accesskit();
        h.run_ok();
        assert!(said(&h).starts_with("C "), "{}", said(&h));
        h.get_by_label("Sharp").click_accesskit();
        h.run_ok();
        assert!(said(&h).starts_with("C sharp"), "{}", said(&h));
        // The key does what the tool does.
        h.key_press(Key::Period);
        h.run_ok();
        assert_eq!(toggled(&h, "Dot"), off);
        let ptf = playford_io::ptf::write(h.state().editor.doc().score(), &Default::default());
        assert!(ptf.contains("C#5:8."), "{ptf}");
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("sidebar.png"))
                .unwrap();
        }
    }

    #[test]
    fn the_sidebar_changes_the_key_and_time_at_the_caret_and_gives_the_keyboard_back() {
        let mut h = harness();
        assert!(h.query_by_label("Bar 1").is_some());
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::ArrowRight);
        h.run_ok();
        assert!(h.query_by_label("Bar 2").is_some(), "it follows the caret");
        h.get_by_label("Key").click();
        h.run_ok();
        h.run_ok();
        h.get_by_label("D major").click();
        h.run_ok();
        h.run_ok();
        assert_eq!(said(&h), "bar 2: key change to D major");
        assert!(
            h.get_by_label("Score: test.ptf").is_focused(),
            "back in the score"
        );
        h.get_by_label("Time").click();
        h.run_ok();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.run_ok();
        h.get_by_label("Time").type_text("6/8");
        h.run_ok();
        h.key_press(Key::Enter);
        h.run_ok();
        h.run_ok();
        assert!(
            said(&h).contains("6 8") || said(&h).contains("6/8"),
            "{}",
            said(&h)
        );
        let ptf = playford_io::ptf::write(h.state().editor.doc().score(), &Default::default());
        assert!(ptf.contains("key D major"), "{ptf}");
        assert!(ptf.contains("time 6/8"), "{ptf}");
        // Bad text is said, not applied.
        h.get_by_label("Time").click();
        h.run_ok();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.run_ok();
        h.get_by_label("Time").type_text("x");
        h.run_ok();
        h.key_press(Key::Enter);
        h.run_ok();
        assert_eq!(said(&h), "a time signature is written like 3/4");
        // The part's name, changed in place.
        h.get_by_label("Part").click();
        h.run_ok();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.run_ok();
        h.get_by_label("Part").type_text("Alto Flute");
        h.run_ok();
        h.key_press(Key::Enter);
        h.run_ok();
        assert_eq!(said(&h), "part \"Flute\" renamed to \"Alto Flute\"");
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            let image = h.render().expect("renders");
            image
                .save(std::path::Path::new(&dir).join("properties.png"))
                .unwrap();
        }
    }

    #[test]
    fn f6_goes_round_the_score_the_sidebar_and_the_command_line() {
        let mut h = harness();
        let score = |h: &Harness<'_, App>| h.get_by_label("Score: test.ptf").is_focused();
        assert!(score(&h));
        let f6 = |h: &mut Harness<'_, App>, shift: bool| {
            let m = if shift {
                egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::NONE
            };
            h.key_press_modifiers(m, Key::F6);
            h.run_ok();
            h.run_ok();
        };
        f6(&mut h, false);
        assert!(
            h.get_by_label("Part").is_focused(),
            "the sidebar's first control"
        );
        // In the sidebar, keys are the sidebar's: N does not turn entry on.
        h.key_press(Key::N);
        h.run_ok();
        assert!(h.query_by_label("Score: test.ptf, note entry").is_none());
        f6(&mut h, false);
        assert!(h.get_by_label("Command:").is_focused());
        f6(&mut h, false);
        assert!(h.get_by_label("Score: test.ptf").is_focused());
        f6(&mut h, true);
        assert!(h.get_by_label("Command:").is_focused());
        // Hidden, the sidebar is passed over.
        h.state_mut().view.tools = false;
        f6(&mut h, false);
        f6(&mut h, false);
        assert!(h.get_by_label("Command:").is_focused());
    }

    #[test]
    fn the_window_draws_the_score() {
        let mut h = harness();
        let image = h.render().expect("renders");
        if let Some(dir) = std::env::var_os("PLAYFORD_APP_SHOT") {
            image
                .save(std::path::Path::new(&dir).join("app.png"))
                .unwrap();
        }
        // Some ink on the page.
        let dark = image.pixels().filter(|p| p.0[0] < 60 && p.0[3] > 0).count();
        assert!(dark > 500, "{dark}");
    }
}
