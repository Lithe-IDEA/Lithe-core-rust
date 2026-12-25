//! A program that is not Lithe runs the agent runtime over its own way to the
//! agent plugins. One test, because the runtime belongs to the process.

use lithe_agent_runtime::{
    execute, install_link, AgentBackend, AgentCallFailure, BackendLink, ProcessTable,
    SystemProcesses,
};
use lithe_lsp_transport::process::{LocalProcessLauncher, LspProcessLauncher};
use lithe_plugin_rpc::codes;
use lithe_protocol::CoreError;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PLUGIN: &str = "dev.lithe.test.agents";
const BACKEND: &str = "channel-1";

/// Answers the synthetic plugin's one function and keeps what was asked.
#[derive(Default)]
struct Link(Mutex<Vec<String>>);

impl BackendLink for Link {
    fn session_for(&self, plugin_id: &str, _: &str, _: Option<&str>) -> Option<String> {
        (plugin_id == PLUGIN).then(|| BACKEND.to_string())
    }

    fn call(
        &self,
        session_id: &str,
        _: &str,
        function_id: &str,
        _: Value,
        _: Duration,
    ) -> Result<Value, AgentCallFailure> {
        assert_eq!(session_id, BACKEND);
        self.0.lock().unwrap().push(function_id.to_string());
        Ok(json!({ "format": "litheAgentLatestVersion", "version": 0, "latest": "1.5.0" }))
    }

    fn notify(&self, _: &str, _: &str, _: Value) -> Result<(), CoreError> {
        Ok(())
    }

    fn backend_ready(&self, session_id: &str) -> bool {
        session_id == BACKEND
    }

    fn launcher(&self) -> Arc<dyn LspProcessLauncher> {
        Arc::new(LocalProcessLauncher)
    }

    fn local_launcher(&self) -> Arc<dyn LspProcessLauncher> {
        Arc::new(LocalProcessLauncher)
    }

    fn processes(&self) -> Arc<dyn ProcessTable> {
        Arc::new(SystemProcesses)
    }
}

#[test]
fn commands_reach_the_plugins_through_the_installed_link() {
    let link = Arc::new(Link::default());
    let host = install_link(link.clone()).expect("no command ran yet");
    let manifest = json!({
        "schemaVersion": 0,
        "id": PLUGIN,
        "displayName": "Agent link test plugin",
        "version": "1.0.0",
        "pluginAPIVersion": 0,
        "requires": { "agents": 0, "backend": 0 },
        "requiresTools": ["sample-cli"],
        "vendor": {
            "id": "dev.lithe.test",
            "displayName": "Lithe tests",
            "signatureRequirement": "publisherPackage"
        },
        "permissions": ["agents.native", "agents.run", "backend.launch"],
        "activationEvents": ["onAgent:sample"],
        "agents": [{
            "id": "sample",
            "displayName": "Sample Agent",
            "tool": "sample-cli",
            "native": { "function": "agent.launch" },
            "latestVersion": { "function": "agent.latestVersion" }
        }],
        "backend": { "launch": { "kind": "packaged", "path": "bin/backend" } }
    });
    let configured = execute(
        "agents.configure",
        json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": ["agents.native", "agents.run"] }] }),
    )
    .unwrap();
    assert_eq!(configured["rejected"], json!([]));

    let tool = std::env::current_exe().unwrap();
    let versions = execute(
        "agents.cliVersions",
        json!({
            "agents": [{
                "agent": format!("{PLUGIN}/sample"),
                "installedVersion": "1.0.0",
                "toolPath": tool.to_str().unwrap()
            }],
            "check": "ifStale"
        }),
    )
    .unwrap();
    assert_eq!(versions["agents"][0]["latest"]["version"], "1.5.0");
    assert_eq!(*link.0.lock().unwrap(), ["agent.latestVersion"]);

    // The runtime answers its backends through the host it handed out, and
    // refuses what is not a session of theirs.
    let backend = AgentBackend {
        session_id: BACKEND,
        plugin_id: PLUGIN,
    };
    let refused = host.answer(backend, "lithe/host/documents/list", &json!({}));
    assert_eq!(refused.unwrap_err().code, codes::HOST_UNAVAILABLE);

    assert!(install_link(link).is_none(), "the runtime is in use");
}
