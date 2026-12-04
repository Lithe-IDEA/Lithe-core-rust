//! `agentLibrary.checkServer`: whether a library MCP server starts and
//! answers, the way an agent connects to it, and the tools it lists.
//!
//! A check runs only for a user request and never on its own; at most one
//! check of a server and [`MAX_RUNNING`] checks together run at once
//! (`agentLibrary.checkBusy`). It uses the server as the library keeps it,
//! every variable with its value (`agentLibrary.valueMissing`), and its
//! timeouts, each at most [`MAX_TIMEOUT_SECONDS`]:
//!
//! - A `stdio` server is started on this machine, never on a remote
//!   workspace host, in the user's home directory, with the variables the
//!   host sends (such as the login shell's `PATH`) and then the server's own
//!   on top. The check ends its whole process tree, whatever the result.
//! - An `http` or `sse` server is reached only at a loopback address; any
//!   other answers `unsupported` without a request.
//!
//! The answer carries the result as a category and what the server said
//! about itself and its tools, each tool marked when the library's
//! `disabledTools` leaves it out, so the host edits `disabledTools` with
//! `agentLibrary.save` from the list.
//!
//! What a `stdio` server wrote to its standard error may quote any value it
//! was given, so the answer carries it only when the request asks
//! (`stderr: true`), as a short summary with the value of every variable the
//! check passed replaced ([`lithe_mcp_probe::stderr`]); no log carries it.
//! Logs name the server by its index in the library and carry the result,
//! the step, counts and the duration, never a name, command, argument, URL
//! or value.

use super::servers::{Server, Transport};
use super::{refusal, require_user, unknown_item, user_action_required, Library};
use crate::live::is_valid_environment;
use crate::{log, Runtime};
use lithe_mcp_probe::stderr::summarize;
use lithe_mcp_probe::stdio;
use lithe_mcp_probe::web;
use lithe_mcp_probe::{Budgets, Outcome, Report};
use lithe_platform::Platform;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Most checks that run at once.
pub(super) const MAX_RUNNING: usize = 4;
/// The timeout of a server that keeps none, in seconds.
pub(super) const DEFAULT_TIMEOUT_SECONDS: u32 = 30;
/// The longest a check waits for one step, in seconds, whatever the server
/// keeps.
pub(super) const MAX_TIMEOUT_SECONDS: u32 = 120;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckRequest {
    /// The server's name in the library.
    server: String,
    /// Variables the host adds to a `stdio` server's environment beneath
    /// the server's own, such as the login shell's `PATH`.
    #[serde(default)]
    environment: BTreeMap<String, String>,
    /// Whether the answer carries the summary of the server's standard
    /// error.
    #[serde(default)]
    stderr: bool,
}

/// The checks running now.
#[derive(Default)]
pub(super) struct Checks {
    running: Mutex<Running>,
    next: AtomicU64,
}

#[derive(Default)]
struct Running {
    /// The names of the servers being checked.
    servers: BTreeSet<String>,
    /// The process of each running `stdio` check, by check, once started.
    processes: BTreeMap<u64, u32>,
}

impl Checks {
    fn lock(&self) -> MutexGuard<'_, Running> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserves a check of `server`, or refuses one more.
    fn reserve(&self, server: &str) -> Result<Reservation<'_>, CoreError> {
        let mut running = self.lock();
        if running.servers.contains(server) || running.servers.len() >= MAX_RUNNING {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentLibrary.checkBusy",
                "Lithe is already checking this server, or as many servers as it checks at once.",
            ));
        }
        running.servers.insert(server.to_string());
        Ok(Reservation {
            checks: self,
            server: server.to_string(),
            id: self.next.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// The processes of the `stdio` checks running now, which the process
    /// list leaves out with their descendants.
    pub(super) fn processes(&self) -> Vec<u32> {
        self.lock().processes.values().copied().collect()
    }
}

/// A running check; dropping it ends the reservation.
struct Reservation<'a> {
    checks: &'a Checks,
    server: String,
    id: u64,
}

impl Reservation<'_> {
    fn started(&self, process_id: Option<u32>) {
        if let Some(process_id) = process_id {
            self.checks.lock().processes.insert(self.id, process_id);
        }
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut running = self.checks.lock();
        running.servers.remove(&self.server);
        running.processes.remove(&self.id);
    }
}

/// A server timeout, in seconds, as a check's budget.
fn budget(seconds: Option<u32>) -> Duration {
    Duration::from_secs(u64::from(
        seconds
            .unwrap_or(DEFAULT_TIMEOUT_SECONDS)
            .min(MAX_TIMEOUT_SECONDS),
    ))
}

impl Library {
    /// `agentLibrary.checkServer`.
    pub fn check_server(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        let request: CheckRequest = crate::decode(payload)?;
        if !is_valid_environment(&request.environment) {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentLibrary.invalidServerEnvironment",
                "The environment for the server check is invalid.",
            ));
        }
        let config = self.config()?;
        let (library, _) = self.load(&config)?;
        let (index, server) = library
            .mcp_servers
            .iter()
            .enumerate()
            .find(|(_, server)| server.name == request.server)
            .ok_or_else(unknown_item)?;
        if server
            .environment
            .iter()
            .chain(&server.headers)
            .any(|variable| variable.value.is_none())
        {
            return Err(super::servers::Blocked::ValueMissing.refusal());
        }
        let reservation = self.checks.reserve(&server.name)?;
        let budgets = Budgets {
            startup: budget(server.startup_timeout_seconds),
            call: budget(server.call_timeout_seconds),
        };
        let mut secrets: Vec<&str> = request.environment.values().map(String::as_str).collect();
        let report = match server.transport {
            Transport::Stdio => {
                let mut environment = request.environment.clone();
                for variable in &server.environment {
                    if let Some(value) = &variable.value {
                        environment.insert(variable.name.clone(), value.reveal().to_string());
                    }
                }
                if !Platform::HOST.is_windows() {
                    // The server starts in the home directory, and a shell
                    // it runs reads the directory from `PWD`.
                    environment
                        .entry("PWD".to_string())
                        .or_insert_with(|| config.user_home.clone());
                }
                let launcher = runtime.link.local_launcher();
                stdio::check(
                    &*launcher,
                    stdio::Server {
                        command: server.command.clone().unwrap_or_default(),
                        arguments: server.args.clone(),
                        directory: PathBuf::from(&config.user_home),
                        environment,
                    },
                    budgets,
                    &mut |process_id| reservation.started(process_id),
                )
            }
            Transport::Http | Transport::Sse => web::check(
                &web::Server {
                    url: server.url.clone().unwrap_or_default(),
                    kind: if server.transport == Transport::Http {
                        web::Kind::Http
                    } else {
                        web::Kind::Sse
                    },
                    headers: server
                        .headers
                        .iter()
                        .filter_map(|header| {
                            Some((
                                header.name.clone(),
                                header.value.as_ref()?.reveal().to_string(),
                            ))
                        })
                        .collect(),
                },
                budgets,
            ),
        };
        drop(reservation);
        log_check(index, server.transport, &report);
        let mut answer = answer(server, &report);
        if request.stderr {
            secrets.extend(
                server
                    .environment
                    .iter()
                    .chain(&server.headers)
                    .filter_map(|variable| Some(variable.value.as_ref()?.reveal())),
            );
            if let Some(summary) = summarize(&report.stderr.bytes, report.stderr.cut, &secrets) {
                answer["stderr"] = json!({ "text": summary.text, "truncated": summary.truncated });
            }
        }
        Ok(answer)
    }
}

/// The answer to a check of `server` that reported `report`.
fn answer(server: &Server, report: &Report) -> Value {
    let disabled: BTreeSet<&str> = server.disabled_tools.iter().map(String::as_str).collect();
    let mut answer = json!({
        "server": server.name,
        "transport": server.transport.token(),
        "result": report.outcome.token(),
        "durationMs": duration_ms(report.elapsed),
        "toolCount": report.tools.count,
        "tools": report.tools.listed.iter().map(|tool| {
            let mut entry = json!({ "name": tool.name });
            if let Some(description) = &tool.description {
                entry["description"] = json!(description);
            }
            if disabled.contains(tool.name.as_str()) {
                entry["disabled"] = json!(true);
            }
            entry
        }).collect::<Vec<_>>(),
        "toolsTruncated": report.tools.truncated,
    });
    if let Some(step) = report.outcome.step() {
        answer["step"] = json!(step.token());
    }
    match report.outcome {
        Outcome::StartFailed(reason) => answer["reason"] = json!(reason.token()),
        Outcome::Unsupported(reason) => answer["reason"] = json!(reason.token()),
        Outcome::Exited {
            exit_code: Some(code),
            ..
        } => answer["exitCode"] = json!(code),
        Outcome::HandshakeFailed {
            rpc_code,
            http_status,
            ..
        }
        | Outcome::ProtocolError {
            rpc_code,
            http_status,
            ..
        } => {
            if let Some(code) = rpc_code {
                answer["rpcCode"] = json!(code);
            }
            if let Some(status) = http_status {
                answer["httpStatus"] = json!(status);
            }
        }
        _ => {}
    }
    if let Some(version) = &report.protocol_version {
        answer["protocolVersion"] = json!(version);
    }
    if let Some(info) = &report.server_info {
        let mut entry = json!({});
        if let Some(name) = &info.name {
            entry["name"] = json!(name);
        }
        if let Some(version) = &info.version {
            entry["version"] = json!(version);
        }
        answer["serverInfo"] = entry;
    }
    // Names the library leaves out that the server did not list: renamed or
    // removed tools the host may offer to drop. Only a complete list tells.
    if report.outcome == Outcome::Ok && !report.tools.truncated {
        let listed: BTreeSet<&str> = report
            .tools
            .listed
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        let unlisted: Vec<&str> = server
            .disabled_tools
            .iter()
            .map(String::as_str)
            .filter(|name| !listed.contains(name))
            .collect();
        answer["unlistedDisabledTools"] = json!(unlisted);
    }
    if report.cleanup_failure.is_some() {
        answer["cleanupFailed"] = json!(true);
    }
    answer
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn log_check(index: usize, transport: Transport, report: &Report) {
    let duration = json!(duration_ms(report.elapsed));
    match report.outcome {
        Outcome::Ok | Outcome::Unsupported(_) => log(
            "agent.library.server_check_finished",
            [
                ("server", json!(index)),
                ("transport", json!(transport.token())),
                ("result", json!(report.outcome.token())),
                ("tools", json!(report.tools.count)),
                ("duration_ms", duration),
            ],
        ),
        outcome => log(
            "agent.library.server_check_failed",
            [
                ("server", json!(index)),
                ("transport", json!(transport.token())),
                ("result", json!(outcome.token())),
                (
                    "step",
                    json!(outcome.step().map_or("none", |step| step.token())),
                ),
                ("duration_ms", duration),
            ],
        ),
    }
    if report.cleanup_failure.is_some() {
        log(
            "agent.library.server_check_cleanup_failed",
            [("server", json!(index))],
        );
    }
}
