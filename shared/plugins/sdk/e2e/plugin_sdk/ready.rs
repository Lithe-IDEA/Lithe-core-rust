//! Verifies the first host request of each SDK before the host sends any notification.

use super::{core, Fixture, Session, WAIT};
use serde_json::{json, Value};

/// Starts the same sample used by the other SDK scenarios, with its ready probe enabled.
pub fn run(label: &str, executable: &str, prefix: &[String]) {
    let fixture = Fixture::new(&format!("ready-{label}"));
    let uri = core(
        "lsp.documentUri",
        json!({"path":fixture.root,"platform":"auto"}),
    );
    let path = lithe_document_uri::file_path_from_uri(uri["uri"].as_str().unwrap());
    let mut arguments = prefix.to_vec();
    arguments.extend(["--state".into(), path]);
    let plugin_id = format!("dev.lithe.test.ready.{label}");
    let started = core(
        "lsp.startServer",
        json!({
            "providerId":format!("pluginBackend:{plugin_id}"), "pluginId":plugin_id,
            "executablePath":executable, "arguments":arguments, "environment":{"LITHE_SDK_TEST_READY":"1"},
            "rootUri":uri["uri"], "workingDirectory":fixture.root, "hostServices":["workspace"],
            "initializeTimeoutMilliseconds":WAIT.as_millis() as u64, "requestTimeoutMilliseconds":WAIT.as_millis() as u64,
            "shutdownTimeoutMilliseconds":5000
        }),
    );
    let mut session = Session {
        id: started["sessionId"].as_str().expect("session ID").into(),
        plugin_id,
        events: Vec::new(),
    };
    let is_query = |event: &Value| {
        event["type"] == "hostRequest" && event["method"] == "lithe/host/workspace/listContexts"
    };
    let query = session.await_event("first workspace query from onReady", is_query);
    let listed = json!({"revision":17,"contexts":[{"contextID":"ready-context","generation":1,
        "name":"fixture","authority":{"kind":"local"},"folders":[]}]});
    core(
        "lsp.hostResponse",
        json!({"sessionId":session.id,
        "hostRequestID":query["result"]["hostRequestID"],"result":listed}),
    );
    session.await_event("registration after the first host reply", |event| {
        event["type"] == "functionsChanged"
            && event["result"]["functions"]
                .as_array()
                .is_some_and(|functions| functions.iter().any(|id| id == "fixture.ready"))
    });
    let answer = session.call("ready-result", "fixture.ready", json!({}));
    assert_eq!(answer["result"]["value"], listed);
    assert_eq!(
        session
            .events
            .iter()
            .filter(|event| is_query(event))
            .count(),
        1
    );
    session.stop();
}
