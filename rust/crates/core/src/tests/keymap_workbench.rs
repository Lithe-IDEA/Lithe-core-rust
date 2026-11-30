//! Workbench metadata must remain reachable through the public JSON dispatcher
//! and match the shared contract vectors.

use serde_json::{json, Value};

#[test]
fn workbench_keymap_dispatches_and_matches_shared_fixtures() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/keymap/workbench-actions-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let request = json!({
            "id": "keymap",
            "command": "keymap.workbenchActions",
            "payload": case["request"]
        });
        let response: Value =
            serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap();
        assert_eq!(response["id"], "keymap", "{name}");
        if let Some(error_code) = case["errorCode"].as_str() {
            assert_eq!(response["ok"], false, "{name}: {response}");
            assert_eq!(response["error"]["code"], error_code, "{name}");
            assert!(response.get("data").is_none(), "{name}: {response}");
        } else {
            assert_eq!(response["ok"], true, "{name}: {response}");
            assert_eq!(response["data"], case["expected"], "{name}");
        }
    }
}
