//! Playback in the window: finding and loading a SoundFont, playing a span of the
//! score, and telling the window where playback is so the caret can follow.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use playford_audio::{CHANNELS, Mix, Msg, Player, Schedule, Sounds, Span, VELOCITY};
use playford_core::{EventId, Score, StaffId, instrument};

/// Where to put a SoundFont for the app to find, for messages.
pub fn soundfont_dir() -> Option<PathBuf> {
    // Tests never look in the user's folder.
    if cfg!(test) {
        return None;
    }
    dirs::data_dir().map(|d| d.join("playford"))
}

/// Where the SoundFont chosen with Play → Choose SoundFont is kept: a JSON object
/// with the path as `soundfont`. Tests never touch it.
fn settings_file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(dirs::config_dir()?.join("playford").join("sound.json"))
}

/// The SoundFont chosen in the app, if it is still there.
fn chosen_soundfont() -> Option<PathBuf> {
    let bytes = std::fs::read(settings_file()?).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let path = PathBuf::from(v.get("soundfont")?.as_str()?);
    path.is_file().then_some(path)
}

fn remember_soundfont(path: &Path) {
    let Some(file) = settings_file() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let v = serde_json::json!({ "soundfont": path });
    // Forgetting the choice is not worth an error.
    let _ = std::fs::write(
        file,
        serde_json::to_vec_pretty(&v).expect("a path serializes"),
    );
}

fn is_soundfont(p: &Path) -> bool {
    p.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("sf2") || x.eq_ignore_ascii_case("sf3"))
}

/// A SoundFont's name, to say: a known one's name, else its file's.
pub fn soundfont_name(p: &Path) -> String {
    let file = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if let Some(k) = crate::soundfonts::KNOWN
        .iter()
        .find(|k| k.file.eq_ignore_ascii_case(file))
    {
        return k.name.to_string();
    }
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The SoundFont to play with: `PLAYFORD_SOUNDFONT`, else the one chosen in the app,
/// else the first `.sf2` or `.sf3` in the app's data folder
/// (`~/Library/Application Support/playford` on macOS), else one shipped with the
/// program: beside it (Windows), in a macOS bundle's Resources, or in
/// `share/playford` beside the `bin` it is in (Linux).
pub fn find_soundfont() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PLAYFORD_SOUNDFONT") {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = chosen_soundfont() {
        return Some(p);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()));
    let dirs = [
        soundfont_dir(),
        exe_dir.clone(),
        exe_dir.as_ref().map(|d| d.join("../Resources")),
        exe_dir.map(|d| d.join("../share/playford")),
    ];
    dirs.into_iter().flatten().find_map(|dir| {
        let mut fonts: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| is_soundfont(p))
            .collect();
        fonts.sort_by_key(|p| crate::soundfonts::rank(p));
        fonts.into_iter().next()
    })
}

/// What playback did since the last frame.
#[derive(Debug, PartialEq, Eq)]
pub enum Tick {
    Nothing,
    /// The followed voice moved on to this event.
    Moved(EventId),
    /// The music ended.
    Ended,
}

/// Where playback goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// The built-in synth, with the SoundFont.
    Synth,
    /// A MIDI output port, by name.
    Midi(String),
}

pub struct Sound {
    /// The SoundFont being read on another thread.
    loading: Option<Receiver<Result<Sounds, String>>>,
    sounds: Option<Result<Sounds, String>>,
    /// The SoundFont's file, once one is found.
    path: Option<PathBuf>,
    /// A SoundFont chosen in the app, being read on another thread; the one in use
    /// stays until it has loaded.
    choosing: Option<(PathBuf, Receiver<Result<Sounds, String>>)>,
    /// A SoundFont has been chosen since the synth was opened: it is opened again
    /// with it when nothing is playing.
    new_sounds: bool,
    /// Opened on first play, and kept.
    player: Option<Player>,
    follow: Vec<(f64, EventId)>,
    /// The followed event playback is in, as an index into `follow`.
    at: Option<usize>,
    /// Where the music is in every part heard (see `Schedule::onsets`).
    onsets: Vec<(f64, EventId)>,
    head: Option<EventId>,
    playing: bool,
    pub mix: Mix,
    output: Output,
    /// Whether notes sound as they are entered.
    pub sound_entry: bool,
    /// The MIDI outputs, and when they were last asked for.
    ports: Option<(std::time::Instant, Vec<String>)>,
}

impl Sound {
    /// Starts reading the SoundFont in the background, if there is one. Tests never
    /// look for one, so they make no sound.
    pub fn new() -> Sound {
        let mut s = Sound {
            loading: None,
            sounds: None,
            path: None,
            choosing: None,
            new_sounds: false,
            player: None,
            follow: Vec::new(),
            at: None,
            onsets: Vec::new(),
            head: None,
            playing: false,
            mix: Mix::default(),
            output: Output::Synth,
            ports: None,
            sound_entry: true,
        };
        if cfg!(test) {
            s.sounds = Some(Err(no_soundfont()));
            return s;
        }
        match find_soundfont() {
            Some(path) => {
                s.loading = Some(load(path.clone()));
                s.path = Some(path);
            }
            None => s.sounds = Some(Err(no_soundfont())),
        }
        s
    }

    /// Plays with this SoundFont, for the test that plays through the real output.
    #[cfg(test)]
    pub fn with(path: &Path) -> Sound {
        let mut s = Sound::new();
        s.sounds = Some(Sounds::load(path));
        s.path = Some(path.to_path_buf());
        s
    }

    /// The SoundFont's file, if there is one.
    pub fn soundfont(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Starts reading a SoundFont chosen in the app. The one in use plays until it
    /// has loaded; [`Sound::chosen`] says how it went.
    pub fn choose(&mut self, path: PathBuf) {
        self.choosing = Some((path.clone(), load(path)));
    }

    /// Whether a chosen SoundFont is still loading.
    pub fn choosing(&self) -> bool {
        self.choosing.is_some()
    }

    /// Once a chosen SoundFont has loaded: its name, after which it is the one
    /// played with (from the next play, if music is playing) and is remembered; or
    /// why it could not be read, and the one in use stays.
    pub fn chosen(&mut self) -> Option<Result<String, String>> {
        let (path, rx) = self.choosing.as_ref()?;
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("the SoundFont did not load".into())
            }
        };
        let path = path.clone();
        self.choosing = None;
        let name = soundfont_name(&path);
        Some(match result {
            Ok(sounds) => {
                self.loading = None;
                self.sounds = Some(Ok(sounds));
                self.new_sounds = true;
                remember_soundfont(&path);
                self.path = Some(path);
                Ok(name)
            }
            Err(e) => Err(format!("could not read the SoundFont {name}: {e}")),
        })
    }

    /// The MIDI output ports, asked of the system at most once a second (a menu
    /// shows them every frame it is open). Tests see none.
    pub fn midi_ports(&mut self) -> &[String] {
        let stale = self
            .ports
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed().as_secs_f64() > 1.0);
        if stale {
            let ports = if cfg!(test) {
                Vec::new()
            } else {
                playford_audio::midi_outputs()
            };
            self.ports = Some((std::time::Instant::now(), ports));
        }
        &self.ports.as_ref().expect("just set").1
    }

    pub fn output(&self) -> &Output {
        &self.output
    }

    /// Sends playback somewhere else, from the next play.
    pub fn set_output(&mut self, output: Output) {
        if output != self.output {
            self.stop();
            self.player = None;
            self.output = output;
        }
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Plays `span` of `score`, waiting for the SoundFont if it is still loading.
    /// The player for the chosen output, opened the first time it is needed and
    /// kept. Waits for the SoundFont if it is still loading.
    fn player(&mut self) -> Result<&Player, String> {
        if self.new_sounds && !self.playing {
            self.new_sounds = false;
            if self.output == Output::Synth {
                self.player = None;
            }
        }
        if self.player.is_none() {
            self.player = Some(match &self.output {
                Output::Synth => {
                    if let Some(rx) = self.loading.take() {
                        self.sounds = Some(
                            rx.recv()
                                .unwrap_or_else(|_| Err("the SoundFont did not load".into())),
                        );
                    }
                    match &self.sounds {
                        Some(Ok(s)) => Player::new(s)?,
                        Some(Err(e)) => return Err(e.clone()),
                        None => return Err(no_soundfont()),
                    }
                }
                Output::Midi(port) => Player::midi(port)?,
            });
        }
        Ok(self.player.as_ref().expect("opened"))
    }

    /// Plays `span` of `score`.
    pub fn play(&mut self, score: &Score, span: &Span) -> Result<(), String> {
        let schedule = Schedule::new(score, span, &self.mix);
        let follow = schedule.follow.clone();
        let onsets = schedule.onsets.clone();
        self.player()?.play(schedule);
        self.follow = follow;
        self.onsets = onsets;
        self.at = None;
        self.head = None;
        self.playing = true;
        Ok(())
    }

    /// Sounds an event's notes briefly on its part's instrument, as a note is
    /// entered. Says nothing if it cannot: playing says why.
    pub fn sound_event(&mut self, score: &Score, event: EventId) {
        let (Some(loc), Some(ev)) = (score.event_loc(event), score.event(event)) else {
            return;
        };
        let keys: Vec<u8> = ev
            .notes()
            .map(|n| n.pitch.midi().clamp(0, 127) as u8)
            .collect();
        self.sound_keys(score, loc.staff, &keys);
    }

    /// Sounds MIDI keys briefly on the instrument of the part a staff belongs to.
    pub fn sound_keys(&mut self, score: &Score, staff: StaffId, keys: &[u8]) {
        let Some((i, part)) = score
            .parts()
            .enumerate()
            .find(|(_, p)| p.staves.contains(&staff))
        else {
            return;
        };
        if keys.is_empty() {
            return;
        }
        let channel = CHANNELS[i % CHANNELS.len()];
        let program = instrument::for_part(part).map_or(0, |i| i.program);
        let msgs = std::iter::once(Msg::Program { channel, program })
            .chain(keys.iter().map(|&key| Msg::NoteOn {
                channel,
                key,
                velocity: VELOCITY,
            }))
            .collect();
        if let Ok(p) = self.player() {
            p.sound(msgs, 0.6);
        }
    }

    pub fn stop(&mut self) {
        if let Some(p) = &self.player {
            p.stop();
        }
        self.playing = false;
        self.head = None;
    }

    /// The event where the music is, across every part heard, while it plays:
    /// it moves with whichever part has the quickest notes.
    pub fn head(&self) -> Option<EventId> {
        self.head
    }

    /// Where playback has got to, once a frame.
    pub fn tick(&mut self) -> Tick {
        if !self.playing {
            return Tick::Nothing;
        }
        let Some(now) = self.player.as_ref().and_then(Player::position) else {
            self.playing = false;
            self.head = None;
            return Tick::Ended;
        };
        self.head = self
            .onsets
            .partition_point(|(t, _)| *t <= now)
            .checked_sub(1)
            .map(|n| self.onsets[n].1);
        let i = self
            .follow
            .partition_point(|(t, _)| *t <= now)
            .checked_sub(1);
        if let Some(n) = i
            && i != self.at
        {
            self.at = i;
            return Tick::Moved(self.follow[n].1);
        }
        Tick::Nothing
    }
}

/// Reads a SoundFont on another thread.
fn load(path: PathBuf) -> Receiver<Result<Sounds, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(Sounds::load(&path));
    });
    rx
}

fn no_soundfont() -> String {
    let dir = soundfont_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| "the app's data folder".into());
    format!(
        "no SoundFont to play with: choose or download one in the Play menu (SoundFont), put a .sf2 or .sf3 file in {dir}, or set PLAYFORD_SOUNDFONT to one"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Waits for a chosen SoundFont to load.
    fn wait(sound: &mut Sound) -> Result<String, String> {
        let start = std::time::Instant::now();
        loop {
            if let Some(r) = sound.chosen() {
                return r;
            }
            assert!(start.elapsed().as_secs() < 30, "it loads");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_chosen_soundfont_is_played_with_and_a_bad_one_leaves_it() {
        let sine =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../playford-audio/tests/data/sine.sf3");
        let mut sound = Sound::new();
        assert_eq!(sound.soundfont(), None);
        sound.choose(sine.clone());
        assert!(sound.choosing());
        assert_eq!(wait(&mut sound), Ok("sine.sf3".into()));
        assert!(!sound.choosing());
        assert_eq!(sound.soundfont(), Some(sine.as_path()));
        assert!(matches!(sound.sounds, Some(Ok(_))));

        let bad = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        sound.choose(bad);
        let e = wait(&mut sound).unwrap_err();
        assert!(
            e.starts_with("could not read the SoundFont Cargo.toml: "),
            "{e}"
        );
        assert_eq!(
            sound.soundfont(),
            Some(sine.as_path()),
            "the one in use stays"
        );
        assert!(matches!(sound.sounds, Some(Ok(_))));
    }

    #[test]
    fn sf2_and_sf3_files_are_soundfonts() {
        assert!(is_soundfont(Path::new("a/MuseScore_General.sf3")));
        assert!(is_soundfont(Path::new("GeneralUser.SF2")));
        assert!(!is_soundfont(Path::new("score.ptf")));
    }
}
