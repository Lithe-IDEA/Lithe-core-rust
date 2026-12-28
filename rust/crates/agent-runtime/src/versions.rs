//! The versions of the agents' CLIs (`agents.cliVersions`): the newest
//! version each plugin reports, kept for a while, compared with the version
//! the host found installed, and the update commands of the agents that are
//! behind.
//!
//! The plugin's `latestVersion` function looks the version up, not Core:
//! only the plugin knows where its CLI is published, which channel an
//! installation follows and what the answer looks like, and it uses the
//! proxy and certificates the CLI would use. Core has no HTTP client. Core
//! decides when the plugin is asked and checks what comes back:
//!
//! - Nothing is asked in the background or on a timer. `ifStale`, the
//!   host's check when the user opens its agents page, asks only for an
//!   agent whose last answer is older than [`FRESH_MS`], and not again
//!   within [`RETRY_MS`] of a failed check; `now`, the user's own check,
//!   asks for every agent named and only for a request the user started.
//! - Answers live in memory for the life of the Core process, keyed by the
//!   agent and valid only for the plugin build, the function and the tool
//!   path they were asked for. Nothing is written to disk, so the
//!   installed package and the user's files never change.
//! - One check of an agent runs at a time; a request that finds one running
//!   waits for it, bounded, and uses its answer.
//! - Core runs nothing. The answer lists the update commands of the agents
//!   that are behind; the host runs each, after the user confirms it, as it
//!   runs an agent's `update` today.
//! - Logs carry plugin and agent IDs, the check, the comparison, counts,
//!   durations and refusal codes; never a version, a path or a URL.
//!
//! Note: the decision is recorded in .agents/notes/proposed/architecture/2026-11-25-agent-native-cli-and-local-session-records.md

mod compare;

pub(crate) use compare::Comparison;

use crate::catalog::CatalogAgent;
use crate::{log_fields, now_ms, Runtime};
use lithe_lsp_engine::agent_host::AgentCallFailure;
use lithe_plugin_agents::is_page_url;
use lithe_protocol::{CoreError, ErrorCode};
use lithe_request_context::{trace, Source};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

/// The `format` of a latest-version answer.
const ANSWER_FORMAT: &str = "litheAgentLatestVersion";

/// The plugin's budget for its exchange with the place the CLI is published:
/// resolving the name, connecting, sending and reading the answer.
const EXCHANGE_MILLISECONDS: u64 = 20_000;

/// How long Core waits for the function: the exchange plus time to decide
/// where to ask and to decode the answer.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a request waits for a check of the same agent that another
/// request started: the check's own wait and a margin.
const WAIT_FOR_RUNNING_CHECK: Duration = Duration::from_secs(35);

/// The most of an answer body the plugin reads from the place it asks.
const MAXIMUM_RESPONSE_BYTES: u64 = 1024 * 1024;

/// How long an answer stays fresh: `ifStale` does not ask again sooner.
pub(crate) const FRESH_MS: i64 = 6 * 60 * 60 * 1000;

/// How long after a failed check `ifStale` waits before it asks again.
pub(crate) const RETRY_MS: i64 = 15 * 60 * 1000;

/// Most agents one request names.
const MAX_QUERY_AGENTS: usize = 64;

/// Longest version, in bytes.
const MAX_VERSION_BYTES: usize = 64;

/// Longest tool path, in bytes.
const MAX_TOOL_PATH_BYTES: usize = 4096;

/// The largest integer a JSON number carries exactly.
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// When the plugin is asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Check {
    /// Never: answer from what Core keeps.
    #[default]
    Cached,
    /// For an agent without a fresh answer and without a recent failure.
    IfStale,
    /// For every agent named, for the user.
    Now,
}

impl Check {
    fn name(self) -> &'static str {
        match self {
            Self::Cached => "cached",
            Self::IfStale => "ifStale",
            Self::Now => "now",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    agents: Vec<Query>,
    #[serde(default)]
    check: Check,
}

/// One agent the host asks about, with what its tool resolution found.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Query {
    /// `<pluginID>/<agentID>`.
    agent: String,
    /// The version the host's tool resolution read from the installed CLI.
    #[serde(default)]
    installed_version: Option<String>,
    /// The absolute path of the CLI the host resolved; it tells the plugin
    /// how the CLI was installed, and so where it updates from.
    #[serde(default)]
    tool_path: Option<String>,
}

/// Whether `version` is a version as the contract writes it: 1–64 bytes of
/// ASCII letters, digits, `.`, `-`, `_` and `+`.
fn is_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= MAX_VERSION_BYTES
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

impl Request {
    /// The request's own rules; the message names the field.
    fn check(&self) -> Result<(), CoreError> {
        if self.agents.is_empty() || self.agents.len() > MAX_QUERY_AGENTS {
            return Err(invalid_query(&format!(
                "agents names 1 to {MAX_QUERY_AGENTS} agents."
            )));
        }
        let mut seen = BTreeSet::new();
        for (index, query) in self.agents.iter().enumerate() {
            if !seen.insert(query.agent.as_str()) {
                return Err(invalid_query(&format!(
                    "agents[{index}].agent names an agent twice."
                )));
            }
            if query
                .installed_version
                .as_deref()
                .is_some_and(|version| !is_version(version))
            {
                return Err(invalid_query(&format!(
                    "agents[{index}].installedVersion is 1 to 64 bytes of ASCII letters, digits, '.', '-', '_' and '+'."
                )));
            }
            if query.tool_path.as_deref().is_some_and(|path| {
                path.len() > MAX_TOOL_PATH_BYTES
                    || path.contains('\0')
                    || !Path::new(path).is_absolute()
            }) {
                return Err(invalid_query(&format!(
                    "agents[{index}].toolPath is an absolute path of at most 4096 bytes without NUL."
                )));
            }
        }
        Ok(())
    }
}

/// What a plugin's `latestVersion` function answers.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Answer {
    format: String,
    version: u32,
    latest: String,
    #[serde(default)]
    published_at_ms: Option<u64>,
    #[serde(default)]
    release_notes_url: Option<String>,
}

impl Answer {
    fn is_valid(&self) -> bool {
        self.format == ANSWER_FORMAT
            && self.version == 0
            && is_version(&self.latest)
            && self
                .published_at_ms
                .is_none_or(|at| (1..=MAX_SAFE_INTEGER).contains(&at))
            && self.release_notes_url.as_deref().is_none_or(is_page_url)
    }
}

/// Decodes and checks an answer; `None` for any answer that breaks the
/// contract, including one with an unknown field.
fn decode(answer: Value) -> Option<Answer> {
    serde_json::from_value::<Answer>(answer)
        .ok()
        .filter(Answer::is_valid)
}

/// The newest version a check reported.
#[derive(Debug, Clone)]
struct Latest {
    version: String,
    published_at_ms: Option<u64>,
    release_notes_url: Option<String>,
    checked_at_ms: i64,
}

/// What an answer was asked for. An answer of another plugin build, function
/// or tool path is not this installation's.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    plugin_version: String,
    function: String,
    tool_path: Option<String>,
}

/// A failed check.
#[derive(Debug, Clone, Copy)]
struct Failure {
    code: &'static str,
    at_ms: i64,
}

/// What Core keeps of one agent.
#[derive(Debug)]
struct Entry {
    identity: Identity,
    latest: Option<Latest>,
    /// The last check, when it failed; `latest` keeps the answer before it.
    failure: Option<Failure>,
    /// Whether a check of the agent is running.
    checking: bool,
}

impl Entry {
    /// Whether `ifStale` asks again at `now`.
    fn is_due(&self, now: i64) -> bool {
        let stale = self
            .latest
            .as_ref()
            .is_none_or(|latest| now.saturating_sub(latest.checked_at_ms) >= FRESH_MS);
        let resting = self
            .failure
            .is_some_and(|failure| now.saturating_sub(failure.at_ms) < RETRY_MS);
        stale && !resting
    }
}

/// The clock checks are timed by; tests replace it.
type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The answers Core keeps, by agent key.
pub(crate) struct Versions {
    entries: Mutex<BTreeMap<String, Entry>>,
    /// Signalled when a check ends.
    checked: Condvar,
    clock: RwLock<Clock>,
}

impl Default for Versions {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            checked: Condvar::new(),
            clock: RwLock::new(Arc::new(now_ms)),
        }
    }
}

/// One check to make: the agent and what it is asked for.
struct Pending {
    agent: CatalogAgent,
    key: String,
    identity: Identity,
    installed_version: Option<String>,
}

/// What came of one check.
enum Outcome {
    Answered(Latest),
    Failed {
        code: &'static str,
        call_code: Option<String>,
    },
}

impl Versions {
    fn now(&self) -> i64 {
        (self.clock.read().unwrap_or_else(PoisonError::into_inner))()
    }

    /// Replaces the clock, so tests time checks without waiting.
    #[cfg(test)]
    pub(crate) fn set_clock(&self, clock: impl Fn() -> i64 + Send + Sync + 'static) {
        *self.clock.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(clock);
    }

    /// Drops what Core keeps of agents the catalog no longer has or that no
    /// longer declare `latestVersion`. A check still running keeps its entry.
    pub(crate) fn retain(&self, runtime: &Runtime) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|key, entry| {
            entry.checking
                || runtime
                    .catalog
                    .find_key(key)
                    .is_some_and(|agent| agent.agent.latest_version.is_some())
        });
    }

    /// `agents.cliVersions`.
    pub(crate) fn read(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let started = Instant::now();
        let outcome = self.read_checked(runtime, payload, started);
        if let Err(error) = &outcome {
            let reason = error.details.as_deref().unwrap_or("agents.invalidPayload");
            log_fields(
                "agent.versions.read_failed",
                [("reason", json!(reason))].into_iter(),
            );
        }
        outcome
    }

    fn read_checked(
        &self,
        runtime: &Runtime,
        payload: Value,
        started: Instant,
    ) -> Result<Value, CoreError> {
        let request: Request = crate::decode(payload)?;
        if request.check == Check::Now && trace::current().source != Source::User {
            return Err(refusal(
                ErrorCode::PermissionDenied,
                "agents.userActionRequired",
                "Only the user can check the agents' CLIs for a newer version now.",
            ));
        }
        request.check()?;
        let agents = request
            .agents
            .iter()
            .map(|query| {
                runtime.catalog.find_key(&query.agent).ok_or_else(|| {
                    refusal(
                        ErrorCode::EntryNotFound,
                        "agents.unknownAgent",
                        "No configured plugin declares this agent.",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        let mut denied = BTreeSet::new();
        let mut pending = Vec::new();
        for (query, agent) in request.agents.iter().zip(&agents) {
            let Some(latest) = &agent.agent.latest_version else {
                continue;
            };
            if request.check == Check::Cached {
                continue;
            }
            if !agent.may_run {
                denied.insert(query.agent.clone());
                continue;
            }
            pending.push(Pending {
                agent: agent.clone(),
                key: query.agent.clone(),
                identity: Identity {
                    plugin_version: agent.plugin_version.clone(),
                    function: latest.function.clone(),
                    tool_path: query.tool_path.clone(),
                },
                installed_version: query.installed_version.clone(),
            });
        }
        let pending = self.claim(pending, request.check);
        let checked = pending.len();
        let failed = self.run_checks(runtime, pending, request.check);

        let now = self.now();
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let mut views = Vec::new();
        let mut updates = Vec::new();
        for (query, agent) in request.agents.iter().zip(&agents) {
            let entry = agent.agent.latest_version.as_ref().and_then(|latest| {
                let identity = Identity {
                    plugin_version: agent.plugin_version.clone(),
                    function: latest.function.clone(),
                    tool_path: query.tool_path.clone(),
                };
                entries
                    .get(&query.agent)
                    .filter(|entry| entry.identity == identity)
            });
            let view = view(query, agent, entry, denied.contains(&query.agent), now);
            if view["updateAvailable"] == true && agent.may_run {
                if let (Some(update), Some(latest)) = (
                    &agent.agent.update,
                    entry.and_then(|entry| entry.latest.as_ref()),
                ) {
                    updates.push(json!({
                        "agent": query.agent,
                        "displayName": agent.agent.display_name,
                        "from": query.installed_version,
                        "to": latest.version,
                        "arguments": update.arguments,
                    }));
                }
            }
            views.push(view);
        }
        drop(entries);
        log_fields(
            "agent.versions.read_finished",
            [
                ("check", json!(request.check.name())),
                ("agents", json!(views.len())),
                ("checked", json!(checked)),
                ("failed", json!(failed)),
                ("updates", json!(updates.len())),
                ("duration_ms", json!(elapsed_ms(started))),
            ]
            .into_iter(),
        );
        Ok(json!({ "agents": views, "updates": updates }))
    }

    /// Marks the checks this request makes as running and returns them. A
    /// check of the same agent that another request is running is waited
    /// for, bounded, and its answer used instead. `ifStale` keeps only the
    /// agents that are due.
    fn claim(&self, pending: Vec<Pending>, check: Check) -> Vec<Pending> {
        let deadline = Instant::now() + WAIT_FOR_RUNNING_CHECK;
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let mut claimed = Vec::new();
        for item in pending {
            let mut waited = false;
            while entries.get(&item.key).is_some_and(|entry| entry.checking) {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                waited = true;
                entries = self
                    .checked
                    .wait_timeout(entries, remaining)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            let now = self.now();
            let entry = entries.get_mut(&item.key);
            let wanted = match entry.as_ref() {
                // Still running past the bound: this request does not start a
                // second check of the same agent.
                Some(entry) if entry.checking => false,
                // The check this request waited for answered it.
                Some(entry) if waited && entry.identity == item.identity => false,
                Some(entry) if entry.identity == item.identity => {
                    check == Check::Now || entry.is_due(now)
                }
                _ => true,
            };
            if !wanted {
                continue;
            }
            match entries.get_mut(&item.key) {
                Some(entry) if entry.identity == item.identity => entry.checking = true,
                _ => {
                    entries.insert(
                        item.key.clone(),
                        Entry {
                            identity: item.identity.clone(),
                            latest: None,
                            failure: None,
                            checking: true,
                        },
                    );
                }
            }
            claimed.push(item);
        }
        claimed
    }

    /// Asks each plugin in parallel, keeps the outcomes, logs them on this
    /// thread and returns how many failed. The threads only call the
    /// plugins; every lock and every log stays here.
    fn run_checks(&self, runtime: &Runtime, pending: Vec<Pending>, check: Check) -> usize {
        if pending.is_empty() {
            return 0;
        }
        let context = trace::current();
        let outcomes: Vec<(Pending, Outcome, u64)> = std::thread::scope(|scope| {
            let handles: Vec<_> = pending
                .into_iter()
                .map(|item| {
                    let context = context.clone();
                    scope.spawn(move || {
                        let previous = trace::replace(context);
                        let started = Instant::now();
                        let outcome = ask(runtime, &item, self.now());
                        trace::replace(previous);
                        (item, outcome, elapsed_ms(started))
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("a version check does not panic"))
                .collect()
        });

        let mut failed = 0;
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        for (item, outcome, duration) in outcomes {
            let mut fields = vec![
                ("plugin", json!(item.agent.plugin_id)),
                ("agent", json!(item.agent.agent.id)),
                ("check", json!(check.name())),
            ];
            let entry = entries.entry(item.key.clone()).or_insert_with(|| Entry {
                identity: item.identity.clone(),
                latest: None,
                failure: None,
                checking: false,
            });
            entry.checking = false;
            if entry.identity != item.identity {
                entry.identity = item.identity.clone();
                entry.latest = None;
                entry.failure = None;
            }
            match outcome {
                Outcome::Answered(latest) => {
                    if let Some(installed) = &item.installed_version {
                        fields.push((
                            "comparison",
                            json!(compare::compare(installed, &latest.version).name()),
                        ));
                    }
                    entry.latest = Some(latest);
                    entry.failure = None;
                    fields.push(("duration_ms", json!(duration)));
                    log_fields("agent.versions.check_finished", fields.into_iter());
                }
                Outcome::Failed { code, call_code } => {
                    failed += 1;
                    entry.failure = Some(Failure {
                        code,
                        at_ms: self.now(),
                    });
                    fields.push(("reason", json!(code)));
                    if let Some(call_code) = call_code.as_deref().and_then(log_token) {
                        fields.push(("call_code", json!(call_code)));
                    }
                    fields.push(("duration_ms", json!(duration)));
                    log_fields("agent.versions.check_failed", fields.into_iter());
                }
            }
        }
        drop(entries);
        self.checked.notify_all();
        failed
    }
}

/// Calls the agent's `latestVersion` function once, holding no lock.
fn ask(runtime: &Runtime, item: &Pending, now: i64) -> Outcome {
    let failed =
        |code: &'static str, call_code: Option<String>| Outcome::Failed { code, call_code };
    let function = item.identity.function.as_str();
    let link = &*runtime.link;
    let Some(backend) = link.session_for(&item.agent.plugin_id, function, None) else {
        return failed("agents.backendUnavailable", None);
    };
    let mut params = json!({
        "agentID": item.agent.agent.id,
        "timeoutMilliseconds": EXCHANGE_MILLISECONDS,
        "maximumResponseBytes": MAXIMUM_RESPONSE_BYTES,
    });
    if let Some(installed) = &item.installed_version {
        params["installedVersion"] = json!(installed);
    }
    if let Some(path) = &item.identity.tool_path {
        params["toolPath"] = json!(path);
    }
    match link.call(
        &backend,
        &item.agent.plugin_id,
        function,
        params,
        CHECK_TIMEOUT,
    ) {
        Err(AgentCallFailure { code, .. }) => failed("agents.latestVersionFailed", Some(code)),
        Ok(answer) => match decode(answer) {
            Some(answer) => Outcome::Answered(Latest {
                version: answer.latest,
                published_at_ms: answer.published_at_ms,
                release_notes_url: answer.release_notes_url,
                checked_at_ms: now,
            }),
            None => failed("agents.invalidLatestVersion", None),
        },
    }
}

/// One agent of the answer.
fn view(
    query: &Query,
    agent: &CatalogAgent,
    entry: Option<&Entry>,
    denied: bool,
    now: i64,
) -> Value {
    let mut view = json!({
        "agent": query.agent,
        "pluginID": agent.plugin_id,
        "agentID": agent.agent.id,
        "displayName": agent.agent.display_name,
        "checksLatestVersion": agent.agent.latest_version.is_some(),
        "mayRun": agent.may_run,
        "updateAvailable": false,
    });
    if let Some(installed) = &query.installed_version {
        view["installedVersion"] = json!(installed);
    }
    if let Some(update) = &agent.agent.update {
        view["update"] = json!({ "arguments": update.arguments });
    }
    if denied {
        view["checkFailed"] = json!({ "code": "agents.runNotGranted", "atMs": now });
    }
    let Some(entry) = entry else {
        return view;
    };
    if let Some(latest) = &entry.latest {
        let mut shown = json!({
            "version": latest.version,
            "checkedAtMs": latest.checked_at_ms,
            "stale": now.saturating_sub(latest.checked_at_ms) >= FRESH_MS,
        });
        if let Some(at) = latest.published_at_ms {
            shown["publishedAtMs"] = json!(at);
        }
        if let Some(url) = &latest.release_notes_url {
            shown["releaseNotesUrl"] = json!(url);
        }
        view["latest"] = shown;
        if let Some(installed) = &query.installed_version {
            let comparison = compare::compare(installed, &latest.version);
            view["comparison"] = json!(comparison);
            view["updateAvailable"] = json!(comparison == Comparison::Older);
        }
    }
    if let Some(failure) = entry.failure.filter(|_| !denied) {
        view["checkFailed"] = json!({ "code": failure.code, "atMs": failure.at_ms });
    }
    view
}

fn refusal(code: ErrorCode, details: &'static str, message: &str) -> CoreError {
    CoreError::new(code, message).with_details(details)
}

fn invalid_query(message: &str) -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agents.invalidVersionQuery",
        message,
    )
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// What a log token may hold: at most 64 bytes of ASCII letters, digits and
/// `._:/-$`. A call code that is not one is left out of the log.
fn log_token(code: &str) -> Option<&str> {
    (!code.is_empty()
        && code.len() <= 64
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/-$".contains(c)))
    .then_some(code)
}

#[cfg(test)]
pub(crate) fn compare_for_test(installed: &str, latest: &str) -> &'static str {
    compare::compare(installed, latest).name()
}
