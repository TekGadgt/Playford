//! Note entry, driven by `type` as the shell and the app's command line drive it.

use playford_io::ptf::{self, WriteOptions};
use playford_session::Session;

fn session(text: &str) -> Session {
    Session::new(ptf::load(text).unwrap())
}

const FLUTE: &str =
    "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1-2: | time 4/4 key G major | |\n";

fn music(s: &Session) -> String {
    ptf::write(s.doc().score(), &WriteOptions::default())
        .lines()
        .filter(|l| {
            !l.starts_with("ptf")
                && !l.starts_with("part")
                && !l.starts_with("global")
                && !l.is_empty()
        })
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn typed(s: &mut Session, keys: &str) -> String {
    s.command(&format!("type {keys}"))
        .unwrap()
        .unwrap_or_else(|e| panic!("{keys}: {}", e.0))
}

#[test]
fn letters_go_to_the_nearest_octave_in_the_key_and_cross_bar_lines() {
    let mut s = session(FLUTE);
    let said = typed(&mut s, "5 g a b c d e f g 6 a");
    assert!(said.starts_with("quarter\nG 4, quarter, bar 1"), "{said}");
    assert!(said.contains("F sharp 5"), "the key's F sharp: {said}");
    assert_eq!(
        music(&s),
        "flute 1-3: | G4:4 A4:4 B4:4 C5:4 | D5:4 E5:4 F#5:4 G5:4 | A5:2 r:2 |"
    );
}

#[test]
fn each_note_is_one_undo_step() {
    let mut s = session(FLUTE);
    typed(&mut s, "5 c d");
    assert!(
        s.command("undo")
            .unwrap()
            .unwrap()
            .starts_with("undo: Write D")
    );
    assert_eq!(music(&s), "flute 1-2: | C5:4 r:4 r:2 | R |");
}

#[test]
fn accidentals_octaves_dots_and_rests_change_what_is_written() {
    let mut s = session(FLUTE);
    let said = typed(&mut s, "5 . c - 4 c ' r 6 f 0 ,");
    assert!(said.contains("C flat 5"), "{said}");
    // The dot stays on until turned off; the natural and the octave change every
    // piece of a note tied over the bar line.
    assert_eq!(
        music(&s),
        "flute 1-2: | Cb5:4. C6:8. r!:8. F5:4~ | F5:2 r:2 |",
        "{said}"
    );
}

#[test]
fn chords_by_letter_and_by_interval() {
    let mut s = session(FLUTE);
    typed(&mut s, "6 q c e g q d ^3");
    assert_eq!(music(&s), "flute 1-2: | <C5 E5 G5>:2 <D5 F#5>:2 | R |");
}

#[test]
fn ties_write_the_notes_again_tied() {
    let mut s = session(FLUTE);
    let said = typed(&mut s, "7 c 6 t");
    assert!(said.contains("tied"), "{said}");
    assert_eq!(music(&s), "flute 1-2: | C5:1~ | C5:2 r:2 |");
}

#[test]
fn tuplets_take_the_current_value() {
    let mut s = session(FLUTE);
    typed(&mut s, "4 *3 c d e 5 f");
    assert_eq!(
        music(&s),
        "flute 1-2: | [3:2/8 C5:8 D5:8 E5:8] F5:4 r:2 | R |".replace("F5", "F#5")
    );
}

#[test]
fn insert_mode_pushes_music_along_and_back_removes() {
    let mut s = session(FLUTE);
    typed(&mut s, "5 c d e");
    s.command("first").unwrap().unwrap();
    s.entry_at_focus();
    typed(&mut s, "i b");
    assert_eq!(music(&s), "flute 1-2: | B4:4 C5:4 D5:4 E5:4 | R |");
    typed(&mut s, "<");
    assert_eq!(music(&s), "flute 1-2: | C5:4 D5:4 E5:4 r:4 | R |");
}

#[test]
fn voices_start_where_the_caret_is() {
    let mut s = session(FLUTE);
    typed(&mut s, "6 g g");
    s.command("first").unwrap().unwrap();
    s.entry_at_focus();
    let said = typed(&mut s, "v 7 d");
    assert!(said.starts_with("voice 2"), "{said}");
    let m = music(&s);
    assert!(m.ends_with("flute/v2 1-2: | D5:1 | |"), "{m}");
}

#[test]
fn writing_past_the_end_adds_bars() {
    let mut s = session(FLUTE);
    typed(&mut s, "7 c d e");
    assert_eq!(s.doc().score().measure_count(), 3);
    assert!(
        s.entry_place().starts_with("bar 4, beat 1 (the end)"),
        "{}",
        s.entry_place()
    );
}

#[test]
fn midi_keys_are_spelled_by_the_key_and_the_chord_and_held_keys_make_chords() {
    // C minor, with an E major chord over bar 2.
    let mut s = session(
        "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1-2: | time 2/4 key C minor | |\n\
         harmony 1-2: | Cm:2 | E:2 |\n",
    );
    typed(&mut s, "5");
    // B natural (the raised seventh) and A flat (the key's) in bar 1.
    assert!(s.enter_midi(71, false).unwrap().starts_with("B 4"));
    assert!(s.enter_midi(68, false).unwrap().starts_with("A flat 4"));
    // Over E major, the same key is G sharp; E and B held together make a chord.
    assert!(s.enter_midi(68, false).unwrap().starts_with("G sharp 4"));
    assert_eq!(s.enter_midi(76, true).unwrap(), "added E 5");
    assert_eq!(
        music(&s),
        "harmony 1-2: | Cm:2 | E:2 |\nflute 1-2: | B4:4 Ab4:4 | <G#4 E5>:4 r:4 |"
    );
    // Each key is one undo step.
    s.command("undo").unwrap().unwrap();
    assert!(music(&s).contains("| G#4:4 r:4 |"), "{}", music(&s));
}

#[test]
fn midi_keys_in_a_transposing_part_are_written_for_the_player() {
    let mut s = session(
        "ptf 1\npart cl \"Clarinet\" instrument \"clarinet-bb\" clefs treble transpose 1/2\nglobal 1: | time 4/4 key F major |\n",
    );
    typed(&mut s, "7");
    // Concert B flat in F major, written C for the B-flat clarinet.
    let said = s.enter_midi(70, false).unwrap();
    assert!(said.starts_with("C 5"), "{said}");
}

#[test]
fn transposing_parts_are_entered_as_written() {
    let mut s = session(
        "ptf 1\npart cl \"Clarinet\" instrument \"clarinet-bb\" clefs treble transpose 1/2\nglobal 1: | time 4/4 key C major |\n",
    );
    let said = typed(&mut s, "7 d");
    assert!(
        said.starts_with("whole\nD 5"),
        "said in written pitch: {said}"
    );
    let e = s.focus_event().unwrap();
    let concert = s
        .doc()
        .score()
        .event(e)
        .unwrap()
        .notes()
        .next()
        .unwrap()
        .pitch;
    assert_eq!(
        concert.step,
        playford_core::Step::C,
        "C concert for a written D"
    );
}

#[test]
fn mistakes_say_why() {
    let mut s = session(FLUTE);
    assert!(s.command("type =").unwrap().is_err());
    assert!(s.command("type x").unwrap().is_err());
    assert!(s.command("type *8").unwrap().is_err());
}

mod random {
    use super::*;
    use playford_core::validate;
    use playford_session::entry::{Key, letter, value_key};
    use proptest::prelude::*;

    fn key() -> impl Strategy<Value = Key> {
        prop_oneof![
            6 => (0u8..7).prop_map(|i| Key::Letter(letter("cdefgab".as_bytes()[i as usize] as char).unwrap())),
            1 => Just(Key::Rest),
            2 => (1u8..=8).prop_map(|n| Key::Value(value_key(n).unwrap())),
            1 => Just(Key::Dot),
            1 => prop_oneof![Just(Key::Sharp), Just(Key::Flat), Just(Key::Natural)],
            1 => prop_oneof![Just(Key::OctaveUp), Just(Key::OctaveDown)],
            1 => Just(Key::Tie),
            1 => (2u8..=9).prop_map(Key::Tuplet),
            1 => (2u8..=8).prop_map(Key::Interval),
            1 => Just(Key::Chord),
            1 => Just(Key::Insert),
            1 => Just(Key::Voice),
            1 => Just(Key::Back),
            1 => Just(Key::Skip),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(300))]

        /// Any keys leave a valid score, each change is one undo step, and undoing
        /// them all gets the empty score back.
        #[test]
        fn any_keys_leave_a_valid_score_a_step_each(
            keys in proptest::collection::vec(key(), 1..60)
        ) {
            let text = "ptf 1\npart pno \"Piano\" clefs treble bass\nglobal 1-2: | time 3/4 key Eb major | |\n";
            let mut s = session(text);
            let empty = music(&s);
            let mut steps = 0;
            for k in keys {
                let before = s.doc().undo_labels().count();
                let version = s.doc().version();
                let _ = s.enter(k);
                let after = s.doc().undo_labels().count();
                prop_assert!(after <= before + 1, "{k:?} made {} steps", after - before);
                if s.doc().version() != version {
                    steps += 1;
                }
                let problems = validate(s.doc().score());
                prop_assert!(problems.is_empty(), "{k:?}: {:?}", problems);
            }
            for _ in 0..steps {
                s.undo().unwrap();
            }
            prop_assert_eq!(music(&s), empty);
        }
    }
}
