//! The command schema is the AI tool definition set (DESIGN §4.1). A snapshot makes
//! every change to it visible in review.

use playford_core::{command_schema, diff_schema, transaction_schema};
use serde_json::Value;

/// The schema with every object's keys sorted, so the snapshot does not depend on
/// whether another crate in the build turned on serde_json's `preserve_order`.
fn sorted(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut pairs: Vec<_> = m.into_iter().collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(pairs.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted).collect()),
        other => other,
    }
}

#[test]
fn command_schema_snapshot() {
    insta::assert_json_snapshot!(
        "command_schema",
        sorted(serde_json::to_value(command_schema()).unwrap())
    );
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
        "set_check_groups",
        "set_part",
    ] {
        assert!(
            schema.contains(&format!("\"{name}\"")),
            "schema is missing {name}"
        );
    }
}

#[test]
fn diff_schema_snapshot() {
    insta::assert_json_snapshot!(
        "diff_schema",
        sorted(serde_json::to_value(diff_schema()).unwrap())
    );
}
