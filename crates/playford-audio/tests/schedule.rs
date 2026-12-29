use playford_audio::{Mix, Msg, Schedule, Sequencer, Span};
use playford_core::Fraction;

fn score() -> playford_core::Document {
    // Flute and clarinet (B-flat, sounding a tone below), bar 2 at half the speed.
    playford_io::ptf::load(
        "ptf 1\npart fl \"Flute\" instrument \"flute\" clefs treble\n\
         part cl \"Clarinet\" instrument \"clarinet-bb\" clefs treble transpose 1/2\n\
         global 1-2: | time 2/4 tempo 4=120 | tempo 4=60 |\n\
         fl 1-2: | C5:4 C5:4~ | C5:4 D5:4 |\n\
         cl 1-2: | r:2 | Bb4:2 |\n",
    )
    .unwrap()
}

fn whole() -> Span {
    Span {
        from: Fraction::ZERO,
        to: None,
        follow: None,
    }
}

fn notes(s: &Schedule) -> Vec<(f64, Msg)> {
    s.messages
        .iter()
        .filter(|t| !matches!(t.msg, Msg::Program { .. }))
        .map(|t| (t.at, t.msg))
        .collect()
}

#[test]
fn a_score_becomes_notes_in_seconds_on_each_part_s_channel() {
    let doc = score();
    let s = Schedule::new(doc.score(), &whole(), &Mix::default());
    let on = |at, channel, key| {
        (
            at,
            Msg::NoteOn {
                channel,
                key,
                velocity: 80,
            },
        )
    };
    let off = |at, channel, key| (at, Msg::NoteOff { channel, key });
    assert_eq!(
        s.messages[..2].iter().map(|t| t.msg).collect::<Vec<_>>(),
        [
            Msg::Program {
                channel: 0,
                program: 73
            },
            Msg::Program {
                channel: 1,
                program: 71
            },
        ],
        "General MIDI flute and clarinet"
    );
    assert_eq!(
        notes(&s),
        [
            on(0.0, 0, 72),
            // The repeated C: the first is let go before the second sounds.
            off(0.5, 0, 72),
            on(0.5, 0, 72),
            // Tied into bar 2, which runs at quarter = 60.
            off(2.0, 0, 72),
            on(2.0, 0, 74),
            on(1.0, 1, 70),
        ]
        .into_iter()
        .chain([off(3.0, 0, 74), off(3.0, 1, 70)])
        .collect::<Vec<_>>()
        .tap_sort(),
    );
    assert_eq!(s.end, 3.0);
}

/// Sorts as the schedule does: by time, note-offs first.
trait TapSort {
    fn tap_sort(self) -> Self;
}

impl TapSort for Vec<(f64, Msg)> {
    fn tap_sort(mut self) -> Self {
        self.sort_by(|a, b| {
            a.0.total_cmp(&b.0).then_with(|| {
                matches!(a.1, Msg::NoteOn { .. }).cmp(&matches!(b.1, Msg::NoteOn { .. }))
            })
        });
        self
    }
}

#[test]
fn a_span_starts_from_zero_cuts_at_its_end_and_follows_a_voice() {
    let doc = score();
    let score = doc.score();
    let flute = score.parts().next().unwrap();
    let staff = flute.staves[0];
    // From beat 2 of bar 1 to beat 2 of bar 2.
    let span = Span {
        from: Fraction::new(1, 4),
        to: Some(Fraction::new(3, 4)),
        follow: Some((staff, 1)),
    };
    let s = Schedule::new(score, &span, &Mix::default());
    let keys: Vec<_> = notes(&s);
    assert_eq!(
        keys,
        [
            (
                0.0,
                Msg::NoteOn {
                    channel: 0,
                    key: 72,
                    velocity: 80
                }
            ),
            (
                0.5,
                Msg::NoteOn {
                    channel: 1,
                    key: 70,
                    velocity: 80
                }
            ),
            // The tied C ends with bar 2's first beat; the clarinet is cut at the end.
            (
                1.5,
                Msg::NoteOff {
                    channel: 0,
                    key: 72
                }
            ),
            (
                1.5,
                Msg::NoteOff {
                    channel: 1,
                    key: 70
                }
            ),
        ]
    );
    assert_eq!(s.end, 1.5);
    let times: Vec<f64> = s.follow.iter().map(|(t, _)| *t).collect();
    assert_eq!(times, [0.0, 0.5], "the tied C and bar 2's first C");
    // Every part's starts: the same here, as the clarinet starts with the flute.
    let times: Vec<f64> = s.onsets.iter().map(|(t, _)| *t).collect();
    assert_eq!(times, [0.0, 0.5]);
}

#[test]
fn where_the_music_is_moves_with_the_quickest_part() {
    let doc = playford_io::ptf::load(
        "ptf 1\npart a \"Slow\" clefs treble\npart b \"Quick\" clefs bass\n\
         global 1: | time 2/4 tempo 4=60 |\n\
         a 1: | C5:2 |\n\
         b 1: | C3:8 D3:8 r:4 |\n",
    )
    .unwrap();
    let score = doc.score();
    let s = Schedule::new(score, &whole(), &Mix::default());
    let times: Vec<f64> = s.onsets.iter().map(|(t, _)| *t).collect();
    assert_eq!(
        times,
        [0.0, 0.5, 1.0],
        "the slow part's note, then the quick part's"
    );
    let first = score.event_loc(s.onsets[0].1).unwrap().staff;
    assert_eq!(
        first,
        score.parts().next().unwrap().staves[0],
        "the top part at a tie"
    );
    // Muted, the quick part no longer moves it.
    let mut mix = Mix::default();
    mix.muted.insert(score.parts().nth(1).unwrap().id);
    let s = Schedule::new(score, &whole(), &mix);
    assert_eq!(s.onsets.len(), 1);
}

#[test]
fn where_the_music_is_is_a_note_before_a_rest() {
    // The top part rests the whole bar: its rest is drawn mid-bar, so the
    // bar's start is the lower part's note.
    let doc = playford_io::ptf::load(
        "ptf 1\npart a \"Rests\" clefs treble\npart b \"Plays\" clefs bass\n\
         global 1: | time 2/4 |\n\
         a 1: | r:2 |\n\
         b 1: | C3:4 D3:4 |\n",
    )
    .unwrap();
    let score = doc.score();
    let s = Schedule::new(score, &whole(), &Mix::default());
    let plays = score.parts().nth(1).unwrap().staves[0];
    assert!(
        s.onsets
            .iter()
            .all(|(_, e)| score.event_loc(*e).unwrap().staff == plays)
    );
}

#[test]
fn muting_and_soloing_choose_the_parts_heard() {
    let doc = score();
    let score = doc.score();
    let ids: Vec<_> = score.parts().map(|p| p.id).collect();
    let heard = |mix: &Mix| {
        let s = Schedule::new(score, &whole(), mix);
        let mut ch: Vec<u8> = notes(&s)
            .iter()
            .filter_map(|(_, m)| match m {
                Msg::NoteOn { channel, .. } => Some(*channel),
                _ => None,
            })
            .collect();
        ch.dedup();
        ch.sort();
        ch.dedup();
        ch
    };
    assert_eq!(heard(&Mix::default()), [0, 1]);
    let mut mix = Mix::default();
    mix.muted.insert(ids[0]);
    assert_eq!(heard(&mix), [1]);
    mix.solo.insert(ids[0]);
    assert_eq!(heard(&mix), [0], "a solo wins over a mute");
}

#[test]
fn the_sequencer_hands_out_what_is_due_and_then_finishes() {
    let doc = score();
    let s = Schedule::new(doc.score(), &whole(), &Mix::default());
    let mut seq = Sequencer::new(s);
    let mut got = Vec::new();
    seq.due(0.25, |m| got.push(m));
    assert_eq!(got.len(), 3, "two programs and the first C: {got:?}");
    seq.due(0.5, |m| got.push(m));
    assert_eq!(got.len(), 3, "the second C is due at 0.5, not before");
    seq.due(10.0, |m| got.push(m));
    assert!(!seq.finished(2.9));
    assert!(seq.finished(3.0));
    let mut silence = Vec::new();
    seq.silence(|m| silence.push(m));
    assert_eq!(
        silence,
        [
            Msg::AllNotesOff { channel: 0 },
            Msg::AllNotesOff { channel: 1 }
        ]
    );
    assert_eq!(
        Msg::Program {
            channel: 3,
            program: 40
        }
        .bytes()[..2],
        [0xC3, 40]
    );
}
