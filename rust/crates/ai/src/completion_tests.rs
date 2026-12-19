//! Shared-fixture tests for one-shot completions.

use super::{decode_completion, execute_json, plan_completion, CompletionOptions, Provider};
use serde_json::{json, Value};

fn completion_fixture() -> Value {
    serde_json::from_str(include_str!("../../../fixtures/ai/completion-v1.json")).unwrap()
}

/// The system and user text a protocol carries in the planned body.
fn prompts(protocol: &str, body: &Value) -> (String, String) {
    match protocol {
        "responses" => (
            body["input"][0]["content"].as_str().unwrap().into(),
            body["input"][1]["content"].as_str().unwrap().into(),
        ),
        "chatCompletions" => (
            body["messages"][0]["content"].as_str().unwrap().into(),
            body["messages"][1]["content"].as_str().unwrap().into(),
        ),
        _ => (
            body["system"].as_str().unwrap().into(),
            body["messages"][0]["content"].as_str().unwrap().into(),
        ),
    }
}

#[test]
fn completion_plans_and_decodes_every_protocol_from_the_shared_fixture() {
    let fixture = completion_fixture();
    let mut provider: Provider = serde_json::from_value(fixture["provider"].clone()).unwrap();
    let options: CompletionOptions = serde_json::from_value(fixture["options"].clone()).unwrap();
    let system = fixture["system"].as_str().unwrap();
    let prompt = fixture["prompt"].as_str().unwrap();
    let expected = &fixture["expectedPrompt"];
    for case in fixture["responses"].as_array().unwrap() {
        let protocol = case["protocol"].as_str().unwrap();
        provider.api_protocol = protocol.into();
        let plan = plan_completion(&provider, &options, system, prompt).unwrap();
        assert_eq!(
            plan.body[case["tokenField"].as_str().unwrap()],
            expected["outputTokens"],
            "{protocol}"
        );
        let (planned_system, planned_user) = prompts(protocol, &plan.body);
        assert_eq!(planned_system, expected["system"], "{protocol}");
        assert_eq!(planned_user, expected["user"], "{protocol}");
        // No sampling temperature and no streaming for a one-shot completion.
        assert!(plan.body.get("temperature").is_none(), "{protocol}");
        assert!(plan.body.get("stream").is_none(), "{protocol}");
        assert_eq!(
            decode_completion(protocol, &case["body"]).unwrap(),
            case["expectedText"].as_str().unwrap(),
            "{protocol}"
        );
    }
}

#[test]
fn a_blank_system_instruction_falls_back_to_cores_default() {
    let fixture = completion_fixture();
    let provider: Provider = serde_json::from_value(fixture["provider"].clone()).unwrap();
    let options = CompletionOptions::default();
    let prompt = fixture["prompt"].as_str().unwrap();
    for system in ["", "   \n"] {
        let plan = plan_completion(&provider, &options, system, prompt).unwrap();
        let (planned_system, _) = prompts("chatCompletions", &plan.body);
        assert!(
            planned_system
                .starts_with(fixture["expectedPrompt"]["defaultSystem"].as_str().unwrap()),
            "{system:?}: {planned_system}"
        );
    }
    // The omitted options object and `reasoningEffort: "default"` plan the same
    // body: the field is omitted, leaving the server default.
    let explicit = CompletionOptions {
        reasoning_effort: "default".into(),
    };
    let plain = plan_completion(&provider, &options, "s", prompt).unwrap();
    let same = plan_completion(&provider, &explicit, "s", prompt).unwrap();
    assert_eq!(plain.body, same.body);
    assert!(plain.body.get("reasoning_effort").is_none());
    let high = CompletionOptions {
        reasoning_effort: "high".into(),
    };
    let raised = plan_completion(&provider, &high, "s", prompt).unwrap();
    assert_eq!(raised.body["reasoning_effort"], "high");
}

#[test]
fn completion_rejections_match_the_shared_fixture() {
    let fixture = completion_fixture();
    for case in fixture["planRejections"].as_array().unwrap() {
        let mut provider_json = fixture["provider"].clone();
        if let Some(patch) = case.get("provider") {
            for (key, value) in patch.as_object().unwrap() {
                provider_json[key] = value.clone();
            }
        }
        let provider: Provider = serde_json::from_value(provider_json).unwrap();
        let options: CompletionOptions = serde_json::from_value(
            case.get("options")
                .cloned()
                .unwrap_or_else(|| fixture["options"].clone()),
        )
        .unwrap();
        let prompt = case
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| fixture["prompt"].as_str().unwrap().to_owned());
        let prompt = match case.get("promptBytes").and_then(Value::as_u64) {
            Some(bytes) => "p".repeat(bytes as usize),
            None => prompt,
        };
        let system = match case.get("systemBytes").and_then(Value::as_u64) {
            Some(bytes) => "s".repeat(bytes as usize),
            None => fixture["system"].as_str().unwrap().to_owned(),
        };
        assert_eq!(
            plan_completion(&provider, &options, &system, &prompt).err(),
            case["code"].as_str(),
            "{}",
            case["case"]
        );
    }
    for case in fixture["decodeRejections"].as_array().unwrap() {
        assert_eq!(
            decode_completion(case["protocol"].as_str().unwrap(), &case["body"]).err(),
            case["code"].as_str(),
            "{}",
            case["case"]
        );
    }
}

#[test]
fn completion_json_commands_never_echo_the_prompt() {
    let fixture = completion_fixture();
    let response: Value = serde_json::from_str(&execute_json(
        &json!({"id":"plan","command":"ai.completion.plan","payload":{
            "provider": fixture["provider"], "system": fixture["system"], "prompt": fixture["prompt"]
        }})
        .to_string(),
    ))
    .unwrap();
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(
        response["data"]["url"],
        "https://api.example.com/v1/chat/completions"
    );
    assert_eq!(
        response["data"]["body"]["messages"][1]["content"],
        fixture["prompt"]
    );
    let decoded: Value = serde_json::from_str(&execute_json(
        &json!({"id":"decode","command":"ai.completion.decode","payload":{
            "protocol": "chatCompletions", "response": fixture["responses"][1]["body"]
        }})
        .to_string(),
    ))
    .unwrap();
    assert_eq!(decoded["data"]["text"], "The selection sorts the list.");
    let mut provider = fixture["provider"].clone();
    provider["model"] = json!("");
    let rejected = execute_json(
        &json!({"id":"bad","command":"ai.completion.plan","payload":{
            "provider": provider, "prompt": "private-prompt"
        }})
        .to_string(),
    );
    assert!(
        rejected.contains("AI_COMMIT_INVALID_PROVIDER"),
        "{rejected}"
    );
    assert!(!rejected.contains("private-prompt"));
    let over = execute_json(
        &json!({"id":"long","command":"ai.completion.plan","payload":{
            "provider": fixture["provider"], "prompt": "q".repeat(32_001)
        }})
        .to_string(),
    );
    assert!(over.contains("AI_COMPLETION_PROMPT_TOO_LONG"));
    assert!(!over.contains("qqqq"));
}
