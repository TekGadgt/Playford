//! Plays through the real audio output. Needs a SoundFont and a sound device, so it
//! runs only when asked:
//! `PLAYFORD_SOUNDFONT=path/to/font.sf2 cargo test -p playford-audio --test player -- --ignored`
#![cfg(feature = "synth")]

use std::time::{Duration, Instant};

use playford_audio::{Mix, Player, Schedule, Sounds, Span};
use playford_core::Fraction;

#[test]
#[ignore = "needs PLAYFORD_SOUNDFONT and an audio device"]
fn a_score_plays_and_its_position_moves_on() {
    let path = std::env::var_os("PLAYFORD_SOUNDFONT").expect("PLAYFORD_SOUNDFONT");
    let started = Instant::now();
    let sounds = Sounds::load(path.as_ref()).unwrap();
    eprintln!("loaded the SoundFont in {:?}", started.elapsed());
    let doc = playford_io::ptf::load(
        "ptf 1\npart pno \"Piano\" clefs treble\nglobal 1: | time 4/4 tempo 4=240 |\n\
         pno 1: | C5:4 E5:4 G5:4 C6:4 |\n",
    )
    .unwrap();
    let span = Span {
        from: Fraction::ZERO,
        to: None,
        follow: None,
    };
    let player = Player::new(&sounds).unwrap();
    player.play(Schedule::new(doc.score(), &span, &Mix::default()));
    let start = Instant::now();
    let mut last = 0.0;
    while let Some(at) = player.position() {
        assert!(at >= last, "time only moves on");
        last = at;
        assert!(start.elapsed() < Duration::from_secs(5), "it ends");
        std::thread::sleep(Duration::from_millis(20));
    }
    // A bar of 4/4 at quarter = 240 is one second.
    assert!(last > 0.8, "played to {last}");
    let took = start.elapsed().as_secs_f64();
    assert!((0.9..1.6).contains(&took), "took {took} s");
}
