//! Verifies shared workspace-query fixtures through the public Core JSON command envelope.

use crate::execute_json;
use serde_json::{json, Value};

#[test]
fn workspace_query_fixture_crosses_the_core_dispatch() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/workbench/workspace-query-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let response: Value = serde_json::from_str(&execute_json(
            &json!({
                "id": "workspace-query-fixture",
                "command": case["command"],
                "payload": case["payload"]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "{}", case["name"]);
    }
    for case in fixture["errors"].as_array().unwrap() {
        let response: Value = serde_json::from_str(&execute_json(
            &json!({
                "id": "workspace-query-invalid-fixture",
                "command": case["command"],
                "payload": case["payload"]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], false, "{}", case["name"]);
        assert_eq!(response["error"]["code"], case["error"], "{}", case["name"]);
    }
}
