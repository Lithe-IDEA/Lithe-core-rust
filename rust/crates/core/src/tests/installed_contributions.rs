//! `plugins.installed.contributions` against the shared contribution catalog
//! fixture, which the desktop host's binding also runs.

use serde_json::{json, Value};

fn contributions(request: &Value) -> Value {
    serde_json::from_str(&crate::execute_json(
        &json!({"command":"plugins.installed.contributions", "payload":request}).to_string(),
    ))
    .unwrap()
}

#[test]
fn shared_contribution_catalog_fixture_projects_every_case() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/installed-contributions.json"
    )))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let response = contributions(&case["request"]);
        assert_eq!(response["ok"], true, "case {}: {response}", case["name"]);
        assert_eq!(response["data"], case["response"], "case {}", case["name"]);
    }
    for case in fixture["invalid"].as_array().unwrap() {
        let response = contributions(&case["request"]);
        assert_eq!(response["ok"], false, "case {}: {response}", case["name"]);
        assert_eq!(
            response["error"]["code"], "invalid_request",
            "case {}",
            case["name"]
        );
    }
}

#[test]
fn more_plugins_than_the_limit_are_refused() {
    let plugins: Vec<Value> = (0..4097)
        .map(|index| json!({"pluginID": format!("dev.lithe.test.p{index}"), "manifest": null}))
        .collect();
    let response = contributions(&json!({ "plugins": plugins }));
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(response["error"]["code"], "invalid_request");
}
