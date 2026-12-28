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

Without the `synth` feature the crate needs no system libraries. With it, Linux
builds need ALSA's development files (`libasound2-dev` on Debian and Ubuntu).

Licensed under MIT OR Apache-2.0.
