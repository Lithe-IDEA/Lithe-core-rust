//! The catalog entry of a validated debug adapter: what a host lists and
//! needs to choose and reach the adapter before it plans a start.

use super::*;

impl DebugAdapterDeclaration {
    /// Name shown for the adapter.
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// The catalog part of this validated adapter, as
    /// `plugins.installed.contributions` returns it.
    ///
    /// `adapterID` falls back to the local ID and `requests` to `["launch"]`,
    /// the contract defaults, so a host never applies them itself.
    /// `launchKind` is the `launch.kind` of the adapter's own process and is
    /// absent for `tcpLanguageServer`, which has none. `endpoint` is present
    /// only for `tcpLanguageServer`: the language server and command the host
    /// asks for the loopback port. A `tcpAnnounced` endpoint describes an
    /// output line only the launch plan reads, so it is not listed here.
    /// `acceptsConnection` says the attach configuration binds a remote host
    /// and port, so the host may offer the host-and-port form.
    pub fn presentation(&self) -> Value {
        let requests = if self.requests.is_empty() {
            vec![DebugRequest::Launch]
        } else {
            self.requests.clone()
        };
        let launch_kind = self.launch.process.as_ref().map(|process| match process {
            // The launch is tagged by `kind`; the serialized tag is the
            // manifest's own spelling.
            DebugProcess::Server(server) => serde_json::to_value(&server.launch)
                .ok()
                .and_then(|launch| launch.get("kind").cloned())
                .unwrap_or(Value::Null),
            DebugProcess::SelectedRuntime(_) => json!("runSelectedRuntime"),
        });
        let mut entry = json!({
            "id": self.id,
            "displayName": self.display_name,
            "adapterID": self.adapter_id.as_deref().unwrap_or(&self.id),
            "transport": self.launch.transport,
            "requests": requests,
        });
        if let Some(kind) = launch_kind {
            entry["launchKind"] = kind;
        }
        if !self.configuration_types.is_empty() {
            entry["configurationTypes"] = json!(self.configuration_types);
        }
        if self.launch.transport == DebugTransport::TcpLanguageServer {
            if let Some(endpoint) = &self.launch.endpoint {
                entry["endpoint"] = json!({
                    "languageID": endpoint.language_id,
                    "command": endpoint.command,
                });
            }
        }
        if self.connection_binding().is_some() {
            entry["acceptsConnection"] = json!(true);
        }
        if let Some(features) = &self.features {
            entry["features"] = json!(features);
        }
        if let Some(defaults) = &self.defaults {
            entry["defaults"] = json!(defaults);
        }
        entry
    }
}
