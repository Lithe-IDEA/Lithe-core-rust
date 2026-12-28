//! How the runtime reaches agent plugin backends and starts agent CLIs.
//!
//! The runtime never holds one of its own locks while it uses a
//! [`BackendLink`]: the engine calls the runtime back with a backend's session
//! lock held, so a runtime lock held across an engine call could deadlock.

use lithe_lsp_engine::agent_host::{self, AgentCallFailure};
use lithe_lsp_transport::process::{
    LocalProcessLauncher, LspProcessLauncher, SystemProcessLauncher,
};
use lithe_platform::processes::{self, EndFailure, ProcessRecord};
use lithe_protocol::CoreError;
use serde_json::Value;
use std::io;
use std::sync::Arc;
use std::time::Duration;

/// The plugin backends, process launchers and process table the runtime
/// uses. The engine and the system implement it in Lithe's own process, and
/// [`install_link`](crate::install_link) puts another in their place.
pub trait BackendLink: Send + Sync {
    /// The ready backend session of `plugin_id` that serves `function_id`.
    fn session_for(
        &self,
        plugin_id: &str,
        function_id: &str,
        root_uri: Option<&str>,
    ) -> Option<String>;

    /// Calls a function of a backend and waits for its answer.
    fn call(
        &self,
        session_id: &str,
        plugin_id: &str,
        function_id: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentCallFailure>;

    /// Requests a complete snapshot through the internal conversion channel.
    fn convert(
        &self,
        session_id: &str,
        plugin_id: &str,
        function_id: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentCallFailure> {
        self.call(session_id, plugin_id, function_id, params, timeout)
    }

    /// Sends an agent-session notification to a backend.
    fn notify(&self, session_id: &str, method: &str, params: Value) -> Result<(), CoreError>;

    /// Whether a backend session is still ready. A backend that is stopping
    /// or has stopped holds no agent sessions any more.
    fn backend_ready(&self, session_id: &str) -> bool;

    /// Starts agent CLI processes.
    fn launcher(&self) -> Arc<dyn LspProcessLauncher>;

    /// Starts the MCP servers a library check runs: always on this machine,
    /// whatever workspace host the calling thread works for.
    fn local_launcher(&self) -> Arc<dyn LspProcessLauncher>;

    /// The processes of this machine.
    fn processes(&self) -> Arc<dyn ProcessTable>;
}

/// The processes of this machine, as [`lithe_platform::processes`] reads
/// and ends them.
pub trait ProcessTable: Send + Sync {
    /// Every process the system shows this account.
    fn snapshot(&self) -> io::Result<Vec<ProcessRecord>>;

    /// Ends `processes` and waits until none runs; how many were running.
    fn end(
        &self,
        processes: &[&ProcessRecord],
        grace: Duration,
        timeout: Duration,
    ) -> Result<usize, EndFailure>;
}

/// The system's own process table.
pub struct SystemProcesses;

impl ProcessTable for SystemProcesses {
    fn snapshot(&self) -> io::Result<Vec<ProcessRecord>> {
        processes::snapshot()
    }

    fn end(
        &self,
        processes: &[&ProcessRecord],
        grace: Duration,
        timeout: Duration,
    ) -> Result<usize, EndFailure> {
        processes::end(processes, grace, timeout)
    }
}

/// The engine's plugin backends and real child processes.
pub(crate) struct EngineLink;

impl BackendLink for EngineLink {
    fn session_for(
        &self,
        plugin_id: &str,
        function_id: &str,
        root_uri: Option<&str>,
    ) -> Option<String> {
        agent_host::agent_backend_session(plugin_id, function_id, root_uri)
    }

    fn call(
        &self,
        session_id: &str,
        plugin_id: &str,
        function_id: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentCallFailure> {
        agent_host::call_agent_function(session_id, plugin_id, function_id, params, None, timeout)
    }

    fn convert(
        &self,
        session_id: &str,
        plugin_id: &str,
        function_id: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AgentCallFailure> {
        agent_host::convert_sessions(session_id, plugin_id, function_id, params, timeout)
    }

    fn notify(&self, session_id: &str, method: &str, params: Value) -> Result<(), CoreError> {
        agent_host::notify_agent_backend(session_id, method, params)
    }

    fn backend_ready(&self, session_id: &str) -> bool {
        agent_host::agent_backend_ready(session_id)
    }

    fn launcher(&self) -> Arc<dyn LspProcessLauncher> {
        Arc::new(SystemProcessLauncher)
    }

    fn local_launcher(&self) -> Arc<dyn LspProcessLauncher> {
        Arc::new(LocalProcessLauncher)
    }

    fn processes(&self) -> Arc<dyn ProcessTable> {
        Arc::new(SystemProcesses)
    }
}
