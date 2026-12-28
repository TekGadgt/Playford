//! Playback for Playford.
//!
//! [`Schedule`] turns a stretch of a score into timed MIDI messages, from the same
//! notes and timing as MIDI export ([`playford_core::Score::sounding`] and
//! [`playford_core::Score::timeline`]), with parts muted or soloed by a [`Mix`]. A
//! [`Sequencer`] hands the messages out as time passes. With the default `synth`
//! feature, a [`Player`] plays them through a SoundFont synth on the system's audio
//! output, or with the `midi` feature sends them to a MIDI port.

#[cfg(any(feature = "synth", feature = "midi"))]
mod player;
pub mod schedule;

#[cfg(any(feature = "synth", feature = "midi"))]
pub use player::Player;
#[cfg(feature = "synth")]
pub use player::Sounds;
#[cfg(feature = "midi")]
pub use player::midi_outputs;
pub use schedule::{CHANNELS, Mix, Msg, Schedule, Sequencer, Span, Timed, VELOCITY};
