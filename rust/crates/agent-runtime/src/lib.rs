//! Agent sessions Core runs for agent plugins (plan API-45).
//!
//! An agent plugin declares agents: a CLI it requires as a tool, how a native
//! session talks to it, and where the CLI keeps its session files. Core owns
//! everything that touches the machine. It starts the CLI, writes its input
//! and reads its output, reads the session files, and keeps the cache; the
//! plugin backend only translates. It turns the CLI's lines into Lithe's
//! session events (the `events` module) and session-file lines into records.
//!
//! Core knows no agent: every agent-specific name, argument, protocol and file
//! layout comes from a plugin manifest and its backend.
//!
//! The host drives the runtime with seven command families. `agents.*`
//! covers the catalog of declared agents and the live sessions;
//! `agentSessions.*` covers the local session records; `agentUsage.*` covers
//! the usage features plugins implement and the user's usage settings;
//! `agentLibrary.*` covers Lithe's library of MCP servers, hooks, skills and
//! instructions and applies them to the agents' own configuration (the
//! `library` module); `agentProviders.*` reads and changes an agent's model,
//! model providers and profiles through the same staged copy, and has the
//! agent's plugin reach a provider over the network when the user asks for
//! its models or a connection test; `aiProviders.*` keeps Lithe's own global
//! list of model providers shared by every agent; `agentPlans.*` keeps each
//! agent's model and library switches as named plans and applies one in a
//! single step.
//! `agents.cliVersions` compares each CLI the host found installed with the
//! newest version its plugin reports (the `versions` module). Backends reach
//! it with
//! `lithe/host/agents/*` requests, which the engine hands to the installed
//! [`AgentHost`] and which never reach the host application.
//!
//! Security rules this crate enforces:
//!
//! - Only a request the user started may start a session, send a prompt,
//!   answer a permission request or change a session setting. Sessions run
//!   only in trusted local
//!   workspaces, at most four per agent.
//! - The executable is always the agent's declared tool, as the host resolved
//!   it. The plugin chooses arguments only, never the environment.
//! - Session records are read only for agents the user granted
//!   `agents.sessions.read`. Plugins granted `agents.usage.read` see totals
//!   and rate limits, never text, titles, session IDs or directories.
//! - An agent's configuration changes only for a request the user started,
//!   only for plugins granted `agents.configuration`, and MCP servers and
//!   hooks only through a staged copy the plugin edits and Core checks.
//! - Logs carry opaque IDs and stable codes, never what flows through a
//!   session.

mod backend;
mod catalog;
mod composer;
mod events;
mod files;
mod idle;
mod interaction;
mod library;
mod live;
mod projection;
mod records;
mod versions;

#[cfg(test)]
mod tests;

pub use backend::{BackendLink, ProcessTable, SystemProcesses};
pub use lithe_lsp_engine::agent_host::{
    AgentBackend, AgentCallFailure, AgentHost, AgentHostFailure,
};

use backend::EngineLink;
use catalog::Catalog;
use library::Library;
use lithe_lsp_engine::agent_host::install_agent_host;
use lithe_plugin_rpc::{codes, AGENTS_REPORT, AGENTS_USAGE, AGENTS_WRITE};
use lithe_protocol::{CoreError, ErrorCode};
use live::Live;
use records::Records;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use versions::Versions;

/// The agent catalog, the live sessions, the session records, the agent
/// library and the CLI versions.
pub(crate) struct Runtime {
    pub link: Arc<dyn BackendLink>,
    pub catalog: Catalog,
    pub live: Live,
    pub records: Records,
    pub library: Library,
    pub versions: Versions,
}

impl Runtime {
    pub(crate) fn new(link: Arc<dyn BackendLink>) -> Arc<Self> {
        Arc::new(Self {
            link,
            catalog: Catalog::default(),
            live: Live::default(),
            records: Records::default(),
            library: Library::default(),
            versions: Versions::default(),
        })
    }

    pub(crate) fn execute(
        self: &Arc<Self>,
        command: &str,
        payload: Value,
    ) -> Result<Value, CoreError> {
        match command {
            "agents.configure" => {
                let answer = self.catalog.configure(payload)?;
                self.live.queue.views.purge_unreadable(&self.catalog);
                self.versions.retain(self);
                // A session whose agent is gone or no longer granted ends.
                self.live.end_where(|plugin_id, agent_id| {
                    self.catalog
                        .find(plugin_id, agent_id)
                        .is_none_or(|agent| !agent.may_run)
                });
                Ok(answer)
            }
            "agents.catalog" => Ok(self.catalog.list()),
            "agents.cliVersions" => self.versions.read(self, payload),
            "agents.sessions" => Ok(self.live.list()),
            "agents.start" => live::start(self, payload),
            "agents.prompt" => live::prompt(self, payload),
            "agents.composerAnalyze" => composer::analyze_command(payload),
            "agents.composerSuggest" => composer::suggest(self, payload),
            "agents.composerReconcile" => composer::reconcile_command(payload),
            "agents.cancel" => live::cancel(self, payload),
            "agents.updateQueue" => interaction::update_queue(self, payload),
            "agents.respondQuestion" => interaction::respond_question(self, payload),
            "agents.respondPermission" => live::respond_permission(self, payload),
            "agents.setConfigOption" => live::set_config_option(self, payload),
            "agents.close" => live::close(self, payload),
            "agents.waitEvents" => live::wait_events(self, payload),
            "agents.projection" => self
                .live
                .queue
                .views
                .execute(&self.catalog, crate::decode(payload)?),
            "agentSessions.configure" => self.records.configure(payload),
            "agentSessions.sync" => self.records.sync(self, payload),
            "agentSessions.forget" => self.records.forget(payload),
            "agentSessions.archive" => self.records.archive(payload),
            "agentSessions.files" => self.records.files(self, payload),
            "agentSessions.list" => self.records.list(self, payload),
            "agentSessions.search" => self.records.search(self, payload),
            "agentSessions.read" => self.records.read(self, payload),
            "agentSessions.page" => self.records.page(self, payload),
            "agentSessions.stats" => self.records.stats(self, payload),
            "agentSessions.calls" => self.records.calls(self, payload),
            "agentSessions.resume" => self.records.resume(self, payload),
            "agentSessions.export" => self.records.export(self, payload),
            "agentSessions.subagents" => self.records.subagents(self, payload),
            "agentUsage.read" => self.records.usage_read(self, payload),
            "agentUsage.setPrice" => self.records.usage_set_price(self, payload),
            "agentUsage.setAlert" => self.records.usage_set_alert(self, payload),
            "agentUsage.setCurrency" => self.records.usage_set_currency(payload),
            "agentUsage.setGateway" => self.records.usage_set_gateway(payload),
            "agentUsage.refreshRateLimits" => self.records.usage_refresh_rate_limits(self, payload),
            "agentUsage.refreshExchangeRates" => {
                self.records.usage_refresh_exchange_rates(self, payload)
            }
            "agentUsage.rateLimitHistory" => self.records.usage_rate_limit_history(self, payload),
            "agentLibrary.configure" => self.library.configure(payload),
            "agentLibrary.read" => self.library.read(self, payload),
            "agentLibrary.save" => self.library.save(self, payload),
            "agentLibrary.parseServers" => self.library.parse_servers(payload),
            "agentLibrary.apply" => self.library.apply(self, payload),
            "agentLibrary.createSkill" => self.library.create_skill(payload),
            "agentLibrary.readSkill" => self.library.read_skill(payload),
            "agentLibrary.writeSkill" => self.library.write_skill(payload),
            "agentLibrary.importSkill" => self.library.import_skill(self, payload),
            "agentLibrary.checkSkillSources" => self.library.check_skill_sources(payload),
            "agentLibrary.reinstallSkill" => self.library.reinstall_skill(payload),
            "agentLibrary.removeSkill" => self.library.remove_skill(self, payload),
            "agentLibrary.checkServer" => self.library.check_server(self, payload),
            "agentLibrary.serverProcesses" => self.library.server_processes(self, payload),
            "agentLibrary.endServerProcess" => self.library.end_server_process(self, payload),
            "agentProviders.read" => self.library.read_providers(self, payload),
            "agentProviders.apply" => self.library.apply_providers(self, payload),
            "agentProviders.useGlobalModel" => self.library.use_global_model(self, payload),
            "agentProviders.activateGlobalModels" => {
                self.library.activate_global_models(self, payload)
            }
            "agentProviders.restore" => self.library.restore_backup(self, payload),
            "agentProviders.showModels" => self.library.show_models(self, payload),
            "agentProviders.readModelSettings" => self.library.read_model_settings(self, payload),
            "agentProviders.applyModelSettings" => self.library.apply_model_settings(self, payload),
            "agentPlans.list" => self.library.list_plans(payload),
            "agentPlans.capture" => self.library.capture_plan(self, payload),
            "agentPlans.update" => self.library.update_plan(payload),
            "agentPlans.delete" => self.library.delete_plan(payload),
            "agentPlans.preview" => self.library.preview_plan(self, payload),
            "agentPlans.apply" => self.library.apply_plan(self, payload),
            "agentPlans.current" => self.library.current_plans(self, payload),
            "agentProviders.fetchModels" => self.library.fetch_models(self, payload),
            "agentProviders.testConnection" => self.library.test_connection(self, payload),
            "aiProviders.list" => self.library.list_ai_providers(),
            "aiProviders.save" => self.library.save_ai_provider(payload),
            "aiProviders.remove" => self.library.remove_ai_provider(payload),
            "aiProviders.reorder" => self.library.reorder_ai_providers(payload),
            "aiProviders.setIcon" => self.library.set_ai_provider_icon(payload),
            _ => Err(CoreError::new(
                ErrorCode::NotSupported,
                format!("Unknown agent command {command}."),
            )
            .with_details("agents.unknownCommand")),
        }
    }
}

/// The runtime as the engine reaches it.
struct Host(Arc<Runtime>);

impl AgentHost for Host {
    fn answer(
        &self,
        backend: AgentBackend<'_>,
        method: &str,
        params: &Value,
    ) -> Result<Value, AgentHostFailure> {
        match method {
            AGENTS_WRITE => self.0.live.write(backend, params),
            AGENTS_REPORT => self.0.live.report(&self.0, backend, params),
            AGENTS_USAGE => self.0.records.usage(&self.0, params),
            _ => Err(AgentHostFailure::new(
                codes::HOST_UNAVAILABLE,
                "This host method is not available.",
            )),
        }
    }

    fn backend_ended(&self, session_id: &str) {
        self.0.live.backend_ended(session_id);
    }
}

static RUNTIME: OnceLock<Arc<Runtime>> = OnceLock::new();

fn runtime() -> &'static Arc<Runtime> {
    RUNTIME.get_or_init(|| {
        let runtime = Runtime::new(Arc::new(EngineLink));
        install_agent_host(Arc::new(Host(runtime.clone())));
        runtime
    })
}

/// Makes the runtime of this process reach agent plugins through `link`
/// instead of the engine's plugin backends, for a program that has its own way
/// to them. The answer is what a backend's `lithe/host/agents/*` requests go
/// to; the caller also tells it when a backend ended. `None`, and nothing
/// changes, once a command ran or another link is installed.
pub fn install_link(link: Arc<dyn BackendLink>) -> Option<Arc<dyn AgentHost>> {
    let runtime = Runtime::new(link);
    RUNTIME.set(runtime.clone()).ok()?;
    Some(Arc::new(Host(runtime)))
}

/// Runs one `agents.*`, `agentSessions.*`, `agentUsage.*`, `agentLibrary.*`,
/// `agentProviders.*`, `aiProviders.*` or `agentPlans.*` command.
pub fn execute(command: &str, payload: Value) -> Result<Value, CoreError> {
    runtime().execute(command, payload)
}

/// Decodes a command payload.
pub(crate) fn decode<T: DeserializeOwned>(payload: Value) -> Result<T, CoreError> {
    serde_json::from_value(payload).map_err(|error| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            format!("Invalid agent command payload: {error}"),
        )
        .with_details("agents.invalidPayload")
    })
}

/// A refusal whose `details` names the rule it applies, for the host to
/// tell refusals apart by.
pub(crate) fn refusal(code: ErrorCode, details: &'static str, message: &str) -> CoreError {
    CoreError::new(code, message).with_details(details)
}

/// Lets through only a request the user made; any other, from a plugin or
/// the background, gets the refusal `refused` makes. Commands that change
/// what the user owns, or act for the user, check this first.
pub(crate) fn require_user(refused: impl FnOnce() -> CoreError) -> Result<(), CoreError> {
    if lithe_request_context::trace::current().source == lithe_request_context::Source::User {
        Ok(())
    } else {
        Err(refused())
    }
}

/// Milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Records a catalog event. Logging only queues, so it is safe under locks.
/// A refused fact is a defect of this crate's fields; it counts as dropped,
/// so the next drain reports that a fact was lost.
pub(crate) fn log<const N: usize>(event: &str, fields: [(&str, Value); N]) {
    log_fields(event, fields.into_iter());
}

pub(crate) fn log_fields<'a>(event: &str, fields: impl Iterator<Item = (&'a str, Value)>) {
    let fields: BTreeMap<String, Value> = fields
        .map(|(name, value)| (name.to_string(), value))
        .collect();
    if lithe_diagnostics::core_events::record(event, fields, None).is_err() {
        lithe_diagnostics::core_events::note_dropped();
    }
}
