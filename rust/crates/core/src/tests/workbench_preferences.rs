//! Shared settings cases through the public command boundary.

use crate::execute_json;
use serde_json::{json, Value};

#[test]
fn workbench_preferences_match_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/workbench/preferences-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let request = json!({"command": fixture["command"], "payload": case["payload"]});
        let response: Value = serde_json::from_str(&execute_json(&request.to_string())).unwrap();
        if let Some(error) = case.get("error") {
            assert_eq!(response["ok"], false, "{}", case["name"]);
            assert_eq!(response["error"]["code"], *error, "{}", case["name"]);
        } else {
            assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
            assert_eq!(response["data"], case["expected"], "{}", case["name"]);
        }
    }
}
