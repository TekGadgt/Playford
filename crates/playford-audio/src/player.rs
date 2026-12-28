//! Sound: a SoundFont synth (`rustysynth`) playing through the system's audio
//! output (`cpal`), or messages sent to a MIDI port (`midir`).
//!
//! The synth lives on the audio thread, inside the output callback. The app talks to
//! it through a channel of commands, which the callback reads without waiting, and
//! reads back where playback is through atomics, so neither side ever blocks the
//! other. Messages are handed to the synth in blocks of [`BLOCK`] frames (about
//! 1.5 ms at 44.1 kHz), the synth's own block size, so notes land within a block of
//! their time.
//!
//! Sent to a MIDI port instead, the sequencer runs on a thread of its own that
//! wakes every millisecond, with the same commands and the same position.

#[cfg(feature = "synth")]
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

#[cfg(feature = "synth")]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(feature = "synth")]
use cpal::{FromSample, SampleFormat, SizedSample};
#[cfg(feature = "synth")]
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::schedule::{Msg, Schedule, Sequencer};

/// Frames handed to the synth at a time.
#[cfg(feature = "synth")]
const BLOCK: usize = 64;

/// A loaded SoundFont, ready to give to [`Player::new`]. Loading reads the whole
/// file (tens of megabytes for a full General MIDI set), so do it off the UI
/// thread; this can be sent between threads.
#[cfg(feature = "synth")]
#[derive(Clone)]
pub struct Sounds(Arc<SoundFont>);

#[cfg(feature = "synth")]
impl Sounds {
    /// Reads a SoundFont file: SoundFont 2 (`.sf2`), or SoundFont 3 (`.sf3`, its
    /// samples compressed), which is unpacked as it loads (see [`crate::sf3`]).
    pub fn load(path: &Path) -> Result<Sounds, String> {
        use std::io::Read;
        let failed = |e: String| format!("{}: {e}", path.display());
        let open = || std::fs::File::open(path).map_err(|e| failed(e.to_string()));
        // The version is in the first chunks; a SoundFont 2 is read from the file
        // as it is, without holding all of it twice.
        let mut head = Vec::new();
        open()?
            .take(64 * 1024)
            .read_to_end(&mut head)
            .map_err(|e| failed(e.to_string()))?;
        let font = if crate::sf3::is_sf3(&head) {
            let bytes = std::fs::read(path).map_err(|e| failed(e.to_string()))?;
            let mut sf2 = crate::sf3::unpack(&bytes).map_err(failed)?;
            drop(bytes);
            SoundFont::new(&mut sf2)
        } else {
            SoundFont::new(&mut std::io::BufReader::new(open()?))
        };
        Ok(Sounds(Arc::new(
            font.map_err(|e| failed(format!("{e:?}")))?,
        )))
    }
}

enum Cmd {
    Play(Box<Sequencer>),
    Stop,
    /// Sound these messages now, and turn the notes among them off after a time.
    Sound(Vec<Msg>, f64),
}

/// What the audio thread tells the app.
#[derive(Default)]
struct Shared {
    playing: AtomicBool,
    /// Seconds since playback started, as `f64` bits.
    at: AtomicU64,
}

/// Plays schedules through the default audio output or to a MIDI port. Dropping it
/// stops the sound.
pub struct Player {
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
    _out: Out,
}

/// What makes the sound, held so that dropping the player stops it: the stream
/// closes, or the thread's channel does and it ends.
#[allow(dead_code, reason = "held for what dropping it does")]
enum Out {
    #[cfg(feature = "synth")]
    Synth(cpal::Stream),
    #[cfg(feature = "midi")]
    Midi(std::thread::JoinHandle<()>),
}

impl Player {
    /// Opens the default output device. Fails when there is none, or it will not
    /// take any of the sample formats handled here.
    #[cfg(feature = "synth")]
    pub fn new(sounds: &Sounds) -> Result<Player, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no audio output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = supported.config();
        let synth = Synthesizer::new(
            &sounds.0,
            &SynthesizerSettings::new(config.sample_rate as i32),
        )
        .map_err(|e| format!("{e:?}"))?;
        let (tx, rx) = channel();
        let shared = Arc::new(Shared::default());
        let state = Audio {
            synth,
            rx,
            shared: shared.clone(),
            seq: None,
            frame: 0,
            clock: 0,
            offs: Vec::with_capacity(64),
            rate: f64::from(config.sample_rate),
            left: [0.0; BLOCK],
            right: [0.0; BLOCK],
        };
        let stream = match supported.sample_format() {
            SampleFormat::F32 => open::<f32>(&device, config, state),
            SampleFormat::I16 => open::<i16>(&device, config, state),
            SampleFormat::U16 => open::<u16>(&device, config, state),
            SampleFormat::I32 => open::<i32>(&device, config, state),
            other => Err(format!("the audio output wants {other} samples")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Player {
            tx,
            shared,
            _out: Out::Synth(stream),
        })
    }

    /// Sends to the MIDI output port with this name (see [`midi_outputs`]).
    #[cfg(feature = "midi")]
    pub fn midi(port: &str) -> Result<Player, String> {
        let out = midir::MidiOutput::new("Playford").map_err(|e| e.to_string())?;
        let found = out
            .ports()
            .into_iter()
            .find(|p| out.port_name(p).is_ok_and(|n| n == port))
            .ok_or_else(|| format!("no MIDI output called {port:?}"))?;
        let conn = out
            .connect(&found, "Playford playback")
            .map_err(|e| e.to_string())?;
        let (tx, rx) = channel();
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        let handle = std::thread::Builder::new()
            .name("playford midi out".into())
            .spawn(move || midi_thread(conn, rx, thread_shared))
            .map_err(|e| e.to_string())?;
        Ok(Player {
            tx,
            shared,
            _out: Out::Midi(handle),
        })
    }

    /// Plays a schedule from its start, in place of anything playing.
    pub fn play(&self, schedule: Schedule) {
        self.shared.at.store(0f64.to_bits(), Ordering::Relaxed);
        self.shared.playing.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Play(Box::new(Sequencer::new(schedule))));
    }

    pub fn stop(&self) {
        self.shared.playing.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Stop);
    }

    /// Sounds messages at once (a program change and the notes of a chord just
    /// written, say), turning the notes off after `secs`.
    pub fn sound(&self, msgs: Vec<Msg>, secs: f64) {
        let _ = self.tx.send(Cmd::Sound(msgs, secs));
    }

    /// Seconds since playback started, while it plays.
    pub fn position(&self) -> Option<f64> {
        self.shared
            .playing
            .load(Ordering::Relaxed)
            .then(|| f64::from_bits(self.shared.at.load(Ordering::Relaxed)))
    }
}

#[cfg(feature = "synth")]
fn open<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut state: Audio,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels.max(1));
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| state.fill(data, channels),
            |e| eprintln!("audio output: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// The audio thread's state, owned by the output callback.
#[cfg(feature = "synth")]
struct Audio {
    synth: Synthesizer,
    rx: Receiver<Cmd>,
    shared: Arc<Shared>,
    seq: Option<Box<Sequencer>>,
    /// Frames since playback started.
    frame: u64,
    /// Frames since the stream opened, for the notes of [`Cmd::Sound`].
    clock: u64,
    /// Note-offs due at a clock frame.
    offs: Vec<(u64, Msg)>,
    rate: f64,
    left: [f32; BLOCK],
    right: [f32; BLOCK],
}

#[cfg(feature = "synth")]
impl Audio {
    fn send(synth: &mut Synthesizer, msg: Msg) {
        let [status, d1, d2] = msg.bytes();
        synth.process_midi_message(
            i32::from(status & 0x0F),
            i32::from(status & 0xF0),
            i32::from(d1),
            i32::from(d2),
        );
    }

    fn commands(&mut self) {
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                Cmd::Play(seq) => {
                    self.synth.note_off_all(true);
                    self.seq = Some(seq);
                    self.frame = 0;
                }
                Cmd::Stop => {
                    if let Some(seq) = self.seq.take() {
                        let synth = &mut self.synth;
                        seq.silence(|m| Self::send(synth, m));
                    }
                }
                Cmd::Sound(msgs, secs) => {
                    let due = self.clock + (secs * self.rate) as u64;
                    for m in msgs {
                        Self::send(&mut self.synth, m);
                        if let Msg::NoteOn { channel, key, .. } = m {
                            self.offs.push((due, Msg::NoteOff { channel, key }));
                        }
                    }
                }
            }
        }
    }

    fn fill<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        self.commands();
        for chunk in data.chunks_mut(BLOCK * channels) {
            let n = chunk.len() / channels;
            let end = self.frame + n as u64;
            if let Some(seq) = &mut self.seq {
                let synth = &mut self.synth;
                seq.due(end as f64 / self.rate, |m| Self::send(synth, m));
                if seq.finished(self.frame as f64 / self.rate) {
                    self.seq = None;
                    self.shared.playing.store(false, Ordering::Relaxed);
                }
            }
            let clock_end = self.clock + n as u64;
            let synth = &mut self.synth;
            self.offs.retain(|&(due, m)| {
                let keep = due >= clock_end;
                if !keep {
                    Self::send(synth, m);
                }
                keep
            });
            self.synth.render(&mut self.left[..n], &mut self.right[..n]);
            for (i, frame) in chunk.chunks_mut(channels).enumerate() {
                for (c, sample) in frame.iter_mut().enumerate() {
                    let v = match c {
                        0 => self.left[i],
                        1 => self.right[i],
                        _ => 0.0,
                    };
                    *sample = T::from_sample(v);
                }
            }
            if self.seq.is_some() {
                self.frame = end;
            }
            self.clock = clock_end;
        }
        if self.seq.is_some() {
            self.shared
                .at
                .store((self.frame as f64 / self.rate).to_bits(), Ordering::Relaxed);
        }
    }
}

/// The names of the MIDI output ports there are now: devices, and other programs'
/// virtual inputs (a DAW, say).
#[cfg(feature = "midi")]
pub fn midi_outputs() -> Vec<String> {
    let Ok(out) = midir::MidiOutput::new("Playford") else {
        return Vec::new();
    };
    out.ports()
        .iter()
        .filter_map(|p| out.port_name(p).ok())
        .collect()
}

/// Runs a sequencer against the clock, sending to a MIDI port, until the player
/// is dropped; then silences every channel.
#[cfg(feature = "midi")]
fn midi_thread(mut conn: midir::MidiOutputConnection, rx: Receiver<Cmd>, shared: Arc<Shared>) {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    let mut send = |m: Msg| {
        let _ = conn.send(&m.bytes()[..m.len()]);
    };
    let mut seq: Option<Box<Sequencer>> = None;
    let mut started = Instant::now();
    let mut offs: Vec<(Instant, Msg)> = Vec::new();
    loop {
        let cmd = match rx.recv_timeout(Duration::from_millis(1)) {
            Ok(cmd) => Some(cmd),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        for cmd in cmd
            .into_iter()
            .chain(std::iter::from_fn(|| rx.try_recv().ok()))
        {
            match cmd {
                Cmd::Play(s) => {
                    if let Some(old) = seq.take() {
                        old.silence(&mut send);
                    }
                    seq = Some(s);
                    started = Instant::now();
                }
                Cmd::Stop => {
                    if let Some(old) = seq.take() {
                        old.silence(&mut send);
                    }
                }
                Cmd::Sound(msgs, secs) => {
                    let due = Instant::now() + Duration::from_secs_f64(secs.max(0.0));
                    for m in msgs {
                        send(m);
                        if let Msg::NoteOn { channel, key, .. } = m {
                            offs.push((due, Msg::NoteOff { channel, key }));
                        }
                    }
                }
            }
        }
        if let Some(s) = &mut seq {
            let now = started.elapsed().as_secs_f64();
            s.due(now, &mut send);
            shared.at.store(now.to_bits(), Ordering::Relaxed);
            if s.finished(now) {
                seq = None;
                shared.playing.store(false, Ordering::Relaxed);
            }
        }
        let now = Instant::now();
        offs.retain(|&(due, m)| {
            let keep = due > now;
            if !keep {
                send(m);
            }
            keep
        });
    }
    for channel in 0..16 {
        send(Msg::AllNotesOff { channel });
    }
}
