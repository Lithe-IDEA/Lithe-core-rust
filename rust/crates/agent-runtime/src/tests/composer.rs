//! Composer rules, atomic catalog replacement and prompt references with a synthetic backend.

use super::*;

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../../fixtures/agents/composer-v1.json")).unwrap()
}

#[test]
fn composer_fixture_has_byte_offsets_replacement_and_reconciliation() {
    let h = Harness::new("composer-rules", ALL_GRANTS);
    let f = fixture();
    for case in f["analyze"].as_array().unwrap() {
        assert_eq!(
            h.run("agents.composerAnalyze", case["request"].clone()),
            case["expected"],
            "{case}"
        );
    }
    for case in f["invalidAnalyze"].as_array().unwrap() {
        assert_eq!(
            h.refused("agents.composerAnalyze", case["request"].clone()),
            case["code"]
        );
    }
    for case in f["reconcile"].as_array().unwrap() {
        assert_eq!(
            h.run("agents.composerReconcile", case["request"].clone()),
            case["expected"]
        );
    }
    for command in ["agents.composerAnalyze", "agents.composerReconcile"] {
        let mut request = json!({"text":"a".repeat((1<<20)+1),"cursor":0});
        if command.ends_with("Reconcile") {
            request.as_object_mut().unwrap().remove("cursor");
            request["references"] = json!([]);
        }
        assert_eq!(h.refused(command, request), "agents.invalidComposerText");
    }
}

#[test]
fn composer_reports_replace_project_and_refuse_atomically_without_logging_content() {
    let mut h = Harness::new("composer-reports", ALL_GRANTS);
    let mut payload = h.start_payload();
    payload["projection"] = json!(true);
    let session = h.run("agents.start", payload)["session"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        h.link
            .await_notice(AGENTS_DID_START, |p| p["session"] == session)["composerItems"],
        true
    );
    assert!(h.sessions()[0].get("composerItems").is_none());
    let f = fixture();
    let event = json!({"kind":"composerItems","items":f["items"]});
    h.report(&session, json!([event])).unwrap();
    assert_eq!(h.next_event(&session, "composerItems")["items"], f["items"]);
    assert_eq!(h.sessions()[0]["composerItems"], f["items"]);
    let view = h.run("agents.projection", json!({"op":"read","session":session}));
    assert_eq!(view["header"]["composerItems"], f["items"]);
    let invalid = [
        json!({"kind":"composerItems","items":[{"id":"secret-item-id","kind":"skill","name":"secret name"}]}),
        json!({"kind":"composerItems","turn":0,"items":[]}),
        json!({"kind":"composerItems","items":[{"id":"secret-item-id","kind":"unknown-secret","name":"secret-name"}]}),
        json!({"kind":"composerItems","items":[{"id":"x","kind":"command","name":"one"},{"id":"x","kind":"command","name":"two"}]}),
    ];
    for bad in invalid {
        let (error, logs) = capture::run(false, || {
            h.report(&session, json!([{"kind":"composerItems","items":[]},bad]))
                .unwrap_err()
        });
        assert_eq!(error.code, codes::HOST_INVALID_PARAMS);
        assert!(!error.message.contains("secret"));
        let log = logs
            .iter()
            .find(|l| l.event == "agent.report.rejected")
            .unwrap();
        assert_eq!(log.fields["code"], codes::HOST_INVALID_PARAMS);
        assert!(!format!("{logs:?}").contains("secret"));
        assert_eq!(h.sessions()[0]["composerItems"], f["items"]);
    }
    let many: Vec<_> = (0..513)
        .map(|i| json!({"kind":"command","id":i.to_string(),"name":"ok"}))
        .collect();
    assert_eq!(
        h.report(&session, json!([{"kind":"composerItems","items":many}]))
            .unwrap_err()
            .code,
        codes::HOST_LIMIT_EXCEEDED
    );
    h.report(&session, json!([{"kind":"composerItems","items":[]}]))
        .unwrap();
    assert_eq!(h.sessions()[0]["composerItems"], json!([]));
    assert_eq!(
        h.run(
            "agents.composerSuggest",
            json!({"session":session,"text":"/","cursor":1})
        )["source"],
        "session"
    );
}

#[test]
fn composer_item_and_reference_limits_are_utf8_bytes() {
    use crate::composer::{Item, Items};
    let good = json!({"id":"i".repeat(256),"kind":"skill","name":"中".repeat(42),"description":"d".repeat(1024),"argumentHint":"h".repeat(256),"source":"s".repeat(64)});
    let item: Item = serde_json::from_value(good.clone()).unwrap();
    assert!(item.valid());
    for (key, value) in [
        ("id", json!("")),
        ("id", json!("i".repeat(257))),
        ("name", json!("中".repeat(43))),
        ("name", json!("/a")),
        ("name", json!("$a")),
        ("name", json!("a\u{2003}b")),
        ("name", json!("a\u{7f}")),
        ("description", json!("d".repeat(1025))),
        ("argumentHint", json!("h".repeat(257))),
        ("source", json!("s".repeat(65))),
    ] {
        let mut bad = good.clone();
        bad[key] = value;
        assert!(
            !serde_json::from_value::<Item>(bad).unwrap().valid(),
            "{key}"
        );
    }
    for bad in [
        json!({"id":"x","kind":"skill","name":"ok","description":null}),
        json!({"id":"x","kind":"skill","name":"ok","argumentHint":null}),
        json!({"id":"x","kind":"skill","name":"ok","source":null}),
        json!({"id":"x","kind":"skill","name":"ok","extra":true}),
        json!({"id":"x","kind":"skill"}),
    ] {
        assert!(serde_json::from_value::<Item>(bad).is_err());
    }
    let mut other = item.clone();
    other.kind = crate::composer::Kind::Mcp;
    assert!(Items {
        items: vec![item.clone(), other]
    }
    .check()
    .is_ok());
    assert!(Items {
        items: (0..512)
            .map(|i| {
                let mut x = item.clone();
                x.id = i.to_string();
                x
            })
            .collect()
    }
    .check()
    .is_ok());
    let h = Harness::new("composer-ref-limits", ALL_GRANTS);
    let r = json!({"kind":"skill","id":"s","name":"check"});
    assert_eq!(
        h.refused(
            "agents.composerReconcile",
            json!({"text":"$check","references":vec![r;65]})
        ),
        "agents.tooManyReferences"
    );
    assert_eq!(
        h.refused(
            "agents.composerReconcile",
            json!({"text":"$check","references":[{"kind":"skill","id":"","name":"check"}]})
        ),
        "agents.invalidReferences"
    );
}

#[test]
fn composer_invalid_prompt_references_leave_turn_queue_and_projection_unchanged() {
    let h = Harness::new("composer-invalid-prompt", ALL_GRANTS);
    let mut payload = h.start_payload();
    payload["projection"] = json!(true);
    let session = h.run("agents.start", payload)["session"]
        .as_str()
        .unwrap()
        .to_string();
    let before = h.run("agents.projection", json!({"op":"read","session":session}));
    for (references, code) in [
        (
            json!(vec![
                json!({"kind":"skill","id":"secret-id","name":"check"});
                65
            ]),
            "agents.tooManyReferences",
        ),
        (
            json!([{"kind":"skill","id":"secret-id","name":"secret name"}]),
            "agents.invalidReferences",
        ),
        (
            json!([{"kind":"secret-kind","id":"secret-id","name":"check"}]),
            "agents.invalidPayload",
        ),
        (
            json!([{"kind":"skill","id":"secret-id","name":"check","extra":true}]),
            "agents.invalidPayload",
        ),
        (Value::Null, "agents.invalidPayload"),
    ] {
        assert_eq!(
            h.refused(
                "agents.prompt",
                json!({"session":session,"text":"secret-draft","references":references})
            ),
            code
        );
        assert_eq!(
            h.run("agents.projection", json!({"op":"read","session":session})),
            before
        );
    }
    h.run("agents.prompt", json!({"session":session,"text":"plain"}));
    assert_eq!(h.link.await_notice(AGENTS_DID_PROMPT, |_| true)["turn"], 1);
}

#[test]
fn composer_suggestions_bound_results_and_break_unicode_ties_stably() {
    let h = Harness::new("composer-bounded", ALL_GRANTS);
    let session = h.start();
    let mut items: Vec<_> = (0..60)
        .rev()
        .map(|i| json!({"id":i.to_string(),"kind":"skill","name":format!("item{i:02}")}))
        .collect();
    items.extend([
        json!({"id":"b","kind":"skill","name":"İtem"}),
        json!({"id":"a","kind":"mcp","name":"İtem"}),
        json!({"id":"a","kind":"skill","name":"İtem"}),
    ]);
    h.report(&session, json!([{"kind":"composerItems","items":items}]))
        .unwrap();
    let answer = h.run(
        "agents.composerSuggest",
        json!({"session":session,"text":"$","cursor":1}),
    );
    assert_eq!(answer["items"].as_array().unwrap().len(), 50);
    assert_eq!(answer["items"][0]["name"], "item00");
    assert_eq!(answer["items"][49]["name"], "item49");
    let answer = h.run(
        "agents.composerSuggest",
        json!({"session":session,"text":"$i\u{307}","cursor":4}),
    );
    assert_eq!(
        answer["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| (item["kind"].as_str().unwrap(), item["id"].as_str().unwrap()))
            .collect::<Vec<_>>(),
        [("skill", "a"), ("skill", "b"), ("mcp", "a")]
    );
    assert_eq!(answer["items"][0]["matchSpans"], json!([[0, 2]]));
    for field in ["session", "agent"] {
        let mut request = json!({"text":"/","cursor":1});
        request[field] = Value::Null;
        assert_eq!(
            h.refused("agents.composerSuggest", request),
            "agents.invalidPayload"
        );
    }
}

#[test]
fn composer_suggestions_rank_and_highlight_deterministically_and_normalize_yen() {
    let h = Harness::new("composer-matching", ALL_GRANTS);
    let session = h.start();
    let f = fixture();
    h.report(
        &session,
        json!([{"kind":"composerItems","items":f["items"]}]),
    )
    .unwrap();
    let request = json!({"session":session,"text":"/rev","cursor":4});
    let answer = h.run("agents.composerSuggest", request.clone());
    assert_eq!(answer, h.run("agents.composerSuggest", request));
    let names: Vec<_> = answer["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["review", "zReview", "r-e-v"]);
    assert_eq!(answer["items"][0]["matchSpans"], json!([[0, 3]]));
    assert_eq!(answer["items"][1]["matchSpans"], json!([[1, 4]]));
    assert_eq!(
        answer["items"][2]["matchSpans"],
        json!([[0, 1], [2, 3], [4, 5]])
    );
    assert_eq!(answer["items"][0]["insertText"], "/review ");
    let resource = h.run(
        "agents.composerSuggest",
        json!({"session":session,"text":"¥检c","cursor":6,"limit":1}),
    );
    assert_eq!(resource["items"][0]["insertText"], "$检查Changes ");
    assert_eq!(resource["items"][0]["matchSpans"], json!([[0, 3], [6, 7]]));
    assert_eq!(
        h.refused(
            "agents.composerSuggest",
            json!({"text":"/","cursor":1,"limit":51})
        ),
        "agents.invalidComposerLimit"
    );
    assert_eq!(
        h.run(
            "agents.composerSuggest",
            json!({"session":"unknown","text":"@file","cursor":5})
        )["items"],
        json!([])
    );
    assert_eq!(
        h.run("agents.composerSuggest", json!({"text":"/","cursor":1}))["source"],
        "none"
    );
    assert_eq!(
        h.refused(
            "agents.composerSuggest",
            json!({"session":session,"agent":"other","text":"/","cursor":1})
        ),
        "agents.unknownAgent"
    );
}

#[test]
fn composer_prompt_references_survive_queue_steering_and_recovery() {
    let h = Harness::new("composer-prompt", ALL_GRANTS);
    let mut payload = h.start_payload();
    payload["projection"] = json!(true);
    let session = h.run("agents.start", payload)["session"]
        .as_str()
        .unwrap()
        .to_string();
    let r = json!({"kind":"skill","id":"opaque-secret-id","name":"check"});
    let refs = json!([r]);
    h.run("agents.prompt",json!({"session":session,"text":"$check","references":[r,r,{"kind":"mcp","id":"deleted","name":"gone"}]}));
    assert_eq!(
        h.link.await_notice(AGENTS_DID_PROMPT, |p| p["turn"] == 1)["references"],
        refs
    );
    h.run(
        "agents.prompt",
        json!({"session":session,"mode":"queue","text":"$check","references":refs}),
    );
    assert_eq!(
        h.sessions()[0]["interaction"]["queue"][0]["references"],
        refs
    );
    h.report(&session,json!([{"kind":"turnEnded","turn":1,"reason":"completed"},{"kind":"interactionCapabilities","steering":true}])).unwrap();
    assert_eq!(
        h.link.await_notice(AGENTS_DID_PROMPT, |p| p["turn"] == 2)["references"],
        refs
    );
    let steer=h.run("agents.prompt",json!({"session":session,"mode":"steer","expectedTurn":2,"text":"$check","references":refs}));
    assert_eq!(
        h.link
            .await_notice(AGENTS_DID_PROMPT, |p| p["input"] == steer["input"])["references"],
        refs
    );
    h.report(&session,json!([{"kind":"inputResolved","turn":2,"input":steer["input"],"accepted":false,"code":"internal_error"}])).unwrap();
    let batch = h.run("agents.waitEvents", json!({"after":0}));
    assert_eq!(
        batch["recoveries"][0]["event"]["content"]["references"],
        refs
    );
    let view = h.run("agents.projection", json!({"op":"read","session":session}));
    assert_eq!(view["rows"][0]["references"], refs);
    h.report(
        &session,
        json!([{"kind":"turnEnded","turn":2,"reason":"completed"}]),
    )
    .unwrap();
    h.run(
        "agents.prompt",
        json!({"session":session,"text":"plain","references":refs}),
    );
    assert!(h
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["turn"] == 3)
        .get("references")
        .is_none());
}
