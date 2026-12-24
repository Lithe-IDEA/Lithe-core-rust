//! `plugins.nativeExecution.resolve` against the shared fixture.

use serde_json::{json, Value};

#[test]
fn shared_native_execution_fixture_decides_where_a_library_runs() {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/plugins/native-execution.json"
    )))
    .unwrap();
    let resolve = |case: &Value| -> Value {
        let mut payload = case["request"].clone();
        payload["manifest"] = fixture["manifest"].clone();
        let request = json!({"command":"plugins.nativeExecution.resolve", "payload":payload});
        serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap()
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
