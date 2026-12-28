//! Playback sent to a MIDI port, received by a virtual port this test opens.
//! CoreMIDI makes one without any device; elsewhere (ALSA's sequencer, say) one
//! may not be there, so the test runs only when asked.
#![cfg(all(feature = "midi", unix))]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use midir::os::unix::VirtualInput;
use playford_audio::{Mix, Player, Schedule, Span, midi_outputs};
use playford_core::Fraction;

/// What the virtual port received, and when.
type Received = Arc<Mutex<Vec<(Instant, Vec<u8>)>>>;

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "needs a MIDI system with virtual ports"
)]
fn playback_reaches_a_midi_port_in_order_and_on_time() {
    let name = format!("Playford test {}", std::process::id());
    let got: Received = Arc::default();
    let sink = got.clone();
    let _port = midir::MidiInput::new("Playford test")
        .unwrap()
        .create_virtual(
            &name,
            move |_, bytes, _| sink.lock().unwrap().push((Instant::now(), bytes.to_vec())),
            (),
        )
        .unwrap();
    // The new port shows up among the outputs.
    let t = Instant::now();
    while !midi_outputs().contains(&name) {
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", midi_outputs());
        std::thread::sleep(Duration::from_millis(10));
    }

    let doc = playford_io::ptf::load(
        "ptf 1\npart pno \"Piano\" clefs treble\nglobal 1: | time 2/4 tempo 4=240 |\n\
         pno 1: | C5:4 D5:4 |\n",
    )
    .unwrap();
    let span = Span {
        from: Fraction::ZERO,
        to: None,
        follow: None,
    };
    let player = Player::midi(&name).unwrap();
    let start = Instant::now();
    player.play(Schedule::new(doc.score(), &span, &Mix::default()));
    while player.position().is_some() {
        assert!(start.elapsed() < Duration::from_secs(3), "it ends");
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(50));
    let got = got.lock().unwrap();
    let bytes: Vec<&[u8]> = got.iter().map(|(_, b)| b.as_slice()).collect();
    assert_eq!(
        bytes,
        [
            &[0xC0, 0][..],
            &[0x90, 72, 80],
            &[0x80, 72, 0],
            &[0x90, 74, 80],
            &[0x80, 74, 0],
        ]
    );
    // A quarter at 240 is a quarter of a second: D comes that long after C.
    let gap = (got[3].0 - got[1].0).as_secs_f64();
    assert!((0.2..0.3).contains(&gap), "{gap}");
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "needs a MIDI system with virtual ports"
)]
fn a_sounded_note_is_let_go_after_its_time() {
    let name = format!("Playford test sound {}", std::process::id());
    let got: Received = Arc::default();
    let sink = got.clone();
    let _port = midir::MidiInput::new("Playford test")
        .unwrap()
        .create_virtual(
            &name,
            move |_, bytes, _| sink.lock().unwrap().push((Instant::now(), bytes.to_vec())),
            (),
        )
        .unwrap();
    let t = Instant::now();
    while !midi_outputs().contains(&name) {
        assert!(t.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(10));
    }
    let player = Player::midi(&name).unwrap();
    let sent = Instant::now();
    player.sound(
        vec![playford_audio::Msg::NoteOn {
            channel: 2,
            key: 64,
            velocity: 80,
        }],
        0.2,
    );
    std::thread::sleep(Duration::from_millis(400));
    let got = got.lock().unwrap();
    let bytes: Vec<&[u8]> = got.iter().map(|(_, b)| b.as_slice()).collect();
    assert_eq!(bytes, [&[0x92, 64, 80][..], &[0x82, 64, 0]]);
    let held = (got[1].0 - sent).as_secs_f64();
    assert!((0.18..0.3).contains(&held), "{held}");
}
