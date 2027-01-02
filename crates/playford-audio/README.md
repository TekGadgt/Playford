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
  No SoundFont is bundled: load one with `Sounds::load`, which reads SoundFont 2
  (`.sf2`) and SoundFont 3 (`.sf3`, samples compressed with Ogg Vorbis, as
  MuseScore General ships). A SoundFont 3 is unpacked as it loads, decoding its
  samples on every core with [lewton](https://crates.io/crates/lewton): MuseScore
  General's 40 MB file loads in about 0.4 s in a release build and takes about
  200 MB of memory, as its SoundFont 2 would. The synth follows only the
  standard modulators, not a SoundFont's own, so a set that relies on its own
  (MuseScore General's pianos, whose filter they open) sounds duller and quieter
  than in FluidSynth; GeneralUser GS relies on them far less.
- With the default `midi` feature, `Player::midi` sends them to a MIDI output
  port instead ([midir](https://crates.io/crates/midir)); `midi_outputs` lists
  the ports.

Without the `synth` and `midi` features the crate needs no system libraries.
With either, Linux builds need ALSA's development files (`libasound2-dev` on Debian and Ubuntu).

The library API is unstable before 1.0: expect breaking changes between minor versions.

Part of [Playford](https://github.com/TekGadgt/playford). Licensed under MIT OR Apache-2.0.
