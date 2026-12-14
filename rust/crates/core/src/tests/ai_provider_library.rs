//! End-to-end JSON dispatcher tests for `ai.providerProbe.*`,
//! `ai.providerModels.families` and `aiProviders.*`.

use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

fn run(command: &str, payload: Value, user: bool) -> Value {
    let mut request = json!({ "id": "provider-library", "command": command, "payload": payload });
    if user {
        request["origin"] = json!({ "source": "user" });
    }
    serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap()
}

#[test]
fn provider_probe_and_global_provider_commands_dispatch_through_core_json() {
    let plan = run(
        "ai.providerProbe.plan",
        json!({
            "protocol": "responses",
            "baseUrl": "https://api.example.com/v1",
            "probe": "testModel",
            "model": "gpt-5"
        }),
        true,
    );
    assert_eq!(plan["ok"], true, "{plan}");
    assert_eq!(plan["data"]["url"], "https://api.example.com/v1/responses");

    let detect = run(
        "ai.providerProbe.detect",
        json!({ "baseUrl": "https://api.example.com/v1", "model": "gpt-5" }),
        true,
    );
    assert_eq!(detect["ok"], true, "{detect}");
    assert_eq!(detect["data"]["candidates"].as_array().unwrap().len(), 4);

    let decode = run(
        "ai.providerProbe.decode",
        json!({
            "protocol": "responses",
            "probe": "testModel",
            "status": 200,
            "body": "{\"output\":[]}",
            "durationMs": 42
        }),
        true,
    );
    assert_eq!(decode["ok"], true, "{decode}");
    assert_eq!(decode["data"]["result"]["category"], "ok");

    let icons = run(
        "ai.providerProbe.iconCandidates",
        json!({ "baseUrl": "https://api.example.com/v1" }),
        true,
    );
    assert_eq!(icons["ok"], true, "{icons}");
    assert_eq!(
        icons["data"]["urls"][0],
        "https://example.com/apple-touch-icon.png"
    );

    let families = run(
        "ai.providerModels.families",
        json!({ "models": ["gpt-4.1", "gpt-5"] }),
        true,
    );
    assert_eq!(families["ok"], true, "{families}");
    assert_eq!(families["data"]["families"][0]["models"][0], "gpt-5");

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "lithe-core-ai-providers-{}-{stamp}",
        std::process::id()
    ));
    let _cleanup = TempCleanup(root.clone());

    let configured = run(
        "agentLibrary.configure",
        json!({
            "directory": root.join("library").to_string_lossy(),
            "userHome": root.join("home").to_string_lossy()
        }),
        false,
    );
    assert_eq!(configured["ok"], true, "{configured}");

    let provider = json!({
        "id": "my-relay",
        "name": "My Relay",
        "baseUrl": "https://api.example.com/v1",
        "protocol": "responses"
    });
    let refused = run("aiProviders.save", json!({ "provider": provider }), false);
    assert_eq!(refused["ok"], false);
    assert_eq!(
        refused["error"]["details"],
        "aiProviders.userActionRequired"
    );

    let saved = run("aiProviders.save", json!({ "provider": provider }), true);
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(saved["data"]["providers"][0]["id"], "my-relay");

    let listed = run("aiProviders.list", json!({}), false);
    assert_eq!(listed["ok"], true, "{listed}");
    assert_eq!(listed["data"]["providers"].as_array().unwrap().len(), 1);

    let reordered = run("aiProviders.reorder", json!({ "ids": ["my-relay"] }), true);
    assert_eq!(reordered["ok"], true, "{reordered}");

    let removed = run("aiProviders.remove", json!({ "id": "my-relay" }), true);
    assert_eq!(removed["ok"], true, "{removed}");
    assert_eq!(removed["data"]["providers"], json!([]));
}

struct TempCleanup(std::path::PathBuf);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
