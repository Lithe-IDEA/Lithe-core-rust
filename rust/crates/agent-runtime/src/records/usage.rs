//! The usage features agent plugins implement and the user's usage settings
//! (`agentUsage.*`): rate limits read when the user asks, prices the user
//! sets for an agent's models, the currency costs are shown in and its
//! exchange rate, and alerts on rate-limit windows.
//!
//! Core defines the shapes, checks what the plugin answers and keeps what the
//! user sets; the plugin implements the feature. A feature the agent's
//! `usage` declaration leaves out is refused with `agentUsage.notDeclared`,
//! which the host shows as unsupported. Core makes no network request here:
//! how a plugin learns the rate limits or exchange rates is its own business.
//!
//! Costs stay in US dollars in every answer. A currency the user chose is
//! reported with its rate beside them, and the host converts what it shows.
//!
//! The settings are user data: `usage-settings.json` in the directory the
//! host names in the platform's application data, owner-only, never in the
//! application bundle or the Caches directory. A file that cannot be read is
//! set aside as `usage-settings.unreadable.json` rather than overwritten.
//! Prices and alerts stay when an agent's records are forgotten, so they are
//! back when its plugin is installed again.

use super::archive::ArchivedSessions;
use super::history::{Noted, RateHistory};
use super::{log, now_ms, refusal, split_record_key, RateSnapshot, Records};
use crate::catalog::CatalogAgent;
use crate::events::{check_rate_limits, RateLimits, MAX_RATE_WINDOWS};
use crate::files::{read_bounded, replace_file};
use crate::{require_user, Runtime};
use lithe_agent_sessions::pricing::{Price, Rates};
use lithe_agent_sessions::MAX_LABEL_BYTES;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{MutexGuard, PoisonError};
use std::time::Duration;

/// The settings file in the data directory.
pub(crate) const SETTINGS_FILE: &str = "usage-settings.json";
/// Where an unreadable settings file is set aside.
const UNREADABLE_SETTINGS_FILE: &str = "usage-settings.unreadable.json";
/// The rate-limit history file in the data directory.
pub(crate) const HISTORY_FILE: &str = "rate-limit-history.json";

const MAX_SETTINGS_FILE_BYTES: u64 = 1024 * 1024;
const MAX_HISTORY_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// Most models one agent may have a price for.
pub(crate) const MAX_PRICED_MODELS: usize = 256;
/// Highest price accepted, in US dollars per million tokens.
pub(crate) const MAX_PRICE_PER_MILLION: f64 = 100_000.0;
/// Most thresholds one window may have.
pub(crate) const MAX_ALERT_THRESHOLDS: usize = 4;
/// Most currencies one exchange-rate request may name.
pub(crate) const MAX_CURRENCIES: usize = 32;
/// Highest units of a currency per US dollar accepted.
const MAX_UNITS_PER_USD: f64 = 10_000_000.0;
/// Most providers the user may mark as gateways.
pub(crate) const MAX_GATEWAYS: usize = 64;

/// How long a plugin's usage function may take.
const FUNCTION_TIMEOUT: Duration = Duration::from_secs(15);

/// A price the user set for a model, in US dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct UserPrice {
    input: f64,
    output: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache_write: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reasoning: Option<f64>,
}

impl UserPrice {
    fn valid(&self) -> bool {
        let valid =
            |value: f64| value.is_finite() && (0.0..=MAX_PRICE_PER_MILLION).contains(&value);
        valid(self.input)
            && valid(self.output)
            && [self.cache_read, self.cache_write, self.reasoning]
                .into_iter()
                .flatten()
                .all(valid)
    }

    fn price(&self) -> Price {
        Price {
            base: Rates {
                input: self.input,
                output: self.output,
                reasoning: self.reasoning,
                cache_read: self.cache_read,
                cache_write: self.cache_write,
            },
            tiers: Vec::new(),
        }
    }
}

/// An exchange rate a plugin reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExchangeRate {
    /// Units of the currency per US dollar.
    #[serde(rename = "perUSD")]
    per_usd: f64,
    /// When Core received it, in Unix milliseconds.
    at_ms: i64,
    #[serde(rename = "pluginID")]
    plugin_id: String,
    #[serde(rename = "agentID")]
    agent_id: String,
}

/// What the user set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    /// Prices by agent record key, then model name as calls are counted
    /// under it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    prices: BTreeMap<String, BTreeMap<String, UserPrice>>,
    /// The currency costs are shown in; US dollars when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    currency: Option<String>,
    /// The last rate of each currency, by ISO 4217 code.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    exchange_rates: BTreeMap<String, ExchangeRate>,
    /// Alert thresholds in percent, ascending, by agent record key, then
    /// window ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    alerts: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// Providers, as calls record them, that the user marked as gateways:
    /// their calls count under the provider the model ID names before its
    /// first `/`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    gateways: BTreeSet<String>,
}

impl Settings {
    /// Drops what a valid request could not have set, for a file read from
    /// disk.
    fn retain_valid(&mut self) {
        let key_valid = |key: &String| split_record_key(key).is_some();
        self.prices.retain(|key, models| {
            models.retain(|model, price| model_valid(model) && price.valid());
            key_valid(key) && !models.is_empty() && models.len() <= MAX_PRICED_MODELS
        });
        self.exchange_rates
            .retain(|code, rate| currency_valid(code) && rate_valid(rate.per_usd));
        if self
            .currency
            .as_ref()
            .is_some_and(|code| !self.exchange_rates.contains_key(code))
        {
            self.currency = None;
        }
        self.alerts.retain(|key, windows| {
            windows
                .retain(|window, thresholds| window_valid(window) && thresholds_valid(thresholds));
            key_valid(key) && !windows.is_empty() && windows.len() <= MAX_RATE_WINDOWS
        });
        self.gateways.retain(|provider| gateway_valid(provider));
        while self.gateways.len() > MAX_GATEWAYS {
            self.gateways.pop_last();
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    version: u32,
    settings: Settings,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryFile {
    version: u32,
    history: RateHistory,
}

/// The settings and history in memory, with the data directory they were
/// read from. Without a directory nothing is kept.
#[derive(Default)]
pub(super) struct UsageState {
    directory: Option<PathBuf>,
    settings: Settings,
    history: RateHistory,
    /// The sessions the user archived, kept in the same directory.
    pub(super) archived: ArchivedSessions,
}

fn model_valid(model: &str) -> bool {
    !model.is_empty() && model.len() <= MAX_LABEL_BYTES
}

/// A provider name as calls record it, which has no `/`: a gateway's own
/// name never carries an upstream prefix.
fn gateway_valid(provider: &str) -> bool {
    !provider.is_empty() && provider.len() <= MAX_LABEL_BYTES && !provider.contains('/')
}

fn window_valid(window: &str) -> bool {
    !window.is_empty() && window.len() <= MAX_LABEL_BYTES
}

/// An ISO 4217 code: three uppercase ASCII letters.
fn currency_valid(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_uppercase())
}

fn rate_valid(per_usd: f64) -> bool {
    per_usd.is_finite() && per_usd > 0.0 && per_usd <= MAX_UNITS_PER_USD
}

/// One to [`MAX_ALERT_THRESHOLDS`] percentages from 1 to 100, ascending.
fn thresholds_valid(thresholds: &[u8]) -> bool {
    !thresholds.is_empty()
        && thresholds.len() <= MAX_ALERT_THRESHOLDS
        && thresholds.iter().all(|value| (1..=100).contains(value))
        && thresholds.windows(2).all(|pair| pair[0] < pair[1])
}

fn not_configured() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentUsage.notConfigured",
        "No data directory is configured for usage settings.",
    )
}

fn unknown_agent() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentUsage.unknownAgent",
        "No installed plugin declares this agent.",
    )
}

fn not_declared() -> CoreError {
    refusal(
        ErrorCode::NotSupported,
        "agentUsage.notDeclared",
        "The agent plugin does not implement this usage feature.",
    )
}

fn save_failed() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agentUsage.saveFailed",
        "The usage settings could not be saved.",
    )
}

/// The refusal of a usage change or plugin read the user did not ask for,
/// for [`require_user`].
fn user_action_required() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agentUsage.userActionRequired",
        "Only the user can change usage settings or ask a plugin for usage data.",
    )
}

/// The agent, when the user enabled it to run or to read its sessions.
fn usage_agent(
    runtime: &Runtime,
    plugin_id: &str,
    agent_id: &str,
) -> Result<CatalogAgent, CoreError> {
    let agent = runtime
        .catalog
        .find(plugin_id, agent_id)
        .ok_or_else(unknown_agent)?;
    if !agent.may_run && !agent.may_read_sessions {
        return Err(refusal(
            ErrorCode::PermissionDenied,
            "agentUsage.notGranted",
            "The user has not enabled this agent.",
        ));
    }
    Ok(agent)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentTarget {
    #[serde(rename = "pluginID")]
    plugin_id: String,
    #[serde(rename = "agentID")]
    agent_id: String,
}

/// Logs a failed read or write of the `settings` or `history` file.
fn log_io_failure(file: &str, stage: &str, kind: io::ErrorKind) {
    log(
        "agent.usage.file_failed",
        [
            ("file", json!(file)),
            ("stage", json!(stage)),
            ("error", json!("A usage file could not be read or written")),
            ("error_code", json!(format!("{kind:?}"))),
            ("error_domain", json!("io")),
        ],
    );
}

impl UsageState {
    /// The data directory the state was read from.
    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    /// The state kept in `directory`, created owner-only when missing. An
    /// unreadable settings file is set aside; an unreadable history starts
    /// over.
    pub fn open(directory: &Path) -> Result<Self, CoreError> {
        if !directory.is_dir() {
            fs::create_dir_all(directory).map_err(|_| save_failed())?;
            lithe_platform::fs::restrict_directory_to_owner(directory)
                .map_err(|_| save_failed())?;
        }
        let settings_path = directory.join(SETTINGS_FILE);
        let settings = match read_bounded(&settings_path, MAX_SETTINGS_FILE_BYTES) {
            Ok(None) => Settings::default(),
            Ok(Some(bytes)) => match serde_json::from_slice::<SettingsFile>(&bytes) {
                Ok(file) if file.version == 1 => {
                    let mut settings = file.settings;
                    settings.retain_valid();
                    settings
                }
                _ => {
                    set_aside(directory, &settings_path);
                    Settings::default()
                }
            },
            Err(failure) => {
                log_io_failure("settings", "read", failure.kind());
                set_aside(directory, &settings_path);
                Settings::default()
            }
        };
        let history = read_bounded(&directory.join(HISTORY_FILE), MAX_HISTORY_FILE_BYTES)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<HistoryFile>(&bytes).ok())
            .filter(|file| file.version == 1)
            .map(|file| {
                let mut history = file.history;
                history.retain_valid(|key| split_record_key(key).is_some());
                history.prune(now_ms());
                history
            })
            .unwrap_or_default();
        Ok(Self {
            directory: Some(directory.to_path_buf()),
            settings,
            history,
            archived: ArchivedSessions::load(directory),
        })
    }

    fn save_settings(&self) -> Result<(), CoreError> {
        let directory = self.directory.as_ref().ok_or_else(not_configured)?;
        let bytes = serde_json::to_vec_pretty(&SettingsFile {
            version: 1,
            settings: self.settings.clone(),
        })
        .map_err(|_| save_failed())?;
        replace_file(&directory.join(SETTINGS_FILE), &bytes, |error| {
            log_io_failure("settings", "cleanup", error.kind());
        })
        .map_err(|error| {
            log_io_failure("settings", "write", error.kind());
            save_failed()
        })
    }

    /// Saves the history; a failure is logged, and the next point tries
    /// again.
    fn save_history(&self) {
        let Some(directory) = &self.directory else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec(&HistoryFile {
            version: 1,
            history: self.history.clone(),
        }) else {
            return;
        };
        let written = replace_file(&directory.join(HISTORY_FILE), &bytes, |error| {
            log_io_failure("history", "cleanup", error.kind());
        });
        if let Err(error) = written {
            log_io_failure("history", "write", error.kind());
        }
    }

    /// The providers the user marked as gateways.
    pub fn gateways(&self) -> BTreeSet<String> {
        self.settings.gateways.clone()
    }

    /// The prices the user set, as the price table takes them.
    pub fn overrides(&self) -> HashMap<String, HashMap<String, Price>> {
        self.settings
            .prices
            .iter()
            .map(|(key, models)| {
                let models = models
                    .iter()
                    .map(|(model, price)| (model.clone(), price.price()))
                    .collect();
                (key.clone(), models)
            })
            .collect()
    }
}

/// Moves an unreadable settings file aside so a later save does not lose it.
fn set_aside(directory: &Path, path: &Path) {
    if let Err(error) = fs::rename(path, directory.join(UNREADABLE_SETTINGS_FILE)) {
        log_io_failure("settings", "setAside", error.kind());
    }
}

impl Records {
    pub(super) fn lock_usage(&self) -> MutexGuard<'_, UsageState> {
        self.usage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a kept snapshot to the history and logs each alert threshold its
    /// windows reach that `previous` had not reached.
    pub(super) fn note_history(
        &self,
        key: &str,
        previous: Option<&RateSnapshot>,
        snapshot: &RateSnapshot,
    ) {
        let mut usage = self.lock_usage();
        if usage.directory.is_none() {
            return;
        }
        if usage.history.note(key, snapshot) == Noted::Added {
            usage.save_history();
        }
        let Some(alerts) = usage.settings.alerts.get(key) else {
            return;
        };
        for window in &snapshot.windows {
            let Some(thresholds) = alerts.get(&window.id) else {
                continue;
            };
            let before = previous
                .and_then(|previous| previous.windows.iter().find(|w| w.id == window.id))
                .and_then(|previous| reached(thresholds, previous.used_percent));
            let now = reached(thresholds, window.used_percent);
            if now.is_some() && now > before {
                let (plugin_id, agent_id) = split_record_key(key).unwrap_or((key, ""));
                log(
                    "agent.usage.alert_hit",
                    [
                        ("plugin", json!(plugin_id)),
                        ("agent", json!(agent_id)),
                        ("threshold", json!(now)),
                    ],
                );
            }
        }
    }

    /// Forgets the agent's history.
    pub(super) fn forget_history(&self, key: &str) {
        let mut usage = self.lock_usage();
        if usage.history.forget(key) {
            usage.save_history();
        }
    }

    /// The alert thresholds of the agent `key`, by window ID.
    pub(super) fn alerts_of(&self, key: &str) -> BTreeMap<String, Vec<u8>> {
        self.lock_usage()
            .settings
            .alerts
            .get(key)
            .cloned()
            .unwrap_or_default()
    }

    /// The currency the user chose and its rate, when it is not US dollars.
    pub(super) fn currency_entry(&self) -> Option<Value> {
        let usage = self.lock_usage();
        let code = usage.settings.currency.as_ref()?;
        let rate = usage.settings.exchange_rates.get(code)?;
        Some(json!({ "code": code, "perUSD": rate.per_usd, "atMs": rate.at_ms }))
    }

    /// `agentUsage.read`: what the user set, for the agents installed now.
    pub fn usage_read(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ReadRequest {}
        let _: ReadRequest = crate::decode(payload)?;
        let usage = self.lock_usage();
        if usage.directory.is_none() {
            return Err(not_configured());
        }
        let settings = &usage.settings;
        let keys: std::collections::BTreeSet<&String> = settings
            .prices
            .keys()
            .chain(settings.alerts.keys())
            .collect();
        let mut agents = Vec::new();
        for key in keys {
            let Some(agent) = runtime.catalog.find_key(key) else {
                continue;
            };
            let prices: Vec<Value> = settings
                .prices
                .get(key)
                .into_iter()
                .flatten()
                .map(|(model, price)| {
                    let mut value = json!(price);
                    value["model"] = json!(model);
                    value
                })
                .collect();
            let alerts: Vec<Value> = settings
                .alerts
                .get(key)
                .into_iter()
                .flatten()
                .map(|(window, thresholds)| json!({ "window": window, "thresholds": thresholds }))
                .collect();
            agents.push(json!({
                "pluginID": agent.plugin_id,
                "agentID": agent.agent.id,
                "prices": prices,
                "alerts": alerts,
            }));
        }
        let mut answer = json!({
            "exchangeRates": exchange_rate_entries(settings),
            "agents": agents,
            "gateways": settings.gateways,
        });
        if let Some(currency) = &settings.currency {
            answer["currency"] = json!(currency);
        }
        Ok(answer)
    }

    /// `agentUsage.setPrice`: sets or, with `price` null, removes the price
    /// of one model for the agent's calls.
    pub fn usage_set_price(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct PriceRequest {
            #[serde(rename = "pluginID")]
            plugin_id: String,
            #[serde(rename = "agentID")]
            agent_id: String,
            model: String,
            price: Option<UserPrice>,
        }
        require_user(user_action_required)?;
        let request: PriceRequest = crate::decode(payload)?;
        let agent = usage_agent(runtime, &request.plugin_id, &request.agent_id)?;
        if !agent
            .agent
            .usage
            .as_ref()
            .is_some_and(|usage| usage.custom_prices)
        {
            return Err(not_declared());
        }
        let invalid = || {
            refusal(
                ErrorCode::InvalidRequest,
                "agentUsage.invalidPrice",
                "Name a model and give prices from 0 to 100000 US dollars per million tokens, for at most 256 models per agent.",
            )
        };
        if !model_valid(&request.model) || request.price.is_some_and(|price| !price.valid()) {
            return Err(invalid());
        }
        let key = agent.record_key();
        let overrides = {
            let mut usage = self.lock_usage();
            if usage.directory.is_none() {
                return Err(not_configured());
            }
            let before = usage.settings.clone();
            let models = usage.settings.prices.entry(key.clone()).or_default();
            match request.price {
                Some(price) => {
                    models.insert(request.model.clone(), price);
                }
                None => {
                    models.remove(&request.model);
                }
            }
            if models.len() > MAX_PRICED_MODELS {
                usage.settings = before;
                return Err(invalid());
            }
            if models.is_empty() {
                usage.settings.prices.remove(&key);
            }
            if let Err(error) = usage.save_settings() {
                usage.settings = before;
                return Err(error);
            }
            usage.overrides()
        };
        self.apply_overrides(overrides);
        log(
            "agent.usage.price_changed",
            [
                ("plugin", json!(agent.plugin_id)),
                ("agent", json!(agent.agent.id)),
                ("removed", json!(request.price.is_none())),
            ],
        );
        Ok(json!({}))
    }

    /// `agentUsage.setAlert`: sets the thresholds of one rate-limit window of
    /// the agent, or with none removes them.
    pub fn usage_set_alert(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct AlertRequest {
            #[serde(rename = "pluginID")]
            plugin_id: String,
            #[serde(rename = "agentID")]
            agent_id: String,
            window: String,
            thresholds: Vec<u8>,
        }
        require_user(user_action_required)?;
        let mut request: AlertRequest = crate::decode(payload)?;
        let agent = usage_agent(runtime, &request.plugin_id, &request.agent_id)?;
        if !agent
            .agent
            .usage
            .as_ref()
            .is_some_and(|usage| usage.rate_limit_alerts)
        {
            return Err(not_declared());
        }
        request.thresholds.sort_unstable();
        request.thresholds.dedup();
        let invalid = || {
            refusal(
                ErrorCode::InvalidRequest,
                "agentUsage.invalidAlert",
                "Name a window and give at most four thresholds from 1 to 100 percent, for at most eight windows per agent.",
            )
        };
        if !window_valid(&request.window)
            || (!request.thresholds.is_empty() && !thresholds_valid(&request.thresholds))
        {
            return Err(invalid());
        }
        let key = agent.record_key();
        let mut usage = self.lock_usage();
        if usage.directory.is_none() {
            return Err(not_configured());
        }
        let before = usage.settings.clone();
        let windows = usage.settings.alerts.entry(key.clone()).or_default();
        if request.thresholds.is_empty() {
            windows.remove(&request.window);
        } else {
            windows.insert(request.window.clone(), request.thresholds);
        }
        if windows.len() > MAX_RATE_WINDOWS {
            usage.settings = before;
            return Err(invalid());
        }
        if windows.is_empty() {
            usage.settings.alerts.remove(&key);
        }
        if let Err(error) = usage.save_settings() {
            usage.settings = before;
            return Err(error);
        }
        Ok(json!({}))
    }

    /// `agentUsage.setCurrency`: the currency costs are shown in, which needs
    /// a rate a plugin reported; null or `USD` shows US dollars.
    pub fn usage_set_currency(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CurrencyRequest {
            currency: Option<String>,
        }
        require_user(user_action_required)?;
        let request: CurrencyRequest = crate::decode(payload)?;
        let currency = request.currency.filter(|code| code != "USD");
        if currency
            .as_deref()
            .is_some_and(|code| !currency_valid(code))
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentUsage.invalidCurrency",
                "A currency is an ISO 4217 code of three uppercase letters.",
            ));
        }
        let mut usage = self.lock_usage();
        if usage.directory.is_none() {
            return Err(not_configured());
        }
        if currency
            .as_ref()
            .is_some_and(|code| !usage.settings.exchange_rates.contains_key(code))
        {
            return Err(refusal(
                ErrorCode::EntryNotFound,
                "agentUsage.noExchangeRate",
                "No agent plugin has reported an exchange rate for this currency.",
            ));
        }
        let before = usage.settings.currency.clone();
        usage.settings.currency = currency;
        if let Err(error) = usage.save_settings() {
            usage.settings.currency = before;
            return Err(error);
        }
        Ok(json!({}))
    }

    /// `agentUsage.setGateway`: marks a provider as a gateway, or unmarks it.
    /// Calls through a gateway count under the provider the model ID names
    /// before its first `/`, with the rest as the model.
    pub fn usage_set_gateway(&self, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct GatewayRequest {
            provider: String,
            gateway: bool,
        }
        require_user(user_action_required)?;
        let request: GatewayRequest = crate::decode(payload)?;
        let invalid = || {
            refusal(
                ErrorCode::InvalidRequest,
                "agentUsage.invalidGateway",
                "Name a provider without a slash, for at most 64 gateways.",
            )
        };
        if !gateway_valid(&request.provider) {
            return Err(invalid());
        }
        {
            let mut usage = self.lock_usage();
            if usage.directory.is_none() {
                return Err(not_configured());
            }
            let before = usage.settings.gateways.clone();
            let changed = if request.gateway {
                usage.settings.gateways.insert(request.provider.clone())
            } else {
                usage.settings.gateways.remove(&request.provider)
            };
            if !changed {
                return Ok(json!({}));
            }
            if usage.settings.gateways.len() > MAX_GATEWAYS {
                usage.settings.gateways = before;
                return Err(invalid());
            }
            if let Err(error) = usage.save_settings() {
                usage.settings.gateways = before;
                return Err(error);
            }
        }
        self.apply_gateways();
        log(
            "agent.usage.gateway_changed",
            [("gateway", json!(request.gateway))],
        );
        Ok(json!({}))
    }

    /// `agentUsage.refreshRateLimits`: asks the agent's plugin for its
    /// current rate limits and keeps them as the agent's latest snapshot.
    pub fn usage_refresh_rate_limits(
        &self,
        runtime: &Runtime,
        payload: Value,
    ) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        let target: AgentTarget = crate::decode(payload)?;
        let agent = usage_agent(runtime, &target.plugin_id, &target.agent_id)?;
        let function = agent
            .agent
            .usage
            .as_ref()
            .and_then(|usage| usage.rate_limits.clone())
            .ok_or_else(not_declared)?;
        let answer = call_usage_function(
            runtime,
            &agent,
            "rateLimits",
            &function,
            json!({ "agentID": agent.agent.id }),
        )?;
        let limits: RateLimits = serde_json::from_value(answer)
            .ok()
            .filter(|limits| check_rate_limits(limits).is_ok())
            .ok_or_else(invalid_answer)?;
        let key = agent.record_key();
        self.keep_rate_snapshot(&key, RateSnapshot::new(limits, now_ms()));
        log(
            "agent.usage.rate_limits_updated",
            [
                ("plugin", json!(agent.plugin_id)),
                ("agent", json!(agent.agent.id)),
            ],
        );
        let entry = self.rate_limit_entries(runtime).into_iter().find(|entry| {
            entry["pluginID"] == agent.plugin_id && entry["agentID"] == agent.agent.id
        });
        Ok(json!({ "rateLimits": entry }))
    }

    /// `agentUsage.refreshExchangeRates`: asks the agent's plugin for the
    /// rates of `currencies` per US dollar and keeps them.
    pub fn usage_refresh_exchange_rates(
        &self,
        runtime: &Runtime,
        payload: Value,
    ) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RatesRequest {
            #[serde(rename = "pluginID")]
            plugin_id: String,
            #[serde(rename = "agentID")]
            agent_id: String,
            currencies: Vec<String>,
        }
        require_user(user_action_required)?;
        let mut request: RatesRequest = crate::decode(payload)?;
        request.currencies.sort();
        request.currencies.dedup();
        if request.currencies.is_empty()
            || request.currencies.len() > MAX_CURRENCIES
            || request
                .currencies
                .iter()
                .any(|code| !currency_valid(code) || code == "USD")
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentUsage.invalidCurrency",
                "Name one to 32 ISO 4217 currencies other than USD.",
            ));
        }
        let agent = usage_agent(runtime, &request.plugin_id, &request.agent_id)?;
        let function = agent
            .agent
            .usage
            .as_ref()
            .and_then(|usage| usage.exchange_rates.clone())
            .ok_or_else(not_declared)?;
        if self.lock_usage().directory.is_none() {
            return Err(not_configured());
        }
        let answer = call_usage_function(
            runtime,
            &agent,
            "exchangeRates",
            &function,
            json!({
                "agentID": agent.agent.id,
                "base": "USD",
                "currencies": request.currencies,
            }),
        )?;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RatesAnswer {
            rates: BTreeMap<String, f64>,
        }
        let rates = serde_json::from_value::<RatesAnswer>(answer)
            .ok()
            .filter(|answer| {
                answer.rates.iter().all(|(code, per_usd)| {
                    request.currencies.contains(code) && rate_valid(*per_usd)
                })
            })
            .ok_or_else(invalid_answer)?
            .rates;
        let at_ms = now_ms();
        let mut usage = self.lock_usage();
        if usage.directory.is_none() {
            return Err(not_configured());
        }
        let before = usage.settings.clone();
        for (code, per_usd) in &rates {
            usage.settings.exchange_rates.insert(
                code.clone(),
                ExchangeRate {
                    per_usd: *per_usd,
                    at_ms,
                    plugin_id: agent.plugin_id.clone(),
                    agent_id: agent.agent.id.clone(),
                },
            );
        }
        if let Err(error) = usage.save_settings() {
            usage.settings = before;
            return Err(error);
        }
        log(
            "agent.usage.exchange_rates_updated",
            [
                ("plugin", json!(agent.plugin_id)),
                ("agent", json!(agent.agent.id)),
                ("asked", json!(request.currencies.len())),
                ("answered", json!(rates.len())),
            ],
        );
        Ok(json!({ "exchangeRates": exchange_rate_entries(&usage.settings) }))
    }

    /// `agentUsage.rateLimitHistory`: the agent's kept readings of each
    /// rate-limit window, or of one, in a range.
    pub fn usage_rate_limit_history(
        &self,
        runtime: &Runtime,
        payload: Value,
    ) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct HistoryRequest {
            #[serde(rename = "pluginID")]
            plugin_id: String,
            #[serde(rename = "agentID")]
            agent_id: String,
            #[serde(default)]
            window: Option<String>,
            #[serde(default)]
            since_ms: Option<i64>,
            #[serde(default)]
            until_ms: Option<i64>,
        }
        let request: HistoryRequest = crate::decode(payload)?;
        if matches!((request.since_ms, request.until_ms), (Some(since), Some(until)) if since >= until)
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentUsage.invalidRange",
                "The range ends before it starts.",
            ));
        }
        let agent = usage_agent(runtime, &request.plugin_id, &request.agent_id)?;
        let usage = self.lock_usage();
        if usage.directory.is_none() {
            return Err(not_configured());
        }
        Ok(json!({
            "windows": usage.history.query(
                &agent.record_key(),
                request.window.as_deref(),
                request.since_ms,
                request.until_ms,
            ),
        }))
    }
}

/// The highest of `thresholds` that `used_percent` reaches.
pub(super) fn reached(thresholds: &[u8], used_percent: f64) -> Option<u8> {
    thresholds
        .iter()
        .rev()
        .copied()
        .find(|threshold| used_percent >= f64::from(*threshold))
}

fn exchange_rate_entries(settings: &Settings) -> Vec<Value> {
    settings
        .exchange_rates
        .iter()
        .map(|(code, rate)| {
            let mut value = json!(rate);
            value["currency"] = json!(code);
            value
        })
        .collect()
}

fn invalid_answer() -> CoreError {
    refusal(
        ErrorCode::ParseFailed,
        "agentUsage.invalidAnswer",
        "The agent plugin returned an invalid usage answer.",
    )
}

/// Calls the function the agent's plugin declares for `feature`
/// (`rateLimits` or `exchangeRates`). No runtime lock is held.
fn call_usage_function(
    runtime: &Runtime,
    agent: &CatalogAgent,
    feature: &str,
    function: &str,
    params: Value,
) -> Result<Value, CoreError> {
    let backend = runtime
        .link
        .session_for(&agent.plugin_id, function, None)
        .ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agentUsage.backendUnavailable",
                "The agent plugin's backend is not running.",
            )
        })?;
    runtime
        .link
        .call(
            &backend,
            &agent.plugin_id,
            function,
            params,
            FUNCTION_TIMEOUT,
        )
        .map_err(|_| {
            log(
                "agent.usage.plugin_failed",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    ("feature", json!(feature)),
                ],
            );
            refusal(
                ErrorCode::ProcessFailed,
                "agentUsage.pluginFailed",
                "The agent plugin could not answer the usage request.",
            )
        })
}
