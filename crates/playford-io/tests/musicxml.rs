//! MusicXML export.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use edits::*;
use playford_core::*;
use playford_io::{musicxml, ptf};
use proptest::prelude::*;

/// A pickup, chords, ties (one across a bar line), a triplet, two staves, a second
/// voice, a key change, a transposing part and accidentals that carry through a bar.
const SAMPLE: &str = r#"ptf 1
title "Minuet & Trio"
composer "Anon."
part vln "Violin" clefs treble
part cl "Clarinet in Bb" transpose 1/2
part pno "Piano" clefs treble bass
global 0-3: | pickup 1/4 time 3/4 key G major | | | key F major |
vln 0-3:     | D5:4 | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F5:8] F#5:8 F5:8 E5:4 |
cl 0-3:      | r:4 | Bb4:2. | R | F4:4 F#4:4 F#4:4 |
pno.1 0-3:   | r:4 | <G4 B4 D5>:2.~ | <G4 B4 D5>:2 r:4 | R |
pno.1/v2 0-3: | | D4:16 E4:16 F#4:8 G4:2 | | |
pno.2 0-3:   | r:4 | G3:2. | R | C3:2. |
"#;

#[test]
fn a_sample_score_exports() {
    let doc = ptf::load(SAMPLE).unwrap();
    insta::assert_snapshot!(musicxml::export(doc.score()).unwrap());
}

#[test]
fn free_bars_are_senza_misura_and_the_meter_returns_after() {
    let doc = ptf::load(
        "ptf 1\npart fl \"Flute\"\nglobal 1-4: | time 4/4 key C major | free 5/4 | free 1/4 | irregular 3/4 |\nfl 1-4: | R | C5:1 C5:4 | D5:4 | E5:2. |\n",
    )
    .unwrap();
    let xml = musicxml::export(doc.score()).unwrap();
    let times: Vec<&str> = xml
        .split("<measure ")
        .skip(1)
        .map(|m| {
            if m.contains("<senza-misura/>") {
                "free"
            } else if m.contains("<beats>4</beats>") {
                "4/4"
            } else {
                "-"
            }
        })
        .collect();
    assert_eq!(times, ["4/4", "free", "-", "4/4"]);
    check_bar_totals(&xml);
}

/// Transposing parts (with an octave), percussion, a second clef, dotted tuplet units,
/// 128ths, an irregular bar and XML escaping.
const EDGES: &str = r#"ptf 1
title "Edge <cases> & 'quotes'"
part hn "Horn in F" instrument "French Horn" transpose 4/7
part bcl "Bass Clarinet" transpose 8/14
part dr "Drums" clefs percussion
part vc "Cello" clefs bass tenor
global 1-4: | time 6/8 key c# minor | free 5/4 | time 2/4 key Cb major | irregular 1/8 |
hn 1-4:  | C#4:4. [3:2/8. G4:8. G#4:8. Ab4:8.] | R | C4:128 D4:128 E4:128 F4:128 G4:32 A4:16 B4:8 C5:4 | r:8 |
bcl 1-4: | R | C4:1 C4:4 | Cb3:2 | r:8 |
dr 1-4:  | C4:8 D4:8 E4:8 F4:4. | R | R | r:8 |
vc.1 1-4: | E3:2. | R | <Cb3 Eb3 Gb3>:2 | r!:8 |
vc.2 1-4: | R | D4:1 r:4 | R | r:8 |
"#;

#[test]
fn unusual_scores_export() {
    let doc = ptf::load(EDGES).unwrap();
    let xml = musicxml::export(doc.score()).unwrap();
    check_bar_totals(&xml);
    for expected in [
        "<work-title>Edge &lt;cases&gt; &amp; &apos;quotes&apos;</work-title>",
        // Horn in F: C# minor is written G# minor; bass clarinet: D# minor, a ninth up.
        "<fifths>5</fifths>",
        "<fifths>6</fifths>",
        "<octave-change>-1</octave-change>",
        "<unpitched>",
        "<sign>percussion</sign>",
        "<clef number=\"2\">\n          <sign>C</sign>\n          <line>4</line>",
        "<normal-dot/>",
        "<type>128th</type>",
        "<beam number=\"5\">begin</beam>",
    ] {
        assert!(xml.contains(expected), "missing {expected}");
    }
}

#[test]
fn clef_changes_go_before_their_note() {
    let doc = ptf::load(
        "ptf 1\npart bsn \"Bassoon\" clefs bass\nbsn 1-2: | D3:4 {clef tenor} D4:4 E4:2 | {clef bass} F3:1 |\n",
    )
    .unwrap();
    let xml = musicxml::export(doc.score()).unwrap();
    let bar1 = xml.split("<measure number=\"1\">").nth(1).unwrap();
    let tenor = bar1.find("<sign>C</sign>").expect("tenor clef in bar 1");
    let d3 = bar1
        .find("<step>D</step>\n          <octave>3</octave>")
        .unwrap();
    let d4 = bar1
        .find("<step>D</step>\n          <octave>4</octave>")
        .unwrap();
    assert!(d3 < tenor && tenor < d4, "{bar1}");
    let bar2 = xml.split("<measure number=\"2\">").nth(1).unwrap();
    assert!(bar2.contains("<sign>F</sign>"), "{bar2}");
    check_bar_totals(&xml);
}

#[test]
fn an_empty_score_cannot_be_exported() {
    let doc = Document::new();
    assert!(
        musicxml::export(doc.score())
            .unwrap_err()
            .0
            .contains("part")
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Every score with a part and a bar exports, and in every bar each voice's durations add up to the bar.
    #[test]
    fn every_score_exports(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        if doc.score().part_count() == 0 || doc.score().measure_count() == 0 {
            prop_assert!(musicxml::export(doc.score()).is_err());
            return Ok(());
        }
        let xml = musicxml::export(doc.score()).unwrap();
        check_bar_totals(&xml);
        if let Ok(dir) = std::env::var("PLAYFORD_MUSICXML_DUMP") {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write(xml.as_bytes());
            std::fs::write(format!("{dir}/{:016x}.musicxml", h.finish()), &xml).unwrap();
        }
    }
}

/// A light, independent reading of the output: per measure, the duration written in
/// each voice (between backups) must equal the first voice's.
fn check_bar_totals(xml: &str) {
    for (m, measure) in xml.split("<measure ").skip(1).enumerate() {
        let body = measure.split("</measure>").next().unwrap();
        let mut totals = Vec::new();
        for chunk in body.split("<backup>") {
            let mut total = 0i64;
            for note in chunk.split("<note>").skip(1) {
                if note.contains("<chord/>") {
                    continue;
                }
                let d = note.split("<duration>").nth(1).unwrap();
                total += d.split('<').next().unwrap().parse::<i64>().unwrap();
            }
            totals.push(total);
        }
        let backup: Vec<i64> = body
            .split("<backup>")
            .skip(1)
            .map(|b| {
                let d = b.split("<duration>").nth(1).unwrap();
                d.split('<').next().unwrap().parse().unwrap()
            })
            .collect();
        for (i, t) in totals.iter().enumerate() {
            assert_eq!(*t, totals[0], "measure element {m}, voice {i}");
        }
        for b in backup {
            assert_eq!(b, totals[0], "measure element {m}: backup");
        }
    }
}

#[test]
fn slurs_are_numbered_and_sit_on_their_notes() {
    // An outer slur over the bar, an inner one inside it, and one on the chord's top note.
    let doc = ptf::load(
        "ptf 1\npart fl \"Flute\"\nfl 1-2: | C5:4( D5:4( E5:4) F5:4) | <C5 E5(>:2 <D5 F5)>:2 |\n",
    )
    .unwrap();
    let xml = musicxml::export(doc.score()).unwrap();
    let slurs: Vec<&str> = xml
        .lines()
        .filter_map(|l| l.trim().strip_prefix("<slur "))
        .collect();
    assert_eq!(
        slurs,
        [
            "type=\"start\" number=\"1\"/>",
            "type=\"start\" number=\"2\"/>",
            "type=\"stop\" number=\"2\"/>",
            "type=\"stop\" number=\"1\"/>",
            "type=\"start\" number=\"1\"/>",
            "type=\"stop\" number=\"1\"/>",
        ]
    );
    // The chord slur is on E5 and F5, the second note of each chord.
    let bar2 = xml.split("<measure number=\"2\">").nth(1).unwrap();
    let notes: Vec<&str> = bar2.split("<note>").skip(1).collect();
    assert!(
        !notes[0].contains("<slur") && notes[1].contains("<slur"),
        "{bar2}"
    );
    assert!(
        !notes[2].contains("<slur") && notes[3].contains("<slur"),
        "{bar2}"
    );
    check_bar_totals(&xml);
}

#[test]
fn known_instruments_get_their_sound_and_midi_program() {
    let doc = ptf::load(
        "ptf 1\npart f \"Fiddle\" instrument \"violin\"\npart g \"Guitar\" instrument \"guitar\" clefs treble8vb\npart k \"Kazoo\" instrument \"kazoo\"\nf 1: | R |\ng 1: | R |\nk 1: | R |\n",
    )
    .unwrap();
    let xml = musicxml::export(doc.score()).unwrap();
    assert!(
        xml.contains("<instrument-name>violin</instrument-name>\n        <instrument-sound>strings.violin</instrument-sound>\n      </score-instrument>\n      <midi-instrument id=\"P1-I1\">\n        <midi-channel>1</midi-channel>\n        <midi-program>41</midi-program>"),
        "{xml}"
    );
    assert!(
        xml.contains("<midi-channel>2</midi-channel>\n        <midi-program>25</midi-program>"),
        "{xml}"
    );
    // An instrument the table does not know keeps its name, and nothing else.
    assert!(
        xml.contains(
            "<instrument-name>kazoo</instrument-name>\n      </score-instrument>\n    </score-part>"
        ),
        "{xml}"
    );
}
