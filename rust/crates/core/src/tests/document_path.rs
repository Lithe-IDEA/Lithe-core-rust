//! Shared-fixture coverage for `lsp.documentPath`. Every platform host resolves
//! the URIs a language server names through this one rule, so a divergence
//! here is a cross-platform bug.

use serde_json::{json, Value};

#[test]
fn document_path_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/lsp/document-path-v1.json"
    ))
    .unwrap();
    let cases = fixture["cases"]
        .as_array()
        .expect("fixture should list cases");
    assert!(!cases.is_empty(), "document path fixture has no cases");
    for case in cases {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command": "lsp.documentPath", "payload": case["request"]}).to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["response"], "{}", case["name"]);
    }
}

#[test]
fn document_path_rejects_malformed_requests() {
    let too_many = vec!["file:///a"; lithe_document_uri::MAX_DOCUMENT_PATH_URIS + 1];
    for payload in [
        json!({"uris": []}),
        json!({"platform": "posix"}),
        json!({"uris": [], "platform": "auto"}),
        json!({"uris": ["file:///a"], "platform": "posix", "extra": 1}),
        json!({"uris": "file:///a", "platform": "posix"}),
        json!({"uris": too_many, "platform": "posix"}),
    ] {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command": "lsp.documentPath", "payload": payload}).to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], false, "{payload}: {response}");
        assert_eq!(response["error"]["code"], "invalid_request", "{payload}");
    }
}
