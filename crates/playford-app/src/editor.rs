//! One score being edited, apart from any window: the session, its drawing, the
//! caret and selection, and what to say. Everything the window does goes through
//! here, so it can be tested without a window.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use playford_audio::Span;
use std::collections::HashMap;
use std::ops::Range;

use playford_core::{Document, EventId, Fraction, PartId, PreviewId, StaffId};
use playford_render::{Display, Font, Rect};
use playford_session::{Failure, Session, look};

use crate::files;
use crate::keys::Action;
use crate::mesh::{Mark, ScoreMesh};

/// What the window has to do for an action the editor cannot do alone.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// Nothing more.
    Done,
    New,
    /// Open a file: this one, or one the user picks.
    Open(Option<PathBuf>),
    /// Save: to this file, or (with `None`) to one the user picks.
    Save(Option<PathBuf>),
    Export(Option<PathBuf>),
    Close,
    CommandLine,
    /// Read the bars on screen (the window knows which).
    ReadScreen,
    Zoom(f32),
    /// Zoom so a page (`false`) or two pages side by side (`true`) fit the window.
    Fit(bool),
    /// Open the help window at this page.
    Help(HelpPage),
    /// Play, or stop playing.
    Play,
    /// Play the whole score from its start.
    PlayFromStart,
    /// Mute or solo the caret's part.
    Mute,
    Solo,
    /// Give the keyboard to the next pane (`true`) or the one before.
    Pane(bool),
    /// Show or hide the AI panel.
    Ai,
    /// Stop the AI run under way.
    StopAi,
    /// Show or hide a panel: the action names which.
    Panel(Action),
    /// Play the AI change on show.
    PlayChoice,
}

/// The pages of the help window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpPage {
    /// The keyboard shortcuts, from the key table.
    Keys,
    /// The command line's commands.
    Commands,
}

pub struct Editor {
    work: Session,
    font: Font,
    /// The file being edited; `None` for a new score or an imported one, which is
    /// saved as PTF somewhere the user picks.
    pub path: Option<PathBuf>,
    /// The name to show.
    pub name: String,
    pub display: Display,
    pub mesh: ScoreMesh,
    /// The version laid out, and the offer shown, if one was.
    laid_out: Option<(u64, Option<PreviewId>)>,
    /// AI changes on offer: shown in place of the score until accepted or
    /// rejected.
    pub offer: Option<Offer>,
    /// Where the change on show takes events away: a band at each, in staff
    /// spaces (x0, x1, y0, y1).
    pub removed: Vec<Rect>,
    /// What the change on show adds or changes, each with its edges in staff
    /// spaces: underlined, so the change is seen without its colour.
    pub marked: Vec<(Rect, Mark)>,
    /// Bar number to its left and right edges.
    bars: BTreeMap<i64, Rect>,
    /// Whether the score is laid out on pages, rather than as one long line.
    pages: bool,
    /// Fonts on the computer for text the toolkit's fonts are not trusted with,
    /// and the characters they were looked for.
    text_fonts: Vec<playford_render::TextFont>,
    text_searched: std::collections::BTreeSet<char>,
    /// How many times the text fonts have changed.
    pub text_fonts_changed: u64,
    /// Fonts being downloaded from Playford's font mirror for text the computer
    /// has no font for: what could not be fetched comes back when it is done.
    font_download: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    /// The mirror's fonts asked for already, which are not asked for again.
    fonts_asked: std::collections::BTreeSet<&'static str>,
    /// The part shown on its own, or none for the full score.
    pub part: Option<PartId>,
    /// Say All, while it reads: the bars still to say.
    reading: Option<Reading>,
    /// The other end of the selection, when there is one.
    anchor: Option<EventId>,
    /// The last thing said, for the live region.
    pub said: String,
    /// How many things have been said, so saying the same words twice is still news.
    pub said_count: u64,
    /// Where the caret is, briefly: the score's accessible value.
    pub here: String,
    /// The command line's output, most recent last.
    pub output: Vec<String>,
    /// Whether the view should scroll to the caret.
    pub follow: bool,
    /// Whether note entry is on.
    pub entry_on: bool,
    /// Whether the last entry key did what it was for, so its note may sound.
    pub entry_ok: bool,
}

/// Changes an AI feature offers, each a preview of the document.
#[derive(Clone, Debug)]
pub struct Offer {
    /// Each change's title (a suggestion's few words, or the feature's name) and
    /// its preview.
    pub choices: Vec<(String, PreviewId)>,
    /// The one on show.
    pub at: usize,
}

/// A new score: one treble staff, four bars of 4/4.
pub const NEW_SCORE: &str = "ptf 1\ntitle \"Untitled\"\npart pno \"Piano\" clefs treble bass\nglobal 1-4: | time 4/4 key C major | | | |\n";

impl Editor {
    pub fn new(doc: Document, path: Option<PathBuf>, name: String) -> Editor {
        let mut e = Editor {
            work: Session::new(doc),
            font: Font::bravura(),
            path,
            name,
            display: Display::default(),
            mesh: ScoreMesh::default(),
            laid_out: None,
            offer: None,
            removed: Vec::new(),
            marked: Vec::new(),
            bars: BTreeMap::new(),
            pages: false,
            text_fonts: Vec::new(),
            text_searched: std::collections::BTreeSet::new(),
            text_fonts_changed: 0,
            font_download: None,
            fonts_asked: std::collections::BTreeSet::new(),
            part: None,
            reading: None,
            anchor: None,
            said: String::new(),
            said_count: 0,
            here: String::new(),
            output: Vec::new(),
            follow: true,
            entry_on: false,
            entry_ok: false,
        };
        e.refresh();
        if let Some(Ok(text)) = e.work.step("start", "") {
            e.here = text.clone();
            e.say(format!("{}. {text}", e.name));
        }
        e
    }

    /// An untitled new score.
    pub fn untitled() -> Editor {
        let doc = playford_io::ptf::load(NEW_SCORE).expect("the new score loads");
        Editor::new(doc, None, "Untitled".into())
    }

    /// Opens a file. A MusicXML file is imported, and saved elsewhere as PTF.
    pub fn open(path: &Path) -> Result<Editor, Failure> {
        let opened = files::open(path)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let mut e = Editor::new(
            opened.doc,
            (!opened.imported).then(|| path.to_path_buf()),
            name,
        );
        files::remember(path);
        e.output.push(opened.note);
        Ok(e)
    }

    pub fn doc(&self) -> &Document {
        self.work.doc()
    }

    pub fn dirty(&self) -> bool {
        self.work.dirty()
    }

    /// Lays the score out again if it has changed, or the AI change on show has.
    /// A change on offer is set aside once the score changes under it.
    pub fn refresh(&mut self) {
        if let Some(o) = &self.offer
            && !self.work.doc().is_current(o.choices[o.at].1)
        {
            self.drop_offer();
            self.say("the AI's changes were set aside: the score changed".into());
        }
        if let Some(failed) = self
            .font_download
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        {
            self.font_download = None;
            // Looked for again, with what has come.
            self.text_searched.clear();
            self.laid_out = None;
            match failed.first() {
                None => self.say("fonts for the text downloaded".into()),
                Some(e) => self.say(format!("could not download a font: {e}")),
            }
        }
        let version = self.work.doc().version();
        let shown = self.offer.as_ref().map(|o| o.choices[o.at].1);
        if self.laid_out == Some((version, shown)) {
            return;
        }
        let doc = self.work.doc();
        let preview = shown.and_then(|id| doc.get_preview(id));
        let score = preview.map_or(doc.score(), |p| &p.score);
        // A part that has gone (removed, or undone) leaves the full score.
        if self.part.is_some_and(|p| score.part(p).is_none()) {
            self.part = None;
        }
        // On the paper of the score shown, which a preview may change.
        let view = playford_render::View {
            page: self
                .pages
                .then(|| playford_render::PageSize::of(score.metadata().paper)),
            part: self.part,
        };
        self.display = playford_render::layout_view(score, &self.font, &view);
        let wanted = find_text_fonts(&self.display, &mut self.text_fonts, &mut self.text_searched);
        if wanted.is_some() {
            self.text_fonts_changed += 1;
        }
        self.removed.clear();
        self.marked.clear();
        match shown.and_then(|id| doc.diff_preview(id)) {
            Some(diff) => {
                let marks = marks(&diff);
                let mut edges: HashMap<Key, Rect> = HashMap::new();
                for item in &self.display.items {
                    if let Some(k) = owner_key(item.owner).filter(|k| marks.contains_key(k)) {
                        edges
                            .entry(k)
                            .and_modify(|b| *b = b.union(item.bounds))
                            .or_insert(item.bounds);
                    }
                }
                self.marked = edges.into_iter().map(|(k, r)| (r, marks[&k])).collect();
                self.mesh = ScoreMesh::marked(&self.display, &self.font, &self.text_fonts, &|o| {
                    owner_key(o)
                        .and_then(|k| marks.get(&k).copied())
                        .unwrap_or_default()
                });
                for c in &diff.changes {
                    if let playford_core::Change::EventRemoved { before, .. } = c
                        && let Some(i) = score.measure_index(before.measure)
                        && let Some(x) = self.display.x_at(i, before.offset)
                        && let Some(top) = self.display.staff_top(i, before.staff)
                    {
                        self.removed.push(Rect {
                            x0: x - 0.4,
                            x1: x + 1.6,
                            y0: top - 1.0,
                            y1: top + 5.0,
                        });
                    }
                }
            }
            None => self.mesh = ScoreMesh::build(&self.display, &self.font, &self.text_fonts),
        }
        self.bars.clear();
        for item in &self.display.items {
            let Some(loc) = item.owner.event().and_then(|e| score.event_loc(e)) else {
                continue;
            };
            let Some(i) = score.measure_index(loc.measure) else {
                continue;
            };
            self.bars
                .entry(score.measure_number(i))
                .and_modify(|b| *b = b.union(item.bounds))
                .or_insert(item.bounds);
        }
        self.laid_out = Some((version, shown));
        if let Some(wanted) = wanted {
            self.download_fonts(wanted);
        }
        if self
            .anchor
            .is_some_and(|a| self.work.doc().score().event(a).is_none())
        {
            self.anchor = None;
        }
    }

    /// The bars from the selection's start to its end (measure indexes), when
    /// there is a selection.
    pub fn selected_bars(&mut self) -> Option<Range<usize>> {
        let a = self.anchor?;
        let c = self.caret()?;
        let score = self.work.doc().score();
        let bar = |e| score.measure_index(score.event_loc(e)?.measure);
        let (a, c) = (bar(a)?, bar(c)?);
        Some(a.min(c)..a.max(c) + 1)
    }

    /// Shows what an AI run gave: its words in the output, and any change it
    /// proposes as previews over the score, the first on show.
    pub fn offer(&mut self, title: &str, outcome: playford_ai::Outcome) {
        self.drop_offer();
        // The model's words are made safe once, for the output and for saying.
        let words = playford_session::report::safe_lines(outcome.text.trim());
        if !words.is_empty() {
            self.output.push(words.clone());
        }
        let mut changes: Vec<(String, playford_core::Transaction)> = outcome
            .alternatives
            .into_iter()
            .map(|a| (a.title, a.transaction))
            .collect();
        if let Some(tx) = outcome.transaction {
            changes.insert(0, (title.to_string(), tx));
        }
        let mut choices = Vec::new();
        for (name, tx) in changes {
            match self.work.doc_mut().preview(&tx) {
                Ok(id) => choices.push((playford_session::report::safe(&name), id)),
                Err(e) => self.output.push(format!(
                    "{}: the change does not apply: {}",
                    playford_session::report::safe(&name),
                    playford_session::report::command_error(&e)
                )),
            }
        }
        if choices.is_empty() {
            let text = if words.is_empty() {
                format!("{title}: no change")
            } else {
                format!("{title}: {words}")
            };
            self.say(text);
            return;
        }
        self.offer = Some(Offer { choices, at: 0 });
        self.refresh();
        self.say_offer();
    }

    /// Says the change on show: which of how many, and what it does.
    fn say_offer(&mut self) {
        let Some(o) = &self.offer else {
            self.say("no AI changes on offer".into());
            return;
        };
        let (name, id) = &o.choices[o.at];
        let doc = self.work.doc();
        let p = doc.get_preview(*id).expect("offered");
        let d = doc.diff_preview(*id).expect("offered");
        // Said briefly; the output keeps every change, to read line by line.
        let describe = |verbosity| {
            playford_session::report::safe(&playford_core::describe_diff(
                doc.score(),
                &p.score,
                &d,
                playford_core::DescribeOptions {
                    verbosity,
                    ..Default::default()
                },
            ))
        };
        let brief = describe(playford_core::Verbosity::Brief);
        let full = describe(playford_core::Verbosity::Full);
        let which = if o.choices.len() > 1 {
            format!("{} of {}, {name}", o.at + 1, o.choices.len())
        } else {
            name.clone()
        };
        self.output.push(format!("{which}, on show: {full}"));
        self.say(format!("{which}, on show: {brief}"));
    }

    /// Shows the next change on offer, or the one before.
    pub fn next_choice(&mut self, forward: bool) {
        let Some(o) = &mut self.offer else {
            self.say("no AI changes on offer".into());
            return;
        };
        let n = o.choices.len();
        if n == 1 {
            self.say("only one change on offer".into());
            return;
        }
        o.at = if forward {
            (o.at + 1) % n
        } else {
            (o.at + n - 1) % n
        };
        self.refresh();
        self.say_offer();
    }

    /// Makes the change on show the score's, as one undo step.
    pub fn accept(&mut self) {
        let Some(o) = self.offer.take() else {
            self.say("no AI changes on offer".into());
            return;
        };
        let before = self.work.doc().score().clone();
        let said = self
            .work
            .doc_mut()
            .accept_preview(o.choices[o.at].1)
            .map(|a| {
                format!(
                    "accepted: {}\n{}",
                    playford_session::report::safe(&a.label),
                    self.work.changes(&before)
                )
            })
            .map_err(|e| Failure(playford_session::report::command_error(&e)));
        self.drop_offer();
        self.answer_change(&before, said);
        self.refresh();
    }

    /// Sets the changes on offer aside.
    pub fn reject(&mut self) {
        if self.offer.is_none() {
            self.say("no AI changes on offer".into());
            return;
        }
        self.drop_offer();
        self.refresh();
        self.answer(Ok("rejected; the score is as it was".into()));
    }

    fn drop_offer(&mut self) {
        if let Some(o) = self.offer.take() {
            for (_, id) in o.choices {
                let _ = self.work.doc_mut().reject_preview(id);
            }
        }
    }

    /// The score as drawn and played: with the AI change on show, if there is one.
    pub fn shown_score(&self) -> &playford_core::Score {
        let doc = self.work.doc();
        self.offer
            .as_ref()
            .and_then(|o| doc.get_preview(o.choices[o.at].1))
            .map_or(doc.score(), |p| &p.score)
    }

    /// What to play of the AI change on show: from the bar before the first bar
    /// whose notes it changes to the end of the last. `None` when it changes no
    /// notes (chord symbols only), or nothing is on show.
    pub fn offer_span(&self) -> Option<Span> {
        let o = self.offer.as_ref()?;
        let d = self.work.doc().diff_preview(o.choices[o.at].1)?;
        let score = self.shown_score();
        use playford_core::Change as C;
        let bars: Vec<usize> = d
            .changes
            .iter()
            .filter_map(|c| match c {
                C::EventAdded { after, .. } | C::EventChanged { after, .. } => {
                    score.measure_index(after.measure)
                }
                C::EventRemoved { before, .. } => score.measure_index(before.measure),
                C::MeasureAdded { measure, .. } => score.measure_index(*measure),
                _ => None,
            })
            .collect();
        let (first, last) = (*bars.iter().min()?, *bars.iter().max()?);
        let starts = score.bar_starts();
        Some(Span {
            from: starts[first.saturating_sub(1)].0,
            to: starts.get(last + 1).map(|s| s.0),
            follow: None,
        })
    }

    /// The score as it is, without any change on offer.
    pub fn score(&self) -> &playford_core::Score {
        self.work.doc().score()
    }

    /// The event under the caret.
    pub fn caret(&mut self) -> Option<EventId> {
        self.work.focus_event()
    }

    /// The caret's box, in staff spaces: what the event draws.
    #[cfg(test)]
    pub fn caret_box(&mut self) -> Option<Rect> {
        let e = self.caret()?;
        self.display.event_bounds(e)
    }

    /// An event's band: across the event, and down the whole of its staff, a
    /// space beyond the outer lines, or further for what reaches past them.
    fn band(&self, event: EventId) -> Option<Rect> {
        let score = self.work.doc().score();
        let loc = score.event_loc(event)?;
        let bar = score.measure_index(loc.measure)?;
        let top = self.display.staff_top(bar, loc.staff)?;
        // A rest joined into a bar of several bars' rest is not drawn alone: its
        // band is the joined bar.
        let b = self.display.event_bounds(event).or_else(|| {
            let b = self.display.bars.get(bar)?;
            Some(Rect::new(b.start, top, b.end.1, top + 4.0))
        })?;
        Some(Rect {
            x0: b.x0,
            x1: b.x1,
            y0: b.y0.min(top - 1.0),
            y1: b.y1.max(top + 5.0),
        })
    }

    /// The caret's band, as it is highlighted: the event, the staff's full height.
    pub fn caret_band(&mut self) -> Option<Rect> {
        let e = self.caret()?;
        self.band(e)
    }

    /// Where the music is during playback: the event's band stretched over every
    /// staff of its system, so it shows the moment in all the parts.
    pub fn playhead_band(&mut self, event: EventId) -> Option<Rect> {
        let mut b = self.band(event)?;
        let score = self.work.doc().score();
        let bar = score.measure_index(score.event_loc(event)?.measure)?;
        // On the beat's column, where its noteheads start, a notehead wide: an
        // event's own bounds reach left for accidentals and a bar's rest sits in
        // the middle of its bar, so following those, the band seemed to step
        // back.
        let x = self.display.x_at(bar, score.event_offset(event)?)?;
        b.x0 = x - 0.25;
        b.x1 = x + 1.45;
        let system = self
            .display
            .systems
            .get(self.display.bars.get(bar)?.system)?;
        let (top, bottom) = system
            .staves
            .iter()
            .fold((f32::MAX, f32::MIN), |(t, b), (_, y)| {
                (t.min(*y), b.max(*y))
            });
        Some(Rect {
            y0: b.y0.min(top - 1.0),
            y1: b.y1.max(bottom + 5.0),
            ..b
        })
    }

    /// The selection's box, when there is a selection: from the band of one end to
    /// the band of the other, so it covers every staff between.
    pub fn selection_box(&mut self) -> Option<Rect> {
        let a = self.band(self.anchor?)?;
        Some(a.union(self.caret_band()?))
    }

    /// What to play: the selection, or from the caret to the end, following the
    /// caret's voice.
    pub fn play_span(&mut self) -> Option<Span> {
        let caret = self.work.focus_event()?;
        let score = self.shown_score();
        let bars = score.bar_starts();
        let start = |e: EventId| -> Option<(Fraction, Fraction)> {
            let loc = score.event_loc(e)?;
            let at = bars.get(score.measure_index(loc.measure)?)?.0 + score.event_offset(e)?;
            Some((at, at + score.event_duration(score.event(e)?)))
        };
        let loc = score.event_loc(caret)?;
        let (from, to) = match self.anchor {
            Some(a) => {
                let (a0, a1) = start(a)?;
                let (c0, c1) = start(caret)?;
                (a0.min(c0), Some(a1.max(c1)))
            }
            None => (start(caret)?.0, None),
        };
        Some(Span {
            from,
            to,
            follow: Some((loc.staff, loc.voice)),
        })
    }

    /// The whole score, following the caret's voice, or the top staff's first
    /// voice when there is no caret.
    pub fn whole_span(&mut self) -> Option<Span> {
        let caret = self.work.focus_event();
        let score = self.shown_score();
        let follow = caret
            .and_then(|c| score.event_loc(c))
            .map(|l| (l.staff, l.voice))
            .or_else(|| Some((*score.parts().next()?.staves.front()?, 1)));
        Some(Span {
            from: Fraction::ZERO,
            to: None,
            follow,
        })
    }

    /// Writes a MIDI key at the entry caret, or adds it to the chord when `held`.
    /// Returns whether it wrote.
    pub fn enter_midi(&mut self, key: u8, held: bool) -> bool {
        let said = self.work.enter_midi(key, held);
        let ok = said.is_ok();
        self.entered(said);
        ok
    }

    /// What entry did, said, with the caret's new place.
    fn entered(&mut self, said: Result<String, Failure>) {
        self.entry_ok = said.is_ok();
        self.refresh();
        self.follow = true;
        match said {
            Ok(text) => {
                self.here = format!("entry at {}", self.work.entry_place());
                self.say(text);
            }
            Err(Failure(e)) => self.say(e),
        }
    }

    /// The event of the note last entered or changed, to sound it.
    pub fn last_entered(&self) -> Option<EventId> {
        self.work.entry().last().map(|(e, _)| e)
    }

    /// The staff the caret is on.
    pub fn caret_staff(&mut self) -> Option<StaffId> {
        let caret = self.work.focus_event()?;
        Some(self.work.doc().score().event_loc(caret)?.staff)
    }

    /// The caret's part, for muting and soloing.
    pub fn caret_part(&mut self) -> Option<PartId> {
        let caret = self.work.focus_event()?;
        let score = self.work.doc().score();
        let staff = score.event_loc(caret)?.staff;
        score
            .parts()
            .find(|p| p.staves.contains(&staff))
            .map(|p| p.id)
    }

    /// Moves the caret with playback, without saying so: the music is playing.
    /// In note entry the caret stays where the next note goes.
    pub fn follow_playback(&mut self, event: EventId) {
        if self.entry_on {
            return;
        }
        if let Some(text) = self.work.focus_on(event) {
            self.here = text;
            self.follow = true;
        }
    }

    pub fn say(&mut self, text: String) {
        self.said = text;
        self.said_count += 1;
    }

    /// Does an action, or says what the window must do for it.
    pub fn act(&mut self, action: Action) -> Ask {
        match action {
            Action::Move(verb, arg) => {
                self.anchor = None;
                self.go(verb, arg, "");
            }
            Action::Extend(verb, arg) => {
                if self.anchor.is_none() {
                    self.anchor = self.caret();
                }
                self.go(verb, arg, "selecting to ");
            }
            Action::ClearSelection => {
                if self.anchor.take().is_some() {
                    self.say("selection cleared".into());
                }
            }
            Action::Where => {
                if let Some(Ok(text)) = self.work.step("where", "") {
                    self.say(text);
                }
            }
            Action::ReadScreen => return Ask::ReadScreen,
            Action::SayAll => self.say_all(),
            Action::Undo => self.run("undo"),
            Action::Redo => self.run("redo"),
            Action::CommandLine => return Ask::CommandLine,
            Action::ZoomIn => return Ask::Zoom(1.25),
            Action::ZoomOut => return Ask::Zoom(0.8),
            Action::ZoomReset => return Ask::Zoom(0.0),
            Action::FitPage => return Ask::Fit(false),
            Action::FitSpread => return Ask::Fit(true),
            Action::New => return Ask::New,
            Action::Open => return Ask::Open(None),
            Action::Save => return Ask::Save(self.path.clone()),
            Action::SaveAs => return Ask::Save(None),
            Action::Export => return Ask::Export(None),
            Action::Close => return Ask::Close,
            Action::Keys => return Ask::Help(HelpPage::Keys),
            Action::Play => return Ask::Play,
            Action::PlayFromStart => return Ask::PlayFromStart,
            Action::Mute => return Ask::Mute,
            Action::Solo => return Ask::Solo,
            Action::NextPane => return Ask::Pane(true),
            Action::PrevPane => return Ask::Pane(false),
            Action::Ai => return Ask::Ai,
            Action::StopAi => return Ask::StopAi,
            Action::Accept => self.accept(),
            Action::Reject => self.reject(),
            Action::NextChoice => self.next_choice(true),
            Action::PrevChoice => self.next_choice(false),
            Action::PlayChoice => return Ask::PlayChoice,
            Action::ToggleTools
            | Action::ToggleAiPanel
            | Action::ToggleBottom
            | Action::ScoreOnly
            | Action::PageView => return Ask::Panel(action),
            Action::NextPartView => self.cycle_part(true),
            Action::PrevPartView => self.cycle_part(false),
            Action::ToggleEntry => self.toggle_entry(),
            Action::Entry(key) => {
                let said = self.work.enter(key);
                self.entered(said);
            }
        }
        Ask::Done
    }

    fn go(&mut self, verb: &str, arg: &str, prefix: &str) {
        let before = self.caret();
        match self.work.step(verb, arg) {
            Some(Ok(_)) if self.outside_part() => {
                // A part on its own keeps the caret: it stops at the part's edge.
                if let Some(e) = before {
                    self.work.focus_on(e);
                }
                let name = self.part_name().unwrap_or_default();
                let edge = match verb {
                    "up" => format!("the top of the {name} part"),
                    "down" => format!("the bottom of the {name} part"),
                    _ => format!("the edge of the {name} part"),
                };
                self.say(edge);
            }
            Some(Ok(text)) => {
                self.follow = true;
                if let Some(e) = self.caret()
                    && self.display.event_bounds(e).is_some()
                {
                    self.here = text.clone();
                }
                self.say(format!("{prefix}{text}"));
            }
            Some(Err(Failure(e))) => self.say(e),
            None => {}
        }
        if self.entry_on {
            self.work.entry_at_focus();
            self.here = format!("entry at {}", self.work.entry_place());
        }
    }

    fn toggle_entry(&mut self) {
        self.entry_on = !self.entry_on;
        self.anchor = None;
        if self.entry_on {
            self.work.entry_at_focus();
            self.here = format!("entry at {}", self.work.entry_place());
            let e = self.work.entry();
            let value = playford_core::NoteValue::new(e.value, e.dots);
            let dots = if value.dots > 0 { "dotted " } else { "" };
            self.say(format!(
                "note entry, {dots}{}, at {}",
                value.base.name(),
                self.work.entry_place()
            ));
        } else {
            self.say("note entry off".into());
        }
    }

    /// The entry caret as a line: its x and the top and bottom of its staff.
    pub fn entry_line(&self) -> Option<(f32, f32, f32)> {
        if !self.entry_on {
            return None;
        }
        let score = self.work.doc().score();
        let c = self.work.entry().caret()?;
        let index = c.measure_index(score)?;
        let x = self.display.x_at(index, c.offset)?;
        let top = self.display.staff_top(index, c.staff)?;
        Some((x - 0.6, top - 1.0, top + 5.0))
    }

    /// What is in force at the caret, for the sidebar.
    pub fn props(&mut self) -> Option<crate::props::Props> {
        use playford_core::{PartRef, Position, beat_text};
        let caret = self.work.focus_event()?;
        let score = self.work.doc().score();
        let loc = score.event_loc(caret)?;
        let index = score.measure_index(loc.measure)?;
        let offset = score.event_offset(caret)?;
        let part = score.part(score.staff(loc.staff)?.part)?;
        let staff_no = part.staves.iter().position(|s| *s == loc.staff)? + 1;
        let time = score.time_signature_at(index);
        let bar = score.measure_number(index);
        // A mark in force is this bar's own when the bar before has another.
        let tempo = score.tempo_at(index).map(|t| {
            let own = index == 0
                || !score
                    .tempo_at(index - 1)
                    .is_some_and(|before| std::ptr::eq(before, t));
            (t.clone(), own)
        });
        Some(crate::props::Props {
            part_id: part.id,
            part: part.name.clone(),
            transposition: part.transposition,
            bar,
            clef: score.clef_at(loc.staff, index, offset),
            key: score.key_signature_at(index),
            time,
            tempo,
            at: Position {
                part: PartRef::Id { id: part.id },
                staff: Some(staff_no as u8),
                voice: None,
                measure: bar,
                beat: Some(beat_text(time, offset)),
            },
        })
    }

    /// Makes a change from the sidebar at the caret, as one undo step, and says it.
    pub fn change(&mut self, change: crate::props::Change) {
        let Some(props) = self.props() else {
            self.say("nothing at the caret to change".into());
            return;
        };
        let tx = playford_core::Transaction::single(change.command(&props));
        let before = self.work.doc().score().clone();
        let said = self.work.apply(&tx);
        self.answer_change(&before, said);
        self.refresh();
        self.follow = true;
    }

    /// Note entry's state: the value, the dot and the modes, kept while entry is off.
    pub fn entry(&self) -> &playford_session::entry::Entry {
        self.work.entry()
    }

    /// The input state, for the status line.
    pub fn entry_status(&self) -> Option<String> {
        if !self.entry_on {
            return None;
        }
        let e = self.work.entry();
        let value = playford_core::NoteValue::new(e.value, e.dots);
        let dots = if value.dots > 0 { "dotted " } else { "" };
        let voice = e.caret().map_or(1, |c| c.voice);
        Some(format!(
            "Note entry: {dots}{}, voice {voice}{}{}",
            value.base.name(),
            if e.chord { ", chord" } else { "" },
            if e.insert { ", insert" } else { "" },
        ))
    }

    /// Moves the caret to whatever is drawn at a point, as a click does.
    pub fn click(&mut self, x: f32, y: f32) {
        let Some(owner) = self.display.hit(x, y, 0.2) else {
            return;
        };
        // A tie goes to the note it starts from; a beam is shared, so it goes nowhere.
        let e = match owner {
            playford_render::Owner::Tie(e, _) => e,
            o => match o.event() {
                Some(e) => e,
                None => return,
            },
        };
        self.anchor = None;
        if let Some(text) = self.work.focus_on(e) {
            self.here = text.clone();
            self.say(text);
        }
        if self.entry_on {
            self.work.entry_at_focus();
        }
    }

    /// What is laid out: the full score or a part, as a line or on pages.
    pub fn view(&self) -> playford_render::View {
        playford_render::View {
            page: self.pages.then(|| self.paper()),
            part: self.part,
        }
    }

    /// Shows one part on its own, or (`None`) the full score, and says which. The
    /// caret goes to the part, in the bar it was in, if it was elsewhere.
    pub fn set_part_view(&mut self, part: Option<PartId>) {
        self.part = part;
        self.laid_out = None;
        self.follow = true;
        let score = self.work.doc().score();
        let name = part.and_then(|p| score.part(p)).map(|p| p.name.clone());
        let mut said = match &name {
            Some(n) => format!("{n} part"),
            None => "full score".to_string(),
        };
        if let Some(p) = part
            && self.caret_part() != Some(p)
        {
            let focus = self.work.focus_event();
            let score = self.work.doc().score();
            let bar = focus.and_then(|e| score.event_loc(e)).map(|l| l.measure);
            let staff = score
                .part(p)
                .and_then(|pp| pp.staves.iter().next().copied());
            let target = staff.and_then(|st| {
                let m = bar.or_else(|| score.measure_id_at(0))?;
                score.voice(st, m, 1)?.iter().next().copied()
            });
            if let Some(e) = target
                && let Some(text) = self.work.focus_on(e)
            {
                self.here = text.clone();
                said = format!("{said}, {text}");
            }
        }
        self.say(said);
    }

    /// Steps through the parts on their own, and back to the full score.
    fn cycle_part(&mut self, forward: bool) {
        let parts: Vec<PartId> = self.work.doc().score().parts().map(|p| p.id).collect();
        // The full score, then each part, round.
        let mut views: Vec<Option<PartId>> = vec![None];
        views.extend(parts.into_iter().map(Some));
        let at = views.iter().position(|v| *v == self.part).unwrap_or(0);
        let n = views.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        self.set_part_view(views[next]);
    }

    /// Lays the score out on pages, or (`false`) as one long line.
    pub fn set_pages(&mut self, on: bool) {
        if on != self.pages {
            self.pages = on;
            self.laid_out = None;
            self.follow = true;
        }
    }

    /// Downloads, on a thread of its own, the mirror's fonts for text the computer
    /// has no font for, unless they have been asked for already or downloads are
    /// off (as they are in tests). The text is looked at again when they come.
    fn download_fonts(&mut self, wanted: Vec<&'static playford_fonts::Known>) {
        let options = playford_fonts::Options::default();
        let wanted: Vec<_> = wanted
            .into_iter()
            .filter(|k| !self.fonts_asked.contains(k.file))
            .collect();
        let Some(folder) = options.folder else { return };
        if wanted.is_empty() || !options.download || cfg!(test) || self.font_download.is_some() {
            return;
        }
        self.fonts_asked.extend(wanted.iter().map(|k| k.file));
        let names: Vec<String> = wanted
            .iter()
            .map(|k| format!("{} ({:.1} MB)", k.name, k.bytes as f64 / 1_000_000.0))
            .collect();
        self.say(format!(
            "downloading fonts for the text: {}",
            names.join(", ")
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(playford_fonts::fetch(&wanted, &folder, |_| {}));
        });
        self.font_download = Some(rx);
    }

    /// Whether fonts are being downloaded, to look again soon for when they come.
    pub fn downloading_fonts(&self) -> bool {
        self.font_download.is_some()
    }

    /// The fonts found for text outside Windows Latin 1.
    pub fn text_fonts(&self) -> &[playford_render::TextFont] {
        &self.text_fonts
    }

    /// The score's paper, for pages and PDFs.
    pub fn paper(&self) -> playford_render::PageSize {
        playford_render::PageSize::of(self.doc().score().metadata().paper)
    }

    /// Lays the score out on other paper, as one undo step, and says it.
    pub fn set_paper(&mut self, paper: playford_core::Paper) {
        if self.doc().score().metadata().paper == paper {
            self.say(format!("already on {} paper", paper.name()));
            return;
        }
        let tx = playford_core::Transaction::single(playford_core::Command::SetMetadata {
            title: None,
            composer: None,
            paper: Some(paper),
        });
        match self.work.apply(&tx) {
            Ok(_) => self.say(format!("{} paper", paper.name())),
            Err(e) => self.answer(Err(e)),
        }
        self.refresh();
    }

    /// The bars any part of which lies in `seen`, described in full.
    pub fn read_screen(&mut self, seen: Rect) {
        let seen: Vec<i64> = self
            .bars
            .iter()
            .filter(|(_, b)| {
                b.x1 >= seen.x0 && b.x0 <= seen.x1 && b.y1 >= seen.y0 && b.y0 <= seen.y1
            })
            .map(|(n, _)| *n)
            .collect();
        let (Some(first), Some(last)) = (seen.first(), seen.last()) else {
            self.say("no bars on screen".into());
            return;
        };
        let line = format!("describe full {first}-{last}");
        self.run(&line);
    }

    /// Say All: reads on from the caret's bar a bar at a time, in full, moving the
    /// caret (and the view) to each bar as it is said, in Part View only the part
    /// shown. [`Editor::tick_reading`] says each bar when the last has had time to
    /// be heard; any key stops it ([`Editor::stop_reading`]).
    fn say_all(&mut self) {
        let caret = self.caret();
        let score = self.work.doc().score();
        let Some(loc) = caret.and_then(|e| score.event_loc(e)) else {
            return;
        };
        let Some(here) = score.measure_index(loc.measure) else {
            return;
        };
        let staves: Vec<StaffId> = self
            .part
            .and_then(|p| score.part(p))
            .map(|p| p.staves.iter().copied().collect())
            .unwrap_or_default();
        let last = score.measure_count() - 1;
        let (Some(first), Some(last_id)) = (score.measure_id_at(here), score.measure_id_at(last))
        else {
            return;
        };
        let opts = playford_core::DescribeOptions {
            verbosity: playford_core::Verbosity::Full,
            ..Default::default()
        };
        let pieces = match playford_core::describe_bar_chunks(score, &staves, first, last_id, opts)
        {
            Ok(p) => p,
            Err(e) => {
                self.say(e.to_string());
                return;
            }
        };
        let bars = (here..=last).filter_map(|i| score.measure_id_at(i));
        self.reading = Some(Reading {
            bars: bars.zip(pieces).collect(),
            staff: loc.staff,
            voice: loc.voice,
            due: None,
        });
    }

    /// Whether Say All is reading.
    pub fn reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Says the next bar of Say All if the last has had time to be heard (`now`
    /// in seconds, from any steady clock), moving the caret to it quietly. Gives
    /// when to call again, or `None` once it has read to the end.
    pub fn tick_reading(&mut self, now: f64) -> Option<f64> {
        let r = self.reading.as_mut()?;
        if r.due.is_some_and(|due| now < due) {
            return r.due;
        }
        let Some((measure, text)) = r.bars.pop_front() else {
            self.reading = None;
            return None;
        };
        r.due = Some(now + Reading::seconds(&text));
        let (staff, voice, due) = (r.staff, r.voice, r.due);
        let score = self.work.doc().score();
        let event = score
            .voice(staff, measure, voice)
            .or_else(|| score.voice(staff, measure, 1))
            .and_then(|v| v.front().copied());
        if let Some(text) = event.and_then(|e| self.work.focus_on(e)) {
            self.here = text;
            self.follow = true;
        }
        self.say(text);
        due
    }

    /// Stops Say All, leaving the caret on the bar being read, and says where.
    pub fn stop_reading(&mut self) {
        if self.reading.take().is_some() {
            self.say(format!("stopped reading, {}", self.here));
        }
    }

    /// A command line: the shell's commands, and `open`, `save`, `export`, `new`,
    /// `recent`, `keys`, `close` and `help`.
    pub fn command(&mut self, line: &str) -> Ask {
        let line = line.trim();
        if line.is_empty() {
            return Ask::Done;
        }
        self.output.push(format!("> {line}"));
        let (verb, arg) = match line.split_once(char::is_whitespace) {
            Some((v, a)) => (v, a.trim()),
            None => (line, ""),
        };
        let file = || (!arg.is_empty()).then(|| PathBuf::from(arg));
        match verb {
            "open" => return Ask::Open(file()),
            "save" => return Ask::Save(file().or_else(|| self.path.clone())),
            "export" => return Ask::Export(file()),
            "new" => return Ask::New,
            "close" | "quit" | "exit" => return Ask::Close,
            "recent" => {
                let list = files::recent();
                if let Ok(n) = arg.parse::<usize>() {
                    return match list.get(n.wrapping_sub(1)) {
                        Some(p) => Ask::Open(Some(p.clone())),
                        None => {
                            self.answer(Err(Failure(format!("there is no recent file {n}"))));
                            Ask::Done
                        }
                    };
                }
                let text = if list.is_empty() {
                    "no recent files".to_string()
                } else {
                    list.iter()
                        .enumerate()
                        .map(|(i, p)| format!("{}. {}", i + 1, p.display()))
                        .chain(["`recent N` opens one".to_string()])
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                self.answer(Ok(text));
            }
            "keys" => return self.act(Action::Keys),
            "help" | "?" if arg == "type" => {
                self.answer(Ok(playford_session::entry::TYPE_HELP.to_string()));
            }
            "help" | "?" => {
                let text = self.help_text();
                self.answer(Ok(text));
            }
            "apply" => {
                let said = if arg.is_empty() {
                    Err(Failure(
                        "apply takes a PTF file here, e.g. `apply bars.ptf`".into(),
                    ))
                } else {
                    std::fs::read_to_string(arg)
                        .map_err(|e| Failure(format!("{arg}: {e}")))
                        .and_then(|text| self.work.apply_chunk(&text, arg))
                };
                self.answer(said);
            }
            "run" | "preview" if arg.starts_with('@') => {
                let source = &arg[1..];
                let said = std::fs::read_to_string(source)
                    .map_err(|e| Failure(format!("{source}: {e}")))
                    .and_then(|text| self.work.run_text(verb, &text, source));
                self.answer(said);
            }
            _ => self.run(line),
        }
        Ask::Done
    }

    /// The command line's commands, as `help` lists them.
    pub fn help_text(&self) -> String {
        format!(
            "Commands:\n{}\n  open [FILE], save [FILE], export [FILE], new, recent [N], keys, close\n\n{}",
            self.work.command_help(),
            look::NAV_HELP
        )
    }

    /// A shell command, its answer said and kept in the output.
    fn run(&mut self, line: &str) {
        let before = self.work.doc().score().clone();
        let said = match self.work.command(line) {
            Some(said) => said,
            None => Err(Failure(format!(
                "unknown command {:?}; type `help` for the list",
                line.split_whitespace().next().unwrap_or("")
            ))),
        };
        let moved = said.is_ok();
        self.answer_change(&before, said);
        if moved {
            // A command that takes the caret out of the part shown shows the full
            // score, so the caret is always on screen.
            if self.outside_part() {
                let name = self.part_name().unwrap_or_default();
                self.part = None;
                self.laid_out = None;
                self.say(format!("full score: the caret left the {name} part"));
            }
            self.refresh();
            self.follow = true;
        }
    }

    /// Whether a part is shown on its own and the caret is in another.
    fn outside_part(&mut self) -> bool {
        match self.part {
            Some(p) => self.caret_part().is_some_and(|c| c != p),
            None => false,
        }
    }

    /// The name of the part shown on its own.
    fn part_name(&self) -> Option<String> {
        let p = self.part?;
        Some(self.work.doc().score().part(p)?.name.clone())
    }

    /// Answers a command that may have changed the score since `before`. The
    /// output keeps the answer as written; when the change has notes, rests,
    /// tuplets or chord symbols in it, which the answer writes as PTF does ("C#5
    /// half", "F#m7"), what is said is the change in words instead, as the screen
    /// reader should hear it ("C sharp 5, half"), after the answer's first line
    /// when that heads the change ("undo: add note"). Other changes (a key, a
    /// part's name) already read well as written.
    fn answer_change(&mut self, before: &playford_core::Score, said: Result<String, Failure>) {
        use playford_core::Change as C;
        let after = self.work.doc().score();
        let d = playford_core::diff(before, after);
        let Ok(text) = &said else {
            return self.answer(said);
        };
        let musical = d.changes.iter().any(|c| {
            matches!(
                c,
                C::EventAdded { .. }
                    | C::EventRemoved { .. }
                    | C::EventChanged { .. }
                    | C::TupletAdded { .. }
                    | C::TupletRemoved { .. }
                    | C::HarmonyAdded { .. }
                    | C::HarmonyRemoved { .. }
                    | C::HarmonyChanged { .. }
            )
        });
        if !musical {
            return self.answer(said);
        }
        let words = playford_session::report::safe(&playford_core::describe_diff(
            before,
            after,
            &d,
            playford_core::DescribeOptions {
                verbosity: playford_core::Verbosity::Full,
                ..Default::default()
            },
        ));
        let spoken = match text.split_once('\n') {
            Some((head, _)) => format!("{head}. {words}"),
            None => words,
        };
        self.output.push(text.clone());
        self.say(spoken);
    }

    fn answer(&mut self, said: Result<String, Failure>) {
        let text = match said {
            Ok(t) if t.is_empty() => "done".to_string(),
            Ok(t) => t,
            Err(Failure(e)) => format!("error: {e}"),
        };
        self.output.push(text.clone());
        self.say(text);
    }

    /// Saves to `path`, which becomes the file being edited.
    pub fn save(&mut self, path: &Path) -> Result<(), Failure> {
        files::save(self.work.doc(), path)?;
        self.work.mark_saved();
        self.path = Some(path.to_path_buf());
        self.name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        files::remember(path);
        self.answer(Ok(format!("saved {}", path.display())));
        Ok(())
    }

    pub fn export(&mut self, path: &Path) -> Result<(), Failure> {
        files::export(self.work.doc(), path, self.view(), self.paper())?;
        self.answer(Ok(format!("wrote {}", path.display())));
        Ok(())
    }

    /// Says an error from the window's side (a failed save, say).
    pub fn fail(&mut self, e: Failure) {
        self.answer(Err(e));
    }

    /// Whether the editor holds an untouched new score, which opening a file may
    /// replace instead of opening a window.
    pub fn is_blank(&self) -> bool {
        self.path.is_none() && !self.dirty() && self.name == "Untitled"
    }
}

/// What a shape's mark is looked up by: the event, slur or annotation it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Event(EventId),
    Slur(playford_core::SlurId),
    Annotation(playford_core::AnnotationId),
}

fn owner_key(o: playford_render::Owner) -> Option<Key> {
    use playford_render::Owner;
    match o {
        Owner::Event(e) | Owner::Note(e, _) | Owner::Tie(e, _) | Owner::Beam(e) => {
            Some(Key::Event(e))
        }
        Owner::Slur(s) => Some(Key::Slur(s)),
        Owner::Annotation(a) => Some(Key::Annotation(a)),
        _ => None,
    }
}

/// The marks a previewed change gives what it adds and changes.
fn marks(diff: &playford_core::ScoreDiff) -> HashMap<Key, Mark> {
    use playford_core::Change as C;
    let mut out = HashMap::new();
    for c in &diff.changes {
        let (k, m) = match c {
            C::EventAdded { event, .. } => (Key::Event(*event), Mark::Added),
            C::EventChanged { event, .. } => (Key::Event(*event), Mark::Changed),
            C::SlurAdded { slur, .. } => (Key::Slur(*slur), Mark::Added),
            C::SlurChanged { slur, .. } => (Key::Slur(*slur), Mark::Changed),
            C::HarmonyAdded { annotation, .. } => (Key::Annotation(*annotation), Mark::Added),
            C::HarmonyChanged { annotation, .. } => (Key::Annotation(*annotation), Mark::Changed),
            _ => continue,
        };
        out.insert(k, m);
    }
    out
}

/// Looks for fonts, on the computer and among those downloaded, for the display's
/// text outside Windows Latin 1, when it has characters not looked for yet: the
/// search takes a moment, so it is not made again for what has been. When it
/// looked, gives the fonts on Playford's font mirror for what none has.
fn find_text_fonts(
    display: &playford_render::Display,
    fonts: &mut Vec<playford_render::TextFont>,
    searched: &mut std::collections::BTreeSet<char>,
) -> Option<Vec<&'static playford_fonts::Known>> {
    let wanted: std::collections::BTreeSet<char> = display
        .items
        .iter()
        .filter_map(|i| match &i.shape {
            playford_render::Shape::Text { text, .. } if !crate::mesh::latin1(text) => {
                Some(text.chars())
            }
            _ => None,
        })
        .flatten()
        .collect();
    if wanted.is_subset(searched) {
        return None;
    }
    searched.extend(wanted);
    let folder = playford_fonts::Options::default().folder;
    let found = playford_fonts::find(searched, folder.as_deref());
    *fonts = found.fonts;
    Some(found.wanted)
}

/// Say All as it reads: each bar still to say, with its words, and the staff and
/// voice the caret moves in.
struct Reading {
    bars: std::collections::VecDeque<(playford_core::MeasureId, String)>,
    staff: StaffId,
    voice: u8,
    /// When the bar said last will have been heard, or `None` before the first.
    due: Option<f64>,
}

impl Reading {
    /// Words a minute a screen reader says at its usual rate. A live region cannot
    /// tell the app when speech ends, so each bar is given the time its words
    /// take at this rate, and a pause.
    const WORDS_A_MINUTE: f64 = 200.0;

    fn seconds(text: &str) -> f64 {
        text.split_whitespace().count() as f64 * 60.0 / Self::WORDS_A_MINUTE + 0.6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tx(commands: serde_json::Value) -> playford_core::Transaction {
        serde_json::from_value(serde_json::json!({"commands": commands})).unwrap()
    }

    fn colours(e: &Editor) -> Vec<Mark> {
        let mut m: Vec<Mark> = e.mesh.strips.iter().flat_map(|s| s.marks.clone()).collect();
        m.dedup();
        m.sort_by_key(|m| *m as u8);
        m.dedup();
        m
    }

    #[test]
    fn a_suggestion_s_new_bars_are_played_from_the_bar_before() {
        let mut e = editor();
        let flute_a_bar = |bar: i64| {
            serde_json::json!({"command": "write_event",
                "at": {"position": {"part": {"name": "Flute"}, "measure": bar, "beat": "1"}},
                "value": {"base": "half"}, "pitches": ["G5"], "overwrite": true})
        };
        // Two new bars after the two there are.
        let more = tx(serde_json::json!([
            {"command": "insert_measures", "count": 2},
            flute_a_bar(3),
            flute_a_bar(4),
        ]));
        e.offer(
            "Suggest a few bars",
            playford_ai::Outcome {
                transaction: Some(more),
                ..Default::default()
            },
        );
        assert_eq!(e.score().measure_count(), 2, "not yet accepted");
        assert_eq!(e.shown_score().measure_count(), 4, "but drawn and played");
        let span = e.offer_span().unwrap();
        let starts = e.shown_score().bar_starts();
        assert_eq!(
            span.from, starts[1].0,
            "from the bar before the first new one"
        );
        assert_eq!(span.to, None, "to the end, the last new bar");
        // Play from the caret plays on into them, from the score on show.
        let all = e.play_span().unwrap();
        assert_eq!(all.from, Fraction::ZERO);
        assert_eq!(all.to, None);

        // A change that writes no notes has none to play.
        e.reject();
        let title = tx(serde_json::json!([{"command": "set_metadata", "title": "Air"}]));
        e.offer(
            "Ask",
            playford_ai::Outcome {
                transaction: Some(title),
                ..Default::default()
            },
        );
        assert!(e.offer.is_some());
        assert!(e.offer_span().is_none());
    }

    #[test]
    fn ai_changes_are_shown_marked_switched_between_and_accepted_as_one_step() {
        let mut e = editor();
        let undo_before = e.doc().undo_labels().count();
        let first = e.caret().unwrap();
        let pitch = |p: &str| {
            tx(serde_json::json!([{"command": "set_pitch", "note": {"event": first}, "pitch": p}]))
        };
        let outcome = playford_ai::Outcome {
            text: "Two ways up.".into(),
            alternatives: vec![
                playford_ai::feature::Alternative {
                    title: "Up a step".into(),
                    transaction: pitch("D5"),
                },
                playford_ai::feature::Alternative {
                    title: "Up a third".into(),
                    transaction: pitch("E5"),
                },
            ],
            ..Default::default()
        };
        e.offer("Suggest a few bars", outcome);
        assert!(e.output.iter().any(|l| l == "Two ways up."));
        assert!(
            e.said.starts_with("1 of 2, Up a step, on show:"),
            "{}",
            e.said
        );
        assert!(e.said.contains("1 note in bar 1"), "{}", e.said);
        let full = e.output.last().unwrap();
        assert!(full.contains("C 5, quarter becomes D 5"), "{full}");
        // The score is as it was; what is drawn is the change, marked.
        assert_eq!(e.score().event_count(), editor().score().event_count());
        assert!(colours(&e).contains(&Mark::Changed), "{:?}", colours(&e));
        // Underlined too, for whoever cannot tell the colour.
        assert_eq!(e.marked.len(), 1, "{:?}", e.marked);
        assert_eq!(e.marked[0].1, Mark::Changed);
        assert!(e.doc().previews().count() == 2);

        e.act(Action::NextChoice);
        assert!(e.said.starts_with("2 of 2, Up a third"), "{}", e.said);
        e.act(Action::NextChoice);
        assert!(e.said.starts_with("1 of 2"), "{}", e.said);
        e.act(Action::PrevChoice);
        assert!(e.said.starts_with("2 of 2"), "{}", e.said);

        e.act(Action::Accept);
        assert!(e.said.starts_with("accepted"), "{}", e.said);
        assert!(e.offer.is_none());
        assert_eq!(e.doc().previews().count(), 0);
        assert_eq!(e.doc().undo_labels().count(), undo_before + 1);
        assert_eq!(colours(&e), vec![Mark::Ink]);
        assert!(e.marked.is_empty());
        let s = e.score();
        let pitch_now = s
            .event(first)
            .unwrap()
            .notes()
            .next()
            .unwrap()
            .pitch
            .to_string();
        assert_eq!(pitch_now, "E5");

        // Taking events away shows a band where each was; rejecting leaves the
        // score alone.
        let gone = tx(serde_json::json!([{"command": "delete_event", "event": {"event": first}}]));
        e.offer(
            "Ask",
            playford_ai::Outcome {
                transaction: Some(gone),
                ..Default::default()
            },
        );
        assert_eq!(e.removed.len(), 1);
        assert!(e.said.starts_with("Ask, on show:"), "{}", e.said);
        e.act(Action::Reject);
        assert!(e.said.starts_with("rejected"), "{}", e.said);
        assert!(e.removed.is_empty() && e.offer.is_none());
        assert_eq!(e.doc().undo_labels().count(), undo_before + 1);

        // A change on offer is set aside once the score changes under it.
        e.offer(
            "Ask",
            playford_ai::Outcome {
                transaction: Some(pitch("F5")),
                ..Default::default()
            },
        );
        e.command("undo");
        e.refresh();
        assert!(e.offer.is_none());
        assert!(e.said.contains("set aside"), "{}", e.said);

        // Words only: said, nothing offered.
        e.offer(
            "Ask about the score",
            playford_ai::Outcome {
                text: "It is in C.".into(),
                ..Default::default()
            },
        );
        assert_eq!(e.said, "Ask about the score: It is in C.");
        // What the model writes is made safe before it is shown or said.
        e.offer(
            "Ask about the score",
            playford_ai::Outcome {
                text: "In C.\u{1b}[2J\u{202e}".into(),
                ..Default::default()
            },
        );
        assert!(
            !e.said.contains('\u{1b}') && !e.said.contains('\u{202e}'),
            "{:?}",
            e.said
        );
        assert!(e.offer.is_none());
    }

    fn editor() -> Editor {
        let doc = playford_io::ptf::load(
            "ptf 1\npart fl \"Flute\" clefs treble\npart vc \"Cello\" clefs bass\nglobal 1-2: | time 2/4 | |\nfl 1-2: | C5:4 D5:4 | E5:2 |\nvc 1-2: | C3:2 | G2:2 |\n",
        )
        .unwrap();
        Editor::new(doc, None, "test".into())
    }

    #[test]
    fn a_rest_in_a_joined_bar_of_rest_is_highlighted_as_that_bar() {
        let doc = playford_io::ptf::load(
            "ptf 1\npart fl \"Flute\" clefs treble\npart vc \"Cello\" clefs bass\nglobal 1-4: | time 2/4 | | | |\nfl 1-4: | C5:2 | r:2 | r:2 | D5:2 |\nvc 1-4: | C3:2 | C3:2 | C3:2 | C3:2 |\n",
        )
        .unwrap();
        let mut e = Editor::new(doc, None, "test".into());
        e.set_pages(true);
        let flute = e.doc().score().parts().next().unwrap().id;
        e.set_part_view(Some(flute));
        e.refresh();
        e.act(Action::Move("next", ""));
        let band = e.caret_band().expect("a band for the joined rest");
        let bar2 = e.display.bars[1].clone();
        assert_eq!(
            bar2.end.1, e.display.bars[2].end.1,
            "bars 2 and 3 are joined"
        );
        assert!(band.x0 >= bar2.start && band.x1 <= bar2.end.1 && band.width() > 5.0);
        // The rest of the bar after it, drawn in no box of its own, has the same.
        e.act(Action::Move("next", ""));
        let again = e.caret_band().expect("a band for the second rest");
        assert!(
            again.x0 >= bar2.start && again.x1 <= bar2.end.1 + 0.01,
            "{again:?}"
        );
    }

    #[test]
    fn playback_plays_from_the_caret_or_the_selection_and_follows_quietly() {
        let mut e = editor();
        e.act(Action::Move("next", ""));
        let span = e.play_span().unwrap();
        assert_eq!((span.from, span.to), (Fraction::new(1, 4), None));
        let flute = e.doc().score().parts().next().unwrap().staves[0];
        assert_eq!(span.follow, Some((flute, 1)));
        // Select on into bar 2: play to the end of its half note.
        e.act(Action::Extend("next", ""));
        let span = e.play_span().unwrap();
        assert_eq!(
            (span.from, span.to),
            (Fraction::new(1, 4), Some(Fraction::new(1, 1)))
        );
        // Following moves the caret and the view, and says nothing.
        e.act(Action::Move("first", ""));
        let said = e.said_count;
        let e5 = {
            let score = e.doc().score();
            let bar2 = score.measures().nth(1).unwrap().id;
            score.voice(flute, bar2, 1).unwrap()[0]
        };
        e.follow = false;
        e.follow_playback(e5);
        assert_eq!(e.caret(), Some(e5));
        assert!(e.follow && e.here.starts_with("E 5"), "{}", e.here);
        assert_eq!(e.said_count, said);
        assert_eq!(e.act(Action::Play), Ask::Play);
        // From the start: the whole score, still following the caret's voice.
        assert_eq!(e.act(Action::PlayFromStart), Ask::PlayFromStart);
        let span = e.whole_span().unwrap();
        assert_eq!((span.from, span.to), (Fraction::ZERO, None));
        assert_eq!(span.follow, Some((flute, 1)));
    }

    #[test]
    fn the_playhead_covers_every_part_of_the_system() {
        let mut e = editor();
        let (flute, cello) = {
            let score = e.doc().score();
            let mut parts = score.parts();
            (
                parts.next().unwrap().staves[0],
                parts.next().unwrap().staves[0],
            )
        };
        let d5 = {
            let score = e.doc().score();
            score
                .voice(flute, score.measures().next().unwrap().id, 1)
                .unwrap()[1]
        };
        let head = e.playhead_band(d5).unwrap();
        let (top, bottom) = (
            e.display.staff_top(0, flute).unwrap(),
            e.display.staff_top(0, cello).unwrap(),
        );
        assert!(head.y0 <= top && head.y1 >= bottom + 4.0, "{head:?}");
        e.act(Action::Move("next", ""));
        let caret = e.caret_band().unwrap();
        assert!(
            (head.x0 - caret.x0).abs() < 0.5 && head.x1 > caret.x0,
            "at the D's column: {head:?} {caret:?}"
        );
    }

    #[test]
    fn the_playhead_never_steps_back_within_a_system() {
        // A bar of rest above, tuplets, accidentals, two voices and chords.
        let doc = playford_io::ptf::load(
            "ptf 1\npart fl \"Flute\" clefs treble\npart pno \"Piano\" clefs treble bass\n\
             global 1-3: | time 3/4 | | |\n\
             fl 1-3: | r:2. | [3:2/8 Bb5:8 A5:8 G#5:8] F5:2 | C6:4 r:4 D6:4 |\n\
             pno.1 1-3: | <F4 A4 C5>:2. | <E4 G4 Bb4 C5>:2. | C5:8 D5:8 E5:8 F#5:8 G5:4 |\n\
             pno.2 1-3: | F3:4 C3:4 A2:4 | C3:2. | r:2. |\n",
        )
        .unwrap();
        let mut e = Editor::new(doc, None, "test".into());
        let span = Span {
            from: Fraction::ZERO,
            to: None,
            follow: None,
        };
        let s = playford_audio::Schedule::new(e.doc().score(), &span, &Default::default());
        assert!(s.onsets.len() >= 10, "{}", s.onsets.len());
        let mut last: Option<Rect> = None;
        for (_, ev) in &s.onsets {
            let b = e.playhead_band(*ev).unwrap();
            if let Some(a) = last
                && a.y0 == b.y0
            {
                assert!(b.x0 > a.x0, "{a:?} then {b:?}");
            }
            last = Some(b);
        }
    }

    #[test]
    fn moves_say_where_they_land_and_follow_the_caret() {
        let mut e = editor();
        assert!(e.said.starts_with("test. "), "{}", e.said);
        let first = e.caret_box().unwrap();
        e.follow = false;
        assert_eq!(e.act(Action::Move("next", "")), Ask::Done);
        assert!(e.said.starts_with("D 5"), "{}", e.said);
        assert_eq!(e.here, e.said);
        assert!(e.follow);
        assert!(e.caret_box().unwrap().x0 > first.x0);
        // The caret's band is the staff's full height, whatever the event: a
        // whole-bar rest and a note are highlighted alike.
        let band = e.caret_band().unwrap();
        assert!(band.height() >= 6.0, "{band:?}");
        e.act(Action::Move("down", ""));
        assert!(e.said.contains("Cello"), "{}", e.said);
        e.act(Action::Move("down", ""));
        assert_eq!(e.said, "this is the bottom staff");
    }

    #[test]
    fn a_selection_grows_from_where_it_started_and_clears() {
        let mut e = editor();
        assert!(e.selection_box().is_none());
        e.act(Action::Extend("next", "bar"));
        assert!(e.said.starts_with("selecting to "), "{}", e.said);
        let sel = e.selection_box().unwrap();
        assert!(sel.width() > e.caret_box().unwrap().width());
        e.act(Action::ClearSelection);
        assert!(e.selection_box().is_none());
    }

    #[test]
    fn clicking_a_note_puts_the_caret_on_it() {
        let mut e = editor();
        let target = e.doc().score().event_count();
        assert!(target > 0);
        let item = e
            .display
            .items
            .iter()
            .rev()
            .find(|i| matches!(i.owner, playford_render::Owner::Note(..)))
            .unwrap()
            .clone();
        let b = item.bounds;
        e.click((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
        assert_eq!(e.caret(), item.owner.event());
        assert!(e.said.starts_with("G 2"), "{}", e.said);
    }

    #[test]
    fn the_command_line_edits_undoes_and_redraws() {
        let mut e = editor();
        let before = e.display.clone();
        e.command("go 2");
        assert!(e.said.ends_with("bar 2"), "{}", e.said);
        assert_eq!(
            e.command(r#"run {"command":"remove_measures","from":{"number":1},"count":1}"#),
            Ask::Done
        );
        assert!(e.dirty());
        assert_ne!(e.display, before, "{:?}", e.output);
        e.act(Action::Undo);
        assert!(e.said.starts_with("undo: "), "{}", e.said);
        assert_eq!(e.display, before);
        // A change of notes is said in words; the output keeps it as written.
        use playford_session::entry::Key as E;
        e.act(Action::ToggleEntry);
        e.act(Action::Entry(E::Letter(playford_core::Step::C)));
        e.act(Action::Entry(E::Sharp));
        e.act(Action::Undo);
        assert!(e.said.starts_with("undo: "), "{}", e.said);
        assert!(
            e.said.contains("C sharp 5") && !e.said.contains("C#5"),
            "{}",
            e.said
        );
        assert!(
            e.output.last().unwrap().contains("C#5"),
            "{:?}",
            e.output.last()
        );
        assert_eq!(e.command("save"), Ask::Save(None));
        assert_eq!(e.command("open x.ptf"), Ask::Open(Some("x.ptf".into())));
        e.command("bogus");
        assert!(e.said.starts_with("error: unknown command"), "{}", e.said);
        e.command("help");
        assert!(e.said.contains("next bar"));
    }

    #[test]
    fn reading_the_screen_and_saying_all_describe_bars() {
        let mut e = editor();
        e.read_screen(Rect::new(-1.0, -1.0, 1.0e6, 1.0e6));
        assert!(
            e.said.contains("Bar 1") && e.said.contains("Bar 2"),
            "{}",
            e.said
        );
        e.read_screen(Rect::new(1.0e6, 1.0e6, 2.0e6, 2.0e6));
        assert_eq!(e.said, "no bars on screen");
        e.act(Action::Move("next", "bar"));
        e.act(Action::SayAll);
        e.tick_reading(0.0);
        assert!(
            e.said.contains("Bar 2") && !e.said.contains("Bar 1"),
            "{}",
            e.said
        );
    }

    #[test]
    fn say_all_reads_a_bar_at_a_time_moving_the_caret_and_any_key_stops_it() {
        let doc = playford_io::ptf::load(
            "ptf 1\npart fl \"Flute\" clefs treble\npart vc \"Cello\" clefs bass\nglobal 1-3: | time 2/4 | | |\nfl 1-3: | C5:2 | D5:2 | E5:2 |\nvc 1-3: | C3:2 | G2:2 | C3:2 |\n",
        )
        .unwrap();
        let mut e = Editor::new(doc, None, "test".into());
        e.act(Action::Move("next", "bar"));
        e.act(Action::SayAll);
        assert!(e.reading());
        let due = e.tick_reading(0.0).expect("more to read");
        assert!(
            e.said.starts_with("Bar 2") && !e.said.contains("Bar 3"),
            "{}",
            e.said
        );
        assert!(e.said.contains("D 5"), "{}", e.said);
        // Not yet heard: nothing new is said.
        let count = e.said_count;
        assert_eq!(e.tick_reading(due - 0.1), Some(due));
        assert_eq!(e.said_count, count);
        e.tick_reading(due);
        assert!(e.said.starts_with("Bar 3"), "{}", e.said);
        assert!(e.here.contains("bar 3"), "{}", e.here);
        e.stop_reading();
        assert!(!e.reading());
        assert!(e.said.starts_with("stopped reading"), "{}", e.said);
        // In Part View only the part shown is read.
        let cello = e.doc().score().parts().nth(1).unwrap().id;
        e.set_part_view(Some(cello));
        e.act(Action::SayAll);
        e.tick_reading(0.0);
        assert!(!e.said.contains("Flute"), "{}", e.said);
        // Read to the end, it stops by itself.
        let mut now = 0.0;
        while let Some(next) = e.tick_reading(now) {
            now = next;
        }
        assert!(!e.reading());
    }

    #[test]
    fn the_caret_s_properties_are_read_and_changed_one_undo_step_each() {
        use crate::props::Change;
        use playford_core::{Clef, KeySignature, Mode, TimeSignature};
        let mut e = editor();
        e.act(Action::Move("next", "bar"));
        let p = e.props().unwrap();
        assert_eq!((p.part.as_str(), p.bar), ("Flute", 2));
        assert_eq!(p.transposition.words(), "concert pitch");
        assert_eq!(p.time, TimeSignature::new(2, 4));
        assert_eq!(p.clef, Clef::Treble);
        assert!(p.tempo.is_none());
        let start = p.key;
        e.change(Change::Key(KeySignature::new(2, Some(Mode::Major))));
        assert_eq!(e.said, "bar 2: key change to D major");
        e.change(Change::Clef(Clef::Alto));
        e.change(Change::Tempo(Some(playford_core::Tempo {
            beat: playford_core::NoteValue::new(playford_core::BaseValue::Quarter, 0),
            per_minute: 90,
            text: None,
        })));
        let p = e.props().unwrap();
        assert_eq!(p.key, KeySignature::new(2, Some(Mode::Major)));
        assert_eq!(p.clef, Clef::Alto);
        assert_eq!(
            p.tempo.as_ref().map(|(t, own)| (t.per_minute, *own)),
            Some((90, true))
        );
        // Bar 1 keeps its key; the change is from bar 2 on.
        e.act(Action::Move("first", ""));
        assert_eq!(e.props().unwrap().key, start);
        e.act(Action::Undo);
        e.act(Action::Undo);
        e.act(Action::Undo);
        e.act(Action::Move("next", "bar"));
        assert_eq!(e.props().unwrap().key, start, "three steps undone");
        e.change(Change::Time(TimeSignature::new(9, 7)));
        assert!(e.said.starts_with("error: "), "{}", e.said);
        e.change(Change::Name("Alto Flute".into()));
        assert_eq!(e.said, "part \"Flute\" renamed to \"Alto Flute\"");
        e.change(Change::Transposition(crate::props::transposition((3, 5))));
        assert_eq!(
            e.said,
            "part \"Alto Flute\" now written a perfect fourth higher"
        );
        e.change(Change::Name("cello".into()));
        assert!(e.said.contains("already a part named"), "{}", e.said);
    }

    #[test]
    fn saving_makes_the_file_the_one_being_edited() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = editor();
        e.command(r#"run {"command":"remove_measures","from":{"number":1},"count":1}"#);
        assert!(e.dirty());
        let path = dir.path().join("s.ptf");
        e.save(&path).unwrap();
        assert!(!e.dirty());
        assert_eq!(e.path.as_deref(), Some(path.as_path()));
        assert_eq!(e.name, "s.ptf");
        let again = files::open(&path).unwrap();
        assert_eq!(again.doc.score().measure_count(), 1);
    }
}
