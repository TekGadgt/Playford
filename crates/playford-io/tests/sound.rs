//! What a score sounds like in time (`Score::sounding`, `Score::timeline`), which
//! MIDI export and the app's playback share.

use playford_core::Fraction;

fn load(text: &str) -> playford_core::Document {
    playford_io::ptf::load(text).unwrap()
}

#[test]
fn tied_notes_sound_once_and_bars_keep_their_own_tempo() {
    let doc = load(
        "ptf 1\npart fl \"Flute\" clefs treble\n\
         global 1-3: | time 2/4 tempo 4=120 | tempo 4=60 | |\n\
         fl 1-3: | C5:4 <E5 G5~>:4 | G5:4 r:4 | A5:2 |\n",
    );
    let score = doc.score();
    let notes: Vec<_> = score
        .sounding()
        .iter()
        .map(|n| (n.key, n.start, n.end))
        .collect();
    let q = |n| Fraction::new(n, 4);
    assert_eq!(
        notes,
        [
            (72, q(0), q(1)),
            (76, q(1), q(2)),
            // Tied across the bar line: one note, to the end of the G in bar 2.
            (79, q(1), q(3)),
            (81, q(4), q(6)),
        ]
    );

    let t = score.timeline();
    // Bar 1 at quarter = 120: half a second a quarter; bars 2 and 3 at 60: a second.
    assert_eq!(t.seconds(q(0)), 0.0);
    assert_eq!(t.seconds(q(1)), 0.5);
    assert_eq!(t.seconds(q(2)), 1.0);
    assert_eq!(t.seconds(q(3)), 2.0);
    assert_eq!(t.seconds(q(5)), 4.0);
    assert_eq!(t.at_seconds(0.75), Some((0, 0.375)));
    assert_eq!(t.at_seconds(2.0), Some((1, 0.25)));
    assert_eq!(t.at_seconds(5.0), Some((2, 0.5)), "the last bar runs on");
    assert_eq!(t.at_seconds(-1.0), None);
}
