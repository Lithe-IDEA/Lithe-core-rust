//! Fixture-driven tests of provider checks: planning, detection, decoding, icons and families.

use crate::{execute, AiErrorCode};
use serde_json::{json, Value};

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../fixtures/ai/provider-probes-v1.json")).unwrap()
}

fn cases<'a>(fixture: &'a Value, key: &str) -> &'a Vec<Value> {
    fixture[key].as_array().expect(key)
}

#[test]
fn plans_match_the_fixture() {
    let fixture = fixture();
    for case in cases(&fixture, "plans") {
        let plan = execute("ai.providerProbe.plan", case["request"].clone()).expect("plans");
        assert_eq!(plan, case["expected"], "{}", case["case"]);
    }
    for case in cases(&fixture, "refusedPlans") {
        let error = execute("ai.providerProbe.plan", case["request"].clone()).unwrap_err();
        assert_eq!(error.code, AiErrorCode::InvalidRequest, "{}", case["case"]);
        assert_eq!(json!(error.message), case["message"], "{}", case["case"]);
    }
}

#[test]
fn detection_plans_every_protocol_in_preference_order() {
    let fixture = fixture();
    for case in cases(&fixture, "detections") {
        let answer = execute("ai.providerProbe.detect", case["request"].clone()).unwrap();
        let base_urls: Vec<Value> = answer["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|candidate| candidate["baseUrl"].clone())
            .collect();
        let urls: Vec<Value> = answer["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|candidate| candidate["url"].clone())
            .collect();
        assert_eq!(
            json!(base_urls),
            case["expectedBaseUrls"],
            "{}",
            case["case"]
        );
        assert_eq!(json!(urls), case["expectedUrls"], "{}", case["case"]);
        assert_eq!(
            answer["needsModel"], case["expectedNeedsModel"],
            "{}",
            case["case"]
        );
    }
    let dup = execute(
        "ai.providerProbe.detect",
        json!({
            "baseUrl": "https://api.example.com/v1",
            "endpoints": [
                { "protocol": "responses", "baseUrl": "https://a.example.com/v1" },
                { "protocol": "responses", "baseUrl": "https://b.example.com/v1" }
            ]
        }),
    )
    .unwrap_err();
    assert_eq!(dup.code, AiErrorCode::InvalidRequest);
}

#[test]
fn decoding_keeps_categories_codes_and_models_only() {
    let fixture = fixture();
    for case in cases(&fixture, "decodes") {
        let answer = execute("ai.providerProbe.decode", case["request"].clone()).unwrap();
        assert_eq!(answer, case["expected"], "{}", case["case"]);
        assert!(!answer.to_string().contains("SECRET"), "{}", case["case"]);
    }
    for case in cases(&fixture, "refusedDecodes") {
        let error = execute("ai.providerProbe.decode", case["request"].clone()).unwrap_err();
        assert_eq!(error.code, AiErrorCode::InvalidRequest, "{}", case["case"]);
    }
}

/// Detection tests a model with the Chat Completions limit field the host named, as
/// `ai.providerProbe.plan` does: a provider whose models refuse the legacy field is
/// still recognized.
#[test]
fn detection_hands_the_chat_limit_field_to_the_probe() {
    let body_for = |payload: Value| {
        execute("ai.providerProbe.detect", payload).unwrap()["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|candidate| candidate["protocol"] == "chatCompletions")
            .unwrap()["body"]
            .clone()
    };
    let base = json!({
        "baseUrl": "https://api.example.com/v1",
        "model": "example-model"
    });
    let default = body_for(base.clone());
    assert_eq!(default["max_tokens"], 16);
    assert!(default.get("max_completion_tokens").is_none());

    let mut modern = base.clone();
    modern["chatTokenLimitField"] = json!("max_completion_tokens");
    let modern_body = body_for(modern);
    assert_eq!(modern_body["max_completion_tokens"], 16);
    assert!(modern_body.get("max_tokens").is_none());

    let mut refused = base;
    refused["chatTokenLimitField"] = json!("max_output_tokens");
    assert_eq!(
        execute("ai.providerProbe.detect", refused)
            .unwrap_err()
            .message,
        "AI_PROVIDER_PROBE_INVALID_REQUEST"
    );
}

#[test]
fn icon_candidates_try_the_site_before_the_api_host() {
    let fixture = fixture();
    for case in cases(&fixture, "iconCandidates") {
        let answer = execute("ai.providerProbe.iconCandidates", case["request"].clone()).unwrap();
        assert_eq!(answer["urls"], case["expectedUrls"], "{}", case["case"]);
    }
}

#[test]
fn families_put_the_newest_model_first() {
    let fixture = fixture();
    for case in cases(&fixture, "families") {
        let answer = execute(
            "ai.providerModels.families",
            json!({ "models": case["models"] }),
        )
        .unwrap();
        assert_eq!(answer["families"], case["expected"], "{}", case["case"]);
    }
    let error = execute(
        "ai.providerModels.families",
        json!({ "models": ["bad id"] }),
    )
    .unwrap_err();
    assert_eq!(error.message, "AI_PROVIDER_PROBE_INVALID_MODEL");
}

#[test]
fn a_dated_family_member_is_not_its_own_family() {
    assert_eq!(
        crate::provider_probe::family_for_test("gpt-4o-2024-08-06"),
        crate::provider_probe::family_for_test("gpt-4o")
    );
}
