//! The command schema is the AI tool definition set (DESIGN §4.1). A snapshot makes
//! every change to it visible in review.

use playford_core::{command_schema, diff_schema, transaction_schema};

#[test]
fn command_schema_snapshot() {
    insta::assert_json_snapshot!("command_schema", command_schema());
}

#[test]
fn transaction_schema_includes_every_command() {
    let schema = transaction_schema().to_string();
    for name in [
        "set_metadata",
        "add_part",
        "remove_part",
        "insert_measures",
        "remove_measures",
        "set_time_signature",
        "set_key_signature",
        "set_measure_kind",
        "write_event",
        "set_duration",
        "set_pitch",
        "add_note",
        "remove_note",
        "delete_event",
        "tie",
        "untie",
        "remove_voice",
        "create_tuplet",
        "remove_tuplet",
    ] {
        assert!(
            schema.contains(&format!("\"{name}\"")),
            "schema is missing {name}"
        );
    }
}

#[test]
fn diff_schema_snapshot() {
    insta::assert_json_snapshot!("diff_schema", diff_schema());
}
