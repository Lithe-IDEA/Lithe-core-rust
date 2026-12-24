//! `plugins.nativeExecution.*` against the shared fixture.

use serde_json::{json, Value};

fn fixture() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/native-execution.json"
    )))
    .unwrap()
}

fn call(command: &str, request: &Value, manifest: &Value) -> Value {
    let mut payload = request.clone();
    payload["manifest"] = manifest.clone();
    let request = json!({"command":command, "payload":payload});
    serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap()
}

#[test]
fn shared_native_execution_fixture_decides_where_a_library_runs() {
    let fixture = fixture();
    let resolve = |case: &Value| {
        call(
            "plugins.nativeExecution.resolve",
            &case["request"],
            &fixture["manifest"],
        )
    };
    for case in fixture["cases"].as_array().unwrap() {
        let response = resolve(case);
        assert_eq!(response["ok"], true, "case {}: {response}", case["name"]);
        let Some(rejected) = case.get("rejected") else {
            assert_eq!(response["data"], case["response"], "case {}", case["name"]);
            continue;
        };
        let data = &response["data"];
        assert_eq!(data["status"], "rejected", "case {}: {data}", case["name"]);
        assert!(data.get("execution").is_none(), "case {}", case["name"]);
        for key in ["code", "field"] {
            assert_eq!(data["error"][key], rejected[key], "case {}", case["name"]);
        }
    }
    for case in fixture["invalid"].as_array().unwrap() {
        let response = resolve(case);
        assert_eq!(
            response["error"]["code"], "invalid_request",
            "case {}: {response}",
            case["name"]
        );
    }
}

#[test]
fn shared_native_execution_fixture_lists_the_modes_a_user_can_choose() {
    let fixture = fixture();
    let command = "plugins.nativeExecution.options";
    for case in fixture["options"].as_array().unwrap() {
        let manifest = &fixture[case["manifest"].as_str().unwrap()];
        let response = call(command, &case["request"], manifest);
        assert_eq!(response["data"], case["response"], "case {}", case["name"]);
    }
    let response = call(command, &json!({}), &fixture["terminalManifest"]);
    assert_eq!(response["error"]["code"], "invalid_request", "{response}");
}
