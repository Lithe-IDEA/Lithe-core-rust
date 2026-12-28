//! Keys a change carries where the CLI keeps the list of providers: they
//! reach the plugin's `edit` and nothing else.

use super::*;

/// A synthetic key; no real service accepts it.
const KEY: &str = "test-key-not-real";

impl ProvidersTest {
    /// The whole error of a refused change, as Core would format it.
    pub(super) fn refusal_text(&self, change: Value) -> String {
        match self.harness.runtime.execute(
            "agentProviders.apply",
            json!({ "agent": AGENT_KEY, "change": change }),
        ) {
            Ok(answer) => panic!("the change was not refused: {answer}"),
            Err(error) => format!("{error:?}"),
        }
    }

    pub(super) fn provider(&self, id: &str) -> Value {
        self.read()["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|provider| provider["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }
}

/// Fails when `text` shows the synthetic key.
pub(super) fn assert_hidden(text: &str, place: &str) {
    assert!(!text.contains(KEY), "the key shows in {place}");
}

#[test]
fn a_key_reaches_only_the_plugin_edit() {
    let test = ProvidersTest::new("providers keys", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let gamma =
        json!({ "id": "gamma", "name": "Gamma", "baseUrl": "https://gamma.example.test/v1" });

    let ((), logs) = capture::run(false, || {
        assert!(test.apply(json!({ "op": "addProvider", "provider": gamma, "key": KEY })));
        let edits = test.harness.link.calls_of("providers.edit");
        assert_eq!(edits[0]["change"]["key"], KEY, "the plugin gets the key");
        assert_eq!(test.provider("gamma")["keySet"], true);
        assert_eq!(test.provider("alpha")["keySet"], false);
        assert_hidden(&test.read().to_string(), "the read answer");

        assert!(test.apply(json!({ "op": "updateProvider", "provider": {
            "id": "gamma", "name": "Gamma Two", "baseUrl": "https://gamma.example.test/v1"
        } })));
        assert_eq!(
            test.provider("gamma")["keySet"],
            true,
            "a change without a key keeps it"
        );
        assert!(test.apply(json!({ "op": "updateProvider", "provider": gamma, "clearKey": true })));
        assert_eq!(test.provider("gamma")["keySet"], false);
        assert!(test.apply(json!({ "op": "updateProvider", "provider": gamma, "key": KEY })));
        assert_eq!(test.provider("gamma")["keySet"], true);

        // An edit that does not show the change is refused without the key.
        *test.edit.lock().unwrap() = Edit::Wrong;
        let text =
            test.refusal_text(json!({ "op": "updateProvider", "provider": gamma, "key": KEY }));
        assert!(text.contains("agentProviders.editNotApplied"));
        assert_hidden(&text, "an edit refusal");
        *test.edit.lock().unwrap() = Edit::Apply;
    });
    for log in &logs {
        assert_hidden(&format!("{:?}", log.fields), &log.event);
    }
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.providers.change_applied"));
}

#[test]
fn invalid_keys_are_refused_without_being_shown() {
    let test = ProvidersTest::new("providers bad keys", PROVIDER_GRANTS, ALL_OPERATIONS);
    test.write_config(sample_config());
    let gamma = json!({ "id": "gamma", "name": "Gamma" });
    let ((), logs) = capture::run(false, || {
        for (case, key) in [
            ("empty", String::new()),
            ("a line break", format!("{KEY}\n")),
            ("a control character", format!("{KEY}\u{7}")),
            ("too long", format!("{KEY}{}", "k".repeat(1024))),
        ] {
            let change = json!({ "op": "addProvider", "provider": gamma, "key": key });
            assert_eq!(
                test.refused(change.clone()),
                "agentProviders.invalidKey",
                "{case}"
            );
            assert_hidden(&test.refusal_text(change), case);
        }
        assert!(
            test.apply(json!({ "op": "addProvider", "provider": gamma, "key": "k".repeat(1024) }))
        );
        let both =
            json!({ "op": "updateProvider", "provider": gamma, "key": KEY, "clearKey": true });
        assert_eq!(test.refused(both.clone()), "agentProviders.invalidChange");
        assert_hidden(&test.refusal_text(both), "a key and clearKey");
        assert_eq!(
            test.refused(json!({ "op": "addProvider", "provider": gamma, "key": 7 })),
            "agentProviders.invalidChange"
        );
        assert_eq!(
            test.refused(json!({ "op": "setModel", "model": "alpha-small", "key": KEY })),
            "agentProviders.invalidChange",
            "only add and update carry a key"
        );
        assert_eq!(
            test.refused(json!({ "op": "addProvider", "provider": {
                "id": "delta", "name": "Delta", "model": "delta-large"
            } })),
            "agentProviders.invalidChange",
            "a provider names a model only where Lithe keeps the list"
        );
    });
    for log in &logs {
        assert_hidden(&format!("{:?}", log.fields), &log.event);
    }
    assert!(
        test.harness
            .link
            .calls_of("providers.edit")
            .iter()
            .all(|edit| edit["change"]["key"] != KEY),
        "a refused key never reaches the plugin"
    );
}
