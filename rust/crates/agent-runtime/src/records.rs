//! The local session records of agent CLIs: syncing the cache from the files
//! the agents keep, and the lists, searches, reads and statistics the host and
//! plugins ask for.
//!
//! For ordinary sources Core hands lines to the plugin's scan/read functions.
//! For converted sources it supplies only approved input paths to convert,
//! then reads lines from immutable private copies of the resulting snapshot.
//! The cache lives in the directory the host names, which is in the platform's
//! Caches directory and never in the application bundle; deleting it loses
//! nothing the agents' own files do not hold, except the last rate-limit
//! snapshots in `rate-limits.json`. What the user sets and the rate-limit
//! history are user data and live in a data directory instead (`usage` and
//! `history`).
//!
//! Two connections to the cache keep a long sync from blocking the views: the
//! writer syncs and forgets, the reader lists, searches, reads and sums. The
//! writer lock is held across calls to plugin backends; nothing a backend can
//! ask for while it is called takes that lock.
//!
//! Nothing here writes an agent's session files: Core only reads them, and
//! the resume command, the Markdown export and the subagent usage are made
//! from those readings and the cache.

use crate::backend::BackendLink;
use crate::catalog::{record_key, split_record_key, CatalogAgent};
use crate::events::{check_rate_limits, RateLimits, RateWindow, MAX_RATE_WINDOWS};
use crate::{log, now_ms, refusal, Runtime};
use lithe_agent_sessions::folder_category;
use lithe_agent_sessions::pricing::{call_cost, Price, PriceTable};
use lithe_agent_sessions::stats::messages::MessageCounter;
use lithe_agent_sessions::stats::sessions::SessionTally;
use lithe_agent_sessions::stats::{
    call_speed, model_name, sort_summaries, CallSelector, GroupBy, Overview, OverviewQuery,
    SpeedRanker, Summarizer, Summary, SummaryOrder,
};
use lithe_agent_sessions::{
    discover_outside, ArchiveView, ByteRange, CallEntry, CallFilter, ScanChunk, ScanOutput,
    SearchQuery, SessionEntry, SessionFilter, SessionOrder, SessionParser, SessionSource,
    SessionStore, MAX_FILTER_DIRECTORIES, MAX_ID_BYTES, MAX_READ_BYTES, MAX_SEARCH_HITS,
    MAX_SESSIONS_PAGE,
};
use lithe_lsp_engine::agent_host::AgentHostFailure;
use lithe_plugin_agents::SessionSourceDeclaration;
use lithe_plugin_rpc::codes;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

/// How long one `scan` call may take.
const SCAN_TIMEOUT: Duration = Duration::from_secs(30);

/// How long one `read` call may take.
const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Longest title Core passes on, in bytes.
const MAX_TITLE_BYTES: usize = 512;

/// Most messages one read item returns.
const MAX_MESSAGES_PER_ITEM: usize = 2048;

/// Initial source window of a recorded page, grown only for a long line.
const RECORD_PAGE_BYTES: u64 = 256 * 1024;
/// Source bytes and lines of a single plugin read batch.
pub(crate) const RECORD_BATCH_BYTES: usize = 64 * 1024;
const RECORD_BATCH_LINES: usize = 128;
/// Encoded message budget of a recorded page.
const RECORD_RESULT_BYTES: usize = 768 * 1024;

/// Longest text of one read message, in bytes.
const MAX_MESSAGE_TEXT_BYTES: usize = 1024 * 1024;

/// Longest range `lithe/host/agents/usage` sums, in days.
const MAX_USAGE_DAYS: i64 = 366;

/// Most calls one `agentSessions.calls` page returns.
const MAX_CALLS_PAGE: usize = 500;

/// Largest `offset` `agentSessions.calls` takes, which bounds the calls it
/// keeps while it walks the cache.
const MAX_CALLS_OFFSET: usize = 50_000;

/// Longest directory `agentSessions.list`'s `cwdUnder` and the `cwds` of
/// `agentSessions.stats` and `agentSessions.calls` take, in bytes.
const MAX_FILTER_DIRECTORY_BYTES: usize = 4096;

/// Largest `rate-limits.json` Core loads.
const MAX_RATE_FILE_BYTES: u64 = 1024 * 1024;

const RATE_FILE: &str = "rate-limits.json";

const MILLISECONDS_PER_DAY: i64 = 86_400_000;

mod archive;

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum ListArchived {
    #[default]
    Include,
    Hide,
    Only,
}

impl Records {
    fn archive_filter(&self, view: ListArchived, agents: &[String]) -> (ArchiveView, Vec<String>) {
        match view {
            ListArchived::Include => (ArchiveView::All, Vec::new()),
            ListArchived::Hide => (ArchiveView::Hide, self.archived_keys(agents)),
            ListArchived::Only => (ArchiveView::Only, self.archived_keys(agents)),
        }
    }
}
mod conversion;
mod excerpts;
mod export;
mod files;
pub(crate) mod history;
mod previews;
mod resume;
mod snippets;
mod subagents;
mod usage;

/// Where the cache is and what the session roots resolve against.
#[derive(Debug, Clone)]
struct Config {
    cache_directory: PathBuf,
    user_home: String,
    /// The variables the agents' session roots name, from the host.
    environment: BTreeMap<String, String>,
}

/// The latest rate-limit state of one agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RateSnapshot {
    /// When the agent reported it, in Unix milliseconds.
    at_ms: i64,
    windows: Vec<RateWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plan: Option<String>,
}

impl RateSnapshot {
    pub(crate) fn new(limits: RateLimits, at_ms: i64) -> Self {
        Self {
            at_ms,
            windows: limits.windows,
            plan: limits.plan,
        }
    }

    fn check(&self) -> Result<(), String> {
        check_rate_limits(&RateLimits {
            windows: self.windows.clone(),
            plan: self.plan.clone(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RateFile {
    version: u32,
    agents: BTreeMap<String, RateSnapshot>,
}

/// Most resolved session titles held in memory across `agentSessions.list`
/// calls so repeated tab/period switches do not re-read session files or wake
/// plugin backends.
const MAX_TITLE_CACHE_ENTRIES: usize = 2048;

/// Cache key for a resolved session title: invalidated automatically when the
/// file is re-indexed (`generation`) or its title byte range changes.
type TitleCacheKey = (String, String, i64, u64, u64);

/// Bounded FIFO cache of resolved session titles.
#[derive(Default)]
struct TitleCache {
    entries: HashMap<TitleCacheKey, Option<String>>,
    order: VecDeque<TitleCacheKey>,
}

impl TitleCache {
    fn get(&self, key: &TitleCacheKey) -> Option<Option<String>> {
        self.entries.get(key).cloned()
    }

    fn insert(&mut self, key: TitleCacheKey, title: Option<String>) {
        if let Some(slot) = self.entries.get_mut(&key) {
            *slot = title;
            return;
        }
        while self.entries.len() >= MAX_TITLE_CACHE_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, title);
    }

    fn remove_agent(&mut self, agent: &str) {
        self.entries.retain(|key, _| key.0 != agent);
        self.order.retain(|key| key.0 != agent);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

fn validate_session_ids(session_ids: &[String]) -> Result<(), CoreError> {
    if session_ids.len() > MAX_SESSIONS_PAGE
        || session_ids
            .iter()
            .any(|id| id.is_empty() || id.len() > MAX_ID_BYTES || id.chars().any(char::is_control))
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid agent command payload: sessionIDs",
        )
        .with_details("agents.invalidPayload"));
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Records {
    writer: Mutex<Option<SessionStore>>,
    reader: Mutex<Option<SessionStore>>,
    config: RwLock<Option<Config>>,
    /// The table from the host's prices file.
    table: RwLock<Option<PriceTable>>,
    /// The table with the prices the user set; what every cost uses.
    prices: RwLock<Option<PriceTable>>,
    rate_limits: Mutex<BTreeMap<String, RateSnapshot>>,
    usage: Mutex<usage::UsageState>,
    title_cache: Mutex<TitleCache>,
}

fn not_configured() -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "The agent session cache is not configured.",
    )
    .with_details("agentSessions.notConfigured")
}

impl Records {
    fn config(&self) -> Option<Config> {
        self.config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn lock_reader(&self) -> MutexGuard<'_, Option<SessionStore>> {
        self.reader.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_writer(&self) -> MutexGuard<'_, Option<SessionStore>> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_rates(&self) -> MutexGuard<'_, BTreeMap<String, RateSnapshot>> {
        self.rate_limits
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// `agentSessions.configure`.
    pub fn configure(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ConfigureRequest {
            /// A directory of the platform's Caches directory for the cache.
            cache_directory: String,
            user_home: String,
            /// Values of the variables in the catalog's
            /// `sessionRootVariables`.
            #[serde(default)]
            environment: BTreeMap<String, String>,
            /// A models.dev `api.json` the host keeps, to price calls.
            #[serde(default)]
            prices_file: Option<String>,
            /// A directory of the platform's application data for the
            /// user's usage settings and the rate-limit history.
            #[serde(default)]
            data_directory: Option<String>,
        }
        let request: ConfigureRequest = crate::decode(payload)?;
        let cache_directory = PathBuf::from(&request.cache_directory);
        let data_directory = request.data_directory.as_deref().map(PathBuf::from);
        if !cache_directory.is_absolute()
            || !Path::new(&request.user_home).is_absolute()
            || data_directory
                .as_deref()
                .is_some_and(|directory| !directory.is_absolute() || directory == cache_directory)
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidDirectory",
                "The cache directory, data directory and user home must be absolute paths, and the data directory is not the cache directory.",
            ));
        }
        if request.environment.len() > 256
            || request
                .environment
                .iter()
                .any(|(name, value)| name.is_empty() || name.len() > 256 || value.len() > 32 * 1024)
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidEnvironment",
                "The environment for session roots is invalid.",
            ));
        }

        // Everything that can fail is opened before anything is replaced, so
        // a refused configure leaves the previous one in place.
        let mut writer_guard = self.lock_writer();
        let same_data = self.lock_usage().directory() == data_directory.as_deref();
        let usage = match (&data_directory, same_data) {
            (_, true) => None,
            (Some(directory), false) => Some(usage::UsageState::open(directory)?),
            (None, false) => Some(usage::UsageState::default()),
        };
        let same_directory = self
            .config()
            .is_some_and(|config| config.cache_directory == cache_directory);
        if !same_directory {
            let writer = SessionStore::open(&cache_directory)?;
            let reader = SessionStore::open(&cache_directory)?;
            *writer_guard = Some(writer);
            *self.lock_reader() = Some(reader);
            *self.lock_rates() = load_rate_file(&cache_directory);
            self.title_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }
        if let Some(usage) = usage {
            *self.lock_usage() = usage;
        }
        *self.config.write().unwrap_or_else(PoisonError::into_inner) = Some(Config {
            cache_directory,
            user_home: request.user_home,
            environment: request.environment,
        });
        drop(writer_guard);

        let mut answer = json!({});
        let table = match request.prices_file.as_deref().map(load_prices) {
            None => None,
            Some(Ok(table)) => {
                answer["pricedModels"] = json!(table.len());
                Some(table)
            }
            Some(Err(error)) => {
                answer["pricesError"] = json!(error.code);
                None
            }
        };
        *self.table.write().unwrap_or_else(PoisonError::into_inner) = table;
        let overrides = self.lock_usage().overrides();
        self.apply_overrides(overrides);
        self.apply_gateways();
        Ok(answer)
    }

    /// Gives both stores the gateways the user marked. The stores are locked
    /// first, so no read runs between the two and a later change is never
    /// overwritten by an earlier one.
    fn apply_gateways(&self) {
        let mut writer = self.lock_writer();
        let mut reader = self.lock_reader();
        let gateways = self.lock_usage().gateways();
        for store in [writer.as_mut(), reader.as_mut()].into_iter().flatten() {
            store.set_gateways(gateways.clone());
        }
    }

    /// Makes the prices every cost uses: the host's table with the prices
    /// the user set, which apply even without a table.
    fn apply_overrides(&self, overrides: HashMap<String, HashMap<String, Price>>) {
        let table = self
            .table
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let prices = match table {
            None if overrides.is_empty() => None,
            table => {
                let mut table = table.unwrap_or_default();
                table.set_overrides(overrides);
                Some(table)
            }
        };
        *self.prices.write().unwrap_or_else(PoisonError::into_inner) = prices;
    }

    /// `agentSessions.sync`: brings the records of one agent up to date.
    pub fn sync(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let request: AgentRequest = crate::decode(payload)?;
        let started = Instant::now();
        let outcome = self.sync_checked(runtime, &request);
        match &outcome {
            Ok(report) => log(
                "agent.records.updated",
                [
                    ("plugin", json!(request.plugin_id)),
                    ("agent", json!(request.agent_id)),
                    ("files_read", report["filesRead"].clone()),
                    ("files_failed", report["filesFailed"].clone()),
                    (
                        "duration_ms",
                        json!(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
                    ),
                ],
            ),
            Err(error) => log(
                "agent.records.sync_failed",
                [
                    ("plugin", json!(request.plugin_id)),
                    ("agent", json!(request.agent_id)),
                    (
                        "reason",
                        json!(error
                            .details
                            .as_deref()
                            .unwrap_or("agentSessions.syncFailed")),
                    ),
                ],
            ),
        }
        outcome
    }

    fn sync_checked(&self, runtime: &Runtime, request: &AgentRequest) -> Result<Value, CoreError> {
        let mut writer = self.lock_writer();
        let store = writer.as_mut().ok_or_else(not_configured)?;
        let config = self.config().ok_or_else(not_configured)?;
        let agent = readable_agent(runtime, &request.plugin_id, &request.agent_id)?;
        let key = agent.record_key();
        let converted = agent
            .agent
            .session_sources
            .iter()
            .any(|source| source.convert.is_some());
        let cache = conversion::Cache::open(&config, &key, converted)?;
        let result = self.sync_sources(runtime, store, &config, &agent, cache.is_some());
        if let Some(cache) = cache {
            // Only committed paths survive. This also reclaims interrupted writes.
            cache.prune(&store.snapshot_paths(&key)?)?;
        }
        result
    }

    fn sync_sources(
        &self,
        runtime: &Runtime,
        store: &mut SessionStore,
        config: &Config,
        agent: &CatalogAgent,
        snapshot: bool,
    ) -> Result<Value, CoreError> {
        let mut routes = Vec::new();
        let mut files = Vec::new();
        let mut truncated = Vec::new();
        let mut unreadable_entries = 0u64;
        let sources = rooted_sources(agent, config);
        let committed = if agent
            .agent
            .session_sources
            .iter()
            .any(|source| source.paged == Some(true))
        {
            store.snapshot_paths(&agent.record_key())?
        } else {
            Default::default()
        };
        for source in &agent.agent.session_sources {
            let Some(root) = lithe_plugin_agents::resolve_root(
                &source.roots,
                &config.user_home,
                &config.environment,
            ) else {
                continue;
            };
            let input = SessionSource {
                root: root.clone(),
                include: source.include.clone(),
            };
            let root = if source.convert.is_some() {
                let root = conversion::source_root(config, agent, source);
                let output = conversion::convert(
                    runtime,
                    agent,
                    source,
                    input,
                    &root,
                    &config.cache_directory,
                    &committed,
                )?;
                if output.is_empty() {
                    continue;
                }
                files.extend(output);
                root
            } else {
                if root.starts_with(&config.cache_directory) {
                    continue;
                }
                let discovery =
                    discover_outside(&input, Some(&config.cache_directory)).map_err(|error| {
                        CoreError::new(error.code, "Could not list the agent's session files.")
                            .with_details("agentSessions.discoveryFailed")
                    })?;
                if discovery.truncated {
                    truncated.push(source.id.clone());
                }
                unreadable_entries += discovery.unreadable_entries;
                // Raw inputs take precedence even if a sibling source uses **/*.
                files.extend(
                    discovery
                        .files
                        .into_iter()
                        .filter(|path| !raw_input(&sources, path)),
                );
                root
            };
            routes.push(Route {
                root,
                source: source.clone(),
            });
        }

        let key = agent.record_key();
        let mut parser = PluginParser {
            link: &*runtime.link,
            plugin_id: &agent.plugin_id,
            agent_id: &agent.agent.id,
            routes: &routes,
            backends: vec![None; routes.len()],
            pending_rate_limits: None,
            snapshot_rate_limits: None,
            committed_rate_limits: None,
        };
        let result = if snapshot {
            store.sync_snapshot(&key, &files, &mut parser, || check_access(runtime, agent))
        } else {
            store.sync_agent(&key, &files, &mut parser)
        };
        if result.is_ok() {
            parser.commit_snapshot_rate_limits();
        }
        if let Some(snapshot) = parser.committed_rate_limits.take() {
            self.keep_rate_snapshot(&key, snapshot);
        }
        let report = result?;
        let mut answer = serde_json::to_value(&report).unwrap_or_else(|_| json!({}));
        answer["truncatedSources"] = json!(truncated);
        answer["unreadableEntries"] = json!(unreadable_entries);
        Ok(answer)
    }

    /// `agentSessions.forget`: drops the records of one agent, for example
    /// when the user withdraws access to its sessions.
    pub fn forget(&self, payload: Value) -> Result<Value, CoreError> {
        let request: AgentRequest = crate::decode(payload)?;
        let key = record_key(&request.plugin_id, &request.agent_id);
        let files = {
            let mut writer = self.lock_writer();
            let store = writer.as_mut().ok_or_else(not_configured)?;
            let config = self.config().ok_or_else(not_configured)?;
            let cache = conversion::Cache::open(&config, &key, false)?;
            let count = store.remove_agent(&key)?;
            if let Some(cache) = cache {
                cache.prune(&Default::default())?;
            }
            count
        };
        let removed_limits = self.lock_rates().remove(&key).is_some();
        if removed_limits {
            self.save_rate_file();
        }
        self.forget_history(&key);
        self.forget_archived(&key);
        self.title_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove_agent(&key);
        log(
            "agent.records.removed",
            [
                ("plugin", json!(request.plugin_id)),
                ("agent", json!(request.agent_id)),
                ("files", json!(files)),
            ],
        );
        Ok(json!({ "files": files }))
    }

    /// `agentSessions.list`: a page of the readable agents' sessions, most
    /// recently active or started first, with their titles and the counts of
    /// the whole list when asked.
    pub fn list(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize, Default, PartialEq, Eq)]
        #[serde(rename_all = "camelCase")]
        enum ListOrder {
            #[default]
            Updated,
            Started,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ListRequest {
            #[serde(default)]
            agents: Option<Vec<String>>,
            #[serde(default)]
            cwd: Option<String>,
            #[serde(default)]
            cwd_under: Vec<String>,
            #[serde(default)]
            active_since_ms: Option<i64>,
            #[serde(rename = "sessionID", default)]
            session_id: Option<String>,
            #[serde(rename = "sessionIDs", default)]
            session_ids: Vec<String>,
            #[serde(default)]
            order: ListOrder,
            #[serde(default)]
            offset: u64,
            #[serde(default)]
            limit: Option<usize>,
            #[serde(default)]
            titles: bool,
            #[serde(default)]
            counts: bool,
            #[serde(default)]
            archived: ListArchived,
        }
        let request: ListRequest = crate::decode(payload)?;
        if request.cwd_under.len() > MAX_FILTER_DIRECTORIES
            || request.cwd_under.iter().any(|directory| {
                directory.is_empty()
                    || directory.len() > MAX_FILTER_DIRECTORY_BYTES
                    || directory.chars().any(char::is_control)
            })
        {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Invalid agent command payload: cwdUnder",
            )
            .with_details("agents.invalidPayload"));
        }
        validate_session_ids(&request.session_ids)?;
        let Some(agents) = allowed_agents(runtime, request.agents) else {
            let mut answer = json!({ "sessions": [] });
            if request.counts {
                answer["total"] = json!(0);
                answer["groups"] = json!([]);
                answer["groupsTruncated"] = json!(false);
            }
            return Ok(answer);
        };
        let (archive, archived) = self.archive_filter(request.archived, &agents);
        let filter = SessionFilter {
            cwd: request.cwd,
            cwd_under: request.cwd_under,
            active_since_ms: request.active_since_ms,
            session_id: request.session_id,
            session_ids: request.session_ids,
            order: match request.order {
                ListOrder::Updated => SessionOrder::Updated,
                ListOrder::Started => SessionOrder::Started,
            },
            offset: request.offset,
            limit: request.limit.unwrap_or(100).clamp(1, MAX_SESSIONS_PAGE),
            archive,
            archived,
            agents,
        };
        let (entries, counts) = {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            let entries = store.sessions(&filter)?;
            let counts = if request.counts {
                Some(store.session_counts(&filter)?)
            } else {
                None
            };
            (entries, counts)
        };

        let mut titles: Vec<Option<String>> = vec![None; entries.len()];
        if request.titles {
            let mut title_keys: Vec<Option<TitleCacheKey>> = Vec::with_capacity(entries.len());
            let mut missing_indexes: Vec<usize> = Vec::new();
            {
                let cache = self
                    .title_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                for (index, entry) in entries.iter().enumerate() {
                    let Some(range) = entry.title_range else {
                        title_keys.push(None);
                        continue;
                    };
                    let key = (
                        entry.agent.clone(),
                        entry.path.clone(),
                        entry.generation,
                        range.start,
                        range.end,
                    );
                    if let Some(cached) = cache.get(&key) {
                        titles[index] = cached;
                    } else {
                        missing_indexes.push(index);
                    }
                    title_keys.push(Some(key));
                }
            }
            if !missing_indexes.is_empty() {
                let mut title_bytes: Vec<Option<Vec<u8>>> = vec![None; entries.len()];
                {
                    let reader = self.lock_reader();
                    let store = reader.as_ref().ok_or_else(not_configured)?;
                    // One archive can hold many sessions: read its titles together.
                    let mut files: BTreeMap<(&str, &str), Vec<(usize, ByteRange)>> =
                        BTreeMap::new();
                    for &index in &missing_indexes {
                        let entry = &entries[index];
                        if let Some(range) = entry.title_range {
                            files
                                .entry((&entry.agent, &entry.path))
                                .or_default()
                                .push((index, range));
                        }
                    }
                    for ((agent, path), titles) in files {
                        let (indexes, ranges): (Vec<usize>, Vec<ByteRange>) =
                            titles.into_iter().unzip();
                        if let Ok(contents) = store.read_ranges(agent, path, &ranges) {
                            for (index, bytes) in indexes.into_iter().zip(contents) {
                                title_bytes[index] = bytes;
                            }
                        }
                    }
                }
                let config = self.config().ok_or_else(not_configured)?;
                // One read call per agent and source, with every uncached title of it.
                let mut groups: BTreeMap<(String, usize), Vec<usize>> = BTreeMap::new();
                let mut routes: BTreeMap<String, Option<(CatalogAgent, Vec<RootedSource>)>> =
                    BTreeMap::new();
                for &index in &missing_indexes {
                    if title_bytes[index].is_none() {
                        continue;
                    }
                    let entry = &entries[index];
                    let rooted = routes.entry(entry.agent.clone()).or_insert_with(|| {
                        let agent = readable_key(runtime, &entry.agent).ok()?;
                        let sources = rooted_sources(&agent, &config);
                        Some((agent, sources))
                    });
                    let Some((_, sources)) = rooted else { continue };
                    if let Some(source) = source_index(sources, Path::new(&entry.path)) {
                        groups
                            .entry((entry.agent.clone(), source))
                            .or_default()
                            .push(index);
                    }
                }
                let mut resolved: Vec<(TitleCacheKey, Option<String>)> = Vec::new();
                for ((key, source), indexes) in groups {
                    let Some(Some((agent, sources))) = routes.get(&key) else {
                        continue;
                    };
                    let items: Vec<Value> = indexes
                        .iter()
                        .map(|index| {
                            json!({
                                "path": entries[*index].path,
                                "lines": text_lines(title_bytes[*index].as_deref().unwrap_or_default()),
                            })
                        })
                        .collect();
                    let Ok(answers) = call_read(
                        runtime,
                        agent,
                        &sources[source].source,
                        "titles",
                        items,
                        false,
                    ) else {
                        continue;
                    };
                    for (index, answer) in indexes.iter().zip(answers) {
                        let title = decode_title(&answer);
                        titles[*index] = title.clone();
                        if let Some(cache_key) = title_keys[*index].take() {
                            resolved.push((cache_key, title));
                        }
                    }
                }
                if !resolved.is_empty() {
                    let mut cache = self
                        .title_cache
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    for (cache_key, title) in resolved {
                        cache.insert(cache_key, title);
                    }
                }
            }
        }

        let mut declared: BTreeMap<&str, Option<CatalogAgent>> = BTreeMap::new();
        let sessions: Vec<Value> = entries
            .iter()
            .zip(titles)
            .map(|(entry, title)| {
                let mut value = serde_json::to_value(entry).unwrap_or_else(|_| json!({}));
                add_agent_ids(&mut value, &entry.agent);
                if let Some(title) = title {
                    value["title"] = json!(title);
                }
                let agent = declared
                    .entry(entry.agent.as_str())
                    .or_insert_with(|| runtime.catalog.find_key(&entry.agent));
                value["resumable"] = json!(agent
                    .as_ref()
                    .is_some_and(|agent| resume::resumable(agent, &entry.session_id)));
                if self.is_archived(&entry.agent, &entry.session_id) {
                    value["archived"] = json!(true);
                }
                value
            })
            .collect();
        let mut answer = json!({ "sessions": sessions });
        if let Some(mut counts) = counts {
            let home = self.config().map(|config| config.user_home);
            for group in &mut counts.groups {
                group.category = group
                    .cwd
                    .as_deref()
                    .and_then(|cwd| folder_category(cwd, home.as_deref()));
            }
            answer["total"] = json!(counts.total);
            answer["groups"] = serde_json::to_value(&counts.groups).unwrap_or_else(|_| json!([]));
            answer["groupsTruncated"] = json!(counts.groups_truncated);
        }
        Ok(answer)
    }

    /// `agentSessions.search`: where the readable agents' sessions contain
    /// the words of a query, and with `snippets` a piece of each hit's text
    /// with the words marked.
    pub fn search(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct SearchRequest {
            text: String,
            #[serde(default)]
            agents: Option<Vec<String>>,
            #[serde(rename = "sessionID", default)]
            session_id: Option<String>,
            #[serde(default)]
            limit: Option<usize>,
            #[serde(default)]
            snippets: bool,
            #[serde(default)]
            archived: ListArchived,
        }
        let request: SearchRequest = crate::decode(payload)?;
        let Some(agents) = allowed_agents(runtime, request.agents) else {
            return Ok(json!({ "hits": [] }));
        };
        let (archive, archived) = self.archive_filter(request.archived, &agents);
        let hits = {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            store.search(&SearchQuery {
                text: request.text.clone(),
                archive,
                archived,
                agents,
                session_id: request.session_id,
                limit: request.limit.unwrap_or(50).clamp(1, MAX_SEARCH_HITS),
            })?
        };
        let mut snippets = if request.snippets {
            self.snippets(runtime, &hits, &request.text)
        } else {
            Vec::new()
        };
        snippets.resize(hits.len(), None);
        let hits: Vec<Value> = hits
            .iter()
            .zip(snippets)
            .map(|(hit, snippet)| {
                let mut value = serde_json::to_value(hit).unwrap_or_else(|_| json!({}));
                add_agent_ids(&mut value, &hit.agent);
                if let Some(snippet) = snippet {
                    value["snippet"] = json!(snippet.text);
                    value["snippetMatches"] = json!(snippet.matches);
                }
                value
            })
            .collect();
        Ok(json!({ "hits": hits }))
    }

    /// `agentSessions.read`: the messages of a byte range of a session file,
    /// as the agent's plugin reads them. A range that ends inside a line is
    /// read up to its last whole line, and `end` says where that is, so a host
    /// reads a long session a page at a time and no line is cut in two.
    pub fn read(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct ReadRequest {
            agent: String,
            path: String,
            range: ByteRange,
        }
        let request: ReadRequest = crate::decode(payload)?;
        let config = self.config().ok_or_else(not_configured)?;
        let agent = readable_key(runtime, &request.agent)?;
        let sources = rooted_sources(&agent, &config);
        let source = source_index(&sources, Path::new(&request.path)).ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.outsideSources",
                "The file is not in a session directory of the agent.",
            )
        })?;
        let (bytes, ends_line) = {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            let bytes = store.read_range(&request.agent, &request.path, request.range)?;
            // A range ends a line when its last byte is a newline or the byte
            // after it begins one; a span a plugin recorded without its
            // newline is read whole.
            let ends_line = match &bytes {
                Some(bytes) if bytes.last() != Some(&b'\n') => {
                    let next = ByteRange {
                        start: request.range.end,
                        end: request.range.end.saturating_add(1),
                    };
                    !matches!(
                        store.read_range(&request.agent, &request.path, next),
                        Ok(Some(byte)) if byte != b"\n" && byte != b"\r"
                    )
                }
                _ => true,
            };
            (bytes, ends_line)
        };
        let Some(mut bytes) = bytes else {
            return Ok(json!({ "changed": true, "messages": [] }));
        };
        if !ends_line {
            bytes.truncate(whole_lines(&bytes));
        }
        // A range inside one line reads nothing and answers its own start, so
        // the caller asks again with a larger range.
        let end = request.range.start + bytes.len() as u64;
        if bytes.is_empty() {
            return Ok(json!({ "changed": false, "messages": [], "end": end }));
        }
        let items = vec![json!({ "path": request.path, "lines": text_lines(&bytes) })];
        let answers = call_read(
            runtime,
            &agent,
            &sources[source].source,
            "messages",
            items,
            false,
        )?;
        let messages = answers
            .into_iter()
            .next()
            .map(|item| decode_messages(item, false))
            .transpose()?
            .unwrap_or_default();
        Ok(json!({ "changed": false, "messages": messages, "end": end }))
    }

    /// `agentSessions.page`: a bounded window before or after a whole-line cursor.
    /// Core owns range growth and the output budget; hosts retain only a few pages.
    /// The plugin still receives the existing, format-neutral `read` request.
    pub fn page(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct PageTarget {
            session: String,
            ticket: u64,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct PageRequest {
            agent: String,
            path: String,
            size: u64,
            /// The `generation` the listed record carried with `size`.
            generation: i64,
            cursor: u64,
            direction: String,
            projection: Option<PageTarget>,
        }
        let request: PageRequest = crate::decode(payload)?;
        let invalid = || {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidPage",
                "The session page or direction is invalid.",
            )
        };
        if request.size == 0
            || request.cursor > request.size
            || !matches!(request.direction.as_str(), "before" | "after")
        {
            return Err(invalid());
        }
        let before = request.direction == "before";
        let config = self.config().ok_or_else(not_configured)?;
        let agent = readable_key(runtime, &request.agent)?;
        let sources = rooted_sources(&agent, &config);
        let source = source_index(&sources, Path::new(&request.path)).ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.outsideSources",
                "The file is not in a session directory of the agent.",
            )
        })?;
        let empty = |changed: bool, too_long: bool| json!({ "changed": changed, "tooLong": too_long, "start": request.cursor, "end": request.cursor, "messages": [] });
        // Validate the snapshot even for an exhausted edge. A cursor inside a line cannot
        // silently discard that line; callers must use the boundaries returned by Core.
        // Offsets of an earlier reading of a replaced or truncated file are void.
        let current = |store: &SessionStore| -> Result<bool, CoreError> {
            Ok(store.generation(&request.agent, &request.path)? == Some(request.generation))
        };
        {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            if !current(store)? {
                return Ok(empty(true, false));
            }
        }
        if request.size > 0 {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            if store
                .read_range(
                    &request.agent,
                    &request.path,
                    ByteRange {
                        start: request.size - 1,
                        end: request.size,
                    },
                )?
                .is_none()
            {
                return Ok(empty(true, false));
            }
            if request.cursor > 0 && request.cursor < request.size {
                let preceding = store.read_range(
                    &request.agent,
                    &request.path,
                    ByteRange {
                        start: request.cursor - 1,
                        end: request.cursor,
                    },
                )?;
                match preceding {
                    None => return Ok(empty(true, false)),
                    Some(byte) if byte != b"\n" => return Err(invalid()),
                    _ => {}
                }
            }
        }
        if (before && request.cursor == 0) || (!before && request.cursor == request.size) {
            return Ok(empty(false, false));
        }
        let mut span = RECORD_PAGE_BYTES;
        let (start, bytes) = loop {
            let start = if before {
                request.cursor.saturating_sub(span)
            } else {
                request.cursor
            };
            let end = if before {
                request.cursor
            } else {
                request.cursor.saturating_add(span).min(request.size)
            };
            let (bytes, preceding) = {
                let reader = self.lock_reader();
                let store = reader.as_ref().ok_or_else(not_configured)?;
                if !current(store)? {
                    return Ok(empty(true, false));
                }
                let bytes =
                    store.read_range(&request.agent, &request.path, ByteRange { start, end })?;
                let preceding = if before && start > 0 {
                    store.read_range(
                        &request.agent,
                        &request.path,
                        ByteRange {
                            start: start - 1,
                            end: start,
                        },
                    )?
                } else {
                    Some(Vec::new())
                };
                (bytes, preceding)
            };
            let (Some(mut bytes), Some(preceding)) = (bytes, preceding) else {
                return Ok(empty(true, false));
            };
            let mut aligned = start;
            if before && start > 0 && preceding != b"\n" {
                let skip = bytes
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .map_or(bytes.len(), |index| index + 1);
                bytes.drain(..skip);
                aligned += skip as u64;
            } else if !before && end < request.size && bytes.last() != Some(&b'\n') {
                bytes.truncate(whole_lines(&bytes));
            }
            if !bytes.is_empty() {
                break (aligned, bytes);
            }
            if span >= MAX_READ_BYTES || (!before && end == request.size) || (before && start == 0)
            {
                return Ok(empty(false, true));
            }
            span = (span * 4).min(MAX_READ_BYTES);
        };
        // Accept batches atomically, so no message can be skipped at a page boundary.
        let mut groups = line_batches(&bytes);
        // Work from the cursor outwards. Splitting a group below keeps the cursor at
        // a real source-line boundary so the adjacent page can be read in either direction.
        if !before {
            groups.reverse();
        }
        let viewer = request
            .projection
            .as_ref()
            .filter(|t| t.session.starts_with("history-"));
        let cwd = if let Some(target) = viewer {
            let view = runtime
                .live
                .queue
                .views
                .get(&target.session)
                .ok_or_else(invalid)?;
            let view = view
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if view.owner.as_deref() != Some(&request.agent) {
                return Err(invalid());
            }
            Some(view.cwd.clone())
        } else {
            None
        };
        let mut range = 0..bytes.len();
        let (messages, from, to) = loop {
            let mut collected = VecDeque::new();
            let mut total = 0;
            let mut count = 0;
            let (mut from, mut to) = if before {
                (range.end, range.end)
            } else {
                (range.start, range.start)
            };
            for &(low, high) in groups.iter().rev() {
                let (low, high) = (low.max(range.start), high.min(range.end));
                if low >= high {
                    continue;
                }
                let answer = call_read(
                    runtime,
                    &agent,
                    &sources[source].source,
                    "messages",
                    vec![json!({ "path": request.path, "lines": text_lines(&bytes[low..high]) })],
                    true,
                )?;
                let messages =
                    decode_messages(answer.into_iter().next().unwrap_or_else(|| json!({})), true)?;
                let size = serde_json::to_vec(&messages)
                    .map_or(RECORD_RESULT_BYTES + 1, |data| data.len());
                let messages: Vec<Value> = messages.into_iter().map(|m| json!(m)).collect();
                if count > 0
                    && (total + size > RECORD_RESULT_BYTES
                        || count + messages.len() > MAX_MESSAGES_PER_ITEM)
                {
                    break;
                }
                total += size;
                count += messages.len();
                if before {
                    from = low;
                    collected.push_front(messages);
                } else {
                    to = high;
                    collected.push_back(messages);
                }
            }
            let messages: Vec<Value> = collected.into_iter().flatten().collect();
            if cwd
                .as_deref()
                .is_none_or(|dir| crate::projection::Projection::record_page_fits(dir, &messages))
            {
                break (messages, from, to);
            }
            // Narrow the source range towards the cursor. Each retry drops at least one
            // complete line; an indivisible over-budget line leaves the cursor unchanged.
            let middle = from + (to - from) / 2;
            let split = bytes[from..to - 1]
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .map(|(i, _)| from + i + 1)
                .min_by_key(|at| at.abs_diff(middle));
            let Some(split) = split else {
                return Ok(empty(false, true));
            };
            range = if before { split..to } else { from..split };
        };
        let low = start + from as u64;
        let high = start + to as u64;
        if let Some(target) = request.projection {
            let view = runtime
                .live
                .queue
                .views
                .get(&target.session)
                .ok_or_else(invalid)?;
            let mut view = view
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if view.owner.as_deref() != Some(request.agent.as_str()) {
                return Err(invalid());
            }
            // The catalog may have changed while the backend read the file.
            readable_key(runtime, &request.agent)?;
            let restart = view.page(
                target.ticket,
                (low, high, before),
                &messages,
                target.session.starts_with("history-"),
                false,
            );
            return Ok(
                json!({"changed":false,"tooLong":false,"start":low,"end":high,"restarted":restart}),
            );
        }
        Ok(json!({"changed":false,"tooLong":false,"start":low,"end":high,"messages":messages}))
    }

    /// `agentSessions.stats`: usage of the readable agents for the host.
    pub fn stats(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum SummaryOrderRequest {
            Tokens,
            UncachedTokens,
            Cost,
            CostUncached,
            LastStartedAt,
        }
        impl SummaryOrderRequest {
            fn into_order(self) -> SummaryOrder {
                match self {
                    Self::Tokens => SummaryOrder::Tokens,
                    Self::UncachedTokens => SummaryOrder::UncachedTokens,
                    Self::Cost => SummaryOrder::Cost,
                    Self::CostUncached => SummaryOrder::CostUncached,
                    Self::LastStartedAt => SummaryOrder::LastStartedAt,
                }
            }
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct StatsRequest {
            #[serde(default)]
            agents: Option<Vec<String>>,
            #[serde(rename = "sessionID", default)]
            session_id: Option<String>,
            #[serde(rename = "sessionIDs", default)]
            session_ids: Vec<String>,
            #[serde(default)]
            since_ms: Option<i64>,
            #[serde(default)]
            until_ms: Option<i64>,
            group_by: String,
            #[serde(default)]
            split_by: Option<String>,
            #[serde(default)]
            order_by: Option<SummaryOrderRequest>,
            #[serde(default)]
            offset: Option<usize>,
            #[serde(default)]
            limit: Option<usize>,
            #[serde(default)]
            utc_offset_seconds: i32,
            #[serde(default)]
            hour_anchor_ms: Option<i64>,
            #[serde(default)]
            models: Vec<String>,
            #[serde(default)]
            providers: Vec<String>,
            #[serde(default)]
            accounts: Vec<String>,
            #[serde(default)]
            purposes: Vec<String>,
            #[serde(default)]
            cwds: Vec<String>,
            #[serde(default)]
            failed: Option<bool>,
            #[serde(default)]
            cancelled: Option<bool>,
            #[serde(default)]
            search: Option<String>,
            #[serde(default)]
            detail: bool,
            #[serde(default)]
            overview: Option<OverviewQuery>,
            /// Figures per session, with at most `top` costliest sessions.
            #[serde(default)]
            sessions: Option<SessionsQuery>,
            /// Messages per hour or day.
            #[serde(default)]
            messages: bool,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct SessionsQuery {
            #[serde(default)]
            top: usize,
        }
        let request: StatsRequest = crate::decode(payload)?;
        validate_session_ids(&request.session_ids)?;
        if request
            .limit
            .is_some_and(|limit| limit == 0 || limit > MAX_SESSIONS_PAGE)
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidPage",
                "Ask for 1 to 500 summaries.",
            ));
        }
        let group_by = parse_group_by(
            &request.group_by,
            request.utc_offset_seconds,
            request.hour_anchor_ms,
            true,
        )
        .ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidGroup",
                "Group by hour, day, agent, model, provider, modelProvider, account, purpose, session, cwd or all. Only hour accepts hourAnchorMs.",
            )
        })?;
        let split_by = request
            .split_by
            .as_deref()
            .map(|name| {
                parse_split_by(name).ok_or_else(|| {
                    refusal(
                        ErrorCode::InvalidRequest,
                        "agentSessions.invalidSplit",
                        "Split by agent, model, provider, modelProvider, account or purpose.",
                    )
                })
            })
            .transpose()?;
        let selector = call_selector(
            CallSelector {
                models: request.models,
                providers: request.providers,
                accounts: request.accounts,
                purposes: request.purposes,
                failed: request.failed,
                cancelled: request.cancelled,
                cwds: request.cwds,
                words: Vec::new(),
            },
            request.search.as_deref(),
        )?;
        let messages = request
            .messages
            .then(|| {
                MessageCounter::new(group_by, request.overview.as_ref()).ok_or_else(|| {
                    refusal(
                        ErrorCode::InvalidRequest,
                        "agentSessions.invalidMessagesGroup",
                        "Messages are counted by hour or day.",
                    )
                })
            })
            .transpose()?;
        let readable = allowed_agents(runtime, request.agents);
        let filter = readable.map(|agents| CallFilter {
            agents,
            session_id: request.session_id,
            session_ids: request.session_ids,
            since_ms: request.since_ms,
            until_ms: request.until_ms,
        });
        let paged =
            request.order_by.is_some() || request.offset.is_some() || request.limit.is_some();
        let mut answer = match &request.overview {
            Some(calendar) => self.overview(
                filter.as_ref(),
                &selector,
                group_by,
                split_by,
                calendar,
                request.detail,
            )?,
            None => match &filter {
                None => {
                    let mut empty = json!({ "summaries": [], "speeds": [] });
                    if paged {
                        empty["totalSummaries"] = json!(0);
                    }
                    empty
                }
                Some(filter) => {
                    let reader = self.lock_reader();
                    let store = reader.as_ref().ok_or_else(not_configured)?;
                    let (mut summaries, speeds) = self.summarize(
                        store,
                        filter,
                        group_by,
                        split_by,
                        &selector,
                        request.detail,
                    )?;
                    let total_summaries = summaries.len();
                    if let Some(order) = request.order_by {
                        sort_summaries(&mut summaries, order.into_order());
                    }
                    if request.offset.is_some() || request.limit.is_some() {
                        let start = request.offset.unwrap_or(0).min(summaries.len());
                        let end = request.limit.map_or(summaries.len(), |limit| {
                            start.saturating_add(limit).min(summaries.len())
                        });
                        summaries = summaries[start..end].to_vec();
                    }
                    let mut result = json!({
                        "summaries": serde_json::to_value(summaries).unwrap_or_else(|_| json!([])),
                        "speeds": speeds,
                    });
                    if paged {
                        result["totalSummaries"] = json!(total_summaries);
                    }
                    result
                }
            },
        };
        if matches!(group_by, GroupBy::Cwd) {
            self.add_folder_categories(&mut answer["summaries"]);
        }
        if let Some(query) = request.sessions {
            answer["sessions"] = self.session_figures(filter.as_ref(), &selector, query.top)?;
        }
        if let Some(mut counter) = messages {
            if let Some(filter) = &filter {
                let reader = self.lock_reader();
                let store = reader.as_ref().ok_or_else(not_configured)?;
                store.for_each_message_time(filter, |at_ms| counter.add(at_ms))?;
            }
            answer["messages"] =
                serde_json::to_value(counter.finish()).unwrap_or_else(|_| json!([]));
        }
        answer["rateLimits"] = json!(self.rate_limit_entries(runtime));
        if let Some(currency) = self.currency_entry() {
            answer["currency"] = currency;
        }
        Ok(answer)
    }

    /// The overview of a statistics request: its summaries, groups and
    /// series from the daily cache.
    fn overview(
        &self,
        filter: Option<&CallFilter>,
        selector: &CallSelector,
        group_by: GroupBy,
        split_by: Option<GroupBy>,
        calendar: &OverviewQuery,
        detail: bool,
    ) -> Result<Value, CoreError> {
        let split = split_by.ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidSplit",
                "An overview requires splitBy.",
            )
        })?;
        if !matches!(group_by, GroupBy::Day { .. } | GroupBy::Hour { .. }) {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidOverviewGroup",
                "An overview requires day or hour grouping.",
            ));
        }
        if !detail {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidOverviewDetail",
                "An overview requires detail.",
            ));
        }
        if !calendar.valid() {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidCalendar",
                "Supply valid offsets and chronologically ordered changes for the overview.",
            ));
        }
        let result = if let Some(filter) = filter {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            let prices = self.prices.read().unwrap_or_else(PoisonError::into_inner);
            store.usage_overview(filter, selector, prices.as_ref(), group_by, split, calendar)?
        } else {
            Overview::default()
        };
        if let Some(reason) = result.cache_warning {
            log(
                "agent.records.usage_cache_failed",
                [("reason", json!(reason))],
            );
        }
        let mut answer = json!({
            "summaries": result.summaries,
            "groups": result.groups,
            "series": result.series,
        });
        if calendar.speeds {
            answer["speeds"] = json!(result.speeds);
        }
        Ok(answer)
    }

    /// Adds the folder category of each working directory group, as the
    /// session list gives it.
    fn add_folder_categories(&self, summaries: &mut Value) {
        let home = self.config().map(|config| config.user_home);
        for summary in summaries.as_array_mut().into_iter().flatten() {
            let category = summary["key"]["cwd"]
                .as_str()
                .and_then(|cwd| folder_category(cwd, home.as_deref()));
            if let Some(category) = category {
                summary["key"]["category"] = json!(category);
            }
        }
    }

    /// The figures per session of the calls `filter` and `selector` keep.
    fn session_figures(
        &self,
        filter: Option<&CallFilter>,
        selector: &CallSelector,
        top: usize,
    ) -> Result<Value, CoreError> {
        let figures = match filter {
            None => SessionTally::new(None).finish(top),
            Some(filter) => {
                // The reader before the prices, as everywhere both are held.
                let reader = self.lock_reader();
                let store = reader.as_ref().ok_or_else(not_configured)?;
                let prices = self.prices.read().unwrap_or_else(PoisonError::into_inner);
                let mut tally = SessionTally::new(prices.as_ref());
                store.for_each_call(filter, |entry| {
                    if selector.keeps(&entry) {
                        tally.add(&entry);
                    }
                    Ok(())
                })?;
                tally.finish(top)
            }
        };
        let mut figures = serde_json::to_value(figures).unwrap_or_else(|_| json!({}));
        for session in figures["costliest"].as_array_mut().into_iter().flatten() {
            if let Some(agent) = session["agent"].as_str().map(str::to_string) {
                add_agent_ids(session, &agent);
            }
        }
        Ok(figures)
    }

    /// `agentSessions.calls`: one page of the readable agents' calls for the
    /// host's request table, most recent first, each with what it would cost
    /// at API prices, its cache hit rate and its output speed, and with
    /// `previews` the start of its prompt. `total` counts every call the
    /// filter keeps.
    pub fn calls(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct CallsRequest {
            #[serde(default)]
            agents: Option<Vec<String>>,
            #[serde(rename = "sessionID", default)]
            session_id: Option<String>,
            #[serde(default)]
            since_ms: Option<i64>,
            #[serde(default)]
            until_ms: Option<i64>,
            #[serde(default)]
            model: Option<String>,
            #[serde(default)]
            models: Vec<String>,
            #[serde(default)]
            providers: Vec<String>,
            #[serde(default)]
            accounts: Vec<String>,
            #[serde(default)]
            purposes: Vec<String>,
            #[serde(default)]
            cwds: Vec<String>,
            #[serde(default)]
            failed: Option<bool>,
            #[serde(default)]
            cancelled: Option<bool>,
            #[serde(default)]
            search: Option<String>,
            #[serde(default)]
            offset: usize,
            limit: usize,
            /// Read the start of each call's prompt through its plugin.
            #[serde(default)]
            previews: bool,
        }
        let request: CallsRequest = crate::decode(payload)?;
        if request.limit == 0 || request.limit > MAX_CALLS_PAGE || request.offset > MAX_CALLS_OFFSET
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidPage",
                "Ask for 1 to 500 calls at an offset of at most 50000.",
            ));
        }
        // `model` is the one-model form of `models`; both must hold.
        let selector = call_selector(
            CallSelector {
                models: request.models,
                providers: request.providers,
                accounts: request.accounts,
                purposes: request.purposes,
                failed: request.failed,
                cancelled: request.cancelled,
                cwds: request.cwds,
                words: Vec::new(),
            },
            request.search.as_deref(),
        )?;
        let Some(agents) = allowed_agents(runtime, request.agents) else {
            return Ok(json!({ "calls": [], "total": 0 }));
        };
        let filter = CallFilter {
            agents,
            session_id: request.session_id,
            session_ids: Vec::new(),
            since_ms: request.since_ms,
            until_ms: request.until_ms,
        };
        // The store visits calls oldest first; the page is the newest
        // `offset + limit` of them, so only that many are kept.
        let keep = request.offset + request.limit;
        let mut newest = VecDeque::with_capacity(keep.min(MAX_CALLS_PAGE * 2));
        let mut total = 0u64;
        {
            let reader = self.lock_reader();
            let store = reader.as_ref().ok_or_else(not_configured)?;
            store.for_each_call(&filter, |entry| {
                let call = &entry.call;
                if request
                    .model
                    .as_deref()
                    .is_some_and(|model| model_name(call) != Some(model))
                    || !selector.keeps(&entry)
                {
                    return Ok(());
                }
                total += 1;
                if newest.len() == keep {
                    newest.pop_front();
                }
                newest.push_back(entry);
                Ok(())
            })?;
        }
        let windows = ContextWindows::of(runtime, &filter.agents);
        let page: Vec<CallEntry> = newest.into_iter().rev().skip(request.offset).collect();
        // The plugin reads the prompts after the cache is let go.
        let mut previews = if request.previews {
            self.previews(runtime, &page)
        } else {
            Vec::new()
        };
        previews.resize(page.len(), None);
        let prices = self.prices.read().unwrap_or_else(PoisonError::into_inner);
        let calls: Vec<Value> = page
            .into_iter()
            .zip(previews)
            .map(|(entry, preview)| {
                let mut row = call_row(entry, prices.as_ref(), &windows);
                if let Some(preview) = preview {
                    row["promptPreview"] = json!(preview);
                }
                row
            })
            .collect();
        Ok(json!({ "calls": calls, "total": total }))
    }

    /// The summaries of the calls `filter` and `selector` keep, grouped by
    /// `group_by` and split by `split_by`, with each group's median speed and
    /// first-token average when `detailed`, and the models ranked by median
    /// output speed over the same calls.
    fn summarize(
        &self,
        store: &SessionStore,
        filter: &CallFilter,
        group_by: GroupBy,
        split_by: Option<GroupBy>,
        selector: &CallSelector,
        detailed: bool,
    ) -> Result<(Vec<Summary>, Value), CoreError> {
        let prices = self.prices.read().unwrap_or_else(PoisonError::into_inner);
        let mut summarizer = Summarizer::new(group_by, prices.as_ref());
        if let Some(split_by) = split_by {
            summarizer = summarizer.split_by(split_by);
        }
        if detailed {
            summarizer = summarizer.detailed();
        }
        let mut speeds = SpeedRanker::default();
        store.for_each_call(filter, |entry| {
            if !selector.keeps(&entry) {
                return Ok(());
            }
            summarizer.add(&entry);
            speeds.add(&entry.call);
            Ok(())
        })?;
        Ok((
            summarizer.finish(),
            serde_json::to_value(speeds.finish()).unwrap_or_else(|_| json!([])),
        ))
    }

    /// Answers `lithe/host/agents/usage` for a plugin granted
    /// `agents.usage.read`: totals of the readable agents, grouped by hour, day,
    /// agent or model, the models' median output speeds, and the agents'
    /// rate limits. It carries no conversation text,
    /// titles, session IDs or directories. Runs with the asking backend's
    /// session lock held, so it never waits for the cache.
    pub fn usage(&self, runtime: &Runtime, params: &Value) -> Result<Value, AgentHostFailure> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct UsageRequest {
            #[serde(default)]
            since_ms: Option<i64>,
            #[serde(default)]
            until_ms: Option<i64>,
            group_by: String,
            #[serde(default)]
            utc_offset_seconds: i32,
            #[serde(default)]
            hour_anchor_ms: Option<i64>,
        }
        let invalid = |message: &str| AgentHostFailure::new(codes::HOST_INVALID_PARAMS, message);
        let request: UsageRequest = serde_json::from_value(params.clone())
            .map_err(|error| invalid(&format!("Invalid usage request: {error}")))?;
        let group_by = parse_group_by(
            &request.group_by,
            request.utc_offset_seconds,
            request.hour_anchor_ms,
            false,
        )
        .ok_or_else(|| {
            invalid("Group usage by hour, day, agent or model. Only hour accepts hourAnchorMs.")
        })?;
        let until_ms = request
            .until_ms
            .unwrap_or_else(|| now_ms() + MILLISECONDS_PER_DAY);
        let since_ms = request
            .since_ms
            .unwrap_or_else(|| until_ms.saturating_sub(30 * MILLISECONDS_PER_DAY));
        if since_ms >= until_ms
            || until_ms.saturating_sub(since_ms) > MAX_USAGE_DAYS * MILLISECONDS_PER_DAY
        {
            return Err(invalid("The usage range is empty or longer than 366 days."));
        }
        let agents: Vec<String> = runtime
            .catalog
            .readable()
            .iter()
            .map(CatalogAgent::record_key)
            .collect();
        let (summaries, speeds) = if agents.is_empty() {
            (json!([]), json!([]))
        } else {
            let reader = match self.reader.try_lock() {
                Ok(reader) => reader,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    return Err(AgentHostFailure::new(
                        codes::HOST_BUSY,
                        "The session records are busy; try again shortly.",
                    ));
                }
            };
            let Some(store) = reader.as_ref() else {
                return Err(AgentHostFailure::new(
                    codes::HOST_UNAVAILABLE,
                    "The session records are not available yet.",
                ));
            };
            let filter = CallFilter {
                agents,
                session_id: None,
                session_ids: Vec::new(),
                since_ms: Some(since_ms),
                until_ms: Some(until_ms),
            };
            let (summaries, speeds) = self
                .summarize(
                    store,
                    &filter,
                    group_by,
                    None,
                    &CallSelector::default(),
                    false,
                )
                .map_err(|_| {
                    AgentHostFailure::new(codes::HOST_FAILED, "Could not sum the session records.")
                })?;
            (
                serde_json::to_value(summaries).unwrap_or_else(|_| json!([])),
                speeds,
            )
        };
        Ok(json!({
            "sinceMs": since_ms,
            "untilMs": until_ms,
            "summaries": summaries,
            "speeds": speeds,
            "rateLimits": self.rate_limit_entries(runtime),
        }))
    }

    /// Keeps a rate-limit snapshot an agent reported while it ran.
    pub fn note_rate_limits(&self, key: &str, limits: RateLimits, at_ms: i64) {
        self.keep_rate_snapshot(key, RateSnapshot::new(limits, at_ms));
    }

    /// Keeps a snapshot unless a later one is kept, and adds it to the
    /// history.
    fn keep_rate_snapshot(&self, key: &str, snapshot: RateSnapshot) {
        let previous = {
            let mut rates = self.lock_rates();
            match rates.get(key) {
                Some(current) if current.at_ms > snapshot.at_ms || *current == snapshot => return,
                _ => rates.insert(key.to_string(), snapshot.clone()),
            }
        };
        self.save_rate_file();
        self.note_history(key, previous.as_ref(), &snapshot);
    }

    /// The latest rate limits of the agents the user enabled. A window with
    /// alert thresholds carries them and the highest one it reaches.
    fn rate_limit_entries(&self, runtime: &Runtime) -> Vec<Value> {
        let rates = self.lock_rates().clone();
        rates
            .into_iter()
            .filter_map(|(key, snapshot)| {
                let agent = runtime.catalog.find_key(&key)?;
                if !agent.may_run && !agent.may_read_sessions {
                    return None;
                }
                let alerts = self.alerts_of(&key);
                let mut value = serde_json::to_value(&snapshot).ok()?;
                if let Some(windows) = value["windows"].as_array_mut() {
                    for (window, reported) in windows.iter_mut().zip(&snapshot.windows) {
                        let Some(thresholds) = alerts.get(&reported.id) else {
                            continue;
                        };
                        let mut alert = json!({ "thresholds": thresholds });
                        if let Some(reached) = usage::reached(thresholds, reported.used_percent) {
                            alert["reached"] = json!(reached);
                        }
                        window["alert"] = alert;
                    }
                }
                value["pluginID"] = json!(agent.plugin_id);
                value["agentID"] = json!(agent.agent.id);
                Some(value)
            })
            .collect()
    }

    fn save_rate_file(&self) {
        let Some(config) = self.config() else { return };
        let file = RateFile {
            version: 1,
            agents: self.lock_rates().clone(),
        };
        let Ok(bytes) = serde_json::to_vec(&file) else {
            return;
        };
        // A lost snapshot comes back with the agent's next report, so a
        // failure is logged and nothing else. A partial file left behind is
        // overwritten by the next save.
        let path = config.cache_directory.join(RATE_FILE);
        let partial = config.cache_directory.join(format!("{RATE_FILE}.partial"));
        let saved = fs::write(&partial, bytes)
            .map_err(|error| ("write", error))
            .and_then(|()| fs::rename(&partial, &path).map_err(|error| ("rename", error)));
        if let Err((stage, error)) = saved {
            log(
                "agent.records.rate_limits_save_failed",
                [
                    ("stage", json!(stage)),
                    ("error", json!("The rate limits could not be saved")),
                    ("error_code", json!(format!("{:?}", error.kind()))),
                    ("error_domain", json!("io")),
                ],
            );
        }
    }
}

fn load_rate_file(directory: &Path) -> BTreeMap<String, RateSnapshot> {
    let path = directory.join(RATE_FILE);
    let readable = fs::metadata(&path).is_ok_and(|meta| meta.len() <= MAX_RATE_FILE_BYTES);
    let file: Option<RateFile> = readable
        .then(|| fs::read(&path).ok())
        .flatten()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let Some(file) = file.filter(|file| file.version == 1) else {
        return BTreeMap::new();
    };
    file.agents
        .into_iter()
        .filter(|(key, snapshot)| split_record_key(key).is_some() && snapshot.check().is_ok())
        .collect()
}

fn load_prices(path: &str) -> Result<PriceTable, CoreError> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The price table path must be absolute.",
        ));
    }
    let bytes = fs::read(path)
        .map_err(|_| CoreError::new(ErrorCode::EntryNotFound, "Could not read the price table."))?;
    PriceTable::from_models_dev(&bytes)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentRequest {
    #[serde(rename = "pluginID")]
    plugin_id: String,
    #[serde(rename = "agentID")]
    agent_id: String,
}

/// `agentSessions.unknownAgent`, always with [`ErrorCode::EntryNotFound`],
/// whether the key is malformed or names an agent no plugin declares.
fn unknown_agent() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentSessions.unknownAgent",
        "No installed plugin declares this agent.",
    )
}

// Backend calls can outlive the grant or even the installed declaration.
fn check_access(runtime: &Runtime, agent: &CatalogAgent) -> Result<(), CoreError> {
    let current = readable_agent(runtime, &agent.plugin_id, &agent.agent.id)?;
    if current.plugin_version != agent.plugin_version
        || current.agent.session_sources != agent.agent.session_sources
    {
        return Err(unknown_agent());
    }
    Ok(())
}

/// The agent a record key `<pluginID>/<agentID>` names, when the user lets
/// Lithe read its sessions.
fn readable_key(runtime: &Runtime, key: &str) -> Result<CatalogAgent, CoreError> {
    let (plugin_id, agent_id) = split_record_key(key).ok_or_else(unknown_agent)?;
    readable_agent(runtime, plugin_id, agent_id)
}

/// The agent, when the user lets Lithe read its sessions.
fn readable_agent(
    runtime: &Runtime,
    plugin_id: &str,
    agent_id: &str,
) -> Result<CatalogAgent, CoreError> {
    let agent = runtime
        .catalog
        .find(plugin_id, agent_id)
        .ok_or_else(unknown_agent)?;
    if !agent.may_read_sessions {
        return Err(refusal(
            ErrorCode::PermissionDenied,
            "agentSessions.readNotGranted",
            "The user has not allowed Lithe to read this agent's sessions.",
        ));
    }
    if agent.agent.session_sources.is_empty() {
        return Err(refusal(
            ErrorCode::NotSupported,
            "agentSessions.noSources",
            "The agent declares no session records.",
        ));
    }
    Ok(agent)
}

/// The record keys a request may cover: the requested agents the user lets
/// Lithe read, or all of them. `None` when that leaves none, because an empty
/// filter would cover every agent in the cache.
fn allowed_agents(runtime: &Runtime, requested: Option<Vec<String>>) -> Option<Vec<String>> {
    let readable: Vec<String> = runtime
        .catalog
        .readable()
        .iter()
        .map(CatalogAgent::record_key)
        .collect();
    let agents = match requested {
        Some(requested) => requested
            .into_iter()
            .filter(|key| readable.contains(key))
            .collect(),
        None => readable,
    };
    (!agents.is_empty()).then_some(agents)
}

/// The context windows of the models the agents' plugins last listed, by
/// agent record key, then model ID.
pub(super) struct ContextWindows(HashMap<String, BTreeMap<String, u64>>);

impl ContextWindows {
    /// The windows of `agents`.
    pub(super) fn of(runtime: &Runtime, agents: &[String]) -> Self {
        Self(
            agents
                .iter()
                .map(|key| (key.clone(), runtime.library.context_windows(key)))
                .collect(),
        )
    }

    fn get(&self, agent: &str, model: &str) -> Option<u64> {
        self.0.get(agent)?.get(model).copied()
    }
}

/// How full the call's context was: the prompt's tokens (input, cache reads
/// and cache writes), and with the model's context window from its plugin's
/// model list, the share of it they took. Absent without an input count.
fn call_context(entry: &CallEntry, windows: &ContextWindows) -> Option<Value> {
    let call = &entry.call;
    let tokens = &call.tokens;
    let prompt = [
        tokens.input?,
        tokens.cache_read.unwrap_or(0),
        tokens.cache_write_5m.unwrap_or(0),
        tokens.cache_write_1h.unwrap_or(0),
    ]
    .into_iter()
    .fold(0u64, u64::saturating_add);
    let mut context = json!({ "tokens": prompt });
    if let Some(window) = model_name(call).and_then(|model| windows.get(&entry.agent, model)) {
        context["window"] = json!(window);
        context["share"] = json!(prompt as f64 / window as f64);
    }
    Some(context)
}

/// One row of `agentSessions.calls`: the call as the cache holds it, the agent
/// split into plugin and agent IDs, the cache's reading of the call's file
/// (`readBytes`, `generation`) that `agentSessions.page` takes to show the
/// call, and what Core derives from it. `cost` is absent without a price for
/// the model or without the input and output counts; `cacheHitRate` is absent
/// when the call reports no cache count.
/// `generation` and `size` are those `agentSessions.page` takes to open the
/// file round `call.range`.
fn call_row(entry: CallEntry, prices: Option<&PriceTable>, windows: &ContextWindows) -> Value {
    let call = &entry.call;
    let cost = prices
        .and_then(|prices| {
            model_name(call)
                .and_then(|model| prices.lookup_for(&entry.agent, call.provider.as_deref(), model))
        })
        .and_then(|price| call_cost(price, &call.tokens))
        .map(|cost| json!({ "usd": cost.usd, "approximate": cost.approximate }));
    let context = call_context(&entry, windows);
    let tokens = &call.tokens;
    let cache_hit_rate = tokens.reports_cache().then(|| {
        let read = tokens.cache_read.unwrap_or(0);
        let prompt = [
            tokens.input,
            Some(read),
            tokens.cache_write_5m,
            tokens.cache_write_1h,
        ]
        .into_iter()
        .flatten()
        .fold(0u64, u64::saturating_add);
        (prompt > 0).then(|| read as f64 / prompt as f64)
    });
    let speed = call_speed(call);
    let mut row = json!({
        "agent": entry.agent,
        "path": entry.path,
        "readBytes": entry.read_bytes,
        "generation": entry.generation,
        "call": call,
        "generation": entry.generation,
        "size": entry.read_bytes,
    });
    if let Some(context) = context {
        row["context"] = context;
    }
    add_agent_ids(&mut row, &entry.agent);
    if let Some(cwd) = &entry.cwd {
        row["cwd"] = json!(cwd);
    }
    if let Some(cost) = cost {
        row["cost"] = cost;
    }
    if let Some(Some(rate)) = cache_hit_rate {
        row["cacheHitRate"] = json!(rate);
    }
    if let Some(speed) = speed {
        row["speed"] = json!(speed);
    }
    row
}

fn add_agent_ids(value: &mut Value, key: &str) {
    if let Some((plugin_id, agent_id)) = split_record_key(key) {
        value["pluginID"] = json!(plugin_id);
        value["agentID"] = json!(agent_id);
    }
}

fn parse_group_by(
    name: &str,
    utc_offset_seconds: i32,
    hour_anchor_ms: Option<i64>,
    host: bool,
) -> Option<GroupBy> {
    if !(-14 * 3600..=14 * 3600).contains(&utc_offset_seconds)
        || (hour_anchor_ms.is_some() && name != "hour")
    {
        return None;
    }
    match name {
        "hour" => Some(GroupBy::Hour {
            anchor_ms: hour_anchor_ms.unwrap_or(-i64::from(utc_offset_seconds) * 1000),
        }),
        "day" => Some(GroupBy::Day { utc_offset_seconds }),
        "agent" => Some(GroupBy::Agent),
        "model" => Some(GroupBy::Model),
        "session" if host => Some(GroupBy::Session),
        "cwd" if host => Some(GroupBy::Cwd),
        "provider" if host => Some(GroupBy::Provider),
        "modelProvider" if host => Some(GroupBy::ModelProvider),
        "account" if host => Some(GroupBy::Account),
        "purpose" if host => Some(GroupBy::Purpose),
        "all" if host => Some(GroupBy::All),
        _ => None,
    }
}

/// What a statistics request can split each group by.
fn parse_split_by(name: &str) -> Option<GroupBy> {
    match name {
        "agent" => Some(GroupBy::Agent),
        "model" => Some(GroupBy::Model),
        "provider" => Some(GroupBy::Provider),
        "modelProvider" => Some(GroupBy::ModelProvider),
        "account" => Some(GroupBy::Account),
        "purpose" => Some(GroupBy::Purpose),
        _ => None,
    }
}

/// Most models, providers, accounts, purposes or directories a request may
/// filter by, and the longest name or search text; a directory may be as long
/// as [`MAX_FILTER_DIRECTORY_BYTES`].
const MAX_FILTER_NAMES: usize = 64;
const MAX_FILTER_TEXT_BYTES: usize = 256;

/// The selector of a statistics or calls request with its search words, or
/// a refusal when a filter is too long.
fn call_selector(selector: CallSelector, search: Option<&str>) -> Result<CallSelector, CoreError> {
    let too_long = |names: &[String]| {
        names.len() > MAX_FILTER_NAMES
            || names.iter().any(|name| name.len() > MAX_FILTER_TEXT_BYTES)
    };
    if too_long(&selector.models)
        || too_long(&selector.providers)
        || too_long(&selector.accounts)
        || too_long(&selector.purposes)
        || selector.cwds.len() > MAX_FILTER_NAMES
        || selector
            .cwds
            .iter()
            .any(|cwd| cwd.len() > MAX_FILTER_DIRECTORY_BYTES)
        || search.is_some_and(|text| text.len() > MAX_FILTER_TEXT_BYTES)
    {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agentSessions.invalidFilter",
            "Filter by at most 64 each of models, providers, accounts, purposes and directories; each name and the search text at most 256 bytes, each directory at most 4096.",
        ));
    }
    Ok(match search {
        Some(text) => selector.with_search(text),
        None => selector,
    })
}

/// A session source with its root resolved.
struct RootedSource {
    root: PathBuf,
    source: SessionSourceDeclaration,
    raw: Option<lithe_agent_sessions::SourceMatcher>,
    cache: PathBuf,
}

fn raw_input(sources: &[RootedSource], path: &Path) -> bool {
    sources.iter().any(|source| {
        source
            .raw
            .as_ref()
            .is_some_and(|matcher| matcher.matches(path))
    })
}

fn rooted_sources(agent: &CatalogAgent, config: &Config) -> Vec<RootedSource> {
    agent
        .agent
        .session_sources
        .iter()
        .filter_map(|source| {
            let root = lithe_plugin_agents::resolve_root(
                &source.roots,
                &config.user_home,
                &config.environment,
            )?;
            let (root, raw) = if source.convert.is_some() {
                let input = SessionSource {
                    root,
                    include: source.include.clone(),
                };
                (
                    conversion::source_root(config, agent, source),
                    Some(input.matcher().ok()?),
                )
            } else {
                (root, None)
            };
            Some(RootedSource {
                root,
                raw,
                cache: config.cache_directory.clone(),
                source: source.clone(),
            })
        })
        .collect()
}

/// The source whose root holds `path`, the deepest one when roots nest.
fn source_index(sources: &[RootedSource], path: &Path) -> Option<usize> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return None;
    }
    sources
        .iter()
        .enumerate()
        .filter(|(_, source)| {
            path.starts_with(&source.root)
                && if source.raw.is_some() {
                    path.starts_with(&source.cache)
                } else {
                    !path.starts_with(&source.cache) && !raw_input(sources, path)
                }
        })
        .max_by_key(|(_, source)| source.root.components().count())
        .map(|(index, _)| index)
}

fn backend_for(
    link: &dyn BackendLink,
    plugin_id: &str,
    function_id: &str,
) -> Result<String, CoreError> {
    link.session_for(plugin_id, function_id, None)
        .ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.backendUnavailable",
                "The agent plugin's backend is not running.",
            )
        })
}

/// The byte ranges of `bytes` to read with one `read` call each, in order.
/// Small batches keep a backend's encoded answer below its function limit. A
/// line that would push a nonempty batch past the threshold starts its own
/// batch, so a long line is never combined with the short lines around it.
fn line_batches(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut groups = Vec::new();
    let mut group_start = 0;
    let mut line_start = 0;
    let mut lines = 0;
    let ends = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .map(|(index, _)| index + 1)
        .chain((whole_lines(bytes) < bytes.len()).then_some(bytes.len()));
    for end in ends {
        if group_start < line_start && end - group_start > RECORD_BATCH_BYTES {
            groups.push((group_start, line_start));
            group_start = line_start;
            lines = 0;
        }
        lines += 1;
        if end - group_start >= RECORD_BATCH_BYTES || lines >= RECORD_BATCH_LINES {
            groups.push((group_start, end));
            group_start = end;
            lines = 0;
        }
        line_start = end;
    }
    if group_start < bytes.len() {
        groups.push((group_start, bytes.len()));
    }
    groups
}

/// The listed session `session_id` of the agent with record key `agent`.
fn find_session(
    store: &SessionStore,
    agent: &str,
    session_id: &str,
) -> Result<SessionEntry, CoreError> {
    let filter = SessionFilter {
        agents: vec![agent.to_owned()],
        session_id: Some(session_id.to_owned()),
        limit: 1,
        ..SessionFilter::default()
    };
    store.sessions(&filter)?.into_iter().next().ok_or_else(|| {
        refusal(
            ErrorCode::EntryNotFound,
            "agentSessions.unknownSession",
            "The session records hold no session with this ID.",
        )
    })
}

/// How many of `bytes`, which end inside a line, make whole lines: up to the
/// last newline, none when they hold no newline.
fn whole_lines(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1)
}

/// The lines of `bytes` as text, without their line breaks.
fn text_lines(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    body.split(|byte| *byte == b'\n')
        .map(|line| String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)).into_owned())
        .collect()
}

/// Calls a source's `read` function with `items` and returns one answer
/// item per request item.
fn call_read(
    runtime: &Runtime,
    agent: &CatalogAgent,
    source: &SessionSourceDeclaration,
    mode: &str,
    items: Vec<Value>,
    message_ids: bool,
) -> Result<Vec<Value>, CoreError> {
    let link = &*runtime.link;
    let backend = backend_for(link, &agent.plugin_id, &source.read)?;
    let count = items.len();
    let mut params = json!({
        "agentID": agent.agent.id,
        "sourceID": source.id,
        "mode": mode,
        "items": items,
    });
    // Older hosts reject unknown message fields. Backends emit IDs only when the
    // caller explicitly asks for them; ordinary reads keep the original wire shape.
    // A page also asks for tool-call details, so recorded turns can show as live ones,
    // and for the commands of `execute` calls, which older hosts reject.
    if message_ids {
        params["messageIDs"] = true.into();
        params["toolCalls"] = true.into();
        params["toolCommands"] = true.into();
    }
    check_access(runtime, agent)?;
    let answer = link
        .call(
            &backend,
            &agent.plugin_id,
            &source.read,
            params,
            READ_TIMEOUT,
        )
        .map_err(|_| {
            refusal(
                ErrorCode::ProcessFailed,
                "agentSessions.readFailed",
                "The agent plugin could not read the session.",
            )
        })?;
    check_access(runtime, agent)?;
    let invalid = || {
        refusal(
            ErrorCode::ParseFailed,
            "agentSessions.invalidRead",
            "The agent plugin returned an invalid reading of the session.",
        )
    };
    let Some(Value::Array(items)) = answer.get("items").cloned() else {
        return Err(invalid());
    };
    if items.len() != count || answer.as_object().is_some_and(|object| object.len() != 1) {
        return Err(invalid());
    }
    Ok(items)
}

fn decode_title(item: &Value) -> Option<String> {
    let title = item.get("title")?.as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let mut end = title.len().min(MAX_TITLE_BYTES);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    Some(title[..end].to_string())
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadMessage {
    /// `user`, `assistant`, `thought` or `tool`.
    role: String,
    text: String,
    /// An optional opaque identity shared by mirrored records in the source file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_name: Option<String>,
    /// Tool-call details in the live `toolCall` shape, only when `toolCalls` was asked for.
    /// Messages of one call share its ID: the call, then its result.
    #[serde(
        default,
        rename = "toolCallID",
        skip_serializing_if = "Option::is_none"
    )]
    tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// The command line of an `execute` call, as in the live `toolCall` event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    locations: Option<Vec<ReadLocation>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReadLocation {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
}

const MAX_TOOL_LABEL_BYTES: usize = 1024;
const MAX_TOOL_LOCATIONS: usize = 64;

/// Checks a message's tool-call details against the live `toolCall` event's bounds.
fn valid_tool_details(message: &ReadMessage) -> bool {
    let label = |text: &str| !text.is_empty() && text.len() <= MAX_TOOL_LABEL_BYTES;
    let details = message.tool_call_id.is_some()
        || message.status.is_some()
        || message.tool_kind.is_some()
        || message.title.is_some()
        || message.command.is_some()
        || message.locations.is_some();
    if !details {
        return true;
    }
    message.role == "tool"
        && message.tool_call_id.as_deref().is_some_and(label)
        && message.status.as_deref().is_none_or(|status| {
            matches!(status, "pending" | "inProgress" | "completed" | "failed")
        })
        && message.tool_kind.as_deref().is_none_or(|kind| {
            matches!(
                kind,
                "read"
                    | "edit"
                    | "delete"
                    | "move"
                    | "search"
                    | "execute"
                    | "think"
                    | "fetch"
                    | "other"
            )
        })
        && message.title.as_deref().is_none_or(label)
        && message
            .command
            .as_deref()
            .is_none_or(|command| !command.is_empty() && command.len() <= MAX_MESSAGE_TEXT_BYTES)
        && message.locations.as_ref().is_none_or(|locations| {
            locations.len() <= MAX_TOOL_LOCATIONS
                && locations.iter().all(|location| label(&location.path))
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadItem {
    #[serde(default)]
    messages: Vec<ReadMessage>,
}

/// The fields a reader may return only when the request asked for `toolCalls`
/// (and, for `command`, `toolCommands`, which Core always asks for with it).
const TOOL_DETAIL_FIELDS: [&str; 6] = [
    "toolCallID",
    "status",
    "toolKind",
    "title",
    "command",
    "locations",
];

/// Decodes one answer item. Without `tool_details` the original strict shape applies:
/// a detail field, even an explicit null, makes the reading invalid.
fn decode_messages(item: Value, tool_details: bool) -> Result<Vec<ReadMessage>, CoreError> {
    let invalid = || {
        refusal(
            ErrorCode::ParseFailed,
            "agentSessions.invalidRead",
            "The agent plugin returned an invalid reading of the session.",
        )
    };
    let unrequested = !tool_details
        && item["messages"].as_array().is_some_and(|messages| {
            messages.iter().any(|message| {
                TOOL_DETAIL_FIELDS
                    .iter()
                    .any(|field| message.get(field).is_some())
            })
        });
    if unrequested {
        return Err(invalid());
    }
    let item: ReadItem = serde_json::from_value(item).map_err(|_| invalid())?;
    let valid = item.messages.len() <= MAX_MESSAGES_PER_ITEM
        && item.messages.iter().all(|message| {
            matches!(
                message.role.as_str(),
                "user" | "assistant" | "thought" | "tool"
            ) && message.text.len() <= MAX_MESSAGE_TEXT_BYTES
                && message.id.as_deref().is_none_or(|id| {
                    !id.is_empty() && id.len() <= 256 && id.bytes().all(|b| b.is_ascii_graphic())
                })
                && message
                    .tool_name
                    .as_deref()
                    .is_none_or(|name| !name.is_empty() && name.len() <= 256)
                && valid_tool_details(message)
        });
    if valid {
        Ok(item.messages)
    } else {
        Err(invalid())
    }
}

/// Pages submitted by a host use the same normalized record shape and per-item
/// limits as pages returned by the authorized record reader.
pub(crate) fn validate_projection_page(messages: &[Value]) -> Result<(), CoreError> {
    decode_messages(json!({"messages":messages}), true).map(|_| ())
}

/// Where the files of one source go to be scanned.
struct Route {
    root: PathBuf,
    source: SessionSourceDeclaration,
}

/// A [`SessionParser`] that asks the agent plugin's backend, resolving each
/// route's backend lazily only when a file actually needs scanning.
struct PluginParser<'a> {
    link: &'a dyn BackendLink,
    plugin_id: &'a str,
    agent_id: &'a str,
    routes: &'a [Route],
    backends: Vec<Option<String>>,
    /// Rate-limit snapshot from the current uncommitted ordinary chunk.
    pending_rate_limits: Option<RateSnapshot>,
    /// Newest rate-limit snapshot from converted snapshot files pending commit.
    snapshot_rate_limits: Option<RateSnapshot>,
    /// Newest rate-limit snapshot whose corresponding chunk has committed.
    committed_rate_limits: Option<RateSnapshot>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScannedRateLimits {
    at_ms: i64,
    windows: Vec<RateWindow>,
    #[serde(default)]
    plan: Option<String>,
}

impl PluginParser<'_> {
    fn route_index(&self, path: &Path) -> Option<usize> {
        self.routes
            .iter()
            .enumerate()
            .filter(|(_, route)| path.starts_with(&route.root))
            .max_by_key(|(_, route)| route.root.components().count())
            .map(|(index, _)| index)
    }

    fn route(&self, path: &Path) -> Option<&Route> {
        self.route_index(path).map(|index| &self.routes[index])
    }

    fn resolve_backend(&mut self, index: usize) -> Result<String, CoreError> {
        if let Some(backend) = &self.backends[index] {
            return Ok(backend.clone());
        }
        let backend = backend_for(self.link, self.plugin_id, &self.routes[index].source.scan)?;
        self.backends[index] = Some(backend.clone());
        Ok(backend)
    }

    fn merge_rate_snapshot(slot: &mut Option<RateSnapshot>, snapshot: RateSnapshot) {
        if slot
            .as_ref()
            .is_none_or(|current| current.at_ms <= snapshot.at_ms)
        {
            *slot = Some(snapshot);
        }
    }

    fn commit_snapshot_rate_limits(&mut self) {
        if let Some(snapshot) = self.snapshot_rate_limits.take() {
            Self::merge_rate_snapshot(&mut self.committed_rate_limits, snapshot);
        }
    }

    fn note(&mut self, limits: Value, is_snapshot: bool) -> Result<(), CoreError> {
        let invalid = || {
            CoreError::new(
                ErrorCode::ParseFailed,
                "The agent plugin returned invalid rate limits.",
            )
            .with_details("agentSessions.invalidScan")
        };
        let limits: ScannedRateLimits = serde_json::from_value(limits).map_err(|_| invalid())?;
        if limits.windows.len() > MAX_RATE_WINDOWS {
            return Err(invalid());
        }
        let snapshot = RateSnapshot {
            at_ms: limits.at_ms,
            windows: limits.windows,
            plan: limits.plan,
        };
        snapshot.check().map_err(|_| invalid())?;
        if is_snapshot {
            Self::merge_rate_snapshot(&mut self.snapshot_rate_limits, snapshot);
        } else {
            self.pending_rate_limits = Some(snapshot);
        }
        Ok(())
    }
}

/// The whole lines of a chunk: each line's file offset, its length with the
/// line break, and its text. Text that is not UTF-8 is replaced, so a parser
/// computes ranges from `offset` and `length`, never from the text.
fn chunk_lines(offset: u64, bytes: &[u8]) -> Vec<Value> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    while start < bytes.len() {
        let end = bytes[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |index| start + index + 1);
        let line = &bytes[start..end];
        let content = line.strip_suffix(b"\n").unwrap_or(line);
        let content = content.strip_suffix(b"\r").unwrap_or(content);
        lines.push(json!({
            "offset": offset + start as u64,
            "length": line.len(),
            "text": String::from_utf8_lossy(content),
        }));
        start = end;
    }
    lines
}

impl SessionParser for PluginParser<'_> {
    fn verify_snapshot(&self, path: &Path) -> Result<(), CoreError> {
        if self
            .route(path)
            .is_some_and(|route| route.source.paged == Some(true))
        {
            conversion::verify_snapshot(path)?;
        }
        Ok(())
    }

    fn parser_version(&self, path: &Path) -> u32 {
        self.route(path)
            .and_then(|route| route.source.parser_version)
            .map_or(0, |version| version.get())
    }

    fn prepare_scan(&mut self, path: &Path) -> Result<(), CoreError> {
        let Some(index) = self.route_index(path) else {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "The file is not in a session directory of the agent.",
            ));
        };
        self.resolve_backend(index).map(|_| ())
    }

    fn scan(&mut self, chunk: ScanChunk<'_>) -> Result<ScanOutput, CoreError> {
        self.pending_rate_limits = None;
        let Some(index) = self.route_index(chunk.path) else {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "The file is not in a session directory of the agent.",
            ));
        };
        let backend = self.resolve_backend(index)?;
        let route = &self.routes[index];
        let is_snapshot = route.source.convert.is_some();
        // `threads` asks for the subagent threads the lines describe, and
        // `promptRanges` for the prompt of each call's turn; a backend sends
        // them only when asked.
        let mut params = json!({
            "agentID": self.agent_id,
            "sourceID": route.source.id,
            "path": chunk.path.to_string_lossy(),
            "lines": chunk_lines(chunk.offset, chunk.bytes),
            "threads": true,
            "promptRanges": true,
        });
        if let Some(state) = chunk.state {
            params["state"] = state.clone();
        }
        let mut answer = self
            .link
            .call(
                &backend,
                self.plugin_id,
                &route.source.scan,
                params,
                SCAN_TIMEOUT,
            )
            .map_err(|_| {
                CoreError::new(
                    ErrorCode::ProcessFailed,
                    "The agent plugin could not read a session file.",
                )
                .with_details("agentSessions.scanFailed")
            })?;
        if let Some(limits) = answer
            .as_object_mut()
            .and_then(|object| object.remove("rateLimits"))
        {
            self.note(limits, is_snapshot)?;
        }
        serde_json::from_value(answer).map_err(|_| {
            CoreError::new(
                ErrorCode::ParseFailed,
                "The agent plugin returned invalid session records.",
            )
            .with_details("agentSessions.invalidScan")
        })
    }

    fn on_chunk_committed(&mut self) {
        if let Some(snapshot) = self.pending_rate_limits.take() {
            Self::merge_rate_snapshot(&mut self.committed_rate_limits, snapshot);
        }
    }
}

#[cfg(test)]
pub(crate) fn chunk_lines_for_test(offset: u64, bytes: &[u8]) -> Vec<Value> {
    chunk_lines(offset, bytes)
}

#[cfg(test)]
pub(crate) fn text_lines_for_test(bytes: &[u8]) -> Vec<String> {
    text_lines(bytes)
}
