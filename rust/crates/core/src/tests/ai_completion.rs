//! The `ai.completion.*` commands through Core's JSON dispatcher, against the
//! shared fixture the `lithe-ai` crate also uses.

use serde_json::{json, Value};

fn completion_fixture() -> Value {
    serde_json::from_str(include_str!("../../../../fixtures/ai/completion-v1.json")).unwrap()
}

fn call(command: &str, payload: Value) -> Value {
    serde_json::from_str(&crate::execute_json(
        &json!({"id":"completion","command":command,"payload":payload}).to_string(),
    ))
    .unwrap()
}

#[test]
fn core_routes_completion_plans_and_decodes_through_the_ai_crate() {
    let fixture = completion_fixture();
    for case in fixture["responses"].as_array().unwrap() {
        let protocol = case["protocol"].as_str().unwrap();
        let mut provider = fixture["provider"].clone();
        provider["apiProtocol"] = json!(protocol);
        let plan = call(
            "ai.completion.plan",
            json!({
                "provider": provider,
                "options": fixture["options"],
                "system": fixture["system"],
                "prompt": fixture["prompt"],
            }),
        );
        assert_eq!(plan["ok"], true, "{protocol}: {plan}");
        assert_eq!(
            plan["data"]["body"][case["tokenField"].as_str().unwrap()],
            fixture["expectedPrompt"]["outputTokens"],
            "{protocol}"
        );
        let decoded = call(
            "ai.completion.decode",
            json!({"protocol": protocol, "response": case["body"]}),
        );
        assert_eq!(decoded["ok"], true, "{protocol}: {decoded}");
        assert_eq!(decoded["data"]["text"], case["expectedText"], "{protocol}");
    }
    // The plan omits an unknown option the same way the other AI commands do:
    // a malformed payload is `invalid_request` with the shared stable code.
    let missing = call(
        "ai.completion.plan",
        json!({"provider": fixture["provider"]}),
    );
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["error"]["message"], "AI_COMMIT_INVALID_OPTIONS");
    assert!(!missing.to_string().contains("fixture-provider"));
}
