//! Verifies shared workspace-query projection, document-check, filter and paging rules.

use lithe_core_rules::{execute, RuleErrorCode};
use serde_json::{json, Value};

const FIXTURE: &str = include_str!("../../../fixtures/workbench/workspace-query-v1.json");

#[test]
fn shared_workspace_query_cases_match() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(fixture["version"], 1);
    for case in fixture["cases"].as_array().unwrap() {
        let command = case["command"].as_str().unwrap();
        let actual = execute(command, case["payload"].clone()).unwrap();
        assert_eq!(actual, case["expected"], "{}", case["name"]);
    }
}

#[test]
fn malformed_workspace_query_requests_are_rejected() {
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

#[test]
fn output_filter_and_paging_preserve_utf8_boundaries_within_32kib() {
    let repeated_cjk = "编译错误:".to_owned() + &"错".repeat(12_000);
    let filtered = execute(
        "workbench.workspaceQuery.filterOutput",
        json!({"lines": [repeated_cjk], "level": "error"}),
    )
    .unwrap();
    assert_eq!(filtered["truncated"], true);
    let text = filtered["output"].as_str().unwrap();
    assert!(text.len() <= 32 * 1024);
    assert!(text.ends_with('\n'));

    // Multi-byte UTF-8 sequence straddling the 32768-byte page boundary must never split a scalar.
    let prefix = "a".repeat(32_766);
    let full = format!("{prefix}中world");
    let first = execute(
        "workbench.workspaceQuery.pageOutput",
        json!({"operationID": "op-utf8", "output": full}),
    )
    .unwrap();
    assert_eq!(first["reset"], false);
    assert_eq!(first["hasMore"], true);
    assert_eq!(first["output"].as_str().unwrap().len(), 32_766);

    let second = execute(
        "workbench.workspaceQuery.pageOutput",
        json!({"operationID": "op-utf8", "output": full, "cursor": first["nextCursor"]}),
    )
    .unwrap();
    assert_eq!(second["reset"], false);
    assert_eq!(second["hasMore"], false);
    assert_eq!(second["output"], "中world");
}

#[test]
fn project_enforces_32kib_json_budget_and_check_never_claims_clean_on_zero_version() {
    let big_message = "x".repeat(4_000);
    let items: Vec<Value> = (0..12)
        .map(|i| {
            json!({
                "path": "src/App.java",
                "line": i,
                "column": 0,
                "severity": 1,
                "message": big_message,
            })
        })
        .collect();
    let projected = execute(
        "workbench.workspaceQuery.project",
        json!({"kind": "diagnostics", "available": true, "limit": 100, "items": items}),
    )
    .unwrap();
    assert_eq!(projected["truncated"], true);
    let count = projected["diagnostics"].as_array().unwrap().len();
    assert!(count > 0 && count < 12, "projected count = {count}");

    let zero_version = execute(
        "workbench.workspaceQuery.checkDocument",
        json!({
            "path": "src/App.java",
            "available": true,
            "diskMatches": true,
            "documentVersion": 0,
            "diagnosticVersion": 0,
            "items": []
        }),
    )
    .unwrap();
    assert_eq!(zero_version["state"], "checking");
    assert_eq!(zero_version["verified"], false);
}
