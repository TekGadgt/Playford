//! Playback in the window: finding and loading a SoundFont, playing a span of the
//! score, and telling the window where playback is so the caret can follow.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use playford_audio::{CHANNELS, Mix, Msg, Player, Schedule, Sounds, Span, VELOCITY};
use playford_core::{EventId, Score, StaffId, instrument};

/// Where to put a SoundFont for the app to find, for messages.
pub fn soundfont_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("playford"))
}

/// The SoundFont to play with: `PLAYFORD_SOUNDFONT`, else the first `.sf2` in the
/// app's data folder (`~/Library/Application Support/playford` on macOS), else one
/// shipped beside the program (in a macOS bundle, its Resources).
pub fn find_soundfont() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PLAYFORD_SOUNDFONT") {
        return Some(PathBuf::from(p));
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()));
    let dirs = [
        soundfont_dir(),
        exe_dir.clone(),
        exe_dir.map(|d| d.join("../Resources")),
    ];
    dirs.into_iter().flatten().find_map(|dir| {
        let mut fonts: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sf2")))
            .collect();
        fonts.sort();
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
    /// Opened on first play, and kept.
    player: Option<Player>,
    follow: Vec<(f64, EventId)>,
    /// The followed event playback is in, as an index into `follow`.
    at: Option<usize>,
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
            player: None,
            follow: Vec::new(),
            at: None,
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
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let _ = tx.send(Sounds::load(&path));
                });
                s.loading = Some(rx);
            }
            None => s.sounds = Some(Err(no_soundfont())),
        }
        s
    }

    /// Plays with this SoundFont, for the test that plays through the real output.
    #[cfg(test)]
    pub fn with(path: &std::path::Path) -> Sound {
        let mut s = Sound::new();
        s.sounds = Some(Sounds::load(path));
        s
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
        self.player()?.play(schedule);
        self.follow = follow;
        self.at = None;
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
    }

    /// Where playback has got to, once a frame.
    pub fn tick(&mut self) -> Tick {
        if !self.playing {
            return Tick::Nothing;
        }
        let Some(now) = self.player.as_ref().and_then(Player::position) else {
            self.playing = false;
            return Tick::Ended;
        };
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

fn no_soundfont() -> String {
    let dir = soundfont_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| "the app's data folder".into());
    format!("no SoundFont to play with: put a .sf2 file in {dir}, or set PLAYFORD_SOUNDFONT to one")
}
