//! Verifies `initialize.locale` delivery and omission through each SDK against Core.

use super::{core, Fixture, Session, WAIT};
use serde_json::{json, Value};

/// Starts each SDK sample twice via `lsp.startServer`: once with `"locale": "zh-Hans-CN"`
/// and once with `"locale"` omitted, asserting both the wire delivery and unset fallback.
pub fn run(label: &str, executable: &str, prefix: &[String], expects_initialize_hook: bool) {
    for (suffix, locale, expected) in [
        ("set", Some("zh-Hans-CN"), json!("zh-Hans-CN")),
        ("unset", None, Value::Null),
    ] {
        let fixture = Fixture::new(&format!("locale-{label}-{suffix}"));
        let uri = core(
            "lsp.documentUri",
            json!({"path": fixture.root, "platform": "auto"}),
        );
        let path = lithe_document_uri::file_path_from_uri(uri["uri"].as_str().unwrap());
        let mut arguments = prefix.to_vec();
        arguments.extend(["--state".into(), path]);
        let plugin_id = format!("dev.lithe.test.locale.{label}");
        let mut payload = json!({
            "providerId": format!("pluginBackend:{plugin_id}"),
            "pluginId": plugin_id,
            "executablePath": executable,
            "arguments": arguments,
            "environment": {"LITHE_SDK_TEST_LOCALE": "1"},
            "rootUri": uri["uri"],
            "workingDirectory": fixture.root,
            "initializeTimeoutMilliseconds": WAIT.as_millis() as u64,
            "requestTimeoutMilliseconds": WAIT.as_millis() as u64,
            "shutdownTimeoutMilliseconds": 5000
        });
        if let Some(locale) = locale {
            payload
                .as_object_mut()
                .expect("startServer payload is an object")
                .insert("locale".into(), json!(locale));
        }
        let started = core("lsp.startServer", payload);
        let mut session = Session {
            id: started["sessionId"].as_str().expect("session ID").into(),
            plugin_id,
            events: Vec::new(),
        };
        let state = session.await_event("locale fixture initialization", |event| {
            event["type"] == "stateChanged"
                && matches!(event["state"].as_str(), Some("ready" | "failed"))
        });
        assert_eq!(
            state["state"], "ready",
            "locale fixture {suffix} failed: {:#?}",
            session.events
        );
        let answer = session.call("locale-result", "fixture.locale", json!({}));
        let value = &answer["result"]["value"];
        assert_eq!(value["locale"], expected, "{label}-{suffix}");
        if expects_initialize_hook {
            assert_eq!(value["onInitialize"], expected, "{label}-{suffix}");
        }
        session.stop();
    }
}
