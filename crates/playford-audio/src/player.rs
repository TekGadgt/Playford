//! Sound: a SoundFont synth (`rustysynth`) playing through the system's audio
//! output (`cpal`).
//!
//! The synth lives on the audio thread, inside the output callback. The app talks to
//! it through a channel of commands, which the callback reads without waiting, and
//! reads back where playback is through atomics, so neither side ever blocks the
//! other. Messages are handed to the synth in blocks of [`BLOCK`] frames (about
//! 1.5 ms at 44.1 kHz), the synth's own block size, so notes land within a block of
//! their time.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

use crate::schedule::{Msg, Schedule, Sequencer};

/// Frames handed to the synth at a time.
const BLOCK: usize = 64;

/// A loaded SoundFont, ready to give to [`Player::new`]. Loading reads the whole
/// file (tens of megabytes for a full General MIDI set), so do it off the UI
/// thread; this can be sent between threads.
#[derive(Clone)]
pub struct Sounds(Arc<SoundFont>);

impl Sounds {
    /// Reads a SoundFont 2 file (`.sf2`).
    pub fn load(path: &Path) -> Result<Sounds, String> {
        let mut file = std::io::BufReader::new(
            std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?,
        );
        let font = SoundFont::new(&mut file).map_err(|e| format!("{}: {e:?}", path.display()))?;
        Ok(Sounds(Arc::new(font)))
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

/// Plays schedules through the default audio output. Dropping it stops the sound.
pub struct Player {
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
    _stream: cpal::Stream,
}

impl Player {
    /// Opens the default output device. Fails when there is none, or it will not
    /// take any of the sample formats handled here.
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
            _stream: stream,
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
