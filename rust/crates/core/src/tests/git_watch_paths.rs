//! Shared-fixture coverage for `git.classifyMetadataEffects` and
//! `git.classifyWorkspacePaths`. Every host asks Core what a watched path can
//! change, so a divergence here is a cross-platform bug.

use serde_json::{json, Value};

#[test]
fn watch_path_classification_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/git/watch-path-classification-v1.json"
    ))
    .unwrap();
    let cases = fixture["cases"]
        .as_array()
        .expect("fixture should list cases");
    assert!(!cases.is_empty(), "watch path fixture has no cases");
    for case in cases {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command": case["command"], "payload": case["request"]}).to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["response"], "{}", case["name"]);
    }
}

#[test]
fn watch_path_classification_rejects_malformed_requests() {
    let context = json!({"gitDirectory": "/w/main/.git"});
    let too_many_paths = vec!["/w/main/.git/HEAD"; lithe_git::MAX_WATCH_PATHS + 1];
    let too_many_repositories = vec!["sub"; lithe_git::MAX_WATCH_REPOSITORIES + 1];
    for (command, payload) in [
        (
            "git.classifyMetadataEffects",
            json!({"paths": ["/w/main/.git/HEAD"]}),
        ),
        (
            "git.classifyMetadataEffects",
            json!({"context": context, "paths": []}),
        ),
        (
            "git.classifyMetadataEffects",
            json!({"context": context, "paths": ["/w/main/.git/HEAD"], "platform": "auto"}),
        ),
        (
            "git.classifyMetadataEffects",
            json!({"context": context, "paths": [""], "platform": "posix"}),
        ),
        (
            "git.classifyMetadataEffects",
            json!({"context": {"gitDirectory": ""}, "paths": [], "platform": "posix"}),
        ),
        (
            "git.classifyMetadataEffects",
            json!({"context": context, "paths": too_many_paths, "platform": "posix"}),
        ),
        (
            "git.classifyMetadataEffects",
            json!({"context": context, "paths": [], "platform": "posix", "extra": 1}),
        ),
        ("git.classifyWorkspacePaths", json!({"paths": ["src"]})),
        (
            "git.classifyWorkspacePaths",
            json!({"paths": [], "platform": "auto"}),
        ),
        (
            "git.classifyWorkspacePaths",
            json!({"paths": too_many_paths, "platform": "posix"}),
        ),
        (
            "git.classifyWorkspacePaths",
            json!({"paths": [], "repositories": too_many_repositories, "platform": "posix"}),
        ),
        (
            "git.classifyWorkspacePaths",
            json!({"paths": [], "platform": "posix", "extra": 1}),
        ),
    ] {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command": command, "payload": payload}).to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], false, "{command} {payload}: {response}");
        assert_eq!(
            response["error"]["code"], "invalid_request",
            "{command} {payload}"
        );
    }
}
