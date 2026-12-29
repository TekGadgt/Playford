//! The plain layout: a snapshot of what it draws for a small score, and properties
//! on random scores.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use std::collections::HashMap;

use edits::*;
use playford_core::{EventId, NoteId, Score};
use playford_render::{Display, Font, Owner, Shape, layout, svg};
use proptest::prelude::*;

const SMALL: &str = "ptf 1
part fl \"Flute\" clefs treble
part pno \"Piano\" clefs treble bass

global 1-2: | tempo 4=72 time 3/4 key F major | |
harmony 1-2: | F:2 C7:4 | F:2. |
fl 1-2: | A4:8( Bb4:8 C5:4) [3:2/8 D5:8 E5:8 F5:8~] | F5:2. |
pno.1 1-2: | <F4 A4 C5>:2 <E4 G4 Bb4 C5>:4 | <F4 A4 C5>:2. |
pno.2 1-2: | F3:4 C3:4 C3:4 | R |
";

fn notehead(ch: char) -> bool {
    ('\u{E0A0}'..='\u{E0A4}').contains(&ch)
}

fn rest_glyph(ch: char) -> bool {
    ('\u{E4E2}'..='\u{E4EA}').contains(&ch)
}

#[test]
fn a_small_score_lays_out() {
    let doc = playford_io::ptf::load(SMALL).unwrap();
    let font = Font::bravura();
    let d = layout(doc.score(), &font);
    insta::assert_snapshot!(d.text(&font));
}

#[test]
fn the_svg_names_what_each_shape_draws() {
    let doc = playford_io::ptf::load(SMALL).unwrap();
    let font = Font::bravura();
    let d = layout(doc.score(), &font);
    let picture = svg(&d, &font, 8.0);
    assert!(picture.contains("<path id=\"noteheadBlack\""));
    let first = doc.score().notes_of_first_event();
    assert!(picture.contains(&format!("data-id=\"n{}\"", first.0)));
    assert!(picture.ends_with("</svg>\n"));
}

/// The notes of the first event, for finding one in the SVG.
trait First {
    fn notes_of_first_event(&self) -> NoteId;
}

impl First for Score {
    fn notes_of_first_event(&self) -> NoteId {
        sorted_notes(self)[0]
    }
}

/// Every note has one notehead and every rest one rest glyph; every event can be
/// found by its ID, and clicking a notehead's middle finds its event.
fn check(score: &Score, d: &Display) -> Result<(), TestCaseError> {
    let mut heads: HashMap<NoteId, usize> = HashMap::new();
    let mut rests: HashMap<EventId, usize> = HashMap::new();
    for item in &d.items {
        if let Shape::Glyph { ch, .. } = item.shape {
            match item.owner {
                Owner::Note(_, n) if notehead(ch) => *heads.entry(n).or_default() += 1,
                Owner::Event(e) if rest_glyph(ch) => *rests.entry(e).or_default() += 1,
                _ => {}
            }
        }
        prop_assert!(item.bounds.x0.is_finite() && item.bounds.y1.is_finite());
    }
    for e in sorted_events(score) {
        let ev = score.event(e).unwrap();
        prop_assert!(d.event_bounds(e).is_some(), "event e{} is not drawn", e.0);
        if ev.is_rest() {
            prop_assert_eq!(rests.get(&e).copied(), Some(1), "rest e{}", e.0);
        }
        for n in ev.notes() {
            prop_assert_eq!(heads.get(&n.id).copied(), Some(1), "note n{}", n.id.0);
            let b = d
                .items
                .iter()
                .find(|i| {
                    i.owner == Owner::Note(e, n.id)
                        && matches!(i.shape, Shape::Glyph { ch, .. } if notehead(ch))
                })
                .unwrap()
                .bounds;
            let hit = d.hit((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0, 0.0);
            prop_assert!(hit.is_some(), "nothing found at note n{}", n.id.0);
        }
    }
    Ok(())
}

#[test]
fn the_small_score_passes_the_checks() {
    let doc = playford_io::ptf::load(SMALL).unwrap();
    let d = layout(doc.score(), &Font::bravura());
    check(doc.score(), &d).unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, ..ProptestConfig::default() })]

    #[test]
    fn every_score_lays_out(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        let font = Font::bravura();
        let d = layout(doc.score(), &font);
        check(doc.score(), &d)?;
        let _ = svg(&d, &font, 8.0);
    }
}

#[test]
fn an_event_s_box_holds_only_what_is_drawn_for_it() {
    // The first eighth of a beamed group, and a tied note: neither box reaches over
    // the beam or the tie to the next note.
    let doc = playford_io::ptf::load(
        "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1-2: | time 2/4 | |\nfl 1-2: | D4:8 A4:8 C5:8 G5:8~ | G5:2 |\n",
    )
    .unwrap();
    let font = Font::bravura();
    let d = layout(doc.score(), &font);
    let score = doc.score();
    let staff = score.staves().next().unwrap().id;
    let m = score.measure_id_at(0).unwrap();
    let events: Vec<_> = score.voice(staff, m, 1).unwrap().iter().copied().collect();
    let first = d.event_bounds(events[0]).unwrap();
    let second = d.event_bounds(events[1]).unwrap();
    assert!(first.x1 < second.x0, "{first:?} reaches over {second:?}");
    let last = d.event_bounds(events[3]).unwrap();
    let beam = d
        .items
        .iter()
        .find(|i| matches!(i.owner, Owner::Beam(e) if e == events[0]))
        .expect("the group's beam");
    assert!(beam.bounds.width() > first.width() * 2.0);
    let tie = d
        .items
        .iter()
        .find(|i| matches!(i.owner, Owner::Tie(e, _) if e == events[3]))
        .expect("the tie");
    assert!(
        tie.bounds.x1 > last.x1,
        "{last:?} holds its tie {:?}",
        tie.bounds
    );
}

#[test]
fn a_tuplet_keeps_outside_the_staff_and_a_beamed_one_has_its_number_alone() {
    // A beamed triplet with stems down inside the staff, then a quarter-note
    // triplet, unbeamed.
    let doc = playford_io::ptf::load(
        "ptf 1\npart fl \"Flute\" clefs treble\nglobal 1-2: | time 3/4 | |\n\
         fl 1-2: | [3:2/8 Bb5:8 A5:8 G5:8] F5:2 | [3:2/4 C5:4 D5:4 E5:4] C5:4 |\n",
    )
    .unwrap();
    let font = Font::bravura();
    let d = layout(doc.score(), &font);
    let staff = doc.score().parts().next().unwrap().staves[0];
    let top = d.staff_top(0, staff).unwrap();
    let mut tuplets: Vec<(usize, usize, f32, f32)> = Vec::new(); // lines, digits, y0, y1
    let mut ids = Vec::new();
    for i in &d.items {
        if let Owner::Tuplet(t) = i.owner {
            let k = ids.iter().position(|x| *x == t).unwrap_or_else(|| {
                ids.push(t);
                tuplets.push((0, 0, f32::MAX, f32::MIN));
                ids.len() - 1
            });
            match i.shape {
                Shape::Line { .. } => tuplets[k].0 += 1,
                _ => tuplets[k].1 += 1,
            }
            tuplets[k].2 = tuplets[k].2.min(i.bounds.y0);
            tuplets[k].3 = tuplets[k].3.max(i.bounds.y1);
        }
    }
    assert_eq!(tuplets.len(), 2);
    assert_eq!(
        (tuplets[0].0, tuplets[0].1),
        (0, 1),
        "the beamed one: a 3 alone"
    );
    assert_eq!(
        (tuplets[1].0, tuplets[1].1),
        (4, 1),
        "the other: a bracket and a 3"
    );
    for (_, _, y0, y1) in tuplets {
        // Below the staff, clear of its bottom line (a hook may reach toward
        // the notes, but not to the line).
        assert!(
            y0 > top + 4.2 || y1 < top - 0.2,
            "{y0}..{y1}, staff {top}..{}",
            top + 4.0
        );
    }
}
