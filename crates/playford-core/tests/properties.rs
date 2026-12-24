//! Property tests (DESIGN §3.5): random command sequences never leave the score
//! invalid, failed commands change nothing, and undo/redo replay exact snapshots.

mod common;

use common::edits::*;
use playford_core::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn random_edits_keep_the_score_valid_and_undoable(ops in prop::collection::vec(op_strategy(), 1..60)) {
        let mut doc = start();
        // Model of the undo history: the scores undo should return to, and redo targets.
        let mut undo_model: Vec<Score> = Vec::new();
        let mut redo_model: Vec<Score> = Vec::new();

        for op in &ops {
            match op {
                Op::Undo => {
                    if doc.can_undo() && !undo_model.is_empty() {
                        let current = doc.score().clone();
                        doc.undo().unwrap();
                        prop_assert_eq!(doc.score(), &undo_model.pop().unwrap());
                        redo_model.push(current);
                    }
                }
                Op::Redo => {
                    if let Some(expected) = redo_model.pop() {
                        let current = doc.score().clone();
                        doc.redo().unwrap();
                        prop_assert_eq!(doc.score(), &expected);
                        undo_model.push(current);
                    }
                }
                _ => {
                    let Some(tx) = to_transaction(doc.score(), op) else { continue };
                    let before = doc.score().clone();
                    match doc.apply(&tx) {
                        Ok(_) => {
                            // The diff is symmetric: what one direction adds, the other removes.
                            let forward = diff(&before, doc.score()).counts();
                            let backward = diff(doc.score(), &before).counts();
                            for (add, remove) in [("events_added", "events_removed"), ("parts_added", "parts_removed"),
                                ("measures_added", "measures_removed"), ("tuplets_added", "tuplets_removed"),
                                ("harmony_added", "harmony_removed")] {
                                prop_assert_eq!(forward.get(add), backward.get(remove));
                                prop_assert_eq!(forward.get(remove), backward.get(add));
                            }
                            prop_assert_eq!(forward.get("events_changed"), backward.get("events_changed"));
                            undo_model.push(before);
                            redo_model.clear();
                        }
                        Err(e) => {
                            prop_assert!(e.code != ErrorCode::Internal, "internal error on {:?}: {}", tx, e);
                            prop_assert_eq!(doc.score(), &before, "failed command changed the score");
                        }
                    }
                }
            }
            let problems = validate(doc.score());
            prop_assert!(problems.is_empty(), "invalid after {:?}: {:?}", op, problems);
            prop_assert!(doc.score().max_id() < doc.next_id());
            let messy = unnormalized_voices(doc.score());
            prop_assert!(messy.is_empty(), "rests not grouped after {:?}: {:?}", op, messy);
        }

        // Undo everything this test did, then redo it all.
        let end = doc.score().clone();
        let mut undone = 0;
        while !undo_model.is_empty() {
            doc.undo().unwrap();
            undo_model.pop();
            undone += 1;
        }
        let fresh = start();
        prop_assert_eq!(doc.score(), fresh.score());
        for _ in 0..undone {
            doc.redo().unwrap();
        }
        prop_assert_eq!(doc.score(), &end);
    }
}
