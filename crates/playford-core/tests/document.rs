mod common;

use common::*;
use playford_core::*;
use serde_json::json;

fn note_tx(beat: &str, pitch: &str) -> Transaction {
    Transaction::new(
        format!("write {pitch}"),
        vec![cmd(
            json!({"command": "write_event", "at": pos("Flute", 1, beat), "value": q(), "pitches": [pitch]}),
        )],
    )
}

#[test]
fn undo_and_redo_restore_exact_snapshots() {
    let mut doc = doc_with(&["Flute"], 1);
    let empty = doc.score().clone();
    doc.apply(&note_tx("1", "C5")).unwrap();
    let one = doc.score().clone();
    doc.apply(&note_tx("2", "D5")).unwrap();

    assert_eq!(doc.undo_label(), Some("write D5"));
    assert_eq!(doc.undo().unwrap(), "write D5");
    assert_eq!(doc.score(), &one);
    doc.undo().unwrap();
    assert_eq!(doc.score(), &empty);
    assert_eq!(doc.redo().unwrap(), "write C5");
    assert_eq!(doc.score(), &one);

    // A new change clears the redo stack.
    doc.apply(&note_tx("3", "E5")).unwrap();
    assert_eq!(doc.redo().unwrap_err().code, ErrorCode::NothingToRedo);
}

#[test]
fn undo_never_lets_ids_be_reused() {
    let mut doc = doc_with(&["Flute"], 1);
    let first = doc.apply(&note_tx("1", "C5")).unwrap().outputs[0].created[0];
    doc.undo().unwrap();
    let second = doc.apply(&note_tx("1", "C5")).unwrap().outputs[0].created[0];
    assert!(second.raw() > first.raw());
}

#[test]
fn default_labels_name_the_commands() {
    let mut doc = doc_with(&["Flute"], 1);
    doc.apply(&Transaction::single(cmd(
        json!({"command": "insert_measures", "count": 2}),
    )))
    .unwrap();
    assert_eq!(doc.undo_label(), Some("insert measures"));
}

#[test]
fn previews_do_not_change_the_score_until_accepted() {
    let mut doc = doc_with(&["Flute"], 1);
    let before = doc.score().clone();
    let a = doc.preview(&note_tx("1", "C5")).unwrap();
    let b = doc.preview(&note_tx("1", "G5")).unwrap();
    assert_eq!(doc.score(), &before);
    assert_eq!(doc.previews().count(), 2);
    assert_eq!(
        voice_text(&doc.get_preview(b).unwrap().score, "Flute", 1, 1),
        "G5:q r:q r:h"
    );

    // Accepting one alternative discards the others and is one undo step.
    doc.accept_preview(a).unwrap();
    assert_eq!(voice_text(doc.score(), "Flute", 1, 1), "C5:q r:q r:h");
    assert_eq!(doc.previews().count(), 0);
    assert_eq!(doc.accept_preview(b).unwrap_err().code, ErrorCode::NotFound);
    doc.undo().unwrap();
    assert_eq!(doc.score(), &before);
}

#[test]
fn stale_previews_cannot_be_accepted() {
    let mut doc = doc_with(&["Flute"], 1);
    let p = doc.preview(&note_tx("1", "C5")).unwrap();
    assert!(doc.is_current(p));
    doc.apply(&note_tx("3", "E5")).unwrap();
    assert!(!doc.is_current(p));
    assert_eq!(
        doc.accept_preview(p).unwrap_err().code,
        ErrorCode::StalePreview
    );
    doc.reject_preview(p).unwrap();
    assert_eq!(doc.previews().count(), 0);
}

#[test]
fn failed_previews_report_errors() {
    let mut doc = doc_with(&["Flute"], 1);
    doc.apply(&note_tx("1", "C5")).unwrap();
    let err = doc.preview(&note_tx("1", "D5")).unwrap_err();
    assert_eq!(err.code, ErrorCode::Occupied);
    assert_eq!(doc.previews().count(), 0);
}
