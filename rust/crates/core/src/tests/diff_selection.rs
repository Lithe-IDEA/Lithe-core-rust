//! End-to-end dispatcher checks for `diff.compareSelection`.

use serde_json::{json, Value};

fn execute(payload: Value) -> Value {
    serde_json::from_str(&crate::execute_json(
        &json!({"id": "sel", "command": "diff.compareSelection", "payload": payload}).to_string(),
    ))
    .expect("core response should parse")
}

#[test]
fn diff_compare_selection_dispatches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/diff/compare-selection-v1.json"
    )))
    .expect("compare-selection fixture should parse");
    for case in fixture["cases"].as_array().expect("cases") {
        let response = execute(case["request"].clone());
        assert_eq!(response["ok"], true, "case {}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "case {}", case["name"]);
    }
}

#[test]
fn diff_compare_selection_rejects_invalid_range_through_dispatcher() {
    let response = execute(json!({
        "oldText": "a\nb\n",
        "newText": "a\nb\n",
        "startLine": 0,
        "endLine": 1,
    }));
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"]["code"], "invalid_request");
}
