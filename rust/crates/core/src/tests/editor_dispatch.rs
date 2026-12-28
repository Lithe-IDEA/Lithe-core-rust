//! The `editor.*` commands through the JSON dispatcher: shared fixtures for
//! navigation input, text edit plans, navigation history, rainbow coloring,
//! default folding and the file tab limit.

use serde_json::{json, Value};

#[test]
fn malformed_rainbow_palettes_record_a_private_fallback_fact_per_theme() {
    let (response, facts) = lithe_diagnostics::core_events::capture::run(false, || {
        crate::execute_json(
            &json!({"command":"editor.preferences.resolve","payload":{
                "rainbowLightColors":["private-invalid-color"],
                "rainbowDarkColors":[],"lineNumbers":false,"futureOption":true
            }})
            .to_string(),
        )
    });
    let response: Value = serde_json::from_str(&response).unwrap();
    assert_eq!(response["ok"], true);
    assert_eq!(response["data"]["lineNumbers"], false);
    let fallbacks: Vec<_> = facts
        .iter()
        .filter(|fact| fact.event == "editor.preferences.palette_fallback_selected")
        .collect();
    assert_eq!(fallbacks.len(), 2);
    for (fact, theme) in fallbacks.iter().zip(["light", "dark"]) {
        assert_eq!(fact.level, lithe_diagnostics::record::LogLevel::Warn);
        assert_eq!(fact.fields["palette"], theme);
        assert_eq!(fact.fields["reason"], "invalid_palette");
        assert_eq!(fact.fields.len(), 2);
    }
    let (_, facts) = lithe_diagnostics::core_events::capture::run(false, || {
        crate::execute_json(
            &json!({"command":"editor.preferences.resolve","payload":{}}).to_string(),
        )
    });
    assert!(facts
        .iter()
        .all(|fact| fact.event != "editor.preferences.palette_fallback_selected"));
}

#[test]
fn rainbow_brackets_match_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/rainbow-brackets-v1.json"
    ))
    .unwrap();
    assert_eq!(
        fixture["maxBrackets"],
        lithe_editor::rainbow_brackets::MAX_BRACKETS
    );
    assert_command_fixture(&fixture);
}

#[test]
fn rainbow_variables_match_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/rainbow-variables-v1.json"
    ))
    .unwrap();
    assert_eq!(
        fixture["maxVariables"],
        lithe_editor::rainbow_variables::MAX_VARIABLES
    );
    assert_eq!(
        fixture["maxNameBytes"],
        lithe_editor::rainbow_variables::MAX_NAME_BYTES
    );
    assert_command_fixture(&fixture);
}

#[test]
fn default_folding_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/default-folding-v1.json"
    ))
    .unwrap();
    assert_eq!(
        fixture["maxRanges"],
        lithe_editor::default_folding::MAX_RANGES
    );
    assert_eq!(
        fixture["maxSymbols"],
        lithe_editor::default_folding::MAX_SYMBOLS
    );
    assert_eq!(
        fixture["maxVisibleLines"],
        lithe_editor::default_folding::MAX_VISIBLE_LINES
    );
    assert_command_fixture(&fixture);
}

#[test]
fn tab_limit_resolve_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/tab-limit-resolve-v1.json"
    ))
    .unwrap();
    assert_eq!(
        fixture["defaultLimit"],
        lithe_editor::tab_limit::DEFAULT_LIMIT
    );
    assert_command_fixture(&fixture);
}

#[test]
fn tab_limit_plan_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/tab-limit-plan-v1.json"
    ))
    .unwrap();
    assert_eq!(
        fixture["maxDocuments"],
        lithe_editor::tab_limit::MAX_DOCUMENTS
    );
    assert_command_fixture(&fixture);
}

/// Runs each case of a `{command, cases:[{payload, expected|expectedError}]}`
/// fixture through the JSON dispatcher. A case naming a `document` starts from
/// that entry of the fixture's `documents` (without its description), and its
/// own payload fields replace the document's.
fn assert_command_fixture(fixture: &Value) {
    for case in fixture["cases"].as_array().unwrap() {
        let payload = match case["document"].as_str() {
            Some(name) => {
                let mut document = fixture["documents"][name].clone();
                let fields = document.as_object_mut().unwrap();
                fields.remove("description");
                for (key, value) in case["payload"].as_object().unwrap() {
                    fields.insert(key.clone(), value.clone());
                }
                document
            }
            None => case["payload"].clone(),
        };
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command": fixture["command"], "payload": payload}).to_string(),
        ))
        .unwrap();
        if let Some(code) = case.get("expectedError") {
            assert_eq!(response["ok"], false, "{}: {response}", case["name"]);
            assert_eq!(response["error"]["code"], *code, "{}", case["name"]);
        } else {
            assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
            assert_eq!(response["data"], case["expected"], "{}", case["name"]);
        }
    }
}

#[test]
fn navigation_input_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/navigation-input-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command":"editor.parseNavigationInput", "payload":{"text":case["input"]}})
                .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(
            response["data"]["target"], case["target"],
            "{}",
            case["name"]
        );
    }
}

/// Plugin edit plans follow the shared fixture, and applying a plan's
/// document-separator text in reverse order yields the fixture's result.
#[test]
fn text_edit_plan_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/text-edit-plan-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut payload = json!({"text": case["text"], "edits": case["edits"]});
        if let Some(positions) = case.get("positions") {
            payload["positions"] = positions.clone();
        }
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command":"editor.planTextEdits", "payload": payload}).to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "{}", case["name"]);
        if let Some(expected) = case["expectedText"].as_str() {
            let mut units: Vec<u16> = case["text"].as_str().unwrap().encode_utf16().collect();
            for edit in response["data"]["edits"].as_array().unwrap().iter().rev() {
                let offset = edit["utf16Offset"].as_u64().unwrap() as usize;
                let length = edit["utf16Length"].as_u64().unwrap() as usize;
                let replacement: Vec<u16> = edit["text"].as_str().unwrap().encode_utf16().collect();
                units.splice(offset..offset + length, replacement);
            }
            assert_eq!(
                String::from_utf16(&units).unwrap(),
                expected,
                "{}",
                case["name"]
            );
        }
    }
}

#[test]
fn text_edit_plan_rejects_malformed_requests() {
    for payload in [
        json!({"edits": []}),
        json!({"text": "a", "edits": [{"range": {"start": {"line": -1, "column": 1}, "end": {"line": 1, "column": 1}}, "text": ""}]}),
        json!({"text": "a", "unknown": true}),
    ] {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command":"editor.planTextEdits", "payload": payload}).to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], false, "{payload}");
        assert_eq!(response["error"]["code"], "invalid_request");
    }
}

fn navigation_history(payload: Value) -> Value {
    serde_json::from_str(&crate::execute_json(
        &json!({"command":"editor.navigationHistory.reduce", "payload":payload}).to_string(),
    ))
    .unwrap()
}

#[test]
fn navigation_history_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/navigation-history-v1.json"
    ))
    .unwrap();
    assert_eq!(
        fixture["maxEntries"],
        lithe_editor::navigation_history::MAX_HISTORY_ENTRIES
    );
    for case in fixture["cases"].as_array().unwrap() {
        let response = navigation_history(case["request"].clone());
        if let Some(code) = case.get("expectedError") {
            assert_eq!(response["ok"], false, "{}: {response}", case["name"]);
            assert_eq!(response["error"]["code"], *code, "{}", case["name"]);
            continue;
        }
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "{}", case["name"]);
    }
}

// Both stacks are bounded so a long editing session cannot grow history (or
// the IPC payload that carries it) without limit; the oldest entries go first.
#[test]
fn navigation_history_keeps_only_the_newest_entries() {
    let limit = lithe_editor::navigation_history::MAX_HISTORY_ENTRIES as u64;
    let back: Vec<Value> = (0..limit)
        .map(|line| json!({"document":"a", "line":line, "column":0}))
        .collect();
    let response = navigation_history(json!({
        "state": {"back": back, "forward": []},
        "event": {"type":"record", "departure":{"document":"b", "line":0, "column":0}}
    }));
    let back = response["data"]["state"]["back"].as_array().unwrap();
    assert_eq!(back.len() as u64, limit);
    assert_eq!(back[0]["line"], 1);
    assert_eq!(back[back.len() - 1]["document"], "b");

    let oversized: Vec<Value> = (0..limit + 5)
        .map(|line| json!({"document":"a", "line":line, "column":0}))
        .collect();
    let response = navigation_history(json!({
        "state": {"back": [], "forward": oversized},
        "event": {"type":"back", "current":null}
    }));
    let forward = response["data"]["state"]["forward"].as_array().unwrap();
    assert_eq!(forward.len() as u64, limit);
    assert_eq!(forward[0]["line"], 5);
}

#[test]
fn copy_reference_location_matches_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/copy-reference-location-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({"command":"editor.copyReferenceLocation","payload":case["request"]})
                .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "{}", case["name"]);
    }
}

#[test]
fn file_type_mappings_match_shared_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/editor/file-type-mappings-v1.json"
    ))
    .unwrap();
    assert_eq!(
        fixture["maxMappingsPerScope"],
        lithe_editor::file_type_mappings::MAX_MAPPINGS_PER_SCOPE
    );
    for case in fixture["normalizeCases"].as_array().unwrap() {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({
                "command": "editor.fileTypeMappings.normalize",
                "payload": case["payload"]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert!(
            !response["data"]["builtins"].as_array().unwrap().is_empty(),
            "{}: expected builtins",
            case["name"]
        );
        assert_eq!(
            response["data"]["global"], case["expectedGlobal"],
            "{}",
            case["name"]
        );
        assert_eq!(
            response["data"]["project"], case["expectedProject"],
            "{}",
            case["name"]
        );
        assert_eq!(
            response["data"]["issues"], case["expectedIssues"],
            "{}",
            case["name"]
        );
    }
    for case in fixture["resolveCases"].as_array().unwrap() {
        let response: Value = serde_json::from_str(&crate::execute_json(
            &json!({
                "command": "editor.fileTypeMappings.resolve",
                "payload": case["payload"]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{}: {response}", case["name"]);
        assert_eq!(response["data"], case["expected"], "{}", case["name"]);
    }
}
