use super::*;
use serde_json::Value;

#[test]
fn text_edits_use_lsp_utf16_positions() {
    let response = apply_text_edits(ApplyTextEditsRequest {
        text: "one 😀\ntwo three\n".to_string(),
        edits: vec![
            LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        utf16_column: 4,
                    },
                    end: LspPosition {
                        line: 0,
                        utf16_column: 6,
                    },
                },
                new_text: "rocket".to_string(),
            },
            LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 1,
                        utf16_column: 4,
                    },
                    end: LspPosition {
                        line: 1,
                        utf16_column: 9,
                    },
                },
                new_text: "four".to_string(),
            },
        ],
    })
    .unwrap();

    assert_eq!(response.text, "one rocket\ntwo four\n");
}

#[test]
fn text_edits_reject_invalid_and_overlapping_ranges() {
    let invalid = apply_text_edits(ApplyTextEditsRequest {
        text: "one line".to_string(),
        edits: vec![LspTextEdit {
            range: LspRange {
                start: LspPosition {
                    line: 9,
                    utf16_column: 0,
                },
                end: LspPosition {
                    line: 9,
                    utf16_column: 1,
                },
            },
            new_text: "x".to_string(),
        }],
    })
    .unwrap_err();
    assert_eq!(invalid.details.as_deref(), Some("invalidRange"));

    let overlapping = apply_text_edits(ApplyTextEditsRequest {
        text: "one line".to_string(),
        edits: vec![
            LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        utf16_column: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        utf16_column: 4,
                    },
                },
                new_text: "a".to_string(),
            },
            LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        utf16_column: 2,
                    },
                    end: LspPosition {
                        line: 0,
                        utf16_column: 6,
                    },
                },
                new_text: "b".to_string(),
            },
        ],
    })
    .unwrap_err();
    assert_eq!(overlapping.details.as_deref(), Some("overlappingEdits"));
}

#[test]
fn snippet_plain_text_removes_tab_stops_and_keeps_defaults() {
    assert_eq!(snippet_plain_text("print(${1:value})$0"), "print(value)");
    assert_eq!(snippet_plain_text("${1:let} ${2:name} = $3"), "let name = ");
}

#[test]
fn snippet_stops_follow_their_numbers_and_end_at_the_final_one() {
    let places = |value: &str| {
        let snippet = plain_snippet(PlainSnippetRequest {
            value: value.to_owned(),
        });
        let stops: Vec<String> = snippet
            .stops
            .iter()
            .map(|stop| format!("{}:{}", stop.start, &snippet.text[stop.start..stop.end]))
            .collect();
        (snippet.text, stops)
    };
    let expect = |value: &str, text: &str, stops: &[&str]| {
        let expected: Vec<String> = stops.iter().map(ToString::to_string).collect();
        assert_eq!(places(value), (text.to_owned(), expected), "{value}");
    };
    expect("plain", "plain", &[]);
    expect("f(${2:b}, ${1:é})$0;", "f(b, é);", &["5:é", "2:b", "8:"]);
    expect("$1 = 1", " = 1", &["0:", "4:"]);
    // A nested stop lies inside the default text of its placeholder.
    expect("${1:a(${2:b})}", "a(b)", &["0:a(b)", "2:b", "4:"]);
    // A repeated number shows the same text and is visited once.
    expect("for ${1:i} in $1", "for i in i", &["4:i", "10:"]);
    expect("${1|one,two|}!", "one!", &["0:one", "4:"]);
    // Escapes, variables and what only resembles syntax stay text.
    expect(r"\$5 \} $", r"$5 } $", &[]);
    expect("$name ${name} ${1/x/y/}", "$name ${name} ${1/x/y/}", &[]);
    expect("${1:open", "open", &["0:open", "4:"]);
}

#[test]
fn snippets_neither_recurse_nor_repeat_without_bound() {
    // What nests too deep stays text.
    let nested = snippet_plain_text(&"${1:".repeat(100_000));
    assert!(nested.len() > 100_000);
    let repeated = snippet_plain_text(&format!(
        "${{1:{}}}{}",
        "x".repeat(100_000),
        "$1".repeat(10_000)
    ));
    assert!(repeated.len() <= 1024 * 1024);
}

#[test]
fn builtin_completion_returns_current_file_identifiers_for_prefix() {
    let response = builtin_completions(BuiltinRequest {
        file_path: "/tmp/main.swift".to_string(),
        text: "struct RocketShip {}\nlet rocketSpeed = Roc\n".to_string(),
        position: LspPosition {
            line: 1,
            utf16_column: 19,
        },
    })
    .unwrap();

    assert!(response.items.iter().any(|item| item.label == "RocketShip"));
    let item = response
        .items
        .iter()
        .find(|item| item.label == "RocketShip")
        .unwrap();
    assert_eq!(item.text_edit.range.start.utf16_column, 18);
    assert_eq!(item.text_edit.new_text, "RocketShip");
}

#[test]
fn builtin_hover_returns_current_identifier_range() {
    let response = builtin_hover(BuiltinRequest {
        file_path: "/tmp/main.rs".to_string(),
        text: "fn launch() {}\n".to_string(),
        position: LspPosition {
            line: 0,
            utf16_column: 4,
        },
    })
    .unwrap();

    let hover = response.hover.unwrap();
    assert_eq!(hover.contents, "`launch`");
    assert_eq!(hover.range.start.utf16_column, 3);
    assert_eq!(hover.range.end.utf16_column, 9);
}

#[test]
fn builtin_navigation_prefers_declarations_and_finds_references() {
    let text = "let service = 1\nprint(service)\n";
    let definitions = builtin_navigation(BuiltinNavigationRequest {
        file_path: "/tmp/main.swift".to_string(),
        text: text.to_string(),
        position: LspPosition {
            line: 1,
            utf16_column: 8,
        },
        method: "textDocument/definition".to_string(),
    })
    .unwrap();
    assert_eq!(definitions.locations.len(), 1);
    assert_eq!(definitions.locations[0].range.start.line, 0);
    assert_eq!(definitions.locations[0].range.start.utf16_column, 4);

    let references = builtin_navigation(BuiltinNavigationRequest {
        file_path: "/tmp/main.swift".to_string(),
        text: text.to_string(),
        position: LspPosition {
            line: 1,
            utf16_column: 8,
        },
        method: "textDocument/references".to_string(),
    })
    .unwrap();
    assert_eq!(references.locations.len(), 2);
}

#[test]
fn text_edits_follow_shared_windows_fixture() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/lsp/text-edits-v1.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let edits: Vec<Value> = case["edits"].as_array().unwrap().iter().map(|edit| serde_json::json!({
            "range": { "start": { "line": edit["range"]["start"]["line"], "utf16Column": edit["range"]["start"]["character"] },
                       "end": { "line": edit["range"]["end"]["line"], "utf16Column": edit["range"]["end"]["character"] } },
            "newText": edit["newText"]
        })).collect();
        let result = apply_text_edits(
            serde_json::from_value(serde_json::json!({ "text": case["text"], "edits": edits }))
                .unwrap(),
        );
        if let Some(expected) = case.get("expectedError") {
            assert_eq!(
                result.unwrap_err().details.as_deref(),
                expected.as_str(),
                "{}",
                case["name"]
            );
        } else {
            assert_eq!(
                result.unwrap().text,
                case["expectedText"].as_str().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
}

#[test]
fn text_edits_of_other_lengths_keep_the_text_between_them() {
    let edit = |line: i64, start: i64, end: i64, text: &str| LspTextEdit {
        range: LspRange {
            start: LspPosition {
                line,
                utf16_column: start,
            },
            end: LspPosition {
                line,
                utf16_column: end,
            },
        },
        new_text: text.to_string(),
    };
    // Out of order, with a deletion, adjacent edits, and two insertions at one position, which
    // keep the order they were given in.
    let response = apply_text_edits(ApplyTextEditsRequest {
        text: "a😀b = old;\r\nold(old)\nend".to_string(),
        edits: vec![
            edit(2, 3, 3, "!"),
            edit(1, 4, 7, ""),
            edit(0, 7, 10, "renamed"),
            edit(1, 0, 3, "longer"),
            edit(1, 3, 3, "<1>"),
            edit(1, 3, 3, "<2>"),
            edit(0, 0, 0, "é"),
        ],
    })
    .unwrap();
    assert_eq!(response.text, "éa😀b = renamed;\r\nlonger<1><2>()\nend!");
}
