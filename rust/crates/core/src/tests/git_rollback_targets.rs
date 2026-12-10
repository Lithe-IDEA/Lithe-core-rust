//! `git.rollbackTargets` against the shared fixture.

use serde_json::{json, Value};

fn call(payload: Value) -> Value {
    serde_json::from_str(&crate::execute_json(
        &json!({"id":"rollback-targets", "command":"git.rollbackTargets", "payload":payload})
            .to_string(),
    ))
    .unwrap()
}

#[test]
fn shared_fixture_cases_pick_the_rollback_scope() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/git/rollback-targets-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let response = call(case["request"].clone());
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(
            response["data"]["indices"], case["indices"],
            "{}",
            case["name"]
        );
    }
    for case in fixture["invalid"].as_array().unwrap() {
        let response = call(case["request"].clone());
        assert_eq!(response["ok"], false, "{}", case["name"]);
        assert_eq!(
            response["error"]["code"], "invalid_request",
            "{}",
            case["name"]
        );
    }
}

#[test]
fn bare_root_slash_selection_does_not_match_unrelated_changes() {
    let response = call(json!({
        "changes": [{ "path": "a.go" }, { "path": "b.go" }],
        "selection": { "marked": ["/", "a.go"] }
    }));
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["data"]["indices"], json!([0]));
}
