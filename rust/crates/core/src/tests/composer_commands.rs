//! Composer rules are available through the application JSON dispatcher.

use serde_json::{json, Value};

#[test]
fn composer_commands_match_the_shared_fixture() {
    let f: Value =
        serde_json::from_str(include_str!("../../../../fixtures/agents/composer-v1.json")).unwrap();
    for (section, command) in [
        ("analyze", "agents.composerAnalyze"),
        ("reconcile", "agents.composerReconcile"),
    ] {
        for case in f[section].as_array().unwrap() {
            let request = json!({"id":"composer","command":command,"payload":case["request"]});
            let result: Value =
                serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(result["data"], case["expected"]);
        }
    }
    let request = json!({"id":"composer","command":"agents.composerSuggest","payload":{"text":"@src","cursor":4}});
    let result: Value = serde_json::from_str(&crate::execute_json(&request.to_string())).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["data"]["analysis"]["triggerKind"], "file");
    assert_eq!(result["data"]["items"], json!([]));
}

#[test]
fn composer_failures_trace_stable_reasons_without_draft_or_reference_content() {
    use lithe_diagnostics::core_events::capture;
    for (command, payload, code) in [
        (
            "agents.composerAnalyze",
            json!({"text":"secret-draft", "cursor":99}),
            "agents.invalidComposerCursor",
        ),
        (
            "agents.composerReconcile",
            json!({"text":"secret-draft", "references":[{"kind":"secret-kind","id":"secret-id","name":"secret-name"}]}),
            "agents.invalidPayload",
        ),
        (
            "agents.prompt",
            json!({"session":"none", "text":"secret-draft", "references":[{"kind":"skill","id":"", "name":"secret-name"}]}),
            "agents.invalidReferences",
        ),
    ] {
        let request = json!({"id":"composer-check", "command":command, "origin":{"source":"user"}, "payload":payload});
        let (_, events) = capture::run(false, || crate::execute_json(&request.to_string()));
        let failure = events
            .iter()
            .find(|event| event.event == "app.core.request.failed")
            .unwrap();
        assert_eq!(failure.fields["method"], command);
        assert_eq!(failure.fields["error_code"], code);
        assert_eq!(failure.op.as_deref(), Some("composer-check"));
        assert!(!serde_json::to_string(&events).unwrap().contains("secret"));
    }
    let (_, events) = capture::run(true, || {
        crate::execute_json(
            &json!({"command":"agents.composerAnalyze", "payload":{"text":"/secret", "cursor":7}})
                .to_string(),
        )
    });
    assert!(events.is_empty());
}
