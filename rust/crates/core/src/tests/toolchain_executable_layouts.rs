//! Shared-fixture coverage for `toolchains.executableLayoutHome`. Every host asks Core which
//! installation root an executable path belongs to, so a divergence here is a cross-platform bug.

use serde_json::{json, Value};

#[test]
fn executable_layout_home_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/toolchains/executable-layout-home-v1.json"
    ))
    .unwrap();
    let cases = fixture["cases"]
        .as_array()
        .expect("fixture should list cases");
    assert!(!cases.is_empty(), "executable layout fixture has no cases");
    for case in cases {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command": "toolchains.executableLayoutHome", "payload": case["request"]})
                .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"]["home"], case["home"], "{}", case["name"]);
    }
}

#[test]
fn executable_layout_home_rejects_malformed_requests() {
    let layouts = json!([{"path": "bin/cc"}]);
    for payload in [
        json!({"layouts": layouts, "platform": "linux", "caseSensitive": true}),
        json!({"executable": "/opt/bin/cc", "platform": "linux", "caseSensitive": true}),
        json!({"executable": "/opt/bin/cc", "layouts": layouts, "caseSensitive": true}),
        json!({"executable": "/opt/bin/cc", "layouts": layouts, "platform": "solaris", "caseSensitive": true}),
        json!({"executable": "", "layouts": layouts, "platform": "linux", "caseSensitive": true}),
        json!({"executable": "/opt/bin/cc", "layouts": layouts, "platform": "linux", "caseSensitive": "yes"}),
        json!({"executable": "/opt/bin/cc", "layouts": layouts, "platform": "linux", "caseSensitive": true, "extra": 1}),
    ] {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command": "toolchains.executableLayoutHome", "payload": payload}).to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], false, "{payload}: {response}");
        assert_eq!(response["error"]["code"], "invalid_request", "{payload}");
    }
}
