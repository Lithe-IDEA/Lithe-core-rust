//! Workbench metadata must remain reachable through the public JSON dispatcher.

use serde_json::{json, Value};

#[test]
fn workbench_keymap_dispatches_and_rejects_invalid_requests() {
    for platform in ["macos", "windows", "linux"] {
        let request = json!({"id":"keymap", "command":"keymap.workbenchActions", "payload": {
            "platform":platform, "debug":{"active":true, "state":"running", "threadResumed":false}
        }});
        let response: Value =
            serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap();
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(
            response["data"]["enabledDebugActions"],
            json!(["debug.pause", "debug.stop"])
        );
        assert_eq!(
            response["data"]["ideaActions"]["GotoFile"],
            "search.everywhere"
        );
    }
    for payload in [
        json!({}),
        json!({"platform":"unknown"}),
        json!({"platform":"macos", "extra":true}),
    ] {
        let request =
            json!({"id":"keymap", "command":"keymap.workbenchActions", "payload":payload});
        let response: Value =
            serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap();
        assert_eq!(response["ok"], false, "{response}");
        assert_eq!(response["error"]["code"], "invalid_request");
    }
}
