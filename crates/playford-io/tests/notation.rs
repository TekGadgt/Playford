//! The shared notation rules (`playford_core::notation`) on scores written as PTF.

use playford_core::notation::{self, Beam};
use playford_core::{EventId, MeasureKind, Score, StaffId};
use playford_io::ptf;

fn score(body: &str) -> playford_core::Document {
    ptf::load(body).unwrap_or_else(|e| panic!("{e:?}"))
}

fn staff(score: &Score, index: usize) -> StaffId {
    score.staves().nth(index).unwrap().id
}

/// The events of one staff, voice and bar (bars counted from 0).
fn events(score: &Score, index: usize, bar: usize, voice: u8) -> Vec<EventId> {
    let m = score.measure_id_at(bar).unwrap();
    score
        .voice(staff(score, index), m, voice)
        .unwrap()
        .iter()
        .copied()
        .collect()
}

/// Each note of one voice in a bar, in order, with the accidental it shows.
fn shown(doc: &playford_core::Document, bar: usize, voice: u8) -> Vec<(String, Option<i8>)> {
    let score = doc.score();
    let part = score.parts().next().unwrap();
    let acc = notation::accidentals(score, staff(score, 0), bar, part.transposition);
    events(score, 0, bar, voice)
        .into_iter()
        .flat_map(|e| {
            let ev = score.event(e).unwrap();
            ev.notes()
                .map(|n| (n.pitch.to_string(), acc.get(&n.id).copied()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn s(p: &str, a: Option<i8>) -> (String, Option<i8>) {
    (p.to_string(), a)
}

#[test]
fn an_accidental_holds_to_the_end_of_the_bar_at_its_octave() {
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 1-2: | time 4/4 key C major | |\n\
         p 1-2: | F#4:4 F#4:4 F4:4 <C4 F4>:4 | F#4:4 F#5:4 F#4:4 r:4 |\n",
    );
    assert_eq!(
        shown(&doc, 0, 1),
        [
            s("F#4", Some(1)),
            s("F#4", None),
            s("F4", Some(0)),
            s("C4", None),
            s("F4", None)
        ]
    );
    // A new bar starts again from the key; another octave is another place.
    assert_eq!(
        shown(&doc, 1, 1),
        [s("F#4", Some(1)), s("F#5", Some(1)), s("F#4", None)]
    );
}

#[test]
fn accidentals_count_across_voices_in_time_order() {
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 1: | time 4/4 key C major |\n\
         p.1 1: | F#5:2 r:2 |\n\
         p.1/v2 1: | r:4 F#5:4 F5:2 |\n",
    );
    assert_eq!(shown(&doc, 0, 1), [s("F#5", Some(1))]);
    assert_eq!(shown(&doc, 0, 2), [s("F#5", None), s("F5", Some(0))]);
}

#[test]
fn the_key_signature_is_the_starting_point() {
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 1: | time 4/4 key D major |\n\
         p 1: | F#4:4 F4:4 F#4:4 C#5:4 |\n",
    );
    assert_eq!(
        shown(&doc, 0, 1),
        [
            s("F#4", None),
            s("F4", Some(0)),
            s("F#4", Some(1)),
            s("C#5", None)
        ]
    );
}

#[test]
fn a_note_continuing_a_tie_shows_no_accidental() {
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 1-2: | time 4/4 key C major | |\n\
         p 1-2: | F#4:1~ | F#4:2 F#4:2 |\n",
    );
    // The tied note shows nothing, so the next one in the bar needs its sharp.
    assert_eq!(shown(&doc, 1, 1), [s("F#4", None), s("F#4", Some(1))]);
}

#[test]
fn transposing_parts_use_written_pitch() {
    // A B-flat clarinet in concert C major is written in D major: concert E-flat is
    // written F natural, which needs a natural sign against the key's F sharp.
    let doc = score(
        "ptf 1\npart cl \"Clarinet\" clefs treble transpose 1/2\n\
         global 1: | time 4/4 key C major |\n\
         cl 1: | Eb4:4 E4:4 r:2 |\n",
    );
    assert_eq!(shown(&doc, 0, 1), [s("Eb4", Some(0)), s("E4", Some(1))]);
}

fn beams_of(doc: &playford_core::Document, bar: usize) -> Vec<Vec<(u8, Beam)>> {
    let score = doc.score();
    let m = score.measure_id_at(bar).unwrap();
    let kind = score.measure(m).unwrap().kind;
    notation::beams(
        score,
        &events(score, 0, bar, 1),
        score.time_signature_at(bar),
        kind,
    )
}

#[test]
fn beams_group_by_beat_and_break_at_rests() {
    use Beam::*;
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 1: | time 4/4 key C major |\n\
         p 1: | C5:8 D5:8 E5:8 r:8 G5:16 A5:16 B5:8 C6:4 |\n",
    );
    assert_eq!(
        beams_of(&doc, 0),
        vec![
            vec![(1, Begin)],
            vec![(1, End)],
            vec![],
            vec![],
            vec![(1, Begin), (2, Begin)],
            vec![(1, Continue), (2, End)],
            vec![(1, End)],
            vec![],
        ]
    );
}

#[test]
fn a_dotted_eighth_and_sixteenth_take_a_hook() {
    use Beam::*;
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 1: | time 2/4 key C major |\n\
         p 1: | C5:8. D5:16 E5:16 F5:8. |\n",
    );
    assert_eq!(
        beams_of(&doc, 0),
        vec![
            vec![(1, Begin)],
            vec![(1, End), (2, BackwardHook)],
            vec![(1, Begin), (2, ForwardHook)],
            vec![(1, End)],
        ]
    );
}

#[test]
fn compound_meters_beam_in_dotted_beats() {
    use Beam::*;
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 1: | time 6/8 key C major |\n\
         p 1: | C5:8 D5:8 E5:8 F5:8 G5:8 A5:8 |\n",
    );
    let b: Vec<Beam> = beams_of(&doc, 0).into_iter().map(|v| v[0].1).collect();
    assert_eq!(b, [Begin, Continue, End, Begin, Continue, End]);
}

#[test]
fn a_pickup_counts_its_beats_from_the_end_of_a_full_bar() {
    use Beam::*;
    // In 2/4 a pickup of three eighths starts halfway through beat 1, so its first
    // eighth stands alone and the other two share beat 2.
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble\n\
         global 0-1: | pickup 3/8 time 2/4 key C major | |\n\
         p 0-1: | G4:8 A4:8 B4:8 | C5:2 |\n",
    );
    let m = doc.score().measure_id_at(0).unwrap();
    assert!(matches!(
        doc.score().measure(m).unwrap().kind,
        MeasureKind::Pickup { .. }
    ));
    assert_eq!(
        beams_of(&doc, 0),
        vec![vec![], vec![(1, Begin)], vec![(1, End)]]
    );
}

#[test]
fn staff_positions_and_stems_for_a_real_chord() {
    let doc = score(
        "ptf 1\npart p \"Piano\" clefs treble bass\n\
         global 1: | time 4/4 key C major |\n\
         p.1 1: | <C4 E4 G4>:2 <F5 A5>:2 |\n\
         p.2 1: | C3:1 |\n",
    );
    let score = doc.score();
    let clef = score.staff(staff(score, 0)).unwrap().clef;
    let pos = |e: EventId| -> Vec<i32> {
        score
            .event(e)
            .unwrap()
            .notes()
            .map(|n| notation::staff_position(n.pitch, clef))
            .collect()
    };
    let ev = events(score, 0, 0, 1);
    assert_eq!(pos(ev[0]), [-6, -4, -2]);
    assert!(notation::stem_up(&pos(ev[0]), 1, false));
    assert_eq!(pos(ev[1]), [4, 6]);
    assert!(!notation::stem_up(&pos(ev[1]), 1, false));
}
