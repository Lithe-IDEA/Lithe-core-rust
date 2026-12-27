//! Exercises one New menu provider through each SDK and the Core proposal
//! decoder. The host owns the final write and the selected directory.

use super::{core, Fixture, Session, WAIT};
use serde_json::{json, Value};

/// Exercise file, directory and localized rejection responses, including
/// absent source marks and a source mark on the workspace itself.
pub fn run(label: &str, executable: &str, prefix: &[String]) {
    let fixture = Fixture::new(&format!("new-items-{label}"));
    let uri = core(
        "lsp.documentUri",
        json!({"path":fixture.root, "platform":"auto"}),
    );
    let mut arguments = prefix.to_vec();
    arguments.extend([
        "--state".into(),
        lithe_document_uri::file_path_from_uri(uri["uri"].as_str().unwrap()),
    ]);
    let plugin_id = "dev.lithe.fixture.new-items";
    let started = core(
        "lsp.startServer",
        json!({
          "providerId":format!("pluginBackend:{plugin_id}"), "pluginId":plugin_id,
          "executablePath":executable, "arguments":arguments, "environment":{"LITHE_SDK_TEST_NEW_ITEMS":"1"},
          "rootUri":uri["uri"], "workingDirectory":fixture.root,
          "initializeTimeoutMilliseconds":WAIT.as_millis() as u64,
          "requestTimeoutMilliseconds":WAIT.as_millis() as u64, "shutdownTimeoutMilliseconds":5000
        }),
    );
    let mut session = Session {
        id: started["sessionId"].as_str().expect("session ID").into(),
        plugin_id: plugin_id.into(),
        events: Vec::new(),
    };
    let state = session.await_event("new items fixture", |event| {
        event["type"] == "stateChanged"
            && matches!(event["state"].as_str(), Some("ready" | "failed"))
    });
    assert_eq!(state["state"], "ready", "{label} {state}");
    let action = format!("{plugin_id}.type");
    for (operation, kind, params, expected) in [
        (
            "source-file",
            "file",
            json!({"actionID":action,"directory":"lib","sourceRoot":"","name":"订单","variantID":"record","language":"zh-Hans"}),
            json!({"path":"订单.demo","text":"record 订单"}),
        ),
        (
            "new-folder",
            "directory",
            json!({"actionID":format!("{plugin_id}.package"),"directory":"","name":"api","language":"en"}),
            json!({"path":"api"}),
        ),
        (
            "bad-name",
            "file",
            json!({"actionID":action,"directory":"lib","sourceRoot":"lib","variantID":"record","name":"!","language":"zh-Hans"}),
            json!({"error":"名称无效"}),
        ),
        (
            "unsafe-path",
            "directory",
            json!({"actionID":format!("{plugin_id}.package"),"directory":"","name":"..","language":"en"}),
            Value::Null,
        ),
    ] {
        core(
            "lsp.functionRequest",
            json!({
               "sessionId":session.id,"operationId":operation,
               "function":{"pluginID":plugin_id,"functionID":"source.newItem"},
               "params":params,"context":{"contextID":"w-sample","generation":1}
            }),
        );
        let answer = session.completion(operation);
        let value = &answer["result"]["value"];
        assert!(value.is_object(), "{label} {answer}");
        let checked = core(
            "plugins.newItems.decode",
            json!({"kind":kind,"result":value}),
        );
        if expected.is_null() {
            assert_eq!(checked["status"], "rejected", "{label} {checked}");
            assert_eq!(checked["error"]["code"], "plugin.ui.invalidNewItem");
        } else {
            assert_eq!(checked["status"], "ok", "{label} {checked}");
            assert_eq!(checked["result"], expected, "{label} {operation}");
        }
    }
    check_generator_options(&mut session, plugin_id, label);
    check_application(&mut session, plugin_id, label, &fixture.root);
    check_project_root(&mut session, plugin_id, label);
    session.stop();
}

// API-33 also runs without a workspace on the welcome screen. Pass its
// result through both commands to catch drift in SDK serialization.
fn check_generator_options(session: &mut Session, plugin_id: &str, label: &str) {
    core(
        "lsp.functionRequest",
        json!({
            "sessionId":session.id,"operationId":"options",
            "function":{"pluginID":plugin_id,"functionID":"starter.options"},
            "params":{"metadata":{"title":"Extra feature"}}
        }),
    );
    let answer = session.completion("options");
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../contract/v1/fixtures/project-generators/project-generator-options.plugin.json"
    ))
    .unwrap();
    let mut request = json!({
        "manifest":manifest,"generatorID":"starter",
        "form":{"projectName":"demo","choices":{"url":"https://starter.example.org/","catalog":answer["result"]["value"]}}
    });
    let result = core("project.generatorForm", request.clone());
    assert_eq!(result["status"], "ok", "{label} {result}");
    let form = &result["form"];
    assert_eq!(form["fields"][1]["value"], "2", "{label}");
    assert_eq!(
        form["choiceLists"]["features"][1],
        json!({
            "value":"extra","title":"Extra feature","group":"General","description":"For this release"
        }),
        "{label}"
    );
    request["form"]["values"] = json!({"version":"1","features":["extra"]});
    let previous = core("project.generatorForm", request.clone());
    assert_eq!(previous["form"]["valid"], false, "{label}");
    assert_eq!(
        previous["form"]["choiceLists"]["features"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    request["packagePath"] = json!(".");
    let rejected = core("project.generationPlan", request.clone());
    assert_eq!(rejected["status"], "rejected", "{label} {rejected}");
    request["form"]["values"]["version"] = json!("2");
    let plan = core("project.generationPlan", request);
    assert_eq!(
        plan["plan"]["steps"][0]["url"],
        "https://starter.example.org/project.zip?version=2&features=extra",
        "{label} {plan}"
    );
}

// The same workspace backend also contributes a standalone application. Carry
// a selection across both SDK calls, validating each reply with the host Core.
fn check_application(session: &mut Session, plugin_id: &str, label: &str, root: &std::path::Path) {
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../contract/v1/fixtures/run-configuration-types/workspace-launch.plugin.json"
    ))
    .unwrap();
    let mut invoke = |op: &str, function: &str, params: Value| {
        core(
            "lsp.functionRequest",
            json!({
                "sessionId":session.id,"operationId":op,
                "function":{"pluginID":plugin_id,"functionID":function},
                "params":params, "context":{"contextID":"w-sample","generation":1}
            }),
        );
        let answer = session.completion(op);
        let decoded = core(
            "run.decodeApplication",
            json!({
                "workspaceRoot":root,"manifest":manifest,"type":"application","operation":op,"result":answer["result"]["value"]
            }),
        );
        assert_eq!(decoded["status"], "ok", "{label} {op}: {answer} {decoded}");
        decoded
    };
    let list = invoke("targets", "application.list", json!({}));
    assert_eq!(
        list["targets"],
        json!([{"title":"Main","detail":"app","values":{"entry":"demo.Main"}}])
    );
    let launch = invoke(
        "launch",
        "application.plan",
        json!({"values":list["targets"][0]["values"]}),
    );
    assert_eq!(
        launch["start"]["arguments"],
        json!(["two words", "demo.Main"])
    );
    assert_eq!(launch["start"]["executable"]["value"], "vm");
}

// Round-trip a lazy Project root through all SDKs. The backend alone knows
// how a library is enumerated. Core checks the tree on both frames.
fn check_project_root(session: &mut Session, plugin_id: &str, label: &str) {
    let mut manifest: Value = serde_json::from_str(include_str!(
        "../../../contract/v1/fixtures/ui/view-panel.plugin.json"
    ))
    .unwrap();
    let window = &mut manifest["ui"]["toolWindows"][0];
    window["placement"] = json!("project");
    window["view"]["function"] = json!("library.draw");
    let surface = json!({"toolWindowID":window["id"]});
    let mut frame = None;
    for event in ["open", "expand"] {
        let op = format!("library-{event}");
        let mut params = json!({"event":event,"instance":"sdk-tree","surface":surface});
        if event == "expand" {
            params["node"] = json!("types");
            params["item"] = json!("sdk");
            params["value"] = json!(true);
        }
        core(
            "lsp.functionRequest",
            json!({
                "sessionId":session.id,"operationId":op,
                "function":{"pluginID":plugin_id,"functionID":"library.draw"},
                "params":params,"context":{"contextID":"w-sample","generation":1}
            }),
        );
        let reply = session.completion(&op);
        let checked = core(
            "plugins.ui.applyResult",
            json!({
                "manifest":manifest,"surface":surface,"view":frame,"result":reply["result"]["value"]
            }),
        );
        assert_eq!(checked["status"], "ok", "{label} {op}: {reply} {checked}");
        let view = &checked["view"]["view"];
        let row = &view[0]["items"][0];
        assert_eq!(row["hasChildren"], true);
        if event == "open" {
            assert!(row.get("children").is_none());
        } else {
            assert_eq!(
                row["children"][0]["contentURI"],
                "sample-src://sdk/Example.java"
            );
        }
        frame = Some(view.clone());
    }
}
