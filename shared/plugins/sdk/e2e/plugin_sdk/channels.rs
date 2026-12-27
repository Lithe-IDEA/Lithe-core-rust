//! Verifies channels between two backends of each SDK, carried by Core.

use super::{core, Fixture, Session, WAIT};
use serde_json::{json, Value};

const POINT: &str = "fixture.echo";

/// Starts the sample as the plugin that offers a point and opens a channel to
/// its extension, whose backend is started only when Core asks for it. Then
/// the extension opens one to the plugin that offers the point.
pub fn run(label: &str, executable: &str, prefix: &[String]) {
    let hub_id = format!("dev.lithe.test.channels.{label}.hub");
    let extension_id = format!("dev.lithe.test.channels.{label}.extension");
    core(
        "lsp.configureFunctionRelay",
        json!({ "contexts": [], "plugins": [
            { "pluginID": hub_id, "pluginExtensions": { "points": [{ "id": POINT, "version": 3 }] } },
            { "pluginID": extension_id, "pluginExtensions": { "extensions": [{
                "point": POINT, "version": 3, "data": { "title": "Echo" },
                "provider": { "id": hub_id, "name": "Hub" },
            }] } },
        ] }),
    );
    let (_hub_state, mut hub) = start(&hub_id, executable, prefix);
    let params = json!({ "point": POINT, "text": "from the hub \u{1f600}" });
    hub.invoke("to-extension", "fixture.channel", params);
    hub.await_event("Core to ask for the extension's backend", |event| {
        event["type"] == "functionProviderStartRequired"
            && event["result"]["pluginID"] == extension_id
    });
    let (_extension_state, mut extension) = start(&extension_id, executable, prefix);
    let answer = hub.completion("to-extension");
    assert_eq!(
        answer["result"]["value"],
        json!({
            "peer": extension_id, "data": { "title": "Echo" },
            "reply": format!("{hub_id}: from the hub \u{1f600}"), "ended": "plugin.channel.closed",
        }),
        "{answer}"
    );

    // One message much larger than a pipe holds, back and forth.
    let text = "0123456789abcdef".repeat(1 << 13);
    let params = json!({ "point": POINT, "text": text });
    let answer = extension.call("to-hub", "fixture.channel", params);
    let value = &answer["result"]["value"];
    assert_eq!(
        (&value["peer"], &value["data"]),
        (&json!(hub_id), &Value::Null)
    );
    assert_eq!(value["reply"], format!("{extension_id}: {text}"));
    assert_eq!(value["ended"], "plugin.channel.closed");
    extension.stop();
    hub.stop();
}

fn start(plugin_id: &str, executable: &str, prefix: &[String]) -> (Fixture, Session) {
    let fixture = Fixture::new(plugin_id);
    let uri = core(
        "lsp.documentUri",
        json!({ "path": fixture.root, "platform": "auto" }),
    );
    let path = lithe_document_uri::file_path_from_uri(uri["uri"].as_str().unwrap());
    let mut arguments = prefix.to_vec();
    arguments.extend(["--state".into(), path]);
    let started = core(
        "lsp.startServer",
        json!({
            "providerId": format!("pluginBackend:{plugin_id}"), "pluginId": plugin_id,
            "executablePath": executable, "arguments": arguments,
            "environment": { "LITHE_SDK_TEST_CHANNELS": "1" },
            "rootUri": uri["uri"], "workingDirectory": fixture.root, "hostServices": ["channels"],
            "initializeTimeoutMilliseconds": WAIT.as_millis() as u64,
            "requestTimeoutMilliseconds": WAIT.as_millis() as u64,
            "shutdownTimeoutMilliseconds": 5000
        }),
    );
    let mut session = Session {
        id: started["sessionId"].as_str().expect("session ID").into(),
        plugin_id: plugin_id.into(),
        events: Vec::new(),
    };
    session.await_event("the backend to become ready", |event| {
        event["type"] == "stateChanged" && event["state"] == "ready"
    });
    (fixture, session)
}
