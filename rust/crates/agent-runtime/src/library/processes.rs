//! `agentLibrary.serverProcesses` and `agentLibrary.endServerProcess`: the
//! processes of this machine that run a library `stdio` server, and ending
//! one the user chose with everything it started.
//!
//! A process runs a server when its command line starts the server's
//! command with its arguments, by the rule of [`lithe_mcp_probe::command`]:
//! command lines compare as words, the program by its name. Of the
//! processes of one server's tree only the topmost is listed
//! ([`lithe_mcp_probe::running`]). The processes of a running check are
//! never listed or ended, nor is Core's own process. The processes Core's
//! own process started are listed like any other: a host that runs Core in
//! its own process, as the desktop client does, starts the agents' CLIs, and
//! they start their servers. No server, agent or CLI is known by name.
//!
//! A listed process names, when it can be told, the agent that started it:
//!
//! - a running session's CLI among the processes that started it names that
//!   session's agent and the session;
//! - otherwise one that runs an agent's tool, as the host sent its path in
//!   `agentTools`, names that agent: the executable is the tool or the file
//!   it links to, or one of the first two command-line words is, or has the
//!   tool's program name.
//!
//! A process is named by its ID and its start (`startKey`), so ending one
//! never ends a later process that got its ID. Ending reads the table again,
//! refuses a process that no longer runs a library server, and ends it with
//! its descendants: on Unix it asks first (`SIGTERM`) and kills what still
//! runs after [`END_GRACE`]; on Windows it terminates them. Both run only
//! for a user request.
//!
//! Logs carry counts, codes and the duration, never a command line, path or
//! process ID.

use super::servers::Transport;
use super::{refusal, require_user, user_action_required, Library};
use crate::backend::ProcessTable;
use crate::live::SessionProcess;
use crate::{log, Runtime};
use lithe_mcp_probe::command::Launch;
use lithe_mcp_probe::running::{find, runs_program, Running};
use lithe_platform::processes::{ancestors, EndFailure, ProcessRecord};
use lithe_platform::Platform;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Most processes a list carries.
pub(super) const MAX_PROCESSES: usize = 256;
/// Most agent tools a list request carries.
const MAX_AGENT_TOOLS: usize = 256;
/// Longest agent tool path, in bytes.
const MAX_TOOL_PATH_BYTES: usize = 4096;
/// How long a Unix process asked to end may take before it is killed.
pub(super) const END_GRACE: Duration = Duration::from_secs(2);
/// How long ending waits until no process of the tree runs.
pub(super) const END_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListRequest {
    /// Where each agent's tool is, as the host resolved it.
    #[serde(default)]
    agent_tools: Vec<AgentTool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentTool {
    #[serde(rename = "pluginID")]
    plugin_id: String,
    #[serde(rename = "agentID")]
    agent_id: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EndRequest {
    #[serde(rename = "processID")]
    process_id: u32,
    /// The process's start as the list gave it.
    start_key: String,
}

impl Library {
    /// `agentLibrary.serverProcesses`.
    pub fn server_processes(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let started = Instant::now();
        require_user(user_action_required)?;
        let request: ListRequest = crate::decode(payload)?;
        if request.agent_tools.len() > MAX_AGENT_TOOLS
            || request
                .agent_tools
                .iter()
                .any(|tool| tool.path.is_empty() || tool.path.len() > MAX_TOOL_PATH_BYTES)
        {
            return Err(invalid_payload());
        }
        let (names, launches) = self.launches()?;
        let table = snapshot(&*runtime.link.processes())?;
        let excluded = self.excluded(&table);
        let found: Vec<Running<'_>> = find(&table, &launches, &excluded, Platform::HOST)
            .into_iter()
            .filter(|running| !is_core(running.process))
            .collect();
        let sessions = runtime.live.processes();
        let tools: Vec<(&AgentTool, Vec<String>)> = request
            .agent_tools
            .iter()
            .map(|tool| (tool, tool_paths(&tool.path)))
            .collect();
        let truncated = found.len() > MAX_PROCESSES;
        let processes: Vec<Value> = found
            .iter()
            .take(MAX_PROCESSES)
            .map(|running| entry(&table, running, &names, &sessions, &tools))
            .collect();
        log(
            "agent.library.server_process_scan_finished",
            [
                ("processes", json!(found.len())),
                ("duration_ms", json!(elapsed_ms(started))),
            ],
        );
        Ok(json!({ "processes": processes, "truncated": truncated }))
    }

    /// `agentLibrary.endServerProcess`.
    pub fn end_server_process(
        &self,
        runtime: &Runtime,
        payload: Value,
    ) -> Result<Value, CoreError> {
        let started = Instant::now();
        let result = self.end_process(runtime, payload);
        match &result {
            Ok((servers, ended)) => log(
                "agent.library.server_process_end_finished",
                [
                    ("servers", json!(servers)),
                    ("processes", json!(ended)),
                    ("duration_ms", json!(elapsed_ms(started))),
                ],
            ),
            Err(error) => log(
                "agent.library.server_process_end_failed",
                [(
                    "reason",
                    json!(error.details.as_deref().unwrap_or("agentLibrary.unknown")),
                )],
            ),
        }
        result.map(|(_, ended)| json!({ "ended": ended }))
    }

    /// Ends the process the request names; how many library servers it ran
    /// and how many processes were running when ending began.
    fn end_process(&self, runtime: &Runtime, payload: Value) -> Result<(usize, usize), CoreError> {
        require_user(user_action_required)?;
        let request: EndRequest = crate::decode(payload)?;
        let start_key: u64 = request.start_key.parse().map_err(|_| invalid_payload())?;
        let (_, launches) = self.launches()?;
        let table_reader = runtime.link.processes();
        let table = snapshot(&*table_reader)?;
        let Some(record) = table.iter().find(|record| {
            record.process_id == request.process_id && record.start.key == start_key
        }) else {
            return Err(refusal(
                ErrorCode::EntryNotFound,
                "agentLibrary.processGone",
                "The process is no longer running.",
            ));
        };
        if is_core(record) {
            return Err(not_server_process());
        }
        let excluded = self.excluded(&table);
        // Any process of a server's tree may be ended, not only the topmost.
        let running = find(&table, &launches, &excluded, Platform::HOST)
            .into_iter()
            .flat_map(|running| {
                let servers = running.servers.len();
                std::iter::once((running.process, servers)).chain(
                    running
                        .descendants
                        .into_iter()
                        .map(move |descendant| (descendant, servers)),
                )
            })
            .find(|(process, _)| {
                process.process_id == record.process_id && process.start == record.start
            });
        let Some((_, servers)) = running else {
            return Err(not_server_process());
        };
        let tree: Vec<&ProcessRecord> = std::iter::once(record)
            .chain(lithe_platform::processes::descendants(&table, record))
            .collect();
        match table_reader.end(&tree, END_GRACE, END_TIMEOUT) {
            Ok(ended) => Ok((servers, ended)),
            Err(EndFailure::Refused(_)) => Err(refusal(
                ErrorCode::PermissionDenied,
                "agentLibrary.processEndRefused",
                "The system refused to end the process.",
            )),
            Err(EndFailure::TimedOut) => Err(refusal(
                ErrorCode::TimedOut,
                "agentLibrary.processEndTimedOut",
                "The process was still running when Lithe stopped waiting for it to end.",
            )),
        }
    }

    /// The names and command lines of the library's `stdio` servers, in the
    /// library's order.
    fn launches(&self) -> Result<(Vec<String>, Vec<Launch>), CoreError> {
        let config = self.config()?;
        let (library, _) = self.load(&config)?;
        Ok(library
            .mcp_servers
            .iter()
            .filter(|server| server.transport == Transport::Stdio)
            .filter_map(|server| {
                let launch = Launch::new(
                    server.command.as_deref().unwrap_or_default(),
                    &server.args,
                    Platform::HOST,
                )?;
                Some((server.name.clone(), launch))
            })
            .unzip())
    }

    /// The processes of the running checks, whose trees are never listed or
    /// ended. Core's own process is not one: the processes it started are
    /// listed, and [`is_core`] leaves out only itself.
    fn excluded<'a>(&self, table: &'a [ProcessRecord]) -> Vec<&'a ProcessRecord> {
        let ids = self.checks.processes();
        table
            .iter()
            .filter(|record| ids.contains(&record.process_id))
            .collect()
    }
}

/// Whether `record` is Core's own process, which is never listed or ended.
fn is_core(record: &ProcessRecord) -> bool {
    record.process_id == std::process::id()
}

/// The refusal of a process the list of server processes does not show.
fn not_server_process() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agentLibrary.notServerProcess",
        "The process is not one the list of server processes shows.",
    )
}

/// One listed process.
fn entry(
    table: &[ProcessRecord],
    running: &Running<'_>,
    names: &[String],
    sessions: &[SessionProcess],
    tools: &[(&AgentTool, Vec<String>)],
) -> Value {
    let process = running.process;
    let mut entry = json!({
        "processID": process.process_id,
        "startKey": process.start.key.to_string(),
        "servers": running.servers.iter().map(|index| names[*index].as_str()).collect::<Vec<_>>(),
        "descendants": running.descendants.len(),
    });
    if let Some(started_at) = process.start.unix_ms {
        entry["startedAtMs"] = json!(started_at);
    }
    let parents = ancestors(table, process);
    if let Some(parent) = parents.first() {
        let mut row = json!({ "processID": parent.process_id });
        if let Some(name) = program_of(parent) {
            row["name"] = json!(name);
        }
        entry["parent"] = row;
    }
    if let Some(agent) = agent_of(&parents, sessions, tools) {
        entry["agent"] = agent;
    }
    entry
}

/// The agent that started a process, from the processes that started it,
/// parent first, as the module describes.
fn agent_of(
    parents: &[&ProcessRecord],
    sessions: &[SessionProcess],
    tools: &[(&AgentTool, Vec<String>)],
) -> Option<Value> {
    for parent in parents {
        if let Some(session) = sessions
            .iter()
            .find(|session| session.process_id == parent.process_id)
        {
            return Some(json!({
                "pluginID": session.plugin_id,
                "agentID": session.agent_id,
                "session": session.session,
            }));
        }
        if let Some((tool, _)) = tools
            .iter()
            .find(|(_, paths)| runs_program(parent, paths, Platform::HOST))
        {
            return Some(json!({ "pluginID": tool.plugin_id, "agentID": tool.agent_id }));
        }
    }
    None
}

/// A tool path and, when it is a link, the file it links to.
fn tool_paths(path: &str) -> Vec<String> {
    tool_paths_with_resolved(
        path,
        std::fs::canonicalize(Path::new(path)).ok(),
        Platform::HOST,
    )
}

/// Collects `path` and appends its simplified canonical target when it resolves
/// to a distinct path on `platform`.
fn tool_paths_with_resolved(
    path: &str,
    resolved: Option<PathBuf>,
    platform: Platform,
) -> Vec<String> {
    let mut paths = vec![path.to_string()];
    if let Some(resolved) = resolved {
        // `canonicalize` adds the verbatim prefix on Windows, which a process's
        // image path never has. The shared rule drops it, including for UNC paths.
        let resolved = lithe_platform::paths::simplify_verbatim_path(resolved, platform)
            .to_string_lossy()
            .into_owned();
        if resolved != path {
            paths.push(resolved);
        }
    }
    paths
}

/// A process's program name: the last part of its executable's path, or of
/// its first argument.
fn program_of(record: &ProcessRecord) -> Option<String> {
    let path = record
        .executable
        .as_deref()
        .or_else(|| record.arguments.first().map(String::as_str))?;
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    (!name.is_empty()).then(|| name.to_string())
}

fn snapshot(table: &dyn ProcessTable) -> Result<Vec<ProcessRecord>, CoreError> {
    table.snapshot().map_err(|error| {
        if error.kind() == io::ErrorKind::Unsupported {
            refusal(
                ErrorCode::NotSupported,
                "agentLibrary.processesUnsupported",
                "Lithe cannot read the processes of this system.",
            )
        } else {
            refusal(
                ErrorCode::ProcessFailed,
                "agentLibrary.processTableUnreadable",
                "The processes of this machine could not be read.",
            )
        }
    })
}

fn invalid_payload() -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, "Invalid agent command payload.")
        .with_details("agents.invalidPayload")
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::tool_paths_with_resolved;
    use lithe_platform::Platform;
    use std::path::PathBuf;

    /// Canonicalized Windows tool paths drop safe verbatim prefixes so they
    /// match process image paths, deduplicate identical paths, and keep unsafe
    /// verbatim forms untouched.
    #[test]
    fn tool_paths_simplify_safe_windows_verbatim_targets() {
        assert_eq!(
            tool_paths_with_resolved(
                r"C:\tools\agent.exe",
                Some(PathBuf::from(r"\\?\C:\tools\agent.exe")),
                Platform::Windows,
            ),
            vec![r"C:\tools\agent.exe"]
        );
        assert_eq!(
            tool_paths_with_resolved(
                r"C:\bin\agent.exe",
                Some(PathBuf::from(r"\\?\UNC\server\share\agent.exe")),
                Platform::Windows,
            ),
            vec![r"C:\bin\agent.exe", r"\\server\share\agent.exe"]
        );
        assert_eq!(
            tool_paths_with_resolved(
                r"C:\bin\agent.exe",
                Some(PathBuf::from(r"\\?\C:\tools\agent.")),
                Platform::Windows,
            ),
            vec![r"C:\bin\agent.exe", r"\\?\C:\tools\agent."]
        );
        assert_eq!(
            tool_paths_with_resolved(
                "/usr/local/bin/agent",
                Some(PathBuf::from(r"\\?\C:\tools\agent.exe")),
                Platform::Unix,
            ),
            vec!["/usr/local/bin/agent", r"\\?\C:\tools\agent.exe"]
        );
    }
}
