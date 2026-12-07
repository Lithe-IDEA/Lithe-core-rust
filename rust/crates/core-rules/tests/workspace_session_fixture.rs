//! Checks shared workspace session normalization and restore planning through the dispatch used by Core.

use lithe_core_rules::{execute, RuleErrorCode};
use serde_json::Value;

const FIXTURE: &str = include_str!("../../../fixtures/workbench/workspace-session-v1.json");

#[test]
fn shared_workspace_session_cases_match() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(fixture["version"], 1);
    for case in fixture["cases"].as_array().unwrap() {
        let command = case["command"].as_str().unwrap();
        let actual = execute(command, case["payload"].clone()).unwrap();
        assert_eq!(actual, case["expected"], "{}", case["name"]);
    }
}

#[test]
fn malformed_workspace_session_requests_are_rejected() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in fixture["errors"].as_array().unwrap() {
        let command = case["command"].as_str().unwrap();
        let error = execute(command, case["payload"].clone()).unwrap_err();
        assert_eq!(
            error.code,
            RuleErrorCode::InvalidRequest,
            "{}",
            case["name"]
        );
    }
}
