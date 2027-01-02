use super::*;
use lithe_protocol::ErrorCode;
use serde_json::{json, Value};

#[test]
fn document_uri_identity_keeps_reserved_characters_distinct() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/lsp/document-uri-v1.json")).unwrap();
    for case in fixture["identityCases"].as_array().unwrap() {
        let opened_uri = case["opened"].as_str().unwrap();
        let published_uri = case["published"].as_str().unwrap();
        let opened = client_open_document(ClientOpenDocumentRequest {
            state: LspClientState::default(),
            uri: opened_uri.to_string(),
            language_id: "fixture".into(),
            text: "test".into(),
        })
        .unwrap();
        let result = client_apply_server_message(ClientApplyServerMessageRequest {
            state: opened.state,
            message: json!({"jsonrpc":"2.0", "method":"textDocument/publishDiagnostics",
                "params":{"uri":published_uri,"version":1,"diagnostics":[]}})
            .to_string(),
        })
        .unwrap();
        assert_eq!(
            result.state.diagnostics.contains_key(opened_uri),
            case["same"].as_bool().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn client_hover_contents_match_fixture() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/lsp/hover-contents-v1.json")).unwrap();
    let mut mismatches = Vec::new();
    for case in fixture["cases"].as_array().unwrap() {
        let actual = lsp_feature_result_for_method(
            Some("textDocument/hover"),
            Some(&case["result"]),
            &Default::default(),
        )
        .unwrap();
        if actual["hover"] != case["expected"] {
            mismatches.push(json!({
                "name": case["name"],
                "expected": case["expected"],
                "actual": actual["hover"]
            }));
        }
    }
    assert!(
        mismatches.is_empty(),
        "hover normalization: {mismatches:#?}"
    );
}

#[test]
fn client_core_initializes_and_applies_server_capabilities() {
    let initialized = client_initialize(ClientInitializeRequest {
        state: LspClientState::default(),
        root_uri: "file:///tmp/project".to_string(),
        process_id: Some(42),
        locale: None,
        initialization_options: Some(json!({
            "ui.semanticTokens": true
        })),
    })
    .unwrap();
    assert_eq!(
        initialized.state.pending_requests.get("1").unwrap(),
        "initialize"
    );
    let initialize_message: Value =
        serde_json::from_str(&initialized.messages[0]).expect("initialize JSON");
    assert_eq!(initialize_message["method"], "initialize");
    assert_eq!(
        initialize_message["params"]["rootUri"],
        "file:///tmp/project"
    );
    assert_eq!(initialize_message["params"]["clientInfo"]["name"], "Lithe");
    assert_eq!(
        initialize_message["params"]["clientInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        initialize_message["params"]["workspaceFolders"],
        json!([{
            "uri": "file:///tmp/project",
            "name": "project"
        }])
    );
    let client_capabilities = &initialize_message["params"]["capabilities"];
    assert_eq!(client_capabilities["workspace"]["configuration"], true);
    assert_eq!(client_capabilities["workspace"]["applyEdit"], true);
    assert_eq!(client_capabilities["workspace"]["workspaceFolders"], true);
    assert_eq!(
        client_capabilities["workspace"]["symbol"]["dynamicRegistration"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["completion"]["contextSupport"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["completion"]["completionItem"]["snippetSupport"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["completion"]["completionItem"]["labelDetailsSupport"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["completion"]["completionItem"]["resolveSupport"]
            ["properties"],
        json!([
            "detail",
            "documentation",
            "textEdit",
            "additionalTextEdits",
            "labelDetails"
        ])
    );
    assert_eq!(
        initialize_message["params"]["initializationOptions"]["ui.semanticTokens"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["inlayHint"]["dynamicRegistration"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["foldingRange"]["dynamicRegistration"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["codeLens"]["dynamicRegistration"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["synchronization"]["didSave"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["publishDiagnostics"]["relatedInformation"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["publishDiagnostics"]["versionSupport"],
        true
    );
    assert_eq!(
        client_capabilities["textDocument"]["publishDiagnostics"]["tagSupport"]["valueSet"],
        json!([1, 2])
    );
    assert_eq!(client_capabilities["window"]["workDoneProgress"], true);

    let applied = client_apply_server_message(ClientApplyServerMessageRequest {
        state: initialized.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "1",
                "result": {
                    "capabilities": {
                        "definitionProvider": true,
                        "hoverProvider": true,
                        "completionProvider": { "resolveProvider": true },
                        "codeActionProvider": { "resolveProvider": true },
                        "inlayHintProvider": true,
                        "foldingRangeProvider": {},
                        "documentLinkProvider": { "resolveProvider": true },
                        "codeLensProvider": { "resolveProvider": false },
                        "workspaceSymbolProvider": true
                    }
                }
            }"#
        .to_string(),
    })
    .unwrap();

    assert!(applied.state.initialized);
    assert!(applied.state.pending_requests.is_empty());
    assert!(applied
        .state
        .server_capabilities
        .contains(&"definition".to_string()));
    assert!(applied
        .state
        .server_capabilities
        .contains(&"completionResolve".to_string()));
    assert!(applied
        .state
        .server_capabilities
        .contains(&"documentLinks".to_string()));
    for feature in [
        "inlayHints",
        "foldingRanges",
        "codeLens",
        "workspaceSymbols",
    ] {
        assert!(applied
            .state
            .server_capabilities
            .contains(&feature.to_string()));
    }
    assert_eq!(applied.messages.len(), 1);
    let initialized_notification: Value =
        serde_json::from_str(&applied.messages[0]).expect("initialized JSON");
    assert_eq!(initialized_notification["method"], "initialized");
}

#[test]
fn client_core_does_not_initialize_without_valid_capabilities() {
    for message in [
        r#"{"jsonrpc":"2.0","id":"1","result":null}"#,
        r#"{"jsonrpc":"2.0","id":"1","result":{}}"#,
        r#"{"jsonrpc":"2.0","id":"1","error":{"code":-32603,"message":"rejected"}}"#,
    ] {
        let initialized = client_initialize(ClientInitializeRequest {
            state: LspClientState::default(),
            root_uri: "file:///tmp/project".to_string(),
            process_id: None,
            locale: None,
            initialization_options: None,
        })
        .unwrap();
        let applied = client_apply_server_message(ClientApplyServerMessageRequest {
            state: initialized.state,
            message: message.to_string(),
        })
        .unwrap();

        assert!(!applied.state.initialized);
        assert!(applied.messages.is_empty());
        assert!(applied.state.server_capabilities.is_empty());
    }
}

#[test]
fn client_core_tracks_documents_and_feature_requests() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/main.rs".to_string(),
        language_id: "rust".to_string(),
        text: "fn main() {}\n".to_string(),
    })
    .unwrap();
    assert_eq!(
        opened
            .state
            .open_documents
            .get("file:///tmp/project/main.rs")
            .unwrap()
            .version,
        1
    );
    let did_open: Value = serde_json::from_str(&opened.messages[0]).unwrap();
    assert_eq!(did_open["method"], "textDocument/didOpen");

    let changed = client_change_document(ClientChangeDocumentRequest {
        state: opened.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        text: "fn main() { launch(); }\n".to_string(),
        content_changes: Vec::new(),
    })
    .unwrap();
    assert_eq!(
        changed
            .state
            .open_documents
            .get("file:///tmp/project/main.rs")
            .unwrap()
            .version,
        2
    );
    let did_change: Value = serde_json::from_str(&changed.messages[0]).unwrap();
    assert_eq!(did_change["method"], "textDocument/didChange");

    let requested = client_feature_request(ClientFeatureRequest {
        query: None,
        state: changed.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "textDocument/definition".to_string(),
        position: Some(LspPosition {
            line: 0,
            utf16_column: 12,
        }),
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        requested.state.pending_requests.get("1").unwrap(),
        "textDocument/definition"
    );
    let request_message: Value = serde_json::from_str(&requested.messages[0]).unwrap();
    assert_eq!(request_message["method"], "textDocument/definition");
    assert_eq!(request_message["params"]["position"]["character"], 12);
}

/// The usages shown from a declaration ask the server to leave the
/// declaration out; every other references request keeps it, as before.
#[test]
fn client_references_request_passes_include_declaration() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/Main.java".to_string(),
        language_id: "java".to_string(),
        text: "class Main {}\n".to_string(),
    })
    .unwrap();
    for (include_declaration, sent) in [(None, true), (Some(true), true), (Some(false), false)] {
        let requested = client_feature_request(ClientFeatureRequest {
            query: None,
            state: opened.state.clone(),
            uri: "file:///tmp/project/Main.java".to_string(),
            method: "textDocument/references".to_string(),
            position: Some(LspPosition {
                line: 0,
                utf16_column: 7,
            }),
            new_name: None,
            range: None,
            diagnostics: Vec::new(),
            completion_context: None,
            completion_item: None,
            code_action: None,
            command: None,
            formatting_options: None,
            include_declaration,
            ..Default::default()
        })
        .unwrap();
        let message: Value = serde_json::from_str(&requested.messages[0]).unwrap();
        assert_eq!(message["method"], "textDocument/references");
        assert_eq!(
            message["params"]["context"]["includeDeclaration"], sent,
            "{include_declaration:?}"
        );
    }
}

#[test]
fn client_change_document_emits_incremental_ranges_when_the_server_supports_them() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/main.rs".to_string(),
        language_id: "rust".to_string(),
        text: "fn main() {}\n".to_string(),
    })
    .unwrap();
    let mut state = opened.state;
    state.text_document_sync = LspTextDocumentSyncKind::Incremental;
    let changed = client_change_document(ClientChangeDocumentRequest {
        state,
        uri: "file:///tmp/project/main.rs".to_string(),
        text: String::new(),
        content_changes: vec![LspDocumentContentChange {
            range: Some(LspRange {
                start: LspPosition {
                    line: 0,
                    utf16_column: 8,
                },
                end: LspPosition {
                    line: 0,
                    utf16_column: 8,
                },
            }),
            text: "launch".to_string(),
        }],
    })
    .unwrap();
    assert_eq!(
        changed
            .state
            .open_documents
            .get("file:///tmp/project/main.rs")
            .unwrap()
            .text
            .as_ref(),
        "fn main(launch) {}\n"
    );
    let did_change: Value = serde_json::from_str(&changed.messages[0]).unwrap();
    assert_eq!(did_change["method"], "textDocument/didChange");
    assert_eq!(did_change["params"]["contentChanges"][0]["text"], "launch");
    assert_eq!(
        did_change["params"]["contentChanges"][0]["range"]["start"]["character"],
        8
    );
}

#[test]
fn client_change_document_applies_changes_in_the_order_they_happened() {
    // Two keystrokes debounced into one batch: "X" lands at column 2, then "Y"
    // right after it at column 3, a position that only exists once "X" is in.
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/typing.rs".to_string(),
        language_id: "rust".to_string(),
        text: "abcd".to_string(),
    })
    .unwrap();
    let mut state = opened.state;
    state.text_document_sync = LspTextDocumentSyncKind::Incremental;
    let insert_at = |column, text: &str| LspDocumentContentChange {
        range: Some(LspRange {
            start: LspPosition {
                line: 0,
                utf16_column: column,
            },
            end: LspPosition {
                line: 0,
                utf16_column: column,
            },
        }),
        text: text.to_string(),
    };
    let changed = client_change_document(ClientChangeDocumentRequest {
        state,
        uri: "file:///tmp/project/typing.rs".to_string(),
        text: String::new(),
        content_changes: vec![insert_at(2, "X"), insert_at(3, "Y")],
    })
    .unwrap();

    let document = changed
        .state
        .open_documents
        .get("file:///tmp/project/typing.rs")
        .unwrap();
    assert_eq!(document.text.as_ref(), "abXYcd");
}

#[test]
fn client_change_document_sends_ranged_changes_in_host_order() {
    // A multi-cursor edit arrives end to start, so neither change moves the other.
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/multi.rs".to_string(),
        language_id: "rust".to_string(),
        text: "abcd".to_string(),
    })
    .unwrap();
    let mut state = opened.state;
    state.text_document_sync = LspTextDocumentSyncKind::Incremental;
    let insert_at = |column, text: &str| LspDocumentContentChange {
        range: Some(LspRange {
            start: LspPosition {
                line: 0,
                utf16_column: column,
            },
            end: LspPosition {
                line: 0,
                utf16_column: column,
            },
        }),
        text: text.to_string(),
    };
    let changed = client_change_document(ClientChangeDocumentRequest {
        state,
        uri: "file:///tmp/project/multi.rs".to_string(),
        text: "aXbc\nd".to_string(),
        content_changes: vec![insert_at(3, "\n"), insert_at(1, "X")],
    })
    .unwrap();

    let document = changed
        .state
        .open_documents
        .get("file:///tmp/project/multi.rs")
        .unwrap();
    assert_eq!(document.text.as_ref(), "aXbc\nd");

    let did_change: Value = serde_json::from_str(&changed.messages[0]).unwrap();
    let content_changes = did_change["params"]["contentChanges"].as_array().unwrap();
    assert_eq!(content_changes.len(), 2);
    assert_eq!(content_changes[0]["text"], "\n");
    assert_eq!(content_changes[0]["range"]["start"]["character"], 3);
    assert_eq!(content_changes[1]["text"], "X");
    assert_eq!(content_changes[1]["range"]["start"]["character"], 1);
}

#[test]
fn client_change_document_applies_ranged_changes_for_full_sync_servers() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/full.rs".to_string(),
        language_id: "rust".to_string(),
        text: "abcd".to_string(),
    })
    .unwrap();
    let insert_at = |column, text: &str| LspDocumentContentChange {
        range: Some(LspRange {
            start: LspPosition {
                line: 0,
                utf16_column: column,
            },
            end: LspPosition {
                line: 0,
                utf16_column: column,
            },
        }),
        text: text.to_string(),
    };
    let changed = client_change_document(ClientChangeDocumentRequest {
        state: opened.state,
        uri: "file:///tmp/project/full.rs".to_string(),
        text: String::new(),
        content_changes: vec![insert_at(2, "X"), insert_at(3, "Y")],
    })
    .unwrap();

    let did_change: Value = serde_json::from_str(&changed.messages[0]).unwrap();
    assert_eq!(did_change["params"]["contentChanges"][0]["text"], "abXYcd");
    assert!(did_change["params"]["contentChanges"][0]
        .get("range")
        .is_none());
}

#[test]
fn client_change_document_rejects_unreplayable_changes_without_full_text() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/stale.rs".to_string(),
        language_id: "rust".to_string(),
        text: "ab".to_string(),
    })
    .unwrap();
    let error = client_change_document(ClientChangeDocumentRequest {
        state: opened.state,
        uri: "file:///tmp/project/stale.rs".to_string(),
        text: String::new(),
        content_changes: vec![LspDocumentContentChange {
            range: Some(LspRange {
                start: LspPosition {
                    line: 9,
                    utf16_column: 0,
                },
                end: LspPosition {
                    line: 9,
                    utf16_column: 0,
                },
            }),
            text: "X".to_string(),
        }],
    })
    .unwrap_err();
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
}

#[test]
fn client_change_document_prefers_host_text_when_the_replay_disagrees() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/overlap.rs".to_string(),
        language_id: "rust".to_string(),
        text: "abcdef".to_string(),
    })
    .unwrap();
    let mut state = opened.state;
    state.text_document_sync = LspTextDocumentSyncKind::Incremental;
    let changed = client_change_document(ClientChangeDocumentRequest {
        state,
        uri: "file:///tmp/project/overlap.rs".to_string(),
        text: "Z".to_string(),
        content_changes: vec![
            LspDocumentContentChange {
                range: Some(LspRange {
                    start: LspPosition {
                        line: 0,
                        utf16_column: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        utf16_column: 3,
                    },
                }),
                text: "AA".to_string(),
            },
            LspDocumentContentChange {
                range: Some(LspRange {
                    start: LspPosition {
                        line: 0,
                        utf16_column: 2,
                    },
                    end: LspPosition {
                        line: 0,
                        utf16_column: 5,
                    },
                }),
                text: "BB".to_string(),
            },
        ],
    })
    .unwrap();

    assert_eq!(
        changed
            .state
            .open_documents
            .get("file:///tmp/project/overlap.rs")
            .unwrap()
            .text
            .as_ref(),
        "Z"
    );
    let did_change: Value = serde_json::from_str(&changed.messages[0]).unwrap();
    assert_eq!(
        did_change["params"]["contentChanges"],
        json!([{ "text": "Z" }])
    );
}

#[test]
fn client_core_closes_open_documents() {
    let uri = "file:///tmp/project/main.go";
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: uri.to_string(),
        language_id: "go".to_string(),
        text: "package main\n".to_string(),
    })
    .unwrap();
    let diagnosed = client_apply_server_message(ClientApplyServerMessageRequest {
        state: opened.state,
        message: json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "version": 1,
                "diagnostics": [{
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 0, "character": 7 }
                    },
                    "message": "Example diagnostic"
                }]
            }
        })
        .to_string(),
    })
    .unwrap();
    assert!(diagnosed.state.diagnostics.contains_key(uri));
    assert_eq!(diagnosed.state.diagnostic_versions.get(uri), Some(&1));

    let closed = client_close_document(ClientCloseDocumentRequest {
        state: diagnosed.state,
        uri: uri.to_string(),
    })
    .unwrap();

    assert!(!closed.state.open_documents.contains_key(uri));
    assert!(!closed.state.diagnostics.contains_key(uri));
    assert!(!closed.state.diagnostic_versions.contains_key(uri));
    assert_eq!(closed.messages.len(), 1);
    let did_close: Value = serde_json::from_str(&closed.messages[0]).unwrap();
    assert_eq!(
        did_close,
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didClose",
            "params": {
                "textDocument": {
                    "uri": uri
                }
            }
        })
    );

    let error = client_close_document(ClientCloseDocumentRequest {
        state: closed.state,
        uri: uri.to_string(),
    })
    .unwrap_err();
    assert_eq!(serde_json::to_value(error.code).unwrap(), "invalid_request");
}

#[test]
fn client_core_matches_reencoded_windows_uris_from_published_diagnostics() {
    // The host opens the document with an unencoded drive letter while servers
    // using VS Code's URI library echo `d%3A` back; diagnostics must still land.
    let opened_uri = "file:///D:/project/main.php";
    let published_uri = "file:///d%3A/project/main.php";
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: opened_uri.to_string(),
        language_id: "php".to_string(),
        text: "<?php\n".to_string(),
    })
    .unwrap();
    let diagnosed = client_apply_server_message(ClientApplyServerMessageRequest {
        state: opened.state,
        message: json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": published_uri,
                "version": 1,
                "diagnostics": [{
                    "range": {
                        "start": { "line": 1, "character": 0 },
                        "end": { "line": 1, "character": 1 }
                    },
                    "message": "Unexpected ';'"
                }]
            }
        })
        .to_string(),
    })
    .unwrap();
    // Diagnostics are stored and emitted under the document's canonical URI so
    // the frontend can resolve them back to the open file path.
    assert!(diagnosed.state.diagnostics.contains_key(opened_uri));
    assert_eq!(
        diagnosed.state.diagnostic_versions.get(opened_uri),
        Some(&1)
    );
    let diagnostics_event = diagnosed
        .events
        .iter()
        .find(|event| event.kind == "diagnostics")
        .expect("re-encoded publishDiagnostics should emit a diagnostics event");
    assert_eq!(diagnostics_event.uri.as_deref(), Some(opened_uri));
}

#[test]
fn editor_intentions_follow_registered_kinds_commands_and_resolve_support() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/lsp/editor-intentions-v1.json"
    ))
    .unwrap();
    let mut state = LspClientState::default();
    apply_dynamic_registration(
        &mut state,
        &json!({"params":{"registrations":fixture["registrations"]}}),
    );
    let response = |state: &LspClientState, method: &str, result: Value| {
        let mut state = state.clone();
        state.pending_requests.insert("1".into(), method.into());
        client_apply_server_message_for_plugin(state, &json!({"id":1,"result":result}), false)
            .unwrap()
            .events[0]
            .result
            .clone()
            .unwrap_or(Value::Null)
    };
    let item = &fixture["completion"];
    let completion = response(&state, "textDocument/completion", json!([item]));
    assert_eq!(completion["items"][0]["resolvePayload"], *item);
    for feature in [
        "codeAction.quickfix",
        "codeAction.source",
        "codeAction.source.organizeImports",
        "codeAction.refactor",
    ] {
        assert!(
            state.server_capabilities.iter().any(|s| s == feature),
            "{feature}"
        );
    }
    let actions = response(
        &state,
        "textDocument/codeAction",
        fixture["actions"].clone(),
    );
    assert_eq!(actions["actions"].as_array().unwrap().len(), 2);
    assert_eq!(actions["actions"][0]["title"], "Lazy");
    assert_eq!(actions["actions"][1]["title"], "Run");
    assert!(response(&state, "codeAction/resolve", fixture["actions"][3].clone()).is_null());
    apply_dynamic_unregistration(
        &mut state,
        &json!({"params":{"unregistrations":[
            {"method":"textDocument/codeAction","id":"b"},
            {"method":"workspace/executeCommand","id":"cmd"},
            {"method":"textDocument/completion","id":"c"}
        ]}}),
    );
    assert!(state.server_capabilities.iter().any(|s| s == "codeActions"));
    assert!(!state
        .server_capabilities
        .iter()
        .any(|s| s == "codeActionResolve" || s == "completionResolve"));
    assert_eq!(
        response(
            &state,
            "textDocument/codeAction",
            fixture["actions"].clone()
        )["actions"],
        json!([])
    );
    assert!(
        response(&state, "textDocument/completion", json!([item]))["items"][0]
            .get("resolvePayload")
            .is_none()
    );
}

#[test]
fn client_core_preserves_class_completion_namespace_and_import_edits() {
    // Incomplete class items carry the namespace in labelDetails; the import
    // `use` edit arrives only after completionItem/resolve.
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/index.php".to_string(),
        language_id: "php".to_string(),
        text: "<?php\nnew Car".to_string(),
    })
    .unwrap();
    let requested = client_feature_request(ClientFeatureRequest {
        query: None,
        state: opened.state,
        uri: "file:///tmp/project/index.php".to_string(),
        method: "textDocument/completion".to_string(),
        position: Some(LspPosition {
            line: 1,
            utf16_column: 7,
        }),
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let completed = client_apply_server_message(ClientApplyServerMessageRequest {
        state: requested.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "1",
                "result": {
                    "items": [{
                        "label": "Carbon",
                        "kind": 7,
                        "labelDetails": { "description": "Carbon\\Carbon" },
                        "insertText": "Carbon",
                        "data": { "fqn": "Carbon\\Carbon" }
                    }]
                }
            }"#
        .to_string(),
    })
    .unwrap();
    let completion = completed.events[0].result.as_ref().unwrap();
    assert_eq!(completion["items"][0]["label"], "Carbon");
    assert_eq!(completion["items"][0]["kind"], 7);
    assert_eq!(
        completion["items"][0]["labelDetails"]["description"],
        "Carbon\\Carbon"
    );
    assert_eq!(completion["items"][0]["data"]["fqn"], "Carbon\\Carbon");
    assert!(completion["items"][0].get("additionalTextEdits").is_none());

    let resolve = client_feature_request(ClientFeatureRequest {
        query: None,
        state: completed.state,
        uri: "file:///tmp/project/index.php".to_string(),
        method: "completionItem/resolve".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: Some(json!({
            "label": "Carbon",
            "kind": 7,
            "insertText": "Carbon",
            "data": { "fqn": "Carbon\\Carbon" }
        })),
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let resolved = client_apply_server_message(ClientApplyServerMessageRequest {
        state: resolve.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "2",
                "result": {
                    "label": "Carbon",
                    "kind": 7,
                    "detail": "class Carbon\\Carbon",
                    "insertText": "Carbon",
                    "additionalTextEdits": [{
                        "range": {
                            "start": { "line": 1, "character": 0 },
                            "end": { "line": 1, "character": 0 }
                        },
                        "newText": "use Carbon\\Carbon;\n"
                    }],
                    "data": { "fqn": "Carbon\\Carbon" }
                }
            }"#
        .to_string(),
    })
    .unwrap();
    let item = &resolved.events[0].result.as_ref().unwrap()["item"];
    assert_eq!(item["detail"], "class Carbon\\Carbon");
    assert_eq!(
        item["additionalTextEdits"][0]["newText"],
        "use Carbon\\Carbon;\n"
    );
    assert_eq!(
        item["additionalTextEdits"][0]["range"]["start"]["utf16Column"],
        0
    );
}

#[test]
fn workspace_diagnostics_need_an_authorized_target_and_no_buffer_version() {
    let uri = "file:///workspace/dependency.txt";
    let mut state = LspClientState::default();
    let mut params = json!({"uri":uri, "diagnostics":[{
        "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},
        "message":"missing argument",
        "relatedInformation":[{"location":{"uri":"file:///outside.txt",
            "range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}},
            "message":"not authorized"}]
    }, {
        "range":{"start":{"line":-1,"character":0},"end":{"line":0,"character":1}},
        "message":"invalid range"
    }]});
    assert!(client_apply_diagnostics(&mut state, &params, None)
        .unwrap()
        .is_none());
    let event = client_apply_diagnostics(&mut state, &params, Some(uri))
        .unwrap()
        .unwrap();
    assert_eq!(event.uri.as_deref(), Some(uri));
    let diagnostics = event.diagnostics.unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].message, "missing argument");
    assert!(diagnostics[0].related_information.is_empty());
    assert!(state.open_documents.is_empty());
    assert!(state.diagnostics.is_empty());
    params["version"] = json!(1);
    assert!(client_apply_diagnostics(&mut state, &params, Some(uri))
        .unwrap()
        .is_none());
}

#[test]
fn client_core_ignores_diagnostics_for_unopened_or_stale_document_versions() {
    let uri = "file:///tmp/project/main.rs";
    let unopened = client_apply_server_message(ClientApplyServerMessageRequest {
        state: LspClientState::default(),
        message: json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "version": 1,
                "diagnostics": []
            }
        })
        .to_string(),
    })
    .unwrap();
    assert!(unopened.events.is_empty());
    assert!(!unopened.state.diagnostics.contains_key(uri));

    let opened = client_open_document(ClientOpenDocumentRequest {
        state: unopened.state,
        uri: uri.to_string(),
        language_id: "rust".to_string(),
        text: "fn main() {}\n".to_string(),
    })
    .unwrap();
    let changed = client_change_document(ClientChangeDocumentRequest {
        state: opened.state,
        uri: uri.to_string(),
        text: "fn main() { launch(); }\n".to_string(),
        content_changes: Vec::new(),
    })
    .unwrap();

    for stale_version in [1, 3] {
        let stale = client_apply_server_message(ClientApplyServerMessageRequest {
            state: changed.state.clone(),
            message: json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": uri,
                    "version": stale_version,
                    "diagnostics": [{
                        "range": {
                            "start": { "line": 0, "character": 0 },
                            "end": { "line": 0, "character": 2 }
                        },
                        "message": "Stale diagnostic"
                    }]
                }
            })
            .to_string(),
        })
        .unwrap();
        assert!(stale.events.is_empty());
        assert!(!stale.state.diagnostics.contains_key(uri));
    }

    let current = client_apply_server_message(ClientApplyServerMessageRequest {
        state: changed.state,
        message: json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "version": 2,
                "diagnostics": [{
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 0, "character": 2 }
                    },
                    "message": "Current diagnostic"
                }]
            }
        })
        .to_string(),
    })
    .unwrap();
    assert_eq!(current.events.len(), 1);
    assert_eq!(current.events[0].version, Some(2));
    assert_eq!(current.state.diagnostic_versions.get(uri), Some(&2));

    let stale_after_current = client_apply_server_message(ClientApplyServerMessageRequest {
        state: current.state,
        message: json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "version": 1,
                "diagnostics": []
            }
        })
        .to_string(),
    })
    .unwrap();
    assert!(stale_after_current.events.is_empty());
    assert_eq!(
        stale_after_current.state.diagnostics[uri][0].message,
        "Current diagnostic"
    );
    assert_eq!(
        stale_after_current.state.diagnostic_versions.get(uri),
        Some(&2)
    );

    let unversioned = client_apply_server_message(ClientApplyServerMessageRequest {
        state: stale_after_current.state,
        message: json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "diagnostics": []
            }
        })
        .to_string(),
    })
    .unwrap();
    assert_eq!(unversioned.events.len(), 1);
    assert_eq!(unversioned.events[0].version, None);
    assert!(!unversioned.state.diagnostic_versions.contains_key(uri));
    assert!(serde_json::to_value(&unversioned.events[0])
        .unwrap()
        .get("version")
        .is_none());
}

#[test]
fn client_state_keeps_legacy_diagnostics_shape_compatible() {
    let uri = "file:///tmp/project/main.rs";
    let state: LspClientState = serde_json::from_value(json!({
        "diagnostics": {
            uri: []
        }
    }))
    .unwrap();

    assert!(state.diagnostics.contains_key(uri));
    assert!(state.diagnostic_versions.is_empty());
    let serialized = serde_json::to_value(state).unwrap();
    assert!(serialized["diagnostics"][uri].is_array());
    assert!(serialized.get("diagnosticVersions").is_none());
}

// The engine copies the client state for every request, document change, and
// server message while holding the session locks. Servers publish diagnostics
// for every file during a project import, so copying the open documents' text
// each time stalled completion and navigation behind the import.
#[test]
fn client_core_reduction_shares_open_document_text() {
    let uri = "file:///tmp/project/Main.java";
    let mut state = LspClientState {
        initialized: true,
        ..LspClientState::default()
    };
    state.open_documents.insert(
        uri.to_string(),
        LspClientDocument {
            uri: uri.to_string(),
            language_id: "java".to_string(),
            version: 1,
            text: "class Main {}\n".into(),
        },
    );

    let reduced = client_apply_server_message(ClientApplyServerMessageRequest {
        state: state.clone(),
        message: json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": { "uri": "file:///tmp/project/Other.java", "diagnostics": [] }
        })
        .to_string(),
    })
    .unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &state.open_documents[uri].text,
        &reduced.state.open_documents[uri].text
    ));

    // Hosts and fixtures still see the text as a plain JSON string.
    let serialized = serde_json::to_value(&reduced.state).unwrap();
    assert_eq!(serialized["openDocuments"][uri]["text"], "class Main {}\n");
    let restored: LspClientState = serde_json::from_value(serialized).unwrap();
    assert_eq!(
        restored.open_documents[uri].text.as_ref(),
        "class Main {}\n"
    );
}

#[test]
fn client_core_waits_for_shutdown_response_before_exiting() {
    let mut state = LspClientState {
        initialized: true,
        ..LspClientState::default()
    };
    state.server_capabilities.push("completion".to_string());
    state.open_documents.insert(
        "file:///tmp/project/main.go".to_string(),
        LspClientDocument {
            uri: "file:///tmp/project/main.go".to_string(),
            language_id: "go".to_string(),
            version: 1,
            text: "package main\n".into(),
        },
    );

    let shutting_down = client_shutdown(ClientShutdownRequest { state }).unwrap();
    assert!(shutting_down.state.shutdown_requested);
    assert_eq!(
        shutting_down.state.pending_requests.get("1"),
        Some(&"shutdown".to_string())
    );
    let shutdown: Value = serde_json::from_str(&shutting_down.messages[0]).unwrap();
    assert_eq!(
        shutdown,
        json!({
            "jsonrpc": "2.0",
            "id": "1",
            "method": "shutdown"
        })
    );

    let exited = client_apply_server_message(ClientApplyServerMessageRequest {
        state: shutting_down.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "1",
            "result": null
        })
        .to_string(),
    })
    .unwrap();

    assert!(!exited.state.initialized);
    assert!(!exited.state.shutdown_requested);
    assert!(exited.state.pending_requests.is_empty());
    assert!(exited.state.server_capabilities.is_empty());
    assert!(exited.state.open_documents.is_empty());
    assert_eq!(exited.messages.len(), 1);
    let exit: Value = serde_json::from_str(&exited.messages[0]).unwrap();
    assert_eq!(
        exit,
        json!({
            "jsonrpc": "2.0",
            "method": "exit"
        })
    );
    assert_eq!(exited.events.len(), 1);
    assert_eq!(exited.events[0].method.as_deref(), Some("shutdown"));
}

#[test]
fn client_core_rejects_duplicate_shutdown_requests() {
    let shutting_down = client_shutdown(ClientShutdownRequest {
        state: LspClientState::default(),
    })
    .unwrap();

    let error = client_shutdown(ClientShutdownRequest {
        state: shutting_down.state,
    })
    .unwrap_err();
    assert_eq!(serde_json::to_value(error.code).unwrap(), "invalid_request");
}

#[test]
fn client_core_shapes_feature_responses_for_host_models() {
    let mut state = LspClientState::default();
    register_action_provider(
        &mut state,
        "workspace/executeCommand",
        "",
        &json!({"commands":["rust-analyzer.applySourceChange"]}),
    );
    let opened = client_open_document(ClientOpenDocumentRequest {
        state,
        uri: "file:///tmp/project/main.rs".to_string(),
        language_id: "rust".to_string(),
        text: "fn main() { la }\n".to_string(),
    })
    .unwrap();
    let requested = client_feature_request(ClientFeatureRequest {
        query: None,
        state: opened.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "textDocument/completion".to_string(),
        position: Some(LspPosition {
            line: 0,
            utf16_column: 14,
        }),
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let completed = client_apply_server_message(ClientApplyServerMessageRequest {
        state: requested.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "1",
                "result": {
                    "items": [{
                        "label": "launch",
                        "kind": 3,
                        "insertTextFormat": 2,
                        "detail": "fn()",
                        "textEdit": {
                            "range": {
                                "start": { "line": 0, "character": 12 },
                                "end": { "line": 0, "character": 14 }
                            },
                            "newText": "launch"
                        }
                    }]
                }
            }"#
        .to_string(),
    })
    .unwrap();

    let result = completed.events[0].result.as_ref().unwrap();
    assert_eq!(result["items"][0]["label"], "launch");
    assert_eq!(
        result["items"][0]["textEdit"]["range"]["start"]["utf16Column"],
        12
    );

    assert_eq!(result["items"][0]["insertTextFormat"], 2);

    let rename = client_feature_request(ClientFeatureRequest {
        query: None,
        state: completed.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "textDocument/rename".to_string(),
        position: Some(LspPosition {
            line: 0,
            utf16_column: 12,
        }),
        new_name: Some("start".to_string()),
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let renamed = client_apply_server_message(ClientApplyServerMessageRequest {
        state: rename.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "2",
                "result": {
                    "changes": {
                        "file:///tmp/project/main.rs": [{
                            "range": {
                                "start": { "line": 0, "character": 12 },
                                "end": { "line": 0, "character": 18 }
                            },
                            "newText": "start"
                        }]
                    }
                }
            }"#
        .to_string(),
    })
    .unwrap();
    let rename_result = renamed.events[0].result.as_ref().unwrap();
    assert_eq!(
        rename_result["changes"]["/tmp/project/main.rs"][0]["newText"],
        "start"
    );

    let formatting = client_feature_request(ClientFeatureRequest {
        query: None,
        state: renamed.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "textDocument/formatting".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let formatted = client_apply_server_message(ClientApplyServerMessageRequest {
        state: formatting.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "3",
                "result": [{
                    "range": {
                        "start": { "line": 0, "character": 2 },
                        "end": { "line": 0, "character": 2 }
                    },
                    "newText": " "
                }]
            }"#
        .to_string(),
    })
    .unwrap();
    let format_result = formatted.events[0].result.as_ref().unwrap();
    assert_eq!(
        format_result["edits"][0]["range"]["start"]["utf16Column"],
        2
    );

    let code_actions = client_feature_request(ClientFeatureRequest {
        query: None,
        state: formatted.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "textDocument/codeAction".to_string(),
        position: None,
        new_name: None,
        range: Some(LspRange {
            start: LspPosition {
                line: 0,
                utf16_column: 0,
            },
            end: LspPosition {
                line: 0,
                utf16_column: 0,
            },
        }),
        diagnostics: vec![LspClientDiagnostic {
            range: LspRangeResponse {
                start: LspPositionResponse {
                    line: 0,
                    utf16_column: 12,
                },
                end: LspPositionResponse {
                    line: 0,
                    utf16_column: 18,
                },
            },
            severity: Some(2),
            message: "rename suggestion".to_string(),
            source: Some("rust-analyzer".to_string()),
            code: None,
            tags: vec![1, 99],
            related_information: vec![LspClientDiagnosticRelatedInformation {
                location: LspClientDiagnosticLocation {
                    uri: "file:///tmp/project/lib.rs".to_string(),
                    range: LspRangeResponse {
                        start: LspPositionResponse {
                            line: 3,
                            utf16_column: 4,
                        },
                        end: LspPositionResponse {
                            line: 3,
                            utf16_column: 8,
                        },
                    },
                },
                message: "declared here".to_string(),
            }],
        }],
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let code_action_request: Value = serde_json::from_str(&code_actions.messages[0]).unwrap();
    assert_eq!(code_action_request["method"], "textDocument/codeAction");
    assert_eq!(
        code_action_request["params"]["context"]["diagnostics"][0]["range"]["start"]["character"],
        12
    );
    assert_eq!(
        code_action_request["params"]["context"]["diagnostics"][0]["tags"],
        json!([1, 99])
    );
    assert_eq!(
        code_action_request["params"]["context"]["diagnostics"][0]["relatedInformation"][0]
            ["location"]["uri"],
        "file:///tmp/project/lib.rs"
    );
    assert_eq!(
        code_action_request["params"]["context"]["diagnostics"][0]["relatedInformation"][0]
            ["location"]["range"]["start"]["character"],
        4
    );
    let code_actioned = client_apply_server_message(ClientApplyServerMessageRequest {
        state: code_actions.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "4",
                "result": [{
                    "title": "Apply rename",
                    "kind": "quickfix",
                    "isPreferred": true,
                    "edit": {
                        "changes": {
                            "file:///tmp/project/main.rs": [{
                                "range": {
                                    "start": { "line": 0, "character": 12 },
                                    "end": { "line": 0, "character": 18 }
                                },
                                "newText": "start"
                            }]
                        }
                    },
                    "command": {
                        "title": "Apply",
                        "command": "rust-analyzer.applySourceChange",
                        "arguments": [{ "label": "rename" }]
                    },
                    "data": { "id": "action-1" }
                }]
            }"#
        .to_string(),
    })
    .unwrap();
    let action_result = code_actioned.events[0].result.as_ref().unwrap();
    assert_eq!(action_result["actions"][0]["title"], "Apply rename");
    assert_eq!(
        action_result["actions"][0]["edit"]["changes"]["/tmp/project/main.rs"][0]["newText"],
        "start"
    );
    assert_eq!(
        action_result["actions"][0]["command"]["command"],
        "rust-analyzer.applySourceChange"
    );

    let code_action_resolve = client_feature_request(ClientFeatureRequest {
        query: None,
        state: code_actioned.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "codeAction/resolve".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: Some(json!({
            "title": "Apply rename",
            "kind": "quickfix",
            "isPreferred": true,
            "data": { "id": "action-1" }
        })),
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let code_action_resolve_request: Value =
        serde_json::from_str(&code_action_resolve.messages[0]).unwrap();
    assert_eq!(code_action_resolve_request["method"], "codeAction/resolve");
    assert_eq!(
        code_action_resolve_request["params"]["title"],
        "Apply rename"
    );
    let code_action_resolved = client_apply_server_message(ClientApplyServerMessageRequest {
        state: code_action_resolve.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "5",
                "result": {
                    "title": "Apply rename",
                    "kind": "quickfix",
                    "edit": {
                        "changes": {
                            "file:///tmp/project/main.rs": [{
                                "range": {
                                    "start": { "line": 0, "character": 12 },
                                    "end": { "line": 0, "character": 18 }
                                },
                                "newText": "start"
                            }]
                        }
                    },
                    "data": { "id": "action-1" }
                }
            }"#
        .to_string(),
    })
    .unwrap();
    let code_action_resolve_result = code_action_resolved.events[0].result.as_ref().unwrap();
    assert_eq!(
        code_action_resolve_result["action"]["edit"]["changes"]["/tmp/project/main.rs"][0]
            ["newText"],
        "start"
    );

    let completion_resolve = client_feature_request(ClientFeatureRequest {
        query: None,
        state: code_action_resolved.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "completionItem/resolve".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: Some(json!({
            "label": "launch",
            "insertText": "launch",
            "kind": 3,
            "textEdit": {
                "range": {
                    "start": { "line": 0, "character": 12 },
                    "end": { "line": 0, "character": 14 }
                },
                "newText": "launch"
            },
            "data": { "id": "completion-1" }
        })),
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let completion_resolve_request: Value =
        serde_json::from_str(&completion_resolve.messages[0]).unwrap();
    assert_eq!(
        completion_resolve_request["method"],
        "completionItem/resolve"
    );
    assert_eq!(
        completion_resolve_request["params"]["textEdit"]["range"]["start"]["character"],
        12
    );
    let completion_resolved = client_apply_server_message(ClientApplyServerMessageRequest {
        state: completion_resolve.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "6",
                "result": {
                    "label": "launch",
                    "kind": 3,
                    "detail": "fn launch()",
                    "documentation": { "kind": "markdown", "value": "Launches the app." },
                    "insertText": "launch",
                    "data": { "id": "completion-1" }
                }
            }"#
        .to_string(),
    })
    .unwrap();
    let completion_resolve_result = completion_resolved.events[0].result.as_ref().unwrap();
    assert_eq!(
        completion_resolve_result["item"]["documentation"],
        "Launches the app."
    );

    let execute_command = client_feature_request(ClientFeatureRequest {
        query: None,
        state: completion_resolved.state,
        uri: "file:///tmp/project/main.rs".to_string(),
        method: "workspace/executeCommand".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: Some(json!({
            "title": "Apply",
            "command": "rust-analyzer.applySourceChange",
            "arguments": [{ "label": "rename" }]
        })),
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let execute_request: Value = serde_json::from_str(&execute_command.messages[0]).unwrap();
    assert_eq!(execute_request["method"], "workspace/executeCommand");
    assert_eq!(
        execute_request["params"]["command"],
        "rust-analyzer.applySourceChange"
    );
    let executed = client_apply_server_message(ClientApplyServerMessageRequest {
        state: execute_command.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "7",
                "result": 5005
            }"#
        .to_string(),
    })
    .unwrap();
    assert_eq!(executed.events[0].result.as_ref().unwrap()["value"], 5005);
}

#[test]
fn client_requests_and_normalizes_document_links() {
    let uri = "file:///tmp/project/README.md";
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: uri.to_string(),
        language_id: "markdown".to_string(),
        text: "See https://example.com\nsecond line\n".to_string(),
    })
    .unwrap();

    let request = client_feature_request(ClientFeatureRequest {
        query: None,
        state: opened.state,
        uri: uri.to_string(),
        method: "textDocument/documentLink".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let request_json: Value = serde_json::from_str(&request.messages[0]).unwrap();
    assert_eq!(request_json["method"], "textDocument/documentLink");
    assert_eq!(request_json["params"]["textDocument"]["uri"], uri);

    let response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: request.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "1",
            "result": [
                {
                    "range": {
                        "start": { "line": 0, "character": 4 },
                        "end": { "line": 0, "character": 23 }
                    },
                    "target": "https://example.com/",
                    "tooltip": "Open link"
                },
                {
                    "range": {
                        "start": { "line": 1, "character": 0 },
                        "end": { "line": 1, "character": 6 }
                    }
                },
                { "target": "file:///tmp/project/missing-range.md" }
            ]
        })
        .to_string(),
    })
    .unwrap();
    let links = response.events[0].result.as_ref().unwrap()["links"]
        .as_array()
        .unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0]["range"]["start"]["line"], 0);
    assert_eq!(links[0]["range"]["start"]["utf16Column"], 4);
    assert_eq!(links[0]["range"]["end"]["utf16Column"], 23);
    assert_eq!(links[0]["target"], "https://example.com/");
    assert_eq!(links[0]["tooltip"], "Open link");
    assert_eq!(links[1]["range"]["end"]["line"], 1);
    assert!(links[1]["target"].is_null());
    assert!(links[1]["tooltip"].is_null());
}

#[test]
fn client_requests_and_normalizes_workspace_symbols_without_a_document() {
    let request = client_feature_request(ClientFeatureRequest {
        state: LspClientState::default(),
        uri: String::new(),
        method: "workspace/symbol".to_string(),
        position: None,
        new_name: None,
        query: Some("Parser".to_string()),
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let request_json: Value = serde_json::from_str(&request.messages[0]).unwrap();
    assert_eq!(request_json["method"], "workspace/symbol");
    assert_eq!(request_json["params"], json!({ "query": "Parser" }));

    // SymbolInformation (with a range) and WorkspaceSymbol (URI only) are both accepted.
    let response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: request.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "1",
            "result": [
                {
                    "name": "Parser",
                    "kind": 5,
                    "containerName": "lithe",
                    "location": {
                        "uri": "file:///tmp/project/src/parser.rs",
                        "range": {
                            "start": { "line": 3, "character": 4 },
                            "end": { "line": 9, "character": 1 }
                        }
                    }
                },
                {
                    "name": "ParserState",
                    "kind": 23,
                    "location": { "uri": "file:///tmp/project/src/state.rs" }
                },
                { "name": "missing-location", "kind": 12 }
            ]
        })
        .to_string(),
    })
    .unwrap();
    let symbols = response.events[0].result.as_ref().unwrap()["symbols"]
        .as_array()
        .unwrap();
    assert_eq!(symbols.len(), 2);
    assert_eq!(symbols[0]["name"], "Parser");
    assert_eq!(symbols[0]["kind"], 5);
    assert_eq!(symbols[0]["containerName"], "lithe");
    assert_eq!(symbols[0]["uri"], "file:///tmp/project/src/parser.rs");
    assert_eq!(symbols[0]["range"]["start"]["line"], 3);
    assert_eq!(symbols[0]["range"]["start"]["utf16Column"], 4);
    assert_eq!(symbols[1]["name"], "ParserState");
    assert!(symbols[1]["range"].is_null());
    assert!(symbols[1]["containerName"].is_null());
}

#[test]
fn client_core_requests_and_shapes_inlay_hints_folding_ranges_and_code_lenses() {
    let uri = "file:///tmp/project/Main.java";
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: uri.to_string(),
        language_id: "java".to_string(),
        text: "class Main {}\n".to_string(),
    })
    .unwrap();

    let inlay_request = client_feature_request(ClientFeatureRequest {
        query: None,
        state: opened.state,
        uri: uri.to_string(),
        method: "textDocument/inlayHint".to_string(),
        position: None,
        new_name: None,
        range: Some(LspRange {
            start: LspPosition {
                line: 0,
                utf16_column: 0,
            },
            end: LspPosition {
                line: 20,
                utf16_column: 0,
            },
        }),
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let request_json: Value = serde_json::from_str(&inlay_request.messages[0]).unwrap();
    assert_eq!(request_json["method"], "textDocument/inlayHint");
    assert_eq!(request_json["params"]["range"]["end"]["line"], 20);

    let inlay_response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: inlay_request.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "1",
            "result": [{
                "position": { "line": 4, "character": 12 },
                "label": [{ "value": "parameter" }, { "value": ":" }],
                "kind": 2,
                "tooltip": { "kind": "markdown", "value": "Parameter name" },
                "paddingLeft": true,
                "paddingRight": false,
                "textEdits": [{
                    "range": {
                        "start": { "line": 4, "character": 12 },
                        "end": { "line": 4, "character": 12 }
                    },
                    "newText": "parameter: "
                }],
                "data": { "id": "hint-1" }
            }]
        })
        .to_string(),
    })
    .unwrap();
    let hint = &inlay_response.events[0].result.as_ref().unwrap()["hints"][0];
    assert_eq!(hint["position"]["utf16Column"], 12);
    assert_eq!(hint["label"], "parameter:");
    assert_eq!(hint["kind"], 2);
    assert_eq!(hint["tooltip"], "Parameter name");
    assert_eq!(hint["paddingLeft"], true);
    assert_eq!(hint["textEdits"][0]["range"]["start"]["utf16Column"], 12);
    assert_eq!(hint["data"]["id"], "hint-1");

    let folding_request = client_feature_request(ClientFeatureRequest {
        query: None,
        state: inlay_response.state,
        uri: uri.to_string(),
        method: "textDocument/foldingRange".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let request_json: Value = serde_json::from_str(&folding_request.messages[0]).unwrap();
    assert_eq!(request_json["method"], "textDocument/foldingRange");
    assert_eq!(request_json["params"]["textDocument"]["uri"], uri);
    let folding_response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: folding_request.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "2",
            "result": [{
                "startLine": 2,
                "startCharacter": 4,
                "endLine": 8,
                "endCharacter": 1,
                "kind": "region",
                "collapsedText": "methods"
            }]
        })
        .to_string(),
    })
    .unwrap();
    let range = &folding_response.events[0].result.as_ref().unwrap()["ranges"][0];
    assert_eq!(range["startLine"], 2);
    assert_eq!(range["startUtf16Column"], 4);
    assert_eq!(range["endLine"], 8);
    assert_eq!(range["endUtf16Column"], 1);
    assert_eq!(range["kind"], "region");
    assert_eq!(range["collapsedText"], "methods");

    let code_lens_request = client_feature_request(ClientFeatureRequest {
        query: None,
        state: folding_response.state,
        uri: uri.to_string(),
        method: "textDocument/codeLens".to_string(),
        position: None,
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let code_lens_response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: code_lens_request.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "3",
            "result": [{
                "range": {
                    "start": { "line": 3, "character": 2 },
                    "end": { "line": 3, "character": 7 }
                },
                "command": {
                    "title": "Run test",
                    "command": "java.test.run",
                    "arguments": [{ "test": "MainTest" }]
                },
                "data": { "id": "lens-1" }
            }]
        })
        .to_string(),
    })
    .unwrap();
    let lens = &code_lens_response.events[0].result.as_ref().unwrap()["lenses"][0];
    assert_eq!(lens["range"]["start"]["utf16Column"], 2);
    assert_eq!(lens["command"]["command"], "java.test.run");
    assert_eq!(lens["command"]["arguments"][0]["test"], "MainTest");
    assert_eq!(lens["data"]["id"], "lens-1");
}

#[test]
fn navigation_locations_preserve_uris_without_fabricating_virtual_file_paths() {
    let uri = "file:///tmp/project/Main.java";
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: uri.to_string(),
        language_id: "java".to_string(),
        text: "class Main {}\n".to_string(),
    })
    .unwrap();
    let requested = client_feature_request(ClientFeatureRequest {
        query: None,
        state: opened.state,
        uri: uri.to_string(),
        method: "textDocument/definition".to_string(),
        position: Some(LspPosition {
            line: 0,
            utf16_column: 6,
        }),
        new_name: None,
        range: None,
        diagnostics: Vec::new(),
        completion_context: None,
        completion_item: None,
        code_action: None,
        command: None,
        formatting_options: None,
        include_declaration: None,
        ..Default::default()
    })
    .unwrap();
    let response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: requested.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "1",
            "result": [{
                "uri": "file:///tmp/project/Main%20File.java",
                "range": {
                    "start": { "line": 1, "character": 2 },
                    "end": { "line": 1, "character": 6 }
                }
            }, {
                "uri": "jdt://contents/java.base/java/lang/String.class",
                "range": {
                    "start": { "line": 10, "character": 4 },
                    "end": { "line": 10, "character": 10 }
                }
            }]
        })
        .to_string(),
    })
    .unwrap();
    let locations = &response.events[0].result.as_ref().unwrap()["locations"];

    assert_eq!(locations[0]["uri"], "file:///tmp/project/Main%20File.java");
    assert_eq!(locations[0]["filePath"], "/tmp/project/Main File.java");
    assert_eq!(locations[0]["isReadOnly"], false);
    assert_eq!(
        locations[1]["uri"],
        "jdt://contents/java.base/java/lang/String.class"
    );
    assert!(locations[1]["filePath"].is_null());
    assert_eq!(locations[1]["isReadOnly"], true);
    assert!(locations[1]["displayPath"].is_null());
}

#[test]
fn client_core_applies_diagnostics_and_dynamic_registrations() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/project/main.py".to_string(),
        language_id: "python".to_string(),
        text: "example = value\n".to_string(),
    })
    .unwrap();
    let diagnostics = client_apply_server_message(ClientApplyServerMessageRequest {
        state: opened.state,
        message: r#"{
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": "file:///tmp/project/main.py",
                    "version": 1,
                    "diagnostics": [{
                        "range": {
                            "start": { "line": 2, "character": 4 },
                            "end": { "line": 2, "character": 9 }
                        },
                        "source": "pyright",
                        "code": "reportGeneralTypeIssues",
                        "message": "Example diagnostic",
                        "tags": [1, 2, 99],
                        "relatedInformation": [{
                            "location": {
                                "uri": "file:///tmp/project/types.py",
                                "range": {
                                    "start": { "line": 8, "character": 2 },
                                    "end": { "line": 8, "character": 7 }
                                }
                            },
                            "message": "Type declared here"
                        }]
                    }]
                }
            }"#
        .to_string(),
    })
    .unwrap();
    let stored = diagnostics
        .state
        .diagnostics
        .get("file:///tmp/project/main.py")
        .unwrap();
    assert_eq!(stored[0].message, "Example diagnostic");
    assert_eq!(stored[0].range.start.utf16_column, 4);
    assert_eq!(stored[0].severity, None);
    assert_eq!(stored[0].tags, vec![1, 2, 99]);
    assert_eq!(stored[0].related_information.len(), 1);
    assert_eq!(
        stored[0].related_information[0].location.uri,
        "file:///tmp/project/types.py"
    );
    assert_eq!(
        stored[0].related_information[0]
            .location
            .range
            .start
            .utf16_column,
        2
    );
    assert_eq!(
        stored[0].related_information[0].message,
        "Type declared here"
    );
    assert_eq!(diagnostics.events[0].kind, "diagnostics");
    assert_eq!(diagnostics.events[0].version, Some(1));
    assert_eq!(
        diagnostics
            .state
            .diagnostic_versions
            .get("file:///tmp/project/main.py"),
        Some(&1)
    );
    let event_json = serde_json::to_value(&diagnostics.events[0]).unwrap();
    assert_eq!(event_json["version"], 1);
    assert_eq!(event_json["diagnostics"][0]["tags"], json!([1, 2, 99]));
    assert_eq!(
        event_json["diagnostics"][0]["relatedInformation"][0]["location"]["range"]["start"]
            ["utf16Column"],
        2
    );

    let registered = client_apply_server_message(ClientApplyServerMessageRequest {
        state: diagnostics.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": 77,
                "method": "client/registerCapability",
                "params": {
                    "registrations": [{
                        "id": "formatting",
                        "method": "textDocument/formatting",
                        "registerOptions": {}
                    }, {
                        "id": "inlay-hints",
                        "method": "textDocument/inlayHint",
                        "registerOptions": {}
                    }, {
                        "id": "folding-ranges",
                        "method": "textDocument/foldingRange",
                        "registerOptions": {}
                    }, {
                        "id": "code-lens",
                        "method": "textDocument/codeLens",
                        "registerOptions": {}
                    }, {
                        "id": "workspace-symbols",
                        "method": "workspace/symbol",
                        "registerOptions": {}
                    }]
                }
            }"#
        .to_string(),
    })
    .unwrap();
    assert!(registered
        .state
        .server_capabilities
        .contains(&"formatting".to_string()));
    for feature in [
        "inlayHints",
        "foldingRanges",
        "codeLens",
        "workspaceSymbols",
    ] {
        assert!(registered
            .state
            .server_capabilities
            .contains(&feature.to_string()));
    }
    let response: Value = serde_json::from_str(&registered.messages[0]).unwrap();
    assert_eq!(
        response,
        json!({ "jsonrpc": "2.0", "id": 77, "result": null })
    );

    let unregistered = client_apply_server_message(ClientApplyServerMessageRequest {
        state: registered.state,
        message: r#"{
                "jsonrpc": "2.0",
                "id": "unregister-1",
                "method": "client/unregisterCapability",
                "params": {
                    "unregisterations": [{
                        "id": "formatting",
                        "method": "textDocument/formatting"
                    }, {
                        "id": "inlay-hints",
                        "method": "textDocument/inlayHint"
                    }, {
                        "id": "folding-ranges",
                        "method": "textDocument/foldingRange"
                    }, {
                        "id": "code-lens",
                        "method": "textDocument/codeLens"
                    }, {
                        "id": "workspace-symbols",
                        "method": "workspace/symbol"
                    }]
                }
            }"#
        .to_string(),
    })
    .unwrap();
    assert!(!unregistered
        .state
        .server_capabilities
        .contains(&"formatting".to_string()));
    for feature in [
        "inlayHints",
        "foldingRanges",
        "codeLens",
        "workspaceSymbols",
    ] {
        assert!(!unregistered
            .state
            .server_capabilities
            .contains(&feature.to_string()));
    }
    let response: Value = serde_json::from_str(&unregistered.messages[0]).unwrap();
    assert_eq!(
        response,
        json!({ "jsonrpc": "2.0", "id": "unregister-1", "result": null })
    );
}

#[test]
fn client_core_answers_workspace_configuration_requests_by_item() {
    let response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: LspClientState::default(),
        message: r#"{
                "jsonrpc": "2.0",
                "id": "configuration-1",
                "method": "workspace/configuration",
                "params": {
                    "items": [
                        { "section": "gopls" },
                        { "scopeUri": "file:///tmp/project", "section": "gopls.ui" }
                    ]
                }
            }"#
        .to_string(),
    })
    .unwrap();

    assert!(response.events.is_empty());
    assert_eq!(response.messages.len(), 1);
    let message: Value = serde_json::from_str(&response.messages[0]).unwrap();
    assert_eq!(
        message,
        json!({
            "jsonrpc": "2.0",
            "id": "configuration-1",
            "result": [null, null]
        })
    );
}

#[test]
fn client_core_answers_workspace_folder_and_progress_requests() {
    for (method, id) in [
        ("workspace/workspaceFolders", json!(42)),
        ("window/workDoneProgress/create", json!("progress-1")),
    ] {
        let response = client_apply_server_message(ClientApplyServerMessageRequest {
            state: LspClientState::default(),
            message: json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": {}
            })
            .to_string(),
        })
        .unwrap();

        assert!(response.events.is_empty());
        assert_eq!(response.messages.len(), 1);
        let message: Value = serde_json::from_str(&response.messages[0]).unwrap();
        assert_eq!(
            message,
            json!({ "jsonrpc": "2.0", "id": id, "result": null })
        );
    }
}

#[test]
fn client_core_rejects_unknown_server_requests_with_method_not_found() {
    let response = client_apply_server_message(ClientApplyServerMessageRequest {
        state: LspClientState::default(),
        message: r#"{
                "jsonrpc": "2.0",
                "id": 91,
                "method": "experimental/notSupported",
                "params": { "value": true }
            }"#
        .to_string(),
    })
    .unwrap();

    assert!(response.events.is_empty());
    assert_eq!(response.messages.len(), 1);
    let message: Value = serde_json::from_str(&response.messages[0]).unwrap();
    assert_eq!(
        message,
        json!({
            "jsonrpc": "2.0",
            "id": 91,
            "error": {
                "code": -32601,
                "message": "Method not found"
            }
        })
    );
}

#[test]
fn client_diagnostic_code_action_fixture_preserves_core_fields() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/lsp/diagnostic-code-actions-v1.json"
    ))
    .unwrap();
    for case in fixture["severityCases"].as_array().unwrap() {
        let mut diagnostic = fixture["diagnostic"].clone();
        diagnostic["severity"] = case["severity"].clone();
        // Exercise the exact JSON boundary used by Windows (the diagnostics of a
        // codeActions request), including nullable severity, unknown tags and
        // UTF-16 related locations.
        let decoded: LspClientDiagnostic = serde_json::from_value(diagnostic.clone()).unwrap();
        assert_eq!(serde_json::to_value(&decoded).unwrap(), diagnostic);
        let opened = client_open_document(ClientOpenDocumentRequest {
            state: LspClientState::default(),
            uri: fixture["uri"].as_str().unwrap().to_string(),
            language_id: "java".to_string(),
            text: "class Main {}".to_string(),
        })
        .unwrap();
        let response = client_feature_request(
            serde_json::from_value(json!({
                "state": opened.state,
                "uri": fixture["uri"], "method": "textDocument/codeAction",
                "range": diagnostic["range"], "diagnostics": [diagnostic]
            }))
            .unwrap(),
        )
        .unwrap();
        let message: Value = serde_json::from_str(&response.messages[0]).unwrap();
        let returned = client_apply_server_message(ClientApplyServerMessageRequest {
            state: response.state,
            message: json!({
                "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                "params": { "uri": fixture["uri"], "diagnostics": message["params"]["context"]["diagnostics"] }
            })
            .to_string(),
        })
        .unwrap();
        assert_eq!(
            serde_json::to_value(&returned.state.diagnostics[fixture["uri"].as_str().unwrap()][0])
                .unwrap(),
            diagnostic,
            "{}",
            case["name"]
        );
    }
}

#[test]
fn client_completion_preserves_refresh_context_and_incomplete_lists() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/lsp/completion-refresh-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let opened = client_open_document(ClientOpenDocumentRequest {
            state: LspClientState::default(),
            uri: "file:///tmp/completion/Main.java".into(),
            language_id: "java".into(),
            text: "class Main {}".into(),
        })
        .unwrap();
        let request: ClientFeatureRequest = serde_json::from_value(json!({
            "state": opened.state, "uri": "file:///tmp/completion/Main.java",
            "method": "textDocument/completion", "position": {"line":0,"utf16Column":0},
            "completionContext": case["context"]
        }))
        .unwrap();
        let requested = client_feature_request(request).unwrap();
        let message: Value = serde_json::from_str(&requested.messages[0]).unwrap();
        assert_eq!(message["params"]["context"], case["context"]);
        let completed = client_apply_server_message(ClientApplyServerMessageRequest {
            state: requested.state,
            message: json!({"jsonrpc":"2.0", "id":message["id"], "result":case["response"]})
                .to_string(),
        })
        .unwrap();
        let result = completed.events[0].result.as_ref().unwrap();
        assert_eq!(result["isIncomplete"], case["isIncomplete"]);
    }
}

#[test]
fn client_completion_rejects_invalid_trigger_context() {
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: "file:///tmp/Main.java".into(),
        language_id: "java".into(),
        text: "class Main {}".into(),
    })
    .unwrap();
    for context in [
        json!({"triggerKind":0}),
        json!({"triggerKind":4}),
        json!({"triggerKind":2}),
        json!({"triggerKind":2,"triggerCharacter":"ab"}),
        json!({"triggerKind":"3"}),
        json!([]),
    ] {
        let request: ClientFeatureRequest = serde_json::from_value(json!({
            "state": opened.state,
            "uri":"file:///tmp/Main.java", "method":"textDocument/completion",
            "position":{"line":0,"utf16Column":0}, "completionContext":context
        }))
        .unwrap();
        let error = client_feature_request(request).unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest));
        assert!(matches!(
            error.message.as_str(),
            "Invalid completion trigger kind" | "Completion trigger character is required"
        ));
    }
}

#[test]
fn inlay_hint_capabilities_track_independent_provider_registrations() {
    for static_provider in [false, true] {
        let initialized = client_initialize(ClientInitializeRequest {
            state: LspClientState::default(),
            root_uri: "file:///workspace".into(),
            process_id: None,
            locale: None,
            initialization_options: None,
        })
        .unwrap();
        let initialize: Value = serde_json::from_str(&initialized.messages[0]).unwrap();
        let mut state = client_apply_server_message(ClientApplyServerMessageRequest {
            state: initialized.state,
            message: json!({"jsonrpc": "2.0", "id": initialize["id"], "result": {
                "capabilities": {"inlayHintProvider": static_provider}
            }})
            .to_string(),
        })
        .unwrap()
        .state;
        let apply = |state, id, method, params| {
            client_apply_server_message(ClientApplyServerMessageRequest {
                state,
                message: json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
                    .to_string(),
            })
            .unwrap()
            .state
        };
        state = apply(
            state,
            2,
            "client/registerCapability",
            json!({"registrations": [
                {"id": "basic", "method": "textDocument/inlayHint"},
                {"id": "resolve", "method": "textDocument/inlayHint", "registerOptions": {"resolveProvider": true}}
            ]}),
        );
        let assert_features = |state: &LspClientState, hints, resolve| {
            assert_eq!(
                state.server_capabilities.iter().any(|f| f == "inlayHints"),
                hints
            );
            assert_eq!(
                state
                    .server_capabilities
                    .iter()
                    .any(|f| f == "inlayHintResolve"),
                resolve
            );
        };
        assert_features(&state, true, true);
        for (id, provider, enabled, resolve) in [
            (3, "unregistered-id", true, true),
            (4, "resolve", true, false),
            (5, "basic", static_provider, false),
        ] {
            state = apply(
                state,
                id,
                "client/unregisterCapability",
                json!({"unregisterations": [
                    {"id": provider, "method": "textDocument/inlayHint"}
                ]}),
            );
            assert_features(&state, enabled, resolve);
        }
    }
}

#[test]
fn signature_help_preserves_selected_indices_when_entries_are_filtered() {
    let result = json!({
        "activeSignature": 1,
        "activeParameter": 2,
        "signatures": [
            {"label": " "},
            {"label": "selected(a, c)", "parameters": [
                {"label": "a"}, {"label": [5, 1]}, {"label": "c"}
            ]},
            {"label": "other(x, y, z)", "parameters": [
                {"label": "x"}, {"label": "y"}, {"label": "z"}
            ]}
        ]
    });
    let normalized = lsp_feature_result_for_method(
        Some("textDocument/signatureHelp"),
        Some(&result),
        &Default::default(),
    )
    .unwrap();
    let help = &normalized["signatureHelp"];
    assert_eq!(help["activeSignature"], 0);
    assert_eq!(help["activeParameter"], 1);
    assert_eq!(help["signatures"][0]["parameters"][1]["label"], "c");
    assert_eq!(help["signatures"][1]["activeParameter"], 0);
}

#[test]
fn client_editor_actions_signature_help_inlay_hints_and_apply_edit_match_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/lsp/editor-actions-hints-v1.json"
    ))
    .unwrap();
    let uri = fixture["uri"].as_str().unwrap();

    let initialized = client_initialize(ClientInitializeRequest {
        state: LspClientState::default(),
        root_uri: "file:///workspace".into(),
        process_id: None,
        locale: None,
        initialization_options: None,
    })
    .unwrap();
    let init_req: Value = serde_json::from_str(&initialized.messages[0]).unwrap();
    assert_eq!(
        init_req["params"]["capabilities"]["textDocument"]["signatureHelp"]["signatureInformation"]
            ["parameterInformation"]["labelOffsetSupport"],
        json!(true)
    );
    assert_eq!(
        init_req["params"]["capabilities"]["textDocument"]["signatureHelp"]["contextSupport"],
        json!(true)
    );
    assert_eq!(
        init_req["params"]["capabilities"]["workspace"]["inlayHint"]["refreshSupport"],
        json!(true)
    );

    let ready = client_apply_server_message(ClientApplyServerMessageRequest {
        state: initialized.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": init_req["id"],
            "result": {
                "capabilities": {
                    "codeActionProvider": { "resolveProvider": true },
                    "executeCommandProvider": { "commands": ["workspace.organizeImports"] },
                    "signatureHelpProvider": {
                        "triggerCharacters": ["(", ","],
                        "retriggerCharacters": [","]
                    },
                    "inlayHintProvider": { "resolveProvider": true }
                }
            }
        })
        .to_string(),
    })
    .unwrap();
    assert!(ready
        .state
        .server_capabilities
        .contains(&"signatureHelp".to_string()));
    assert!(ready
        .state
        .server_capabilities
        .contains(&"inlayHintResolve".to_string()));
    assert_eq!(
        signature_help_options(&ready.state),
        Some(json!({
            "triggerCharacters": ["(", ","],
            "retriggerCharacters": [","]
        }))
    );

    let opened = client_open_document(ClientOpenDocumentRequest {
        state: ready.state,
        uri: uri.to_string(),
        language_id: "rust".into(),
        text: "fn main() {}\n".into(),
    })
    .unwrap();

    // 1. Code actions: context forwarding, disabled filtering, deterministic group sort, and resolve.
    let ca_req = client_feature_request(ClientFeatureRequest {
        state: opened.state,
        uri: uri.to_string(),
        method: "textDocument/codeAction".into(),
        range: Some(LspRange {
            start: LspPosition {
                line: 0,
                utf16_column: 0,
            },
            end: LspPosition {
                line: 0,
                utf16_column: 5,
            },
        }),
        code_action_context: Some(fixture["codeActions"]["context"].clone()),
        ..Default::default()
    })
    .unwrap();
    let ca_wire: Value = serde_json::from_str(&ca_req.messages[0]).unwrap();
    assert_eq!(
        ca_wire["params"]["context"]["only"],
        json!(["quickfix", "refactor"])
    );
    assert_eq!(ca_wire["params"]["context"]["triggerKind"], json!(1));

    let ca_done = client_apply_server_message(ClientApplyServerMessageRequest {
        state: ca_req.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": ca_wire["id"],
            "result": fixture["codeActions"]["serverResult"]
        })
        .to_string(),
    })
    .unwrap();
    let actions = ca_done.events[0].result.as_ref().unwrap()["actions"]
        .as_array()
        .unwrap();
    let actual_summary: Vec<Value> = actions
        .iter()
        .map(|item| {
            json!({
                "title": item["title"],
                "group": item["group"],
                "isPreferred": item["isPreferred"]
            })
        })
        .collect();
    assert_eq!(
        json!(actual_summary),
        fixture["codeActions"]["expectedTitlesAndGroups"]
    );

    let resolve_ca_req = client_feature_request(ClientFeatureRequest {
        state: ca_done.state,
        uri: uri.to_string(),
        method: "codeAction/resolve".into(),
        code_action: Some(actions[2].clone()),
        ..Default::default()
    })
    .unwrap();
    let resolve_ca_wire: Value = serde_json::from_str(&resolve_ca_req.messages[0]).unwrap();
    assert!(resolve_ca_wire["params"].get("group").is_none());
    assert_eq!(
        resolve_ca_wire["params"]["data"],
        json!({ "id": "extract-1" })
    );

    // 2. Signature help: trigger context, string & UTF-16 [start, end] offsets, clamping, and retrigger round-trip.
    let sig_req = client_feature_request(ClientFeatureRequest {
        state: resolve_ca_req.state,
        uri: uri.to_string(),
        method: "textDocument/signatureHelp".into(),
        position: Some(LspPosition {
            line: 0,
            utf16_column: 8,
        }),
        signature_help_context: Some(fixture["signatureHelp"]["triggerContext"].clone()),
        ..Default::default()
    })
    .unwrap();
    let sig_wire: Value = serde_json::from_str(&sig_req.messages[0]).unwrap();
    assert_eq!(sig_wire["params"]["context"]["triggerKind"], json!(2));
    assert_eq!(
        sig_wire["params"]["context"]["triggerCharacter"],
        json!("(")
    );

    let sig_done = client_apply_server_message(ClientApplyServerMessageRequest {
        state: sig_req.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": sig_wire["id"],
            "result": fixture["signatureHelp"]["serverResult"]
        })
        .to_string(),
    })
    .unwrap();
    let sig_value = &sig_done.events[0].result.as_ref().unwrap()["signatureHelp"];
    assert_eq!(sig_value, &fixture["signatureHelp"]["expectedResult"]);

    let retrigger_req = client_feature_request(ClientFeatureRequest {
        state: sig_done.state,
        uri: uri.to_string(),
        method: "textDocument/signatureHelp".into(),
        position: Some(LspPosition {
            line: 0,
            utf16_column: 9,
        }),
        signature_help_context: Some(json!({
            "triggerKind": 3,
            "isRetrigger": true,
            "activeSignatureHelp": sig_value
        })),
        ..Default::default()
    })
    .unwrap();
    let retrigger_wire: Value = serde_json::from_str(&retrigger_req.messages[0]).unwrap();
    assert_eq!(
        retrigger_wire["params"]["context"]["activeSignatureHelp"]["signatures"][1]["parameters"]
            [0]["label"],
        json!([3, 14])
    );

    // 3. Inlay hints: sorting, per-line 8-hint culling, 48-char truncation, resolve, and refresh.
    let hints_req = client_feature_request(ClientFeatureRequest {
        state: retrigger_req.state,
        uri: uri.to_string(),
        method: "textDocument/inlayHint".into(),
        range: Some(LspRange {
            start: LspPosition {
                line: 0,
                utf16_column: 0,
            },
            end: LspPosition {
                line: 10,
                utf16_column: 0,
            },
        }),
        ..Default::default()
    })
    .unwrap();
    let hints_wire: Value = serde_json::from_str(&hints_req.messages[0]).unwrap();
    let hints_done = client_apply_server_message(ClientApplyServerMessageRequest {
        state: hints_req.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": hints_wire["id"],
            "result": fixture["inlayHints"]["serverResult"]
        })
        .to_string(),
    })
    .unwrap();
    let hints = hints_done.events[0].result.as_ref().unwrap()["hints"]
        .as_array()
        .unwrap();
    assert_eq!(
        hints.len(),
        fixture["inlayHints"]["expectedCount"].as_u64().unwrap() as usize
    );
    assert_eq!(
        hints[0]["label"],
        fixture["inlayHints"]["expectedFirstLabel"]
    );
    assert_eq!(
        hints[8]["label"],
        fixture["inlayHints"]["expectedTruncatedEighthOnLine2"]
    );

    let resolve_hint_req = client_feature_request(ClientFeatureRequest {
        state: hints_done.state,
        uri: uri.to_string(),
        method: "inlayHint/resolve".into(),
        inlay_hint: Some(hints[0].clone()),
        ..Default::default()
    })
    .unwrap();
    let resolve_hint_wire: Value = serde_json::from_str(&resolve_hint_req.messages[0]).unwrap();
    assert_eq!(
        resolve_hint_wire["params"]["position"]["character"],
        json!(8)
    );
    assert_eq!(
        resolve_hint_wire["params"]["label"],
        fixture["inlayHints"]["serverResult"][2]["label"]
    );

    let refreshed = client_apply_server_message(ClientApplyServerMessageRequest {
        state: resolve_hint_req.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "srv-refresh-1",
            "method": "workspace/inlayHint/refresh"
        })
        .to_string(),
    })
    .unwrap();
    assert_eq!(refreshed.events[0].kind, "inlayHintsRefresh");
    let refresh_reply: Value = serde_json::from_str(&refreshed.messages[0]).unwrap();
    assert_eq!(refresh_reply["result"], Value::Null);

    // 4. Server-initiated workspace/applyEdit: accepted vs resource operation rejection.
    let accepted_edit = client_apply_server_message(ClientApplyServerMessageRequest {
        state: refreshed.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "srv-edit-1",
            "method": "workspace/applyEdit",
            "params": fixture["workspaceApplyEdit"]["acceptedRequest"]
        })
        .to_string(),
    })
    .unwrap();
    assert!(accepted_edit.messages.is_empty());
    assert_eq!(accepted_edit.events[0].kind, "workspaceApplyEdit");
    assert_eq!(
        accepted_edit.events[0].result.as_ref().unwrap()["label"],
        json!("Apply quick fix")
    );
    assert_eq!(
        accepted_edit.events[0].result.as_ref().unwrap()["documentVersions"],
        fixture["workspaceApplyEdit"]["expectedDocumentVersions"]
    );

    let rejected_edit = client_apply_server_message(ClientApplyServerMessageRequest {
        state: accepted_edit.state,
        message: json!({
            "jsonrpc": "2.0",
            "id": "srv-edit-2",
            "method": "workspace/applyEdit",
            "params": fixture["workspaceApplyEdit"]["rejectedResourceRequest"]
        })
        .to_string(),
    })
    .unwrap();
    assert!(rejected_edit.events.is_empty());
    let reject_reply: Value = serde_json::from_str(&rejected_edit.messages[0]).unwrap();
    assert_eq!(reject_reply["result"]["applied"], json!(false));
    assert_eq!(
        reject_reply["result"]["failureReason"],
        fixture["workspaceApplyEdit"]["expectedRejectedFailureReason"]
    );
}

#[test]
fn workspace_apply_edit_rejects_stale_versions_and_malformed_text_before_forwarding() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/lsp/editor-actions-hints-v1.json"
    ))
    .unwrap();
    let accepted = &fixture["workspaceApplyEdit"]["acceptedRequest"];
    let uri = "file:///workspace/main.rs";
    let opened = client_open_document(ClientOpenDocumentRequest {
        state: LspClientState::default(),
        uri: uri.to_string(),
        language_id: "rust".to_string(),
        text: "fn main() {}\n".to_string(),
    })
    .unwrap();
    let mut stale = accepted.clone();
    stale["edit"]["documentChanges"][0]["textDocument"]["version"] = json!(2);
    let mut missing_text = accepted.clone();
    missing_text["edit"]["documentChanges"][0]["edits"][0]
        .as_object_mut()
        .unwrap()
        .remove("newText");
    let mut missing_position = accepted.clone();
    missing_position["edit"]["documentChanges"][0]["edits"][0]["range"]["start"] =
        json!({ "line": 0 });
    let mut annotated = accepted.clone();
    annotated["edit"]["documentChanges"][0]["edits"][0]["annotationId"] = json!("approval");
    let mut repeated = accepted.clone();
    let repeated_target = repeated["edit"]["documentChanges"][0].clone();
    repeated["edit"]["documentChanges"]
        .as_array_mut()
        .unwrap()
        .push(repeated_target);
    for params in [stale, missing_text, missing_position, annotated, repeated] {
        let response = client_apply_server_message(ClientApplyServerMessageRequest {
            state: opened.state.clone(),
            message: json!({
                "jsonrpc": "2.0",
                "id": "edit-rejected",
                "method": "workspace/applyEdit",
                "params": params
            })
            .to_string(),
        })
        .unwrap();
        assert!(
            response.events.is_empty(),
            "unexpected host edit for {params}"
        );
        let wire: Value = serde_json::from_str(&response.messages[0]).unwrap();
        assert_eq!(wire["result"]["applied"], json!(false));
    }
}

#[test]
fn initialize_locale_matches_fixture_and_omits_unset_key() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/lsp/initialize-locale-v1.json"
    ))
    .unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    for plugin_owned in [false, true] {
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let input = case["input"].as_str().map(str::to_string);
            let valid = case.get("valid").and_then(Value::as_bool).unwrap_or(true);
            let result = client_initialize_for_plugin(
                ClientInitializeRequest {
                    state: LspClientState::default(),
                    root_uri: "file:///workspace".into(),
                    process_id: None,
                    locale: input.clone(),
                    initialization_options: None,
                },
                plugin_owned,
            );
            if !valid {
                let err = result.expect_err(name);
                assert!(matches!(err.code, ErrorCode::InvalidRequest), "{name}");
                assert_eq!(err.details.as_deref(), Some("locale"), "{name}");
                // Never echo raw caller input back in the redacted failure message.
                assert!(err.message.contains("locale"), "{name}");
                continue;
            }
            let initialized = result.expect(name);
            let wire: Value = serde_json::from_str(&initialized.messages[0]).unwrap();
            let params = wire["params"].as_object().expect("initialize params");
            match case["expected"].as_str() {
                Some(expected) => {
                    assert_eq!(params.get("locale"), Some(&json!(expected)), "{name}")
                }
                None => assert!(
                    !params.contains_key("locale"),
                    "{name}: omitted/null locale must omit the wire key"
                ),
            }
        }
    }
}
