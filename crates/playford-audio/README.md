# playford-audio

Playback for [Playford](https://playford.app), a scorewriter.

- `Schedule` turns a stretch of a score into timed MIDI messages: the same notes
  and timing as Playford's MIDI export, at concert pitch, with tied notes joined,
  each part on its own channel with its General MIDI program, and parts muted or
  soloed by a `Mix`.
- `Sequencer` hands the messages out as time passes.
- With the default `synth` feature, `Player` plays them through a SoundFont 2
  synth ([rustysynth](https://crates.io/crates/rustysynth)) on the system's audio
  output ([cpal](https://crates.io/crates/cpal)), and reports where playback is.
  No SoundFont is bundled: load one with `Sounds::load`.
- With the default `midi` feature, `Player::midi` sends them to a MIDI output
  port instead ([midir](https://crates.io/crates/midir)); `midi_outputs` lists
  the ports.

Without the `synth` and `midi` features the crate needs no system libraries.
With either, Linux builds need ALSA's development files (`libasound2-dev` on Debian and Ubuntu).

Licensed under MIT OR Apache-2.0.
