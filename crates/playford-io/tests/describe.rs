//! Verbal descriptions and navigation (DESIGN §8), checked on scores written in PTF.

use playford_core::*;
use playford_io::ptf;

const SCORE: &str = r#"ptf 1
title "Minuet in G"
composer "Anon."

part vln "Violin" clefs treble
part cl "Clarinet in B flat" clefs treble transpose 1/2
part pno "Piano" clefs treble bass

global 0-3: | pickup 1/4 time 3/4 key G major | | | time 2/4 |

vln 0-3:   | D5:4 | G5:4( A5:8 B5:8 C6:4) | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F#5:8] G5:8 r:8 |
cl 0-3:    | r:4 | F5:2. | R | R |
pno.1 0-3: | r:4 | <G4 B4~ D5>:2. | <G4 B4 D5>:2 r:4 | R |
pno.2 0-3: | r:4 | G3:2. | {clef tenor} D4:2 r:4 | R |
pno.2/v2 0-3: | | | B2:2 r:4 | |
"#;

fn load() -> Document {
    ptf::load(SCORE).unwrap_or_else(|e| panic!("{e:?}"))
}

fn staff(score: &Score, n: usize) -> StaffId {
    score.staves().nth(n).unwrap().id
}

/// The `n`th event (from 0) of a voice in a bar index.
fn ev(score: &Score, staff_n: usize, bar: usize, voice: u8, n: usize) -> EventId {
    let s = staff(score, staff_n);
    let m = score.measure_id_at(bar).unwrap();
    score.voice(s, m, voice).unwrap()[n]
}

fn say(score: &Score, id: EventId, verbosity: Verbosity) -> String {
    let opts = DescribeOptions {
        verbosity,
        ..DescribeOptions::default()
    };
    describe(score, &Target::Event { event: id }, opts).unwrap()
}

#[test]
fn events_are_described_in_words() {
    let doc = load();
    let s = doc.score();
    let lines = [
        say(s, ev(s, 0, 0, 1, 0), Verbosity::Brief),
        say(s, ev(s, 0, 0, 1, 0), Verbosity::Full),
        say(s, ev(s, 0, 1, 1, 0), Verbosity::Brief),
        say(s, ev(s, 0, 1, 1, 3), Verbosity::Brief),
        say(s, ev(s, 0, 2, 1, 1), Verbosity::Brief),
        say(s, ev(s, 0, 3, 1, 1), Verbosity::Full),
        say(s, ev(s, 1, 1, 1, 0), Verbosity::Brief),
        say(s, ev(s, 2, 1, 1, 0), Verbosity::Brief),
        say(s, ev(s, 3, 2, 1, 0), Verbosity::Full),
        say(s, ev(s, 3, 2, 2, 0), Verbosity::Brief),
    ]
    .join("\n");
    insta::assert_snapshot!(lines, @r#"
    D 5, quarter, bar 0, beat 1, Violin, pickup bar of 1 beat, 3 4 time, key G major
    Bar 0, beat 1, Violin: pickup bar of 1 beat, 3 4 time, key G major, D 5, quarter
    G 5, quarter, slur starts, bar 1, beat 1, Violin
    C 6, quarter, slur ends, bar 1, beat 3, Violin
    B 5, eighth, tie ends, bar 2, beat 3, Violin
    Bar 3, beat 1 1/3, Violin: G 5, triplet eighth, 2 of 3
    G 5, dotted half, bar 1, beat 1, Clarinet in B flat
    chord G 4, B 4 tied, D 5, dotted half, bar 1, beat 1, Piano, staff 1
    Bar 2, beat 1, Piano, staff 2, voice 1: tenor clef, D 4, half
    B 2, half, tenor clef, bar 2, beat 1, Piano, staff 2, voice 2
    "#);
}

#[test]
fn concert_pitch_can_be_asked_for() {
    let doc = load();
    let s = doc.score();
    let opts = DescribeOptions {
        pitch: PitchSpelling::Concert,
        ..DescribeOptions::default()
    };
    let e = ev(s, 1, 1, 1, 0);
    insta::assert_snapshot!(describe(s, &Target::Event { event: e }, opts).unwrap(), @r#"F 5, dotted half, bar 1, beat 1, Clarinet in B flat"#);
    let d = describe_event(s, e, opts).unwrap();
    assert_eq!(d.notes[0].pitch, d.notes[0].concert);
}

#[test]
fn notes_scores_bars_and_carets_are_described() {
    let doc = load();
    let s = doc.score();
    let chord = s.event(ev(s, 2, 1, 1, 0)).unwrap();
    let b4 = chord
        .notes()
        .find(|n| n.pitch.to_string() == "B4")
        .unwrap()
        .id;
    let m = |i| s.measure_id_at(i).unwrap();
    let full = DescribeOptions {
        verbosity: Verbosity::Full,
        ..DescribeOptions::default()
    };
    let brief = DescribeOptions::default();
    let caret = Caret {
        staff: staff(s, 0),
        voice: 1,
        measure: m(2),
        offset: Fraction::new(1, 4),
    };
    let end = Caret {
        measure: m(3),
        offset: Fraction::new(1, 2),
        ..caret
    };
    let empty = Caret { voice: 2, ..caret };
    let lines = [
        describe(s, &Target::Note { note: b4 }, brief).unwrap(),
        describe(s, &Target::Score, brief).unwrap(),
        describe(
            s,
            &Target::Bars {
                staves: vec![],
                first: m(2),
                last: m(2),
            },
            brief,
        )
        .unwrap(),
        describe(
            s,
            &Target::Bars {
                staves: vec![staff(s, 0)],
                first: m(0),
                last: m(1),
            },
            full,
        )
        .unwrap(),
        describe(
            s,
            &Target::Bars {
                staves: vec![],
                first: m(1),
                last: m(3),
            },
            brief,
        )
        .unwrap(),
        describe(s, &Target::Caret { caret }, brief).unwrap(),
        describe(s, &Target::Caret { caret: end }, brief).unwrap(),
        describe(s, &Target::Caret { caret: empty }, brief).unwrap(),
    ]
    .join("\n");
    insta::assert_snapshot!(lines, @r#"
    B 4, tied, in chord G 4, B 4 tied, D 5, dotted half, bar 1, beat 1, Piano, staff 1
    Minuet in G, by Anon. 3 parts: Violin; Clarinet in B flat; Piano, 2 staves. 4 bars, starting with a pickup. 3 4 time, key G major at concert pitch. Time changes at bar 3.
    Bar 2. Violin: B 5, half, tied; B 5, eighth, tie ends; eighth rest. Clarinet in B flat: bar rest. Piano staff 1: chord G 4, B 4 tie ends, D 5, half; quarter rest. Piano staff 2 voice 1: tenor clef, D 4, half; quarter rest. Piano staff 2 voice 2: B 2, half; quarter rest.
    Bar 0, pickup bar of 1 beat, 3 4 time, key G major. Violin: D 5, quarter. Bar 1. Violin: G 5, quarter, slur starts; A 5, eighth; B 5, eighth; C 6, quarter, slur ends.
    Bars 1 to 3. Violin: 10 notes, 2 rests. Clarinet in B flat: 1 note, 2 rests. Piano staff 1: 2 chords, 2 rests. Piano staff 2: 3 notes, 3 rests.
    Bar 2, beat 2, Violin, voice 1: inside B 5, half, tied, from beat 1
    End of the score, after bar 3, Violin, voice 1
    Bar 2, beat 2, Violin, voice 2: the voice is not used in this bar
    "#);
}

/// Stepping through the music says what each event is, then only what changed.
#[test]
fn stepping_says_what_changed() {
    let doc = load();
    let s = doc.score();
    let opts = DescribeOptions::default();
    let mut at = ev(s, 0, 0, 1, 0);
    let mut prev = describe_event(s, at, opts).unwrap();
    let mut lines = vec![prev.text(Verbosity::Brief, None)];
    for m in [
        Move::Next,
        Move::Next,
        Move::Next,
        Move::NextBar,
        Move::StaffDown,
        Move::StaffDown,
        Move::StaffDown,
        Move::NextVoice,
        Move::PreviousVoice,
        Move::PartUp,
        Move::Previous,
        Move::ScoreEnd,
    ] {
        match navigate(s, at, m) {
            Some(to) => {
                let d = describe_event(s, to, opts).unwrap();
                lines.push(format!("{m:?}: {}", d.text(Verbosity::Brief, Some(&prev))));
                at = to;
                prev = d;
            }
            None => lines.push(format!("{m:?}: nowhere")),
        }
    }
    insta::assert_snapshot!(lines.join("\n"), @r#"
    D 5, quarter, bar 0, beat 1, Violin, pickup bar of 1 beat, 3 4 time, key G major
    Next: G 5, quarter, slur starts, bar 1
    Next: A 5, eighth
    Next: B 5, eighth
    NextBar: B 5, half, tied, bar 2
    StaffDown: dotted half rest, Clarinet in B flat
    StaffDown: chord G 4, B 4 tie ends, D 5, half, Piano, staff 1
    StaffDown: D 4, half, tenor clef, staff 2
    NextVoice: B 2, half, voice 2
    PreviousVoice: D 4, half, voice 1
    PartUp: dotted half rest, Clarinet in B flat
    Previous: G 5, dotted half, bar 1
    ScoreEnd: half rest, bar 3, 2 4 time
    "#);
}

#[test]
fn moves_stop_at_the_edges() {
    let doc = load();
    let s = doc.score();
    let first = ev(s, 0, 0, 1, 0);
    assert_eq!(navigate(s, first, Move::Previous), None);
    assert_eq!(navigate(s, first, Move::PreviousBar), None);
    assert_eq!(navigate(s, first, Move::StaffUp), None);
    assert_eq!(navigate(s, first, Move::NextVoice), None);
    assert_eq!(navigate(s, first, Move::BarStart), Some(first));
    let last = navigate(s, first, Move::ScoreEnd).unwrap();
    assert_eq!(navigate(s, last, Move::Next), None);
    let bottom = ev(s, 3, 0, 1, 0);
    assert_eq!(navigate(s, bottom, Move::StaffDown), None);
    assert_eq!(navigate(s, bottom, Move::PartDown), None);
    // Voice 2 is used only in bar 2: stepping on from it finds nothing more.
    let v2 = ev(s, 3, 2, 2, 1);
    assert_eq!(navigate(s, v2, Move::Next), None);
    assert_eq!(
        navigate(s, v2, Move::NextBar),
        Some(ev(s, 3, 3, 1, 0)),
        "the next bar has no voice 2, so voice 1"
    );
}

#[test]
fn the_caret_crosses_bar_lines() {
    let doc = load();
    let s = doc.score();
    let pickup = ev(s, 0, 0, 1, 0);
    let after = Caret::after_event(s, pickup).unwrap();
    assert_eq!(after, Caret::at_event(s, ev(s, 0, 1, 1, 0)).unwrap());
    // From the pickup, a whole note's length (three quarters later) is bar 2, beat 1.
    let c = Caret::at_event(s, pickup).unwrap();
    let on = c.advance(s, Fraction::ONE).unwrap();
    assert_eq!(on.measure, s.measure_id_at(2).unwrap());
    assert_eq!(on.offset, Fraction::ZERO);
    assert_eq!(on.retreat(s, Fraction::ONE), Some(c));
    assert_eq!(c.retreat(s, Fraction::new(1, 8)), None);
    // The end of the score is a place the caret can be, but nothing is past it.
    let last = navigate(s, pickup, Move::ScoreEnd).unwrap();
    let end = Caret::after_event(s, last).unwrap();
    assert!(end.is_at_end(s) && end.is_valid(s));
    assert_eq!(end.event(s), None);
    assert_eq!(end.advance(s, Fraction::new(1, 128)), None);
}

#[test]
fn changes_are_said_in_words() {
    let doc = load();
    let mut after = doc.clone();
    let chunk = ptf::chunk(
        doc.score(),
        "part cl \"Clarinet in B flat\"\nglobal 1: | tempo 4=72 |\ncl 1: | [3:2/4 F5:4 G5:4 A5:4] F5:4 |\n",
    )
    .unwrap();
    after.apply(&chunk.transaction).unwrap();
    let d = diff(doc.score(), after.score());
    let brief = describe_diff(doc.score(), after.score(), &d, DescribeOptions::default());
    assert_eq!(
        brief,
        "This adds 4 notes and removes 1 note in bar 1 of Clarinet in B flat, \
         changes the tempo at bar 1 and adds a tuplet."
    );
    let full = describe_diff(
        doc.score(),
        after.score(),
        &d,
        DescribeOptions {
            verbosity: Verbosity::Full,
            ..DescribeOptions::default()
        },
    );
    // Written pitch for the clarinet by default, and the tuplet placed where it starts.
    for want in [
        "Bar 1: tempo quarter = 72.",
        "Bar 1, beat 1, Clarinet in B flat: removes G 5, dotted half.",
        "Bar 1, beat 1, Clarinet in B flat: adds a triplet of quarters.",
        "Bar 1, beat 1, Clarinet in B flat: adds G 5, triplet quarter.",
        "Bar 1, beat 3, Clarinet in B flat: adds G 5, quarter.",
    ] {
        assert!(full.contains(want), "{want:?} in {full}");
    }
    assert_eq!(
        describe_diff(
            doc.score(),
            doc.score(),
            &diff(doc.score(), doc.score()),
            DescribeOptions::default()
        ),
        "No changes."
    );
}

#[test]
fn bar_pieces_say_where_each_bar_falls() {
    let doc = ptf::load(
        "ptf 1\npart fl \"Flute\"\n\
         global 1-3: | time 4/4 key C major tempo 4=60 | | tempo 4=120 |\n\
         fl 1-3: | C5:1 | D5:2 E5:2 | R |\n",
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let score = doc.score();
    let (first, last) = (
        score.measure_id_at(0).unwrap(),
        score.measure_id_at(2).unwrap(),
    );
    let starts: Vec<f64> = score.bar_starts().iter().map(|b| b.1).collect();
    assert_eq!(starts, [0.0, 4.0, 8.0]);
    for verbosity in [Verbosity::Brief, Verbosity::Full] {
        let opts = DescribeOptions {
            verbosity,
            ..DescribeOptions::default()
        };
        let pieces = describe_bar_pieces(score, &[], first, last, opts).unwrap();
        let tags: Vec<(i64, Fraction, f64)> =
            pieces.iter().map(|p| (p.bar, p.start, p.seconds)).collect();
        assert_eq!(
            tags,
            [
                (1, Fraction::ZERO, 0.0),
                (2, Fraction::new(1, 1), 4.0),
                (3, Fraction::new(2, 1), 8.0)
            ],
            "{verbosity:?}"
        );
        assert!(pieces[1].text.contains("D 5"), "{:?}", pieces[1].text);
    }
    // A pickup is as long as it is written; with no tempo mark, quarter = 120.
    let doc = load();
    let starts = doc.score().bar_starts();
    assert_eq!(starts[0], (Fraction::ZERO, 0.0));
    assert_eq!(starts[1], (Fraction::new(1, 4), 0.5));
    assert_eq!(starts[2], (Fraction::new(1, 1), 2.0));
}

#[test]
fn one_transposing_part_is_read_in_its_written_key() {
    let doc = load();
    let s = doc.score();
    let m = |i: usize| s.measure_id_at(i).unwrap();
    let full = DescribeOptions {
        verbosity: Verbosity::Full,
        ..DescribeOptions::default()
    };
    let bars = |staves: Vec<StaffId>, opts| {
        describe(
            s,
            &Target::Bars {
                staves,
                first: m(1),
                last: m(1),
            },
            opts,
        )
        .unwrap()
    };
    // The clarinet alone: A major, as its player reads it, over its written notes.
    let clarinet = bars(vec![staff(s, 1)], full);
    assert!(clarinet.contains("key A major"), "{clarinet}");
    // At concert pitch, or with the other parts, the score's key.
    let concert = bars(
        vec![staff(s, 1)],
        DescribeOptions {
            pitch: PitchSpelling::Concert,
            ..full
        },
    );
    assert!(concert.contains("key G major"), "{concert}");
    let all = bars(vec![], full);
    assert!(all.contains("key G major"), "{all}");
}
