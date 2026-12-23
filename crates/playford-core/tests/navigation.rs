//! Navigation, the caret and descriptions (DESIGN §8) on random scores: every event
//! can be reached, moves land where they say, and every description succeeds.

mod common;

use common::edits::*;
use playford_core::*;
use proptest::prelude::*;

/// Every (staff, voice) used anywhere, with its events in time order.
fn voices(score: &Score) -> Vec<((StaffId, u8), Vec<EventId>)> {
    let mut out: Vec<((StaffId, u8), Vec<EventId>)> = Vec::new();
    for staff in score.staves() {
        for v in 1..=MAX_VOICES {
            let events: Vec<EventId> = score
                .measures()
                .filter_map(|m| score.voice(staff.id, m.id, v))
                .flat_map(|evs| evs.iter().copied())
                .collect();
            if !events.is_empty() {
                out.push(((staff.id, v), events));
            }
        }
    }
    out
}

fn span(score: &Score, e: EventId) -> (usize, Fraction, Fraction) {
    let (i, start) = score.event_time(e).unwrap();
    (
        i,
        start,
        start + score.event_duration(score.event(e).unwrap()),
    )
}

fn check(score: &Score) -> Result<(), TestCaseError> {
    for ((staff, voice), events) in voices(score) {
        // Next from the first event visits the whole voice in order; Previous undoes it.
        let mut walked = vec![events[0]];
        while let Some(n) = navigate(score, *walked.last().unwrap(), Move::Next) {
            prop_assert!(
                walked.len() <= events.len(),
                "Next loops in {staff} voice {voice}"
            );
            walked.push(n);
        }
        prop_assert_eq!(&walked, &events);
        let mut back = vec![*events.last().unwrap()];
        while let Some(p) = navigate(score, *back.last().unwrap(), Move::Previous) {
            prop_assert!(back.len() <= events.len());
            back.push(p);
        }
        back.reverse();
        prop_assert_eq!(&back, &events);
        prop_assert_eq!(
            navigate(score, events[1.min(events.len() - 1)], Move::ScoreStart),
            Some(events[0])
        );
        prop_assert_eq!(
            navigate(score, events[0], Move::ScoreEnd),
            events.last().copied()
        );

        for &e in &events {
            let (i, start, end) = span(score, e);
            for m in Move::ALL {
                let Some(to) = navigate(score, e, m) else {
                    continue;
                };
                prop_assert!(score.event(to).is_some());
                let (ti, ts, te) = span(score, to);
                let loc = score.event_loc(to).unwrap();
                match m {
                    // Moves to the same moment land on the event sounding then.
                    Move::StaffDown
                    | Move::StaffUp
                    | Move::PartDown
                    | Move::PartUp
                    | Move::NextVoice
                    | Move::PreviousVoice => {
                        prop_assert_eq!(ti, i);
                        prop_assert!(
                            ts <= start && start < te,
                            "{:?} from {} missed the moment",
                            m,
                            e
                        );
                        prop_assert!(loc.staff != staff || loc.voice != voice);
                    }
                    Move::NextBar | Move::PreviousBar => {
                        prop_assert_eq!(
                            ti as i64 - i as i64,
                            if m == Move::NextBar { 1 } else { -1 }
                        );
                        prop_assert!(ts.is_zero() && loc.staff == staff);
                    }
                    Move::BarStart | Move::BarEnd => {
                        prop_assert_eq!(ti, i);
                        prop_assert_eq!(loc.voice, voice);
                    }
                    _ => prop_assert!(loc.staff == staff && loc.voice == voice),
                }
            }

            // The caret after an event is at the next event of the voice, when the
            // voice goes on without a gap.
            let after = Caret::after_event(score, e).unwrap();
            prop_assert!(after.is_valid(score));
            let at = Caret::at_event(score, e).unwrap();
            prop_assert_eq!(at.event(score).map(|x| x.0), Some(e));
            if let Some(n) = score.next_in_voice(e) {
                prop_assert_eq!(Some(after), Caret::at_event(score, n));
            } else if i + 1 == score.measure_count() {
                prop_assert!(after.is_at_end(score));
            }
            let len = end - start;
            prop_assert_eq!(after.retreat(score, len), Some(at));
        }
    }

    // Every description succeeds and says something, whatever is described.
    let opts = [
        DescribeOptions::default(),
        DescribeOptions {
            verbosity: Verbosity::Full,
            pitch: PitchSpelling::Concert,
        },
    ];
    let all: Vec<EventId> = voices(score).into_iter().flat_map(|(_, e)| e).collect();
    for o in opts {
        prop_assert!(!describe(score, &Target::Score, o).unwrap().is_empty());
        let mut prev: Option<EventDescription> = None;
        for &e in &all {
            let d = describe_event(score, e, o).unwrap();
            for v in [Verbosity::Brief, Verbosity::Full] {
                prop_assert!(!d.text(v, None).is_empty());
                prop_assert!(!d.text(v, prev.as_ref()).is_empty());
            }
            for n in score.event(e).unwrap().notes() {
                let r = describe(score, &Target::Note { note: n.id }, o);
                prop_assert!(r.is_ok(), "{:?}", r);
            }
            let caret = Caret::at_event(score, e).unwrap();
            let r = describe(score, &Target::Caret { caret }, o);
            prop_assert!(r.is_ok(), "{:?}", r);
            prev = Some(d);
        }
        let ms: Vec<MeasureId> = score.measures().map(|m| m.id).collect();
        for (k, &m) in ms.iter().enumerate() {
            let r = describe(
                score,
                &Target::Bars {
                    staves: vec![],
                    first: m,
                    last: m,
                },
                o,
            );
            prop_assert!(r.is_ok(), "{:?}", r);
            let last = ms[(k + 2).min(ms.len() - 1)];
            let r = describe(
                score,
                &Target::Bars {
                    staves: vec![],
                    first: m,
                    last,
                },
                o,
            );
            prop_assert!(r.is_ok(), "{:?}", r);
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    #[test]
    fn every_event_can_be_reached_and_described(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        check(doc.score())?;
    }

    /// Every change, and every change from the empty score to the result, can be said in
    /// words, briefly and in full, and the full version says more.
    #[test]
    fn every_change_can_be_described(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        let first = doc.score().clone();
        for op in &ops {
            let before = doc.score().clone();
            if let Some(tx) = to_transaction(doc.score(), op)
                && doc.apply(&tx).is_ok()
            {
                say_both(&before, doc.score())?;
            }
        }
        say_both(&first, doc.score())?;
    }
}

fn say_both(before: &Score, after: &Score) -> Result<(), TestCaseError> {
    let d = diff(before, after);
    let brief = describe_diff(before, after, &d, DescribeOptions::default());
    let full = describe_diff(
        before,
        after,
        &d,
        DescribeOptions {
            verbosity: Verbosity::Full,
            pitch: PitchSpelling::Concert,
        },
    );
    if d.is_empty() {
        prop_assert_eq!(&brief, "No changes.");
    } else {
        prop_assert!(
            brief.starts_with("This ") && brief.ends_with('.'),
            "{}",
            brief
        );
        prop_assert!(
            full.starts_with(&brief) && full.len() > brief.len(),
            "{}",
            full
        );
    }
    Ok(())
}
