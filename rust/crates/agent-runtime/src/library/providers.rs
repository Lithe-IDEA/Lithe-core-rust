//! An agent's model, model providers and profiles (`agentProviders.*`).
//!
//! A plugin that declares `configuration.providers` reads them from the
//! agent's declared files with its `read` function and changes one thing at
//! a time with its `edit` function, on a staged copy Core checks, exactly as
//! MCP servers and hooks change. Core knows no agent, variable or file
//! layout: every name comes from the plugin's answer.
//!
//! A plugin whose manifest says `listKeptBy: "lithe"` serves a CLI whose
//! configuration holds one active custom endpoint. Core then keeps the list
//! of providers the user saved (`saved` module), without keys; the plugin
//! keeps each key in its own credentials, and `setProvider` hands it the
//! chosen provider's whole definition to write.
//!
//! Privacy rules Core enforces on every answer and change:
//!
//! - Keys are write-only. A change may carry a `key`, which Core checks and
//!   hands only to the plugin's `edit` in memory; no log, error, event or
//!   debug output shows it. Answers say only whether a key is set
//!   (`keySet`); a provider's headers and query parameters are reported by
//!   name only, and the answer has no field that could carry a value: an
//!   unknown field refuses the whole answer.
//! - An endpoint URL with a user, a password, a query or a fragment is
//!   refused, in an answer and in a change.
//! - Names, text and lists have upper limits.
//! - Only a request the user started changes anything, and only operations
//!   the manifest declares.
//!
//! A plugin may also list the models an agent offers, with the reasoning
//! efforts and speeds each takes. Core checks a change of model, effort or
//! speed against that list, and keeps which listed models Lithe's pickers
//! show (`models` module). A model change that keeps an effort or speed the
//! new model does not take carries the new model's default in its place,
//! and the answer says what Core replaced.
//!
//! A plugin may offer presets of providers its CLI can reach (`presets`
//! module), save a provider's request headers, whose values are write-only
//! like keys (`headers` module), and reach a provider over the network when
//! the user asks for its models or a connection test (`probe` module).

mod activate;
mod changes;
mod global;
mod headers;
mod models;
mod presets;
mod probe;
mod settings;

#[cfg(test)]
pub(crate) use global::icon_file_name_for_test;
pub(super) use models::{Catalogs, ModelGroup, MAX_HIDDEN};

use changes::Changes;
use headers::HeaderInput;

use super::backups;
use super::saved::{self, SavedProvider};
use super::{
    agent_paths, backend_unavailable, check_description, check_name, configurable_agent,
    files_param, path_text, refusal, require_user, user_action_required, with_staged, AgentPaths,
    Check, Config, Library, FUNCTION_TIMEOUT,
};
use crate::backend::BackendLink;
use crate::catalog::CatalogAgent;
use crate::{log, log_fields, Runtime};
use lithe_plugin_agents::{
    ConfigurationDeclaration, ListKeptBy, ProvidersDeclaration, PROVIDER_OPERATIONS,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Instant;

const READ_FORMAT: &str = "litheAgentProviders";
const EDIT_FORMAT: &str = "litheAgentProvidersEdit";

const MAX_PROVIDERS: usize = 64;
const MAX_PROFILES: usize = 64;
const MAX_NAMES: usize = 64;
const MAX_ID_BYTES: usize = 128;
const MAX_TOKEN_BYTES: usize = 64;
const MAX_URL_BYTES: usize = 2048;
const MAX_PATH_BYTES: usize = 4096;
/// Most models a plugin lists for one agent.
const MAX_MODELS: usize = 512;
/// Most reasoning efforts or speeds an agent offers.
const MAX_LEVELS: usize = 16;
/// Largest context window a listed model may state, in tokens.
const MAX_CONTEXT_WINDOW: u64 = 1_000_000_000;
/// Longest key a change may carry. Windows Credential Manager holds at most
/// 2560 bytes per item, where a plugin may keep it; this leaves room.
pub(super) const MAX_KEY_BYTES: usize = 1024;

// ---------------------------------------------------------------------------
// Keys.

/// A provider's key as a change carries it to the plugin. Its `Debug` output
/// is redacted, and nothing else in Core formats it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(<redacted>)")
    }
}

impl Secret {
    /// Non-empty, at most [`MAX_KEY_BYTES`], no control character or line
    /// break.
    fn is_valid(&self) -> bool {
        !self.0.is_empty() && self.0.len() <= MAX_KEY_BYTES && !self.0.chars().any(char::is_control)
    }
}

fn invalid_key() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentProviders.invalidKey",
        "A key is 1 to 1024 bytes without control characters or line breaks.",
    )
}

fn is_false(value: &bool) -> bool {
    !*value
}

// ---------------------------------------------------------------------------
// What a plugin reports.

/// The configuration layer a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Layer {
    /// The user's configuration file.
    User,
    /// A profile, named by `profile`.
    Profile,
    /// The CLI's own default.
    Default,
    /// An environment variable, named by `variable`.
    Environment,
}

/// Where a value comes from. `file` is a declared file's ID, to which Core
/// adds the `path` it resolved; `path` is an absolute path the plugin found
/// itself, shown as the plugin wrote it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    layer: Layer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    variable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurrentModel {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurrentProvider {
    id: String,
    /// The provider's display name; Core fills it from `providers` when the
    /// plugin leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurrentProfile {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}

/// One model provider. Whether it has a key is a boolean; its headers and
/// query parameters are names only.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Provider {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    /// The wire protocol, as the CLI names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
    /// The environment variable the key is read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_variable: Option<String>,
    /// Whether the configuration holds a key value for the provider.
    #[serde(default)]
    key_set: bool,
    /// The model the configuration pairs with this provider, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    /// The provider's request headers by name, from a plugin that does not
    /// report `headers`. The read answer has it for every provider with a
    /// header, however the plugin reported it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    header_names: Vec<String>,
    /// The provider's request headers with whether each value is set, from
    /// a plugin that reports them; never with `headerNames`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    headers: Vec<headers::ReportedHeader>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    query_parameter_names: Vec<String>,
    /// Absent when the CLI has no on/off switch for providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    /// The IDs of the models the configuration lists under this provider,
    /// from a plugin that declares `setProviderModels`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    models: Option<Vec<String>>,
    /// Built into the CLI: shown, never changed or removed.
    #[serde(default)]
    built_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}

/// Who is signed in, as one label the plugin chose. Plugins never read
/// credential files or the keychain to find it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Account {
    label: String,
}

/// A level of a setting the CLI offers for its models: a reasoning effort,
/// or a speed such as a fast mode. `id` is the value as the CLI writes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Level {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

/// The effort or speed in use.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CurrentLevel {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}

impl CurrentLevel {
    /// Whether the CLI's own default sets it, so it follows the model.
    fn is_default(&self) -> bool {
        self.layer_is(Layer::Default)
    }

    /// Whether an environment variable sets it, so a value written to a
    /// file would not take effect.
    fn is_environment(&self) -> bool {
        self.layer_is(Layer::Environment)
    }

    fn layer_is(&self, layer: Layer) -> bool {
        self.source
            .as_ref()
            .is_some_and(|source| source.layer == layer)
    }
}

/// One model the agent offers. Its efforts and speeds are IDs of the
/// agent's `efforts` and `speeds`; a model that lists none of a kind takes
/// no setting of that kind.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListedModel {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// The provider that serves it, an ID of the snapshot's `providers`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    efforts: Vec<String>,
    /// The effort the CLI uses with the model when none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    speeds: Vec<String>,
    /// The speed the CLI uses with the model when none is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_speed: Option<String>,
    /// How many tokens a prompt may hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_window: Option<u64>,
    /// A line about the model, as the plugin words it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

/// The declared file a plugin changes for each kind of change. Changes of
/// the model, effort and speed all go to `model`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderTargets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    providers: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    /// The file that holds the CLI's own model menu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_menu: Option<String>,
    /// The file that holds plugin-declared agent-specific settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings: Option<String>,
    /// The file that lists the models of providers the CLI keeps, where the
    /// CLI reads a separate model catalog (Codex's `model_catalog_json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_catalog: Option<String>,
}

/// The answer of a providers `read` function.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProvidersSnapshot {
    #[serde(skip_serializing)]
    format: String,
    #[serde(skip_serializing)]
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<CurrentModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provider: Option<CurrentProvider>,
    #[serde(default)]
    providers: Vec<Provider>,
    #[serde(default)]
    profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<CurrentProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<Account>,
    /// Other environment variables the CLI reads, by name only.
    #[serde(default)]
    environment_names: Vec<String>,
    /// The models the agent offers; empty when the plugin lists none.
    #[serde(default)]
    models: Vec<ListedModel>,
    /// The reasoning efforts the CLI offers, lowest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    efforts: Vec<Level>,
    /// The speeds the CLI offers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    speeds: Vec<Level>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<CurrentLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    speed: Option<CurrentLevel>,
    /// The listed models the CLI's own model menu shows, from a plugin that
    /// writes that menu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_menu: Option<Vec<String>>,
    /// Providers the plugin offers to add; empty when it offers none.
    #[serde(default)]
    presets: Vec<presets::Preset>,
    /// Agent-specific settings declared by the plugin; empty when none.
    #[serde(default)]
    settings: Vec<settings::AgentSetting>,
    #[serde(default)]
    targets: ProviderTargets,
}

/// The answer of a providers `edit` function.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProvidersEditAnswer {
    format: String,
    version: u32,
    changed: bool,
}

// ---------------------------------------------------------------------------
// Checks.

/// A provider ID: ASCII letters, digits, `-`, `_` and `.`, 1 to 128 bytes.
fn is_provider_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A protocol or CLI version as the CLI names it: ASCII letters, digits,
/// `-`, `_`, `.` and `+`, 1 to 64 bytes.
fn is_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_BYTES
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

/// An environment variable name: an ASCII letter or `_`, then ASCII
/// letters, digits and `_`, at most 128 bytes.
fn is_environment_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.len() <= MAX_ID_BYTES
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A header or query parameter name: ASCII letters, digits, `-`, `_` and
/// `.`, 1 to 128 bytes.
fn is_parameter_name(name: &str) -> bool {
    is_provider_id(name)
}

/// An endpoint URL: `http` or `https`, a host, no user or password, no query
/// and no fragment, no space or control character, at most 2048 bytes.
fn is_endpoint(url: &str) -> bool {
    if url.len() > MAX_URL_BYTES
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '?' || c == '#')
    {
        return false;
    }
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let host = authority.strip_prefix('[').map_or_else(
        || authority.split(':').next().unwrap_or_default(),
        |v6| v6.split(']').next().unwrap_or_default(),
    );
    !authority.contains('@') && !host.is_empty()
}

/// An endpoint of Lithe's global provider list: every rule of [`is_endpoint`],
/// which the stored addresses of agent plugins also follow, and the URL syntax
/// `ai.providerProbe.plan` parses. A port or host the probe cannot parse is
/// refused here, so a saved provider is never one its own probe calls invalid.
/// Whether plain HTTP may carry a request stays the probe request's decision.
fn is_probe_endpoint(url: &str) -> bool {
    is_endpoint(url) && url::Url::parse(url).is_ok_and(|parsed| parsed.host_str().is_some())
}

fn check_names(names: &[String], field: &str, valid: fn(&str) -> bool) -> Check {
    if names.len() > MAX_NAMES {
        return Err(field.to_string());
    }
    let mut seen = BTreeSet::new();
    for (index, name) in names.iter().enumerate() {
        if !valid(name) || !seen.insert(name.as_str()) {
            return Err(format!("{field}[{index}]"));
        }
    }
    Ok(())
}

/// The efforts or speeds an agent offers: at most [`MAX_LEVELS`], IDs
/// unique. Answers the IDs.
fn check_levels<'a>(levels: &'a [Level], field: &str) -> Result<BTreeSet<&'a str>, String> {
    if levels.len() > MAX_LEVELS {
        return Err(field.to_string());
    }
    let mut ids = BTreeSet::new();
    for (index, level) in levels.iter().enumerate() {
        if !is_token(&level.id) || !ids.insert(level.id.as_str()) {
            return Err(format!("{field}[{index}].id"));
        }
        if let Some(name) = &level.name {
            check_name(name, &format!("{field}[{index}].name"))?;
        }
    }
    Ok(ids)
}

/// The efforts or speeds one model takes: offered ones, each once, and a
/// default among them.
fn check_takes(
    takes: &[String],
    default: Option<&str>,
    offered: &BTreeSet<&str>,
    field: &str,
    default_field: &str,
) -> Check {
    let mut seen = BTreeSet::new();
    for (index, id) in takes.iter().enumerate() {
        if !offered.contains(id.as_str()) || !seen.insert(id.as_str()) {
            return Err(format!("{field}[{index}]"));
        }
    }
    if default.is_some_and(|id| !seen.contains(id)) {
        return Err(default_field.to_string());
    }
    Ok(())
}

impl Source {
    fn check(&self, field: &str, file_ids: &BTreeSet<&str>) -> Check {
        let invalid = |name: &str| Err(format!("{field}.{name}"));
        if self.file.is_some() && self.path.is_some() {
            return invalid("path");
        }
        if self
            .file
            .as_deref()
            .is_some_and(|id| !file_ids.contains(id))
        {
            return invalid("file");
        }
        if self.path.as_deref().is_some_and(|path| {
            path.len() > MAX_PATH_BYTES
                || path.chars().any(char::is_control)
                || !Path::new(path).is_absolute()
        }) {
            return invalid("path");
        }
        match (&self.layer, &self.variable) {
            (Layer::Environment, Some(name)) if is_environment_name(name) => {}
            (Layer::Environment, _) => return invalid("variable"),
            (_, Some(_)) => return invalid("variable"),
            (_, None) => {}
        }
        match (&self.layer, &self.profile) {
            (Layer::Profile, Some(name)) => check_name(name, &format!("{field}.profile")),
            (Layer::Profile, None) | (_, Some(_)) => invalid("profile"),
            (_, None) => Ok(()),
        }
    }
}

fn check_source(source: Option<&Source>, field: &str, file_ids: &BTreeSet<&str>) -> Check {
    source.map_or(Ok(()), |source| source.check(field, file_ids))
}

/// The fields a provider and a change's provider share.
fn check_provider_fields(
    field: &str,
    id: &str,
    name: &str,
    base_url: Option<&str>,
    protocol: Option<&str>,
    key_variable: Option<&str>,
) -> Check {
    if !is_provider_id(id) {
        return Err(format!("{field}.id"));
    }
    check_name(name, &format!("{field}.name"))?;
    if base_url.is_some_and(|url| !is_endpoint(url)) {
        return Err(format!("{field}.baseUrl"));
    }
    if protocol.is_some_and(|protocol| !is_token(protocol)) {
        return Err(format!("{field}.protocol"));
    }
    if key_variable.is_some_and(|name| !is_environment_name(name)) {
        return Err(format!("{field}.keyVariable"));
    }
    Ok(())
}

impl ProvidersSnapshot {
    fn check(&self, file_ids: &BTreeSet<&str>) -> Check {
        if self.format != READ_FORMAT || self.version != 0 {
            return Err("format".into());
        }
        if self.cli_version.as_deref().is_some_and(|v| !is_token(v)) {
            return Err("cliVersion".into());
        }
        if let Some(model) = &self.model {
            check_name(&model.id, "model.id")?;
            check_source(model.source.as_ref(), "model.source", file_ids)?;
        }
        if let Some(provider) = &self.provider {
            if !is_provider_id(&provider.id) {
                return Err("provider.id".into());
            }
            if let Some(name) = &provider.name {
                check_name(name, "provider.name")?;
            }
            check_source(provider.source.as_ref(), "provider.source", file_ids)?;
        }
        if self.providers.len() > MAX_PROVIDERS {
            return Err("providers".into());
        }
        let mut ids = BTreeSet::new();
        for (index, provider) in self.providers.iter().enumerate() {
            let field = format!("providers[{index}]");
            check_provider_fields(
                &field,
                &provider.id,
                &provider.name,
                provider.base_url.as_deref(),
                provider.protocol.as_deref(),
                provider.key_variable.as_deref(),
            )?;
            if !ids.insert(provider.id.as_str()) {
                return Err(format!("{field}.id"));
            }
            if let Some(model) = &provider.model {
                check_name(model, &format!("{field}.model"))?;
            }
            if let Some(models) = &provider.models {
                check_model_ids(models, &format!("{field}.models"), MAX_MODELS)?;
            }
            check_names(
                &provider.header_names,
                &format!("{field}.headerNames"),
                is_parameter_name,
            )?;
            if !provider.headers.is_empty() && !provider.header_names.is_empty() {
                return Err(format!("{field}.headers"));
            }
            headers::check_reported(&provider.headers, &format!("{field}.headers"))?;
            check_names(
                &provider.query_parameter_names,
                &format!("{field}.queryParameterNames"),
                is_parameter_name,
            )?;
            check_source(
                provider.source.as_ref(),
                &format!("{field}.source"),
                file_ids,
            )?;
        }
        if self.profiles.len() > MAX_PROFILES {
            return Err("profiles".into());
        }
        let mut names = BTreeSet::new();
        for (index, profile) in self.profiles.iter().enumerate() {
            let field = format!("profiles[{index}]");
            check_name(&profile.name, &format!("{field}.name"))?;
            if !names.insert(profile.name.as_str()) {
                return Err(format!("{field}.name"));
            }
            if let Some(model) = &profile.model {
                check_name(model, &format!("{field}.model"))?;
            }
            if profile
                .provider
                .as_deref()
                .is_some_and(|id| !is_provider_id(id))
            {
                return Err(format!("{field}.provider"));
            }
            check_source(
                profile.source.as_ref(),
                &format!("{field}.source"),
                file_ids,
            )?;
        }
        if let Some(profile) = &self.profile {
            check_name(&profile.name, "profile.name")?;
            check_source(profile.source.as_ref(), "profile.source", file_ids)?;
        }
        if let Some(account) = &self.account {
            check_name(&account.label, "account.label")?;
        }
        check_names(
            &self.environment_names,
            "environmentNames",
            is_environment_name,
        )?;
        self.check_models(&ids, file_ids)?;
        settings::check(&self.settings, file_ids)?;
        for (field, target) in [
            ("targets.providers", &self.targets.providers),
            ("targets.model", &self.targets.model),
            ("targets.provider", &self.targets.provider),
            ("targets.profile", &self.targets.profile),
            ("targets.modelMenu", &self.targets.model_menu),
            ("targets.settings", &self.targets.settings),
            ("targets.modelCatalog", &self.targets.model_catalog),
        ] {
            if target.as_deref().is_some_and(|id| !file_ids.contains(id)) {
                return Err(field.into());
            }
        }
        Ok(())
    }

    /// The listed models, the efforts and speeds the agent offers and the
    /// ones in use, and the models the CLI's menu shows. `provider_ids` are
    /// the providers the snapshot lists.
    fn check_models(&self, provider_ids: &BTreeSet<&str>, file_ids: &BTreeSet<&str>) -> Check {
        let efforts = check_levels(&self.efforts, "efforts")?;
        let speeds = check_levels(&self.speeds, "speeds")?;
        for (field, current) in [("effort", &self.effort), ("speed", &self.speed)] {
            if let Some(current) = current {
                if !is_token(&current.id) {
                    return Err(format!("{field}.id"));
                }
                check_source(
                    current.source.as_ref(),
                    &format!("{field}.source"),
                    file_ids,
                )?;
            }
        }
        if self.models.len() > MAX_MODELS {
            return Err("models".into());
        }
        let mut ids = BTreeSet::new();
        for (index, model) in self.models.iter().enumerate() {
            let field = format!("models[{index}]");
            check_name(&model.id, &format!("{field}.id"))?;
            if !ids.insert(model.id.as_str()) {
                return Err(format!("{field}.id"));
            }
            if let Some(name) = &model.name {
                check_name(name, &format!("{field}.name"))?;
            }
            if model
                .provider
                .as_deref()
                .is_some_and(|id| !provider_ids.contains(id))
            {
                return Err(format!("{field}.provider"));
            }
            check_takes(
                &model.efforts,
                model.default_effort.as_deref(),
                &efforts,
                &format!("{field}.efforts"),
                &format!("{field}.defaultEffort"),
            )?;
            check_takes(
                &model.speeds,
                model.default_speed.as_deref(),
                &speeds,
                &format!("{field}.speeds"),
                &format!("{field}.defaultSpeed"),
            )?;
            if model
                .context_window
                .is_some_and(|tokens| tokens == 0 || tokens > MAX_CONTEXT_WINDOW)
            {
                return Err(format!("{field}.contextWindow"));
            }
            check_description(
                model.description.as_deref(),
                &format!("{field}.description"),
            )?;
        }
        if let Some(menu) = &self.model_menu {
            if menu.len() > MAX_MODELS {
                return Err("modelMenu".into());
            }
            let mut seen = BTreeSet::new();
            for (index, id) in menu.iter().enumerate() {
                if !ids.contains(id.as_str()) || !seen.insert(id.as_str()) {
                    return Err(format!("modelMenu[{index}]"));
                }
            }
        }
        Ok(())
    }

    fn find(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    fn listed(&self, id: &str) -> Option<&ListedModel> {
        self.models.iter().find(|model| model.id == id)
    }

    /// Refuses a model, effort or speed the listed models rule out. A model
    /// the change sets is one the plugin lists, when it lists any. An effort
    /// or speed the change sets is one the agent offers and, when the plugin
    /// lists the model in use after the change, one that model takes. A new
    /// model also takes the effort and speed the change keeps, unless the
    /// CLI's default sets them or the model lists none of that kind. Runs
    /// after [`ProviderChange::carry_defaults`], so a kept one Core could
    /// replace with the new model's default is no longer kept here.
    fn check_selection(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
        speed: Option<&str>,
        allow_unlisted_model: bool,
    ) -> Result<(), CoreError> {
        if !allow_unlisted_model
            && model.is_some_and(|id| !self.models.is_empty() && self.listed(id).is_none())
        {
            return Err(unknown_model());
        }
        let listed = model
            .or(self.model.as_ref().map(|current| current.id.as_str()))
            .and_then(|id| self.listed(id));
        // One kind of level: the ID the change sets, the levels the agent
        // offers, the level in use, the levels a listed model takes, and the
        // refusal of an ID the agent does not offer.
        struct Kind<'a> {
            set: Option<&'a str>,
            offered: &'a [Level],
            current: Option<&'a CurrentLevel>,
            taken_by: fn(&ListedModel) -> &[String],
            unknown: fn() -> CoreError,
        }
        let kinds = [
            Kind {
                set: effort,
                offered: &self.efforts,
                current: self.effort.as_ref(),
                taken_by: |model| &model.efforts,
                unknown: unknown_effort,
            },
            Kind {
                set: speed,
                offered: &self.speeds,
                current: self.speed.as_ref(),
                taken_by: |model| &model.speeds,
                unknown: unknown_speed,
            },
        ];
        for Kind {
            set,
            offered,
            current,
            taken_by,
            unknown,
        } in kinds
        {
            let takes = listed.map(taken_by);
            let takes_it = |id: &str| takes.is_none_or(|takes| takes.iter().any(|took| took == id));
            match set {
                Some(value) => {
                    if !offered.iter().any(|level| level.id == value) {
                        return Err(unknown());
                    }
                    if !takes_it(value) {
                        return Err(unsupported_combination());
                    }
                }
                None if model.is_some() => {
                    let kept = current.filter(|current| !current.is_default());
                    let some_taken = takes.is_some_and(|takes| !takes.is_empty());
                    if kept.is_some_and(|kept| some_taken && !takes_it(&kept.id)) {
                        return Err(unsupported_combination());
                    }
                }
                None => {}
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Changes.

/// A provider as a change gives it: no query parameters, which the plugin
/// keeps as they are, and no key or headers, which the change carries beside
/// it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderInput {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_variable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    /// The model to use with the provider; only where Lithe keeps the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
}

impl ProviderInput {
    /// Whether `provider` holds what this input asks for.
    fn is_in(&self, provider: &Provider) -> bool {
        provider.id == self.id
            && provider.name == self.name
            && provider.base_url == self.base_url
            && provider.protocol == self.protocol
            && provider.key_variable == self.key_variable
            && self
                .enabled
                .is_none_or(|enabled| provider.enabled == Some(enabled))
    }

    fn saved(&self, key_set: bool) -> SavedProvider {
        SavedProvider {
            id: self.id.clone(),
            name: self.name.clone(),
            base_url: self.base_url.clone().unwrap_or_default(),
            protocol: self.protocol.clone(),
            model: self.model.clone(),
            legacy_models: (),
            key_set,
        }
    }
}

/// One change, by its `op`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum ProviderChange {
    AddProvider {
        provider: ProviderInput,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<Secret>,
        /// The provider's request headers; only for an agent that declares
        /// `editsHeaders`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        headers: Option<Vec<HeaderInput>>,
    },
    UpdateProvider {
        provider: ProviderInput,
        /// A new key; none keeps the current one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<Secret>,
        /// Removes the key.
        #[serde(default, rename = "clearKey", skip_serializing_if = "is_false")]
        clear_key: bool,
        /// The provider's whole list of request headers after the change;
        /// none keeps them all. Only for an agent that declares
        /// `editsHeaders`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        headers: Option<Vec<HeaderInput>>,
    },
    RemoveProvider {
        id: String,
    },
    SetProviderEnabled {
        id: String,
        enabled: bool,
    },
    SetModel {
        model: String,
        /// The effort to use with the model; only for an agent that
        /// declares `setEffort`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        /// The speed to use with the model; only for an agent that declares
        /// `setSpeed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<String>,
    },
    SetEffort {
        effort: String,
    },
    SetSpeed {
        speed: String,
    },
    /// The listed models the CLI's own model menu shows. Core makes this
    /// change when the models Lithe shows change; the host never does.
    SetModelMenu {
        models: Vec<String>,
    },
    /// The whole list of models the configuration lists under a provider
    /// the CLI keeps. Core makes this change when the user activates global
    /// provider models for the agent; the host never does.
    SetProviderModels {
        id: String,
        models: Vec<ProviderModel>,
    },
    SetProvider {
        id: String,
    },
    SetProfile {
        name: String,
    },
    SetSetting {
        id: String,
        value: String,
    },
}

/// One model a `setProviderModels` lists under a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderModel {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_window: Option<u64>,
}

/// The file a change goes to.
#[derive(Debug, Clone, Copy)]
enum Target {
    Providers,
    Model,
    ModelMenu,
    ModelCatalog,
    Provider,
    Profile,
    Settings,
}

/// The kinds of level a request names itself, whatever value it gives:
/// Core never replaces them along with a model. `agentProviders.apply`
/// names a kind by giving it in the change; `applyModelSettings` by giving
/// it in the settings, also when it is the one in use and so is left out
/// of the change.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Named {
    effort: bool,
    speed: bool,
    /// When true, `setModel` is targeting a model from Lithe's global provider
    /// list (`agentProviders.useGlobalModel`), which may not appear in the
    /// plugin's built-in `models` catalog.
    allow_unlisted_model: bool,
    /// When true, Core makes the change itself and it may be a
    /// `setProviderModels`, which the host never makes.
    from_core: bool,
}

/// One effort or speed Core replaced along with a model, by the IDs the
/// CLI writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Replacement {
    /// The one in use, which the new model does not take.
    from: String,
    /// The new model's default, which the change wrote instead.
    to: String,
}

/// The effort and speed Core replaced with the new model's defaults along
/// with a `setModel`, answered as `replaced` so the host can tell the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
struct Replaced {
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<Replacement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<Replacement>,
}

impl Replaced {
    fn is_empty(&self) -> bool {
        self.effort.is_none() && self.speed.is_none()
    }
}

/// What a command that changes an agent's models or providers made.
#[derive(Debug, Default)]
pub(super) struct Applied {
    /// Whether anything changed; false when it already was as asked.
    pub changed: bool,
    /// What Core replaced along with a model; empty for any other change.
    replaced: Replaced,
}

impl Applied {
    /// Adds what a later change of the same command made.
    fn absorb(&mut self, later: Applied) {
        self.changed |= later.changed;
        if later.replaced.effort.is_some() {
            self.replaced.effort = later.replaced.effort;
        }
        if later.replaced.speed.is_some() {
            self.replaced.speed = later.replaced.speed;
        }
    }

    /// `{changed}`, with `replaced` when Core replaced an effort or speed.
    pub(super) fn answer(&self) -> Value {
        let mut answer = json!({ "changed": self.changed });
        if !self.replaced.is_empty() {
            answer["replaced"] = json!(self.replaced);
        }
        answer
    }
}

/// Sets `set` to the new model's `default` in place of the level in use,
/// and answers the replacement, when all of these hold: the change does not
/// give `set` and the kind is Core's to fill (`free`: the request does not
/// name it and the agent declares the change of this kind); a level is in
/// use that neither the CLI's default (which follows the model without a
/// write) nor an environment variable (which would hide the write) sets;
/// and the new model takes levels of this kind (`takes`), not the one in
/// use, with `default` among them.
fn carry_default(
    set: &mut Option<String>,
    free: bool,
    current: Option<&CurrentLevel>,
    takes: &[String],
    default: Option<&str>,
) -> Option<Replacement> {
    if set.is_some() || !free {
        return None;
    }
    let current = current.filter(|current| !current.is_default() && !current.is_environment())?;
    let default = default.filter(|default| takes.iter().any(|took| took == default))?;
    if takes.contains(&current.id) {
        return None;
    }
    *set = Some(default.to_string());
    Some(Replacement {
        from: current.id.clone(),
        to: default.to_string(),
    })
}

impl ProviderChange {
    fn target(&self) -> Target {
        match self {
            Self::AddProvider { .. }
            | Self::UpdateProvider { .. }
            | Self::RemoveProvider { .. }
            | Self::SetProviderEnabled { .. } => Target::Providers,
            Self::SetProviderModels { .. } => Target::ModelCatalog,
            Self::SetModel { .. } | Self::SetEffort { .. } | Self::SetSpeed { .. } => Target::Model,
            Self::SetModelMenu { .. } => Target::ModelMenu,
            Self::SetProvider { .. } => Target::Provider,
            Self::SetProfile { .. } => Target::Profile,
            Self::SetSetting { .. } => Target::Settings,
        }
    }

    /// The request headers an `addProvider` or `updateProvider` carries.
    fn headers(&self) -> Option<&[HeaderInput]> {
        match self {
            Self::AddProvider { headers, .. } | Self::UpdateProvider { headers, .. } => {
                headers.as_deref()
            }
            _ => None,
        }
    }

    /// Checks the change's own fields; a bad endpoint, a bad key and bad
    /// headers have their own codes. Where Lithe keeps the list, a provider
    /// has an endpoint and may name a model; elsewhere it names none.
    fn check(&self, kept_by: ListKeptBy) -> Result<(), CoreError> {
        let (key, clear_key) = match self {
            Self::AddProvider { key, .. } => (key.as_ref(), false),
            Self::UpdateProvider { key, clear_key, .. } => (key.as_ref(), *clear_key),
            _ => (None, false),
        };
        if key.is_some_and(|key| !key.is_valid()) {
            return Err(invalid_key());
        }
        if let Some(headers) = self.headers() {
            headers::check_inputs(headers)?;
        }
        if key.is_some() && clear_key {
            return Err(invalid_change(
                "A change sets a key or clears it, not both.",
            ));
        }
        let fields = match self {
            Self::AddProvider { provider, .. } | Self::UpdateProvider { provider, .. } => {
                match (kept_by, &provider.model, &provider.base_url) {
                    (ListKeptBy::Cli, Some(_), _) => return Err(invalid_change(
                        "A provider names a model only where Lithe keeps the list of providers.",
                    )),
                    (ListKeptBy::Lithe, _, None) => {
                        return Err(invalid_change("A provider Lithe keeps has an endpoint."))
                    }
                    (ListKeptBy::Lithe, _, _)
                        if provider.key_variable.is_some() || provider.enabled.is_some() =>
                    {
                        return Err(invalid_change(
                            "A provider Lithe keeps has no keyVariable or enabled.",
                        ))
                    }
                    (_, Some(model), _) => {
                        check_name(model, "provider.model").map_err(|field| {
                            invalid_change(&format!("The change's {field} is invalid."))
                        })?;
                    }
                    _ => {}
                }
                if provider
                    .base_url
                    .as_deref()
                    .is_some_and(|url| !is_endpoint(url))
                {
                    return Err(refusal(
                        ErrorCode::InvalidRequest,
                        "agentProviders.invalidEndpoint",
                        "An endpoint is an http or https URL without a user, password, query or fragment.",
                    ));
                }
                check_provider_fields(
                    "provider",
                    &provider.id,
                    &provider.name,
                    None,
                    provider.protocol.as_deref(),
                    provider.key_variable.as_deref(),
                )
            }
            Self::RemoveProvider { id }
            | Self::SetProviderEnabled { id, .. }
            | Self::SetProvider { id } => {
                if is_provider_id(id) {
                    Ok(())
                } else {
                    Err("id".into())
                }
            }
            Self::SetModel {
                model,
                effort,
                speed,
            } => check_name(model, "model")
                .and_then(|()| check_level_value(effort.as_deref(), "effort"))
                .and_then(|()| check_level_value(speed.as_deref(), "speed")),
            Self::SetEffort { effort } => check_level_value(Some(effort), "effort"),
            Self::SetSpeed { speed } => check_level_value(Some(speed), "speed"),
            Self::SetModelMenu { models } => check_model_ids(models, "models", MAX_MODELS),
            Self::SetProviderModels { id, models } => {
                if kept_by == ListKeptBy::Lithe {
                    return Err(invalid_change(
                        "A provider lists its models only where the CLI keeps the list of providers.",
                    ));
                }
                check_provider_models(id, models)
            }
            Self::SetProfile { name } => check_name(name, "name"),
            Self::SetSetting { id, value } => settings::check_change_fields(id, value),
        };
        fields.map_err(|field| invalid_change(&format!("The change's {field} is invalid.")))
    }

    /// A saved provider selection carries its definition, not the host's
    /// indication of whether the plugin holds a key.
    fn plugin_params(&self, kept: Option<Kept<'_>>, snapshot: &ProvidersSnapshot) -> Value {
        let mut params = json!(self);
        let Some(kept) = kept else { return params };
        if let Self::UpdateProvider { .. } = self {
            params["active"] = json!(kept.in_use);
        }
        if let Self::SetProvider { id } = self {
            if let Some(chosen) = kept.saved.iter().find(|provider| provider.id == *id) {
                params["provider"] = json!(chosen);
                if let Some(fields) = params["provider"].as_object_mut() {
                    fields.remove("keySet");
                }
            }
        }
        if let Some(ids) = kept.models {
            if let Some(provider) = params.get_mut("provider") {
                provider["models"] = json!(ids);
                // A list-only update must preserve the live model, not replay
                // the model remembered for the last provider switch.
                if kept.in_use && provider.get("model").is_none() {
                    if let Some(current) = &snapshot.model {
                        provider["model"] = json!(current.id);
                    }
                }
            }
        }
        params
    }

    /// Lets a `setModel` that keeps an effort or speed the new model does
    /// not take carry the new model's default in its place, in the same
    /// change, so the plugin writes both at once (see [`carry_default`]).
    /// Only a model the plugin lists has defaults to carry. Answers what it
    /// replaced; any other change is left as it is.
    fn carry_defaults(
        &mut self,
        snapshot: &ProvidersSnapshot,
        declared: &ProvidersDeclaration,
        named: Named,
    ) -> Replaced {
        let Self::SetModel {
            model,
            effort,
            speed,
        } = self
        else {
            return Replaced::default();
        };
        let Some(listed) = snapshot.listed(model) else {
            return Replaced::default();
        };
        let declares = |op: &str| declared.operations.iter().any(|declared| declared == op);
        Replaced {
            effort: carry_default(
                effort,
                !named.effort && declares("setEffort"),
                snapshot.effort.as_ref(),
                &listed.efforts,
                listed.default_effort.as_deref(),
            ),
            speed: carry_default(
                speed,
                !named.speed && declares("setSpeed"),
                snapshot.speed.as_ref(),
                &listed.speeds,
                listed.default_speed.as_deref(),
            ),
        }
    }

    /// Refuses a change the current snapshot rules out, before the plugin
    /// is asked. `saved` is the list Lithe keeps, empty where the CLI keeps
    /// it.
    fn check_against(
        &self,
        snapshot: &ProvidersSnapshot,
        kept_by: ListKeptBy,
        saved: &[SavedProvider],
        allow_unlisted_model: bool,
    ) -> Result<(), CoreError> {
        let changeable = |id: &str| -> Result<&Provider, CoreError> {
            let provider = snapshot.find(id).ok_or_else(unknown_provider)?;
            if provider.built_in {
                return Err(built_in_provider());
            }
            Ok(provider)
        };
        if kept_by == ListKeptBy::Lithe {
            if let Some(checked) = self.check_against_saved(snapshot, saved) {
                return checked;
            }
        }
        match self {
            Self::AddProvider {
                provider, headers, ..
            } => {
                if snapshot.find(&provider.id).is_some() {
                    return Err(provider_exists());
                }
                // A new provider has no value to keep.
                if let Some(headers) = headers {
                    headers::check_kept(headers, std::iter::empty())?;
                }
            }
            Self::UpdateProvider {
                provider, headers, ..
            } => {
                let found = changeable(&provider.id)?;
                if let Some(headers) = headers {
                    headers::check_kept(headers, headers::names(found))?;
                }
            }
            Self::RemoveProvider { id } => {
                changeable(id)?;
            }
            Self::SetProviderEnabled { id, .. } => {
                if changeable(id)?.enabled.is_none() {
                    return Err(refusal(
                        ErrorCode::NotSupported,
                        "agentProviders.noEnabledState",
                        "The CLI has no on/off switch for this provider.",
                    ));
                }
            }
            Self::SetModel {
                model,
                effort,
                speed,
            } => {
                check_not_overridden(snapshot.model.as_ref().and_then(|m| m.source.as_ref()))?;
                if effort.is_some() {
                    check_not_overridden(snapshot.effort.as_ref().and_then(|e| e.source.as_ref()))?;
                }
                if speed.is_some() {
                    check_not_overridden(snapshot.speed.as_ref().and_then(|s| s.source.as_ref()))?;
                }
                snapshot.check_selection(
                    Some(model),
                    effort.as_deref(),
                    speed.as_deref(),
                    allow_unlisted_model,
                )?;
            }
            Self::SetEffort { effort } => {
                check_not_overridden(snapshot.effort.as_ref().and_then(|e| e.source.as_ref()))?;
                snapshot.check_selection(None, Some(effort), None, false)?;
            }
            Self::SetSpeed { speed } => {
                check_not_overridden(snapshot.speed.as_ref().and_then(|s| s.source.as_ref()))?;
                snapshot.check_selection(None, None, Some(speed), false)?;
            }
            // Core builds the menu from the listed models itself.
            Self::SetModelMenu { .. } => {}
            Self::SetProviderModels { id, .. } => {
                changeable(id)?;
            }
            Self::SetProvider { id } => {
                if !saved.iter().any(|provider| provider.id == *id) {
                    snapshot.find(id).ok_or_else(unknown_provider)?;
                }
                check_not_overridden(snapshot.provider.as_ref().and_then(|p| p.source.as_ref()))?;
            }
            Self::SetProfile { name } => {
                if !snapshot
                    .profiles
                    .iter()
                    .any(|profile| profile.name == *name)
                {
                    return Err(refusal(
                        ErrorCode::EntryNotFound,
                        "agentProviders.unknownProfile",
                        "The agent has no profile with this name.",
                    ));
                }
                check_not_overridden(snapshot.profile.as_ref().and_then(|p| p.source.as_ref()))?;
            }
            Self::SetSetting { id, value } => {
                settings::check_against(&snapshot.settings, id, value)?;
            }
        }
        Ok(())
    }

    /// The checks of add, update and remove where Lithe keeps the list:
    /// they go to the saved providers, not the configuration. None for the
    /// other changes, which the snapshot checks as usual.
    fn check_against_saved(
        &self,
        snapshot: &ProvidersSnapshot,
        saved: &[SavedProvider],
    ) -> Option<Result<(), CoreError>> {
        let find = |id: &str| saved.iter().find(|provider| provider.id == id);
        let unknown = |id: &str| {
            if snapshot.find(id).is_some_and(|provider| provider.built_in) {
                built_in_provider()
            } else {
                unknown_provider()
            }
        };
        let endpoint_taken = |provider: &ProviderInput| {
            saved.iter().any(|other| {
                other.id != provider.id && Some(&other.base_url) == provider.base_url.as_ref()
            })
        };
        Some(match self {
            Self::AddProvider { provider, .. } => {
                if find(&provider.id).is_some() || snapshot.find(&provider.id).is_some() {
                    Err(provider_exists())
                } else if endpoint_taken(provider) {
                    Err(endpoint_exists())
                } else {
                    Ok(())
                }
            }
            Self::UpdateProvider { provider, .. } => match find(&provider.id) {
                None => Err(unknown(&provider.id)),
                Some(_) if endpoint_taken(provider) => Err(endpoint_exists()),
                Some(_) => Ok(()),
            },
            Self::RemoveProvider { id } => match find(id) {
                None => Err(unknown(id)),
                Some(_) if active_saved(snapshot, saved).is_some_and(|active| active.id == *id) => {
                    Err(refusal(
                        ErrorCode::InvalidRequest,
                        "agentProviders.activeProvider",
                        "The provider is in use; switch to another before removing it.",
                    ))
                }
                Some(_) => Ok(()),
            },
            _ => return None,
        })
    }

    /// The saved providers after the change, where Lithe keeps the list.
    /// The key itself is never kept; only whether the plugin has one.
    fn saved_after(&self, saved: &[SavedProvider]) -> Vec<SavedProvider> {
        let mut after = saved.to_vec();
        match self {
            Self::AddProvider { provider, key, .. } => after.push(provider.saved(key.is_some())),
            Self::UpdateProvider {
                provider,
                key,
                clear_key,
                ..
            } => {
                if let Some(entry) = after.iter_mut().find(|entry| entry.id == provider.id) {
                    let key_set = key.is_some() || (entry.key_set && !*clear_key);
                    *entry = provider.saved(key_set);
                }
            }
            Self::RemoveProvider { id } => after.retain(|entry| entry.id != *id),
            _ => {}
        }
        after
    }

    /// Whether a re-read staged copy holds the change. `kept` is what Lithe
    /// keeps after the change, none where the CLI keeps the list.
    fn shows_in(&self, snapshot: &ProvidersSnapshot, kept: Option<Kept<'_>>) -> bool {
        let key_shows = |found: &Provider, key: &Option<Secret>, clear_key: bool| {
            (key.is_none() || found.key_set) && (!clear_key || !found.key_set)
        };
        if let Some(Kept {
            saved,
            in_use,
            models,
        }) = kept
        {
            return match self {
                // A saved provider that is not in use has nothing in the
                // configuration to show: the plugin keeps its key in its
                // own credentials.
                Self::AddProvider { .. } | Self::RemoveProvider { .. } => true,
                Self::UpdateProvider { .. } if !in_use => true,
                Self::UpdateProvider {
                    provider,
                    key,
                    clear_key,
                    ..
                } => active_saved(snapshot, saved).is_some_and(|active| {
                    active.id == provider.id
                        && models.is_none_or(|ids| shows_models(snapshot, ids))
                        && current_provider(snapshot)
                            .is_some_and(|found| key_shows(found, key, *clear_key))
                }),
                Self::SetProvider { id } if saved.iter().any(|provider| provider.id == *id) => {
                    active_saved(snapshot, saved).is_some_and(|active| {
                        active.id == *id && models.is_none_or(|ids| shows_models(snapshot, ids))
                    })
                }
                _ => self.shows_in(snapshot, None),
            };
        }
        // Headers a change gives must show by name, each value it set as set.
        let headers_show = |found: &Provider| {
            self.headers()
                .is_none_or(|headers| headers::show_in(headers, found))
        };
        match self {
            Self::AddProvider { provider, key, .. } => {
                snapshot.find(&provider.id).is_some_and(|found| {
                    provider.is_in(found) && key_shows(found, key, false) && headers_show(found)
                })
            }
            Self::UpdateProvider {
                provider,
                key,
                clear_key,
                ..
            } => snapshot.find(&provider.id).is_some_and(|found| {
                provider.is_in(found) && key_shows(found, key, *clear_key) && headers_show(found)
            }),
            Self::RemoveProvider { id } => snapshot.find(id).is_none(),
            Self::SetProviderEnabled { id, enabled } => snapshot
                .find(id)
                .is_some_and(|found| found.enabled == Some(*enabled)),
            Self::SetModel {
                model,
                effort,
                speed,
            } => {
                snapshot.model.as_ref().is_some_and(|m| m.id == *model)
                    && level_shows(snapshot.effort.as_ref(), effort.as_deref())
                    && level_shows(snapshot.speed.as_ref(), speed.as_deref())
            }
            Self::SetEffort { effort } => level_shows(snapshot.effort.as_ref(), Some(effort)),
            Self::SetSpeed { speed } => level_shows(snapshot.speed.as_ref(), Some(speed)),
            Self::SetModelMenu { models } => snapshot.model_menu.as_ref().is_some_and(|menu| {
                menu.iter().collect::<BTreeSet<_>>() == models.iter().collect::<BTreeSet<_>>()
            }),
            Self::SetProviderModels { id, models } => snapshot.find(id).is_some_and(|found| {
                found.models.as_ref().is_some_and(|listed| {
                    listed.iter().map(String::as_str).collect::<BTreeSet<_>>()
                        == models
                            .iter()
                            .map(|m| m.id.as_str())
                            .collect::<BTreeSet<_>>()
                })
            }),
            Self::SetProvider { id } => snapshot.provider.as_ref().is_some_and(|p| p.id == *id),
            Self::SetProfile { name } => snapshot.profile.as_ref().is_some_and(|p| p.name == *name),
            Self::SetSetting { id, value } => settings::shows_in(&snapshot.settings, id, value),
        }
    }
}

/// One model of a global provider to have an agent use, as
/// `agentProviders.useGlobalModel` and the model a plan keeps both ask for
/// it.
#[derive(Debug, Clone)]
struct GlobalSelection<'a> {
    /// The global provider's ID; the agent's own entry of it may keep
    /// another ID (see [`models::AgentModels::entry_id`]).
    provider_id: &'a str,
    model_id: &'a str,
    /// An effort to use with the model; none keeps the one in use.
    effort: Option<String>,
    speed: Option<String>,
}

/// Whether a re-read effort or speed is `wanted`; nothing wanted always
/// shows.
fn level_shows(current: Option<&CurrentLevel>, wanted: Option<&str>) -> bool {
    wanted.is_none_or(|wanted| current.is_some_and(|current| current.id == wanted))
}

/// An effort or speed a change sets, as the CLI names it.
fn check_level_value(value: Option<&str>, field: &str) -> Check {
    if value.is_some_and(|value| !is_token(value)) {
        return Err(field.to_string());
    }
    Ok(())
}

/// The fields of a `setProviderModels`: a provider ID and at most
/// `MAX_MODELS` models with distinct IDs.
fn check_provider_models(id: &str, models: &[ProviderModel]) -> Check {
    if !is_provider_id(id) {
        return Err("id".into());
    }
    if models.len() > MAX_MODELS {
        return Err("models".into());
    }
    let mut seen = BTreeSet::new();
    for (index, model) in models.iter().enumerate() {
        let field = format!("models[{index}]");
        check_name(&model.id, &format!("{field}.id"))?;
        if !seen.insert(model.id.as_str()) {
            return Err(format!("{field}.id"));
        }
        if let Some(name) = &model.name {
            check_name(name, &format!("{field}.name"))?;
        }
        if model
            .context_window
            .is_some_and(|tokens| tokens == 0 || tokens > MAX_CONTEXT_WINDOW)
        {
            return Err(format!("{field}.contextWindow"));
        }
    }
    Ok(())
}

/// At most `max` distinct model IDs.
pub(super) fn check_model_ids(ids: &[String], field: &str, max: usize) -> Check {
    if ids.len() > max {
        return Err(field.to_string());
    }
    let mut seen = BTreeSet::new();
    for (index, id) in ids.iter().enumerate() {
        check_name(id, &format!("{field}[{index}]"))?;
        if !seen.insert(id.as_str()) {
            return Err(format!("{field}[{index}]"));
        }
    }
    Ok(())
}

/// The provider the configuration currently uses, as the plugin listed it.
fn current_provider(snapshot: &ProvidersSnapshot) -> Option<&Provider> {
    snapshot
        .provider
        .as_ref()
        .and_then(|current| snapshot.find(&current.id))
}

/// What a change where Lithe keeps the list of providers is checked
/// against once the plugin has made it.
#[derive(Clone, Copy)]
struct Kept<'a> {
    /// The saved providers after the change.
    saved: &'a [SavedProvider],
    /// Whether the provider an `updateProvider` changes is the one in use,
    /// which the plugin then writes into the configuration too.
    in_use: bool,
    /// The derived projection handed to the active endpoint.
    models: Option<&'a [String]>,
}

fn shows_models(snapshot: &ProvidersSnapshot, expected: &[String]) -> bool {
    current_provider(snapshot)
        .and_then(|p| p.models.as_deref())
        .is_some_and(|listed| {
            listed.iter().collect::<BTreeSet<_>>() == expected.iter().collect::<BTreeSet<_>>()
        })
}

/// The saved provider the configuration currently uses: the one whose
/// endpoint the active custom provider has.
fn active_saved<'a>(
    snapshot: &ProvidersSnapshot,
    saved: &'a [SavedProvider],
) -> Option<&'a SavedProvider> {
    let current = current_provider(snapshot).filter(|provider| !provider.built_in)?;
    let base_url = current.base_url.as_ref()?;
    saved.iter().find(|provider| provider.base_url == *base_url)
}

/// Refuses a value an environment variable sets: a file Core writes would
/// not decide what the CLI uses, so the change would not take effect.
fn check_not_overridden(source: Option<&Source>) -> Result<(), CoreError> {
    if source.is_some_and(|source| source.layer == Layer::Environment) {
        Err(refusal(
            ErrorCode::NotSupported,
            "agentProviders.overridden",
            "An environment variable sets this, so changing the file would not take effect.",
        ))
    } else {
        Ok(())
    }
}

/// The agent did not report the change the plugin's `edit` reported making.
fn edit_not_applied() -> CoreError {
    refusal(
        ErrorCode::ParseFailed,
        "agentProviders.editNotApplied",
        "The agent plugin's edit did not make the change.",
    )
}

fn unknown_provider() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentProviders.unknownProvider",
        "The agent has no provider with this ID.",
    )
}

fn built_in_provider() -> CoreError {
    refusal(
        ErrorCode::NotSupported,
        "agentProviders.builtInProvider",
        "A provider built into the CLI cannot be changed or removed.",
    )
}

fn provider_exists() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentProviders.providerExists",
        "The agent already has a provider with this ID.",
    )
}

fn endpoint_exists() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentProviders.endpointExists",
        "Lithe already keeps a provider with this endpoint for the agent.",
    )
}

fn invalid_change(message: &str) -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentProviders.invalidChange",
        message,
    )
}

fn unsupported_operation() -> CoreError {
    refusal(
        ErrorCode::NotSupported,
        "agentProviders.unsupportedOperation",
        "The agent plugin does not declare this change.",
    )
}

fn unknown_model() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentProviders.unknownModel",
        "The agent plugin does not list this model.",
    )
}

fn unknown_effort() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentProviders.unknownEffort",
        "The agent offers no reasoning effort with this ID.",
    )
}

fn unknown_speed() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentProviders.unknownSpeed",
        "The agent offers no speed with this ID.",
    )
}

fn unsupported_combination() -> CoreError {
    refusal(
        ErrorCode::InvalidRequest,
        "agentProviders.unsupportedCombination",
        "The model does not take this reasoning effort or speed.",
    )
}

// ---------------------------------------------------------------------------
// Plugin calls.

/// The declared providers of a configurable agent.
fn declaration(agent: &CatalogAgent) -> Option<(&ConfigurationDeclaration, &ProvidersDeclaration)> {
    let configuration = agent.agent.configuration.as_ref()?;
    Some((configuration, configuration.providers.as_ref()?))
}

fn not_declared() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "agentProviders.notDeclared",
        "The agent plugin does not report this agent's models and providers.",
    )
}

fn read_providers(
    link: &dyn BackendLink,
    agent: &CatalogAgent,
    configuration: &ConfigurationDeclaration,
    declared: &ProvidersDeclaration,
    files: &[(String, PathBuf)],
) -> Result<ProvidersSnapshot, CoreError> {
    let function = declared.read.as_str();
    let backend = link
        .session_for(&agent.plugin_id, function, None)
        .ok_or_else(backend_unavailable)?;
    let params = json!({ "agentID": agent.agent.id, "files": files_param(files) });
    let answer = link
        .call(
            &backend,
            &agent.plugin_id,
            function,
            params,
            FUNCTION_TIMEOUT,
        )
        .map_err(|_| {
            refusal(
                ErrorCode::ProcessFailed,
                "agentProviders.readFailed",
                "The agent plugin could not report the agent's models and providers.",
            )
        })?;
    let invalid = || {
        refusal(
            ErrorCode::ParseFailed,
            "agentProviders.invalidSnapshot",
            "The agent plugin returned invalid models or providers.",
        )
    };
    let snapshot: ProvidersSnapshot = serde_json::from_value(answer).map_err(|_| invalid())?;
    let ids: BTreeSet<&str> = configuration.files.iter().map(|f| f.id.as_str()).collect();
    snapshot.check(&ids).map_err(|_| invalid())?;
    presets::check(&snapshot.presets, declared.list_kept_by).map_err(|_| invalid())?;
    Ok(snapshot)
}

/// The snapshot as the host sees it: each `source.file` gains the `path`
/// Core resolved for it, and the current provider its name.
fn snapshot_view(snapshot: &ProvidersSnapshot, files: &[(String, PathBuf)]) -> Value {
    fn add_path(value: &mut Value, files: &[(String, PathBuf)]) {
        match value {
            Value::Object(map) => {
                if let Some(Value::Object(source)) = map.get_mut("source") {
                    let path = source
                        .get("file")
                        .and_then(Value::as_str)
                        .and_then(|id| files.iter().find(|(file, _)| file == id))
                        .map(|(_, path)| path_text(path));
                    if let Some(path) = path {
                        source.insert("path".into(), json!(path));
                    }
                }
                for (key, child) in map.iter_mut() {
                    if key != "source" {
                        add_path(child, files);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| add_path(item, files)),
            _ => {}
        }
    }
    let mut view = json!(snapshot);
    add_path(&mut view, files);
    // A provider reported with `headers` gets `headerNames` too, so the host
    // finds the names in one field whichever form the plugin reports.
    if let Some(Value::Array(providers)) = view.get_mut("providers") {
        for (entry, provider) in providers.iter_mut().zip(&snapshot.providers) {
            if !provider.headers.is_empty() {
                entry["headerNames"] = json!(headers::names(provider).collect::<Vec<_>>());
            }
        }
    }
    if let Some(current) = &snapshot.provider {
        if current.name.is_none() {
            if let Some(found) = snapshot.find(&current.id) {
                view["provider"]["name"] = json!(found.name);
            }
        }
    }
    view
}

/// Marks where each provider of `view` comes from. Where Lithe keeps the
/// list (`saved` is some), the provider in use takes the ID and name of the
/// saved provider with its endpoint, and the saved providers not in use
/// follow, as Lithe keeps them; what is in use is always what the plugin
/// read from the configuration.
fn list_view(
    view: &mut Value,
    snapshot: &ProvidersSnapshot,
    saved: Option<&[SavedProvider]>,
    state: &models::AgentModels,
    globals: &[global::ListedProvider],
) -> Result<(), CoreError> {
    let active = saved.and_then(|saved| active_saved(snapshot, saved));
    let current_id = snapshot
        .provider
        .as_ref()
        .map(|current| current.id.as_str());
    if let Some(Value::Array(providers)) = view.get_mut("providers") {
        for provider in providers.iter_mut() {
            let in_use = active.is_some() && provider["id"].as_str() == current_id;
            if let (true, Some(active)) = (in_use, active) {
                provider["id"] = json!(active.id);
                provider["name"] = json!(active.name);
            }
            provider["saved"] = json!(in_use);
            provider["origin"] = json!("configuration");
        }
    }
    if let Some(active) = active {
        view["provider"]["id"] = json!(active.id);
        view["provider"]["name"] = json!(active.name);
        if let Some(Value::Array(models)) = view.get_mut("models") {
            for model in models.iter_mut() {
                if model["provider"].as_str() == current_id {
                    model["provider"] = json!(active.id);
                }
            }
        }
    }
    let Some(saved) = saved else {
        return Ok(());
    };
    let listed: Vec<Value> = saved
        .iter()
        .filter(|provider| active.is_none_or(|active| active.id != provider.id))
        .map(|provider| {
            let mut entry = json!(provider);
            if let Some(global) = globals
                .iter()
                .find(|global| state.entry_id(&global.id) == provider.id)
            {
                if let Some(ids) =
                    activate::saved_models(global, state, snapshot, provider, false, false)?
                {
                    entry["models"] = json!(ids);
                }
            }
            entry["saved"] = json!(true);
            entry["origin"] = json!("lithe");
            Ok(entry)
        })
        .collect::<Result<_, CoreError>>()?;
    match view.get_mut("providers") {
        Some(Value::Array(providers)) => providers.extend(listed),
        _ => view["providers"] = json!(listed),
    }
    Ok(())
}

/// The operation of the change to the CLI's own model menu.
const MODEL_MENU_OPERATION: &str = "setModelMenu";

/// The operation of the change to the models the CLI lists under one of
/// its providers.
const PROVIDER_MODELS_OPERATION: &str = "setProviderModels";

/// Whether the agent's plugin writes the models the CLI lists under a
/// provider.
fn writes_provider_models(declared: &ProvidersDeclaration) -> bool {
    declared.edit.is_some()
        && declared
            .operations
            .iter()
            .any(|op| op == PROVIDER_MODELS_OPERATION)
}

/// Whether the agent's plugin writes the CLI's own model menu.
fn writes_model_menu(declared: &ProvidersDeclaration) -> bool {
    declared.edit.is_some()
        && declared
            .operations
            .iter()
            .any(|op| op == MODEL_MENU_OPERATION)
}

/// Decodes a change of `op` the manifest declares and checks its own
/// fields. A model change carries an effort or speed only for an agent that
/// also declares `setEffort` or `setSpeed`.
fn prepared_change(
    declared: &ProvidersDeclaration,
    op: &str,
    change: Value,
) -> Result<ProviderChange, CoreError> {
    if op == "invalid" {
        let host_operations: Vec<&str> = PROVIDER_OPERATIONS
            .into_iter()
            .filter(|op| *op != MODEL_MENU_OPERATION && *op != PROVIDER_MODELS_OPERATION)
            .collect();
        return Err(invalid_change(&format!(
            "A change's op is one of {}.",
            host_operations.join(", ")
        )));
    }
    let declares = |op: &str| declared.operations.iter().any(|declared| declared == op);
    if declared.edit.is_none() || !declares(op) {
        return Err(unsupported_operation());
    }
    let change: ProviderChange = serde_json::from_value(change)
        .map_err(|_| invalid_change("The change does not have the fields its op takes."))?;
    if let ProviderChange::SetModel { effort, speed, .. } = &change {
        if (effort.is_some() && !declares("setEffort"))
            || (speed.is_some() && !declares("setSpeed"))
        {
            return Err(unsupported_operation());
        }
    }
    // Headers are a part of the change only a plugin that saves them takes.
    if change.headers().is_some() && !declared.edits_headers {
        return Err(unsupported_operation());
    }
    change.check(declared.list_kept_by)?;
    Ok(change)
}

/// Logs the outcome of one command that changes an agent's models or
/// providers; `change` is the operation or the command's own name. An
/// effort or speed Core replaced along with a model is marked by kind,
/// never by value.
pub(super) fn log_change(
    agent: &CatalogAgent,
    change: &str,
    started: Instant,
    outcome: &Result<Applied, CoreError>,
) {
    match outcome {
        Ok(applied) => {
            let replaced = [
                ("effort_replaced", applied.replaced.effort.is_some()),
                ("speed_replaced", applied.replaced.speed.is_some()),
            ]
            .into_iter()
            .filter(|(_, replaced)| *replaced)
            .map(|(field, replaced)| (field, json!(replaced)));
            log_fields(
                "agent.providers.change_applied",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    ("change", json!(change)),
                    ("changed", json!(applied.changed)),
                    ("duration_ms", json!(elapsed_ms(started))),
                ]
                .into_iter()
                .chain(replaced),
            );
        }
        Err(error) => log(
            "agent.providers.change_failed",
            [
                ("plugin", json!(agent.plugin_id)),
                ("agent", json!(agent.agent.id)),
                ("change", json!(change)),
                (
                    "reason",
                    json!(error
                        .details
                        .as_deref()
                        .unwrap_or("agentProviders.applyFailed")),
                ),
            ],
        ),
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

// ---------------------------------------------------------------------------
// Commands.

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadRequest {
    #[serde(default)]
    agent: Option<String>,
}

/// No `Debug`: `change` may carry a key.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplyRequest {
    agent: String,
    change: Value,
}

impl Library {
    /// Reads the agent's snapshot through its plugin and remembers the models
    /// it lists.
    fn read_and_remember(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        paths: &AgentPaths,
    ) -> Result<ProvidersSnapshot, CoreError> {
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let snapshot =
            read_providers(&*runtime.link, agent, configuration, declared, &paths.files)?;
        self.catalogs.remember(&agent.record_key(), &snapshot);
        Ok(snapshot)
    }

    /// `agentProviders.read`: each agent that declares providers (or the one
    /// `agent` names) with its model, providers, profiles, account label and
    /// the models it offers, each with whether Lithe's pickers show it.
    pub fn read_providers(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        let request: ReadRequest = crate::decode(payload)?;
        let started = Instant::now();
        let config = self.config()?;
        let agents = match &request.agent {
            Some(key) => {
                let agent = configurable_agent(runtime, key)?;
                declaration(&agent).ok_or_else(not_declared)?;
                vec![agent]
            }
            None => {
                let agents: Vec<CatalogAgent> = runtime
                    .catalog
                    .configurable()
                    .into_iter()
                    .filter(|agent| declaration(agent).is_some())
                    .collect();
                self.catalogs
                    .retain(&agents.iter().map(CatalogAgent::record_key).collect());
                agents
            }
        };
        let mut failed = 0u64;
        let entries: Vec<Value> = agents
            .iter()
            .map(|agent| {
                let (configuration, declared) = declaration(agent).expect("filtered above");
                let mut entry = json!({
                    "agent": agent.record_key(),
                    "pluginID": agent.plugin_id,
                    "agentID": agent.agent.id,
                    "displayName": agent.agent.display_name,
                    "mayConfigure": agent.may_configure,
                    "operations": declared.operations,
                    "listKeptBy": declared.list_kept_by,
                    "editsHeaders": declared.edits_headers,
                    "probes": declared.probes,
                });
                if !agent.may_configure {
                    return entry;
                }
                let paths = agent_paths(&config, configuration);
                entry["files"] = json!(files_param(&paths.files));
                // The agent's whole backup, as `agentLibrary.read` reports
                // it: a library change may have written the same files.
                if let Some(backup) =
                    backups::status(&config, &agent.record_key(), &|id| paths.backup_path(id))
                {
                    entry["backup"] = backup.answer();
                }
                let key = agent.record_key();
                let read = self
                    .read_and_remember(runtime, agent, &paths)
                    .and_then(|snapshot| match declared.list_kept_by {
                        ListKeptBy::Lithe => {
                            saved::load(&config, &key).map(|saved| (snapshot, Some(saved)))
                        }
                        ListKeptBy::Cli => Ok((snapshot, None)),
                    })
                    .and_then(|(snapshot, saved)| {
                        models::state(&config, &key).map(|state| (snapshot, saved, state))
                    })
                    .and_then(|(snapshot, saved, state)| {
                        let globals = if saved.as_ref().is_some_and(|entries| !entries.is_empty())
                            && writes_provider_models(declared)
                        {
                            global::providers(&config)?
                        } else {
                            Vec::new()
                        };
                        let mut view = snapshot_view(&snapshot, &paths.files);
                        list_view(&mut view, &snapshot, saved.as_deref(), &state, &globals)?;
                        models::shown_view(&mut view, &state);
                        Ok(view)
                    });
                match read {
                    Ok(view) => {
                        if let (Value::Object(entry), Value::Object(view)) = (&mut entry, view) {
                            entry.extend(view);
                        }
                    }
                    Err(error) => {
                        failed += 1;
                        let reason = error
                            .details
                            .as_deref()
                            .unwrap_or("agentProviders.readFailed");
                        log(
                            "agent.providers.read_failed",
                            [
                                ("plugin", json!(agent.plugin_id)),
                                ("agent", json!(agent.agent.id)),
                                ("reason", json!(reason)),
                            ],
                        );
                        entry["readError"] = json!(reason);
                    }
                }
                entry
            })
            .collect();
        log(
            "agent.providers.read_finished",
            [
                ("agents", json!(entries.len())),
                ("failed", json!(failed)),
                ("duration_ms", json!(elapsed_ms(started))),
            ],
        );
        Ok(json!({ "agents": entries }))
    }

    /// `agentProviders.apply`: one declared change to one agent's model,
    /// providers or profile.
    pub fn apply_providers(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        let request: ApplyRequest = crate::decode(payload)?;
        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let op = request
            .change
            .get("op")
            .and_then(Value::as_str)
            .filter(|op| PROVIDER_OPERATIONS.contains(op))
            .unwrap_or("invalid")
            .to_string();
        let outcome =
            self.apply_providers_checked(runtime, &agent, &op, request.change, Named::default());
        log_change(&agent, &op, started, &outcome);
        outcome.map(|applied| applied.answer())
    }

    /// `agentProviders.useGlobalModel`: writes a model from Lithe's global
    /// custom provider list (`aiProviders.*`) into one agent's CLI
    /// configuration by matching the global provider's wire protocol against
    /// the agent's declared `presets[].wire`, then applying `addProvider` or
    /// `updateProvider`, `setProviderModels` where the plugin declares it,
    /// `setProvider` and `setModel` through the plugin's ordinary `edit`
    /// function. The model is activated for the agent too.
    pub fn use_global_model(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Debug, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct UseGlobalModelRequest {
            agent: String,
            provider_id: String,
            model_id: String,
            #[serde(default)]
            key: Option<Secret>,
        }

        require_user(user_action_required)?;
        let request: UseGlobalModelRequest = crate::decode(payload)?;
        if !is_provider_id(&request.provider_id) {
            return Err(invalid_change("The change's providerId is invalid."));
        }
        global::check_model_id(&request.model_id, "modelId")
            .map_err(|field| invalid_change(&format!("The change's {field} is invalid.")))?;
        if request.key.as_ref().is_some_and(|key| !key.is_valid()) {
            return Err(invalid_key());
        }

        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let outcome = self.use_global_model_checked(
            runtime,
            &agent,
            GlobalSelection {
                provider_id: &request.provider_id,
                model_id: &request.model_id,
                effort: None,
                speed: None,
            },
            request.key,
        );
        let applied_outcome = outcome.as_ref().map(|(applied, _, _, _)| Applied {
            changed: applied.changed,
            replaced: applied.replaced.clone(),
        });
        log_change(
            &agent,
            "useGlobalModel",
            started,
            &applied_outcome.map_err(Clone::clone),
        );
        outcome.map(|(applied, wire, protocol, base_url)| {
            let mut answer = applied.answer();
            answer["providerId"] = json!(request.provider_id);
            answer["modelId"] = json!(request.model_id);
            answer["wire"] = json!(wire);
            answer["baseUrl"] = json!(base_url);
            if let Some(proto) = protocol {
                answer["protocol"] = json!(proto);
            }
            answer
        })
    }

    /// Writes one model of a global provider into the agent's configuration,
    /// checked before the first change is made. `selection` names the model
    /// and the effort and speed a plan keeps beside it, which go in the one
    /// `setModel` the selection writes.
    fn use_global_model_checked(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        selection: GlobalSelection<'_>,
        key: Option<Secret>,
    ) -> Result<(Applied, String, Option<String>, String), CoreError> {
        self.provider_changes(agent, |config, changes| {
            self.select_global(runtime, agent, selection, key, config, changes)
        })
    }

    fn select_global(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        selection: GlobalSelection<'_>,
        key: Option<Secret>,
        config: &Config,
        changes: &mut Changes,
    ) -> Result<(Applied, String, Option<String>, String), CoreError> {
        let GlobalSelection {
            provider_id,
            model_id,
            effort,
            speed,
        } = selection;
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let global_provider = global::find_provider(config, provider_id)?;
        if !global_provider.enabled {
            return Err(invalid_change("The global provider is disabled."));
        }
        let paths = agent_paths(config, configuration);
        let snapshot = self.read_and_remember(runtime, agent, &paths)?;
        let candidates = global_provider.candidate_wires_for_model(model_id);
        let Some(matched) = candidates
            .iter()
            .find_map(|wire| activate::wire_match(&global_provider, &snapshot, wire))
        else {
            return Err(activate::incompatible_protocol());
        };
        let wire = matched.wire.clone();
        let base_url = matched.base_url.clone();
        let preset = matched.preset.clone();

        let kept_by = declared.list_kept_by;
        let agent_key = agent.record_key();
        let declares = |op: &str| {
            declared.edit.is_some() && declared.operations.iter().any(|declared| declared == op)
        };
        let cli_protocol = preset.protocol().map(str::to_string);
        let key_variable = if kept_by == ListKeptBy::Cli {
            preset.key_variable().map(str::to_string)
        } else {
            None
        };
        let saved = match kept_by {
            ListKeptBy::Lithe => Some(saved::load(config, &agent_key)?),
            ListKeptBy::Cli => None,
        };
        let mut activated = models::state(config, &agent_key)?;
        let model_key = models::global_model_key(provider_id, model_id);
        let newly_active = !activated.active_global.contains(&model_key);
        if newly_active {
            activated.active_global.push(model_key);
        }
        activated.check_activation(provider_id)?;
        let entry_id = activated.entry_id(provider_id).to_owned();
        let existing_cli = snapshot.find(&entry_id);
        let (exists, already_active) = match saved.as_deref() {
            Some(saved) => (
                saved.iter().any(|provider| provider.id == entry_id),
                active_saved(&snapshot, saved).is_some_and(|active| active.id == entry_id),
            ),
            None => (
                existing_cli.is_some(),
                snapshot
                    .provider
                    .as_ref()
                    .is_some_and(|current| current.id == entry_id),
            ),
        };
        let enabled = if kept_by == ListKeptBy::Cli
            && existing_cli.is_some_and(|provider| provider.enabled == Some(false))
        {
            Some(true)
        } else {
            None
        };
        let input = ProviderInput {
            id: entry_id.clone(),
            name: global_provider.name.clone(),
            base_url: Some(base_url.clone()),
            protocol: cli_protocol.clone(),
            key_variable,
            enabled,
            model: (kept_by == ListKeptBy::Lithe).then(|| model_id.to_string()),
        };
        let expected = if kept_by == ListKeptBy::Lithe && writes_provider_models(declared) {
            activate::saved_models(
                &global_provider,
                &activated,
                &snapshot,
                &input.saved(false),
                already_active,
                newly_active,
            )?
        } else {
            None
        };
        let needs_update = match saved.as_deref() {
            Some(saved) => match saved.iter().find(|provider| provider.id == entry_id) {
                Some(entry) => {
                    entry.name != input.name
                        || entry.base_url != base_url
                        || entry.protocol != input.protocol
                        || entry.model != input.model
                        || (already_active
                            && expected
                                .as_deref()
                                .is_some_and(|ids| !shows_models(&snapshot, ids)))
                        || key.is_some()
                }
                None => false,
            },
            None => existing_cli.is_none_or(|found| !input.is_in(found)) || key.is_some(),
        };
        let needs_model = snapshot.model.as_ref().map(|model| model.id.as_str()) != Some(model_id)
            || effort.is_some()
            || speed.is_some();

        // What the selection needs the plugin to declare, and the values an
        // environment variable sets: neither can be reached by a change, so
        // the request is refused while the configuration is still as it was,
        // rather than once the provider is already written.
        if needs_model && !declares("setModel") {
            return Err(unsupported_operation());
        }
        if !already_active && !declares("setProvider") {
            return Err(unsupported_operation());
        }
        if needs_model {
            check_not_overridden(snapshot.model.as_ref().and_then(|m| m.source.as_ref()))?;
        }
        if !already_active {
            check_not_overridden(snapshot.provider.as_ref().and_then(|p| p.source.as_ref()))?;
        }

        let provider_written = !exists || needs_update;
        let mut steps: Vec<(&'static str, Value, Named)> = Vec::new();
        if provider_written {
            let op = if exists {
                "updateProvider"
            } else {
                "addProvider"
            };
            let mut change = json!({ "op": op, "provider": input });
            if let Some(secret) = &key {
                change["key"] = json!(secret);
            }
            steps.push((op, change, Named::default()));
        }
        if kept_by == ListKeptBy::Cli && writes_provider_models(declared) {
            let keep = already_active
                .then(|| snapshot.model.as_ref().map(|model| model.id.as_str()))
                .flatten();
            let mut listed =
                activate::entry_models(&global_provider, &activated, &wire, existing_cli, keep);
            if !listed.iter().any(|model| model.id == model_id) {
                listed.push(global_provider.provider_model(model_id));
            }
            activate::check_capacity(
                &global_provider,
                &snapshot,
                &activated,
                &wire,
                &listed,
                newly_active,
            )?;
            let unchanged = !provider_written
                && activate::same_models(
                    existing_cli.and_then(|found| found.models.as_deref()),
                    &listed,
                );
            if !unchanged {
                steps.push((
                    PROVIDER_MODELS_OPERATION,
                    activate::entry_models_change(&entry_id, listed),
                    Named {
                        from_core: true,
                        ..Named::default()
                    },
                ));
            }
        }
        if !already_active {
            steps.push((
                "setProvider",
                json!({ "op": "setProvider", "id": entry_id }),
                Named::default(),
            ));
        }
        if needs_model {
            steps.push((
                "setModel",
                json!(ProviderChange::SetModel {
                    model: model_id.to_string(),
                    effort: effort.clone(),
                    speed: speed.clone(),
                }),
                Named {
                    allow_unlisted_model: true,
                    ..Named::default()
                },
            ));
        }

        // Every change is checked against the snapshot the agent has now,
        // before the first is made: the selection makes several changes in a
        // row and writes each one as it makes it, so a change the snapshot
        // refuses must refuse the request while nothing has been written.
        for (op, change, named) in &steps {
            if matches!(*op, PROVIDER_MODELS_OPERATION | "setProvider") {
                // Both name the entry the provider change before them adds or
                // updates, so the snapshot checks them as they are made; the
                // provider in use, which no change before them moves, is
                // checked above.
                continue;
            }
            let mut prepared = prepared_change(declared, op, change.clone())?;
            prepared.carry_defaults(&snapshot, declared, *named);
            prepared.check_against(
                &snapshot,
                kept_by,
                saved.as_deref().unwrap_or_default(),
                named.allow_unlisted_model,
            )?;
        }

        changes.activated = Some(activated);
        let mut total = Applied {
            changed: newly_active,
            ..Applied::default()
        };
        for (op, change, named) in steps {
            total.absorb(self.apply_step(runtime, agent, op, change, named, config, changes)?);
        }

        // A plugin may reach both the provider and the model with the changes
        // it made, or not; the answer is success only once the agent reports
        // the entry in use with this model.
        let after = self.read_and_remember(runtime, agent, &paths)?;
        let uses_entry = match kept_by {
            ListKeptBy::Lithe => {
                let saved = changes.saved(config, &agent_key)?;
                active_saved(&after, &saved).is_some_and(|active| active.id == entry_id)
            }
            ListKeptBy::Cli => after
                .provider
                .as_ref()
                .is_some_and(|current| current.id == entry_id),
        };
        let uses_model = after.model.as_ref().map(|model| model.id.as_str()) == Some(model_id);
        if !(uses_entry
            && uses_model
            && expected
                .as_deref()
                .is_none_or(|ids| shows_models(&after, ids)))
        {
            return Err(edit_not_applied());
        }

        Ok((total, wire, cli_protocol, base_url))
    }

    /// Makes one change. A `setModel` first carries the new model's
    /// defaults in place of an effort or speed it keeps that the new model
    /// does not take, except the kinds `named` (see
    /// [`ProviderChange::carry_defaults`]); the answer lists them.
    pub(super) fn apply_providers_checked(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        op: &str,
        change: Value,
        named: Named,
    ) -> Result<Applied, CoreError> {
        self.provider_changes(agent, |config, changes| {
            self.apply_step(runtime, agent, op, change, named, config, changes)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_step(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        op: &str,
        change: Value,
        named: Named,
        config: &Config,
        changes: &mut Changes,
    ) -> Result<Applied, CoreError> {
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        if op == MODEL_MENU_OPERATION {
            return Err(invalid_change(
                "The CLI's model menu follows the models Lithe shows; change them with agentProviders.showModels.",
            ));
        }
        if op == PROVIDER_MODELS_OPERATION && !named.from_core {
            return Err(invalid_change(
                "The models a provider lists follow the global models activated for the agent; change them with agentProviders.activateGlobalModels.",
            ));
        }
        // providerId belongs to the host request only. The plugin still gets
        // its two declared operations, both on the same staged copy.
        let mut change = change;
        let switch = if op == "setModel" {
            change
                .as_object_mut()
                .and_then(|fields| fields.remove("providerId"))
                .map(|id| {
                    prepared_change(
                        declared,
                        "setProvider",
                        json!({"op":"setProvider", "id":id}),
                    )
                })
                .transpose()?
        } else {
            None
        };
        let mut change = prepared_change(declared, op, change)?;
        let kept_by = declared.list_kept_by;

        let paths = agent_paths(config, configuration);
        let agent_key = agent.record_key();
        let snapshot = self.read_and_remember(runtime, agent, &paths)?;
        let saved_before = match kept_by {
            ListKeptBy::Lithe => Some(changes.saved(config, &agent_key)?),
            ListKeptBy::Cli => None,
        };
        // The carried defaults are checked and written like values the
        // request gave.
        let replaced = change.carry_defaults(&snapshot, declared, named);
        change.check_against(
            &snapshot,
            kept_by,
            saved_before.as_deref().unwrap_or_default(),
            named.allow_unlisted_model,
        )?;
        if let Some(switch) = &switch {
            if snapshot.targets.provider != snapshot.targets.model {
                // Never commit half a choice across independent files.
                return Err(unsupported_operation());
            }
            switch.check_against(
                &snapshot,
                kept_by,
                saved_before.as_deref().unwrap_or_default(),
                false,
            )?;
        }
        let applied = |changed| Applied {
            changed,
            replaced: replaced.clone(),
        };
        let Some(saved_before) = saved_before else {
            let follow = if writes_provider_models(declared) && snapshot.separate_catalog() {
                snapshot.catalog_follow_up(
                    config,
                    &agent_key,
                    changes,
                    switch.as_ref().unwrap_or(&change),
                )?
            } else {
                None
            };
            if let Some(next) = &follow {
                let op = match next {
                    ProviderChange::SetProvider { .. } => "setProvider",
                    _ => PROVIDER_MODELS_OPERATION,
                };
                if !declared.operations.iter().any(|operation| operation == op) {
                    return Err(unsupported_operation());
                }
                next.check(kept_by)?;
                next.check_against(&snapshot, kept_by, &[], false)?;
            }
            let mut changed = self.edit_providers(
                runtime,
                agent,
                config,
                &paths,
                &snapshot,
                &change,
                json!(change),
                None,
                switch.as_ref(),
                changes,
            )?;
            if let Some(next) = follow {
                // Both editors read the other target at its real path. Keep
                // the sequence bounded rather than scheduling recursively.
                changed |= self.edit_providers(
                    runtime,
                    agent,
                    config,
                    &paths,
                    &snapshot,
                    &next,
                    json!(next),
                    None,
                    None,
                    changes,
                )?;
                // A switch binds against the old cache. If refreshing it
                // crosses the empty/nonempty boundary, reconcile the binding
                // once, without replaying a combined model change.
                if let ProviderChange::SetProviderModels { id, models } = &next {
                    let previous = snapshot.find(id).and_then(|entry| entry.models.as_ref());
                    if previous.is_some_and(|ids| ids.is_empty() != models.is_empty()) {
                        let select = switch.as_ref().unwrap_or(&change);
                        changed |= self.edit_providers(
                            runtime,
                            agent,
                            config,
                            &paths,
                            &snapshot,
                            select,
                            json!(select),
                            None,
                            None,
                            changes,
                        )?;
                    }
                }
                let after = self.read_and_remember(runtime, agent, &paths)?;
                if !change.shows_in(&after, None)
                    || !next.shows_in(&after, None)
                    || switch
                        .as_ref()
                        .is_some_and(|first| !first.shows_in(&after, None))
                {
                    return Err(edit_not_applied());
                }
            }
            return Ok(applied(changed));
        };

        let active = active_saved(&snapshot, &saved_before);
        let in_use = matches!(&change, ProviderChange::UpdateProvider {provider,..} if active.is_some_and(|entry|entry.id == provider.id));
        let calls_plugin = match &change {
            ProviderChange::AddProvider { key, .. } => key.is_some(),
            ProviderChange::UpdateProvider { key, clear_key, .. } => {
                key.is_some() || *clear_key || in_use
            }
            _ => true,
        };
        let saved_after = change.saved_after(&saved_before);
        let selected = switch.as_ref().unwrap_or(&change);
        let target = match selected {
            ProviderChange::SetProvider { id } => Some(id),
            ProviderChange::AddProvider { provider, .. }
            | ProviderChange::UpdateProvider { provider, .. } => Some(&provider.id),
            _ => None,
        };
        let projection = match saved_after.iter().find(|entry| Some(&entry.id) == target) {
            Some(entry) if calls_plugin && writes_provider_models(declared) => {
                let current = active.is_some_and(|old| old.id == entry.id);
                changes
                    .projection(config, &agent_key, &snapshot, entry, current)?
                    .or_else(|| {
                        // An unmanaged endpoint has no global projection. Preserve
                        // the list reported by the CLI when editing it in place.
                        if in_use {
                            current_provider(&snapshot)?.models.clone()
                        } else {
                            None
                        }
                    })
            }
            _ => None,
        };
        let listed = saved_after != saved_before;
        let kept = Some(Kept {
            saved: &saved_after,
            in_use,
            models: projection.as_deref(),
        });
        let params = change.plugin_params(kept, &snapshot);
        let edited = calls_plugin
            && self.edit_providers(
                runtime,
                agent,
                config,
                &paths,
                &snapshot,
                &change,
                params,
                kept,
                switch.as_ref(),
                changes,
            )?;
        if listed {
            changes.saved = Some(saved_after);
        }
        Ok(applied(edited || listed))
    }

    /// Hands `change` (as `params`, which may carry more than the change)
    /// to the plugin's `edit` on a staged copy of the change's target file,
    /// and writes the copy when a re-read shows the change; when the plugin
    /// reports no change, a re-read of the file must show it already.
    /// `kept` is what Lithe keeps after the change, none where the CLI
    /// keeps the list.
    #[allow(clippy::too_many_arguments)]
    fn edit_providers(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        config: &Config,
        paths: &AgentPaths,
        snapshot: &ProvidersSnapshot,
        change: &ProviderChange,
        params: Value,
        kept: Option<Kept<'_>>,
        switch: Option<&ProviderChange>,
        changes: &mut Changes,
    ) -> Result<bool, CoreError> {
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let edit = declared.edit.as_deref().ok_or_else(not_declared)?;
        let link = &*runtime.link;
        let target = match change.target() {
            Target::Providers => snapshot.targets.providers.as_deref(),
            Target::Model => snapshot.targets.model.as_deref(),
            Target::ModelMenu => snapshot.targets.model_menu.as_deref(),
            Target::ModelCatalog => snapshot
                .targets
                .model_catalog
                .as_deref()
                .or(snapshot.targets.providers.as_deref()),
            Target::Provider => snapshot.targets.provider.as_deref(),
            Target::Profile => snapshot.targets.profile.as_deref(),
            Target::Settings => snapshot
                .targets
                .settings
                .as_deref()
                .or(snapshot.targets.model.as_deref()),
        };
        let Some((target_id, target_path)) = target
            .and_then(|id| paths.files.iter().find(|(file, _)| file == id))
            .cloned()
        else {
            return Err(refusal(
                ErrorCode::NotSupported,
                "agentProviders.noTarget",
                "The agent keeps no editable file for this change.",
            ));
        };

        let edit_one = |staging: &Path, exists: bool, params: &Value| -> Result<bool, CoreError> {
            let backend = link
                .session_for(&agent.plugin_id, edit, None)
                .ok_or_else(backend_unavailable)?;
            let params = json!({
                "agentID": agent.agent.id,
                "file": { "id": target_id, "staging": path_text(staging), "exists": exists },
                "change": params,
            });
            let answer = link
                .call(&backend, &agent.plugin_id, edit, params, FUNCTION_TIMEOUT)
                .map_err(|_| {
                    refusal(
                        ErrorCode::ProcessFailed,
                        "agentProviders.editFailed",
                        "The agent plugin could not change the agent's models or providers.",
                    )
                })?;
            let answer: ProvidersEditAnswer = serde_json::from_value(answer)
                .ok()
                .filter(|answer: &ProvidersEditAnswer| {
                    answer.format == EDIT_FORMAT && answer.version == 0
                })
                .ok_or_else(|| {
                    refusal(
                        ErrorCode::ParseFailed,
                        "agentProviders.invalidEdit",
                        "The agent plugin returned an invalid edit answer.",
                    )
                })?;
            Ok(answer.changed)
        };
        let edit_file = |staging: &Path, exists: bool| -> Result<bool, CoreError> {
            let Some(switch) = switch else {
                return edit_one(staging, exists, &params);
            };
            let first = switch.plugin_params(kept, snapshot);
            // A plugin cannot smuggle an unreported edit into the other
            // operation's commit, even when one half is already in use.
            let mut changed = false;
            for step in [&first, &params] {
                let read = || {
                    super::read_bounded(staging, super::MAX_CONFIGURATION_FILE_BYTES)
                        .map_err(super::read_failure)
                };
                let before = read()?;
                if edit_one(staging, exists || changed, step)? {
                    changed = true;
                } else if read()? != before {
                    return Err(edit_not_applied());
                }
            }
            Ok(changed)
        };
        let shows_change = |staging: &Path| -> Result<(), CoreError> {
            let staged_files = with_staged(&paths.files, &target_id, staging);
            let staged = read_providers(link, agent, configuration, declared, &staged_files)?;
            if change.shows_in(&staged, kept)
                && switch.is_none_or(|first| first.shows_in(&staged, kept))
            {
                Ok(())
            } else {
                Err(edit_not_applied())
            }
        };
        let agent_key = agent.record_key();
        // The same ID a library change uses for this file, so the file keeps
        // one baseline whichever kind of change came first.
        let backup_id = paths.backup_id(&target_path, &target_id);
        let written = self.edit_staged_tracked(
            config,
            &target_path,
            super::StagedBackup {
                agent: &agent_key,
                file: &backup_id,
                failed: backups::BackupFailed::providers,
            },
            edit_file,
            shows_change,
        )?;
        if let Some(file) = written {
            changes.files.push(file);
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

// ---------------------------------------------------------------------------
// What a plan sees (`plans` module).

/// Where the value of a setting a plan may keep comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlanOrigin {
    /// The user's configuration sets it, or the plugin does not say: a plan
    /// keeps it and sets it again.
    Own,
    /// An environment variable sets it, so a value written to a file would
    /// not take effect.
    Environment,
    /// The CLI's default or a profile sets it, so it follows the model or the
    /// profile; no plugin operation removes a setting, so a plan neither
    /// keeps nor compares it.
    Follows,
}

/// One setting of an agent's model, provider or profile as a plan sees it.
#[derive(Debug, Clone)]
pub(super) struct PlanSetting {
    /// The value in use as the change that sets it takes it; none when
    /// nothing is in use.
    pub current: Option<String>,
    pub origin: PlanOrigin,
}

/// An agent's model, provider and profile as a plan sees them. Each setting
/// is none when the plugin does not declare the change that sets it.
#[derive(Debug, Clone, Default)]
pub(super) struct PlanProviders {
    pub profile: Option<PlanSetting>,
    pub provider: Option<PlanSetting>,
    pub model: Option<PlanSetting>,
    pub effort: Option<PlanSetting>,
    pub speed: Option<PlanSetting>,
    /// Whether the plugin lists models, so Lithe's pickers have models to
    /// show and hide.
    pub lists_models: bool,
    /// The models Lithe's pickers hide, every record kept.
    pub hidden: Vec<String>,
}

fn plan_origin(source: Option<&Source>) -> PlanOrigin {
    match source.map(|source| source.layer) {
        None | Some(Layer::User) => PlanOrigin::Own,
        Some(Layer::Environment) => PlanOrigin::Environment,
        Some(Layer::Default | Layer::Profile) => PlanOrigin::Follows,
    }
}

impl Library {
    /// The agent's model, provider and profile as a plan sees them, read
    /// through its plugin; none when the plugin does not report them. Where
    /// Lithe keeps the list of providers, the provider in use is named by
    /// the saved provider whose endpoint it has, as `setProvider` takes it.
    pub(super) fn plan_providers(
        &self,
        runtime: &Runtime,
        config: &Config,
        agent: &CatalogAgent,
        paths: &AgentPaths,
    ) -> Result<Option<PlanProviders>, CoreError> {
        let Some((_, declared)) = declaration(agent) else {
            return Ok(None);
        };
        let snapshot = self.read_and_remember(runtime, agent, paths)?;
        let key = agent.record_key();
        let declares = |op: &str| {
            declared.edit.is_some() && declared.operations.iter().any(|declared| declared == op)
        };
        let setting = |op: &str, current: Option<(String, Option<&Source>)>| {
            declares(op).then(|| PlanSetting {
                origin: plan_origin(current.as_ref().and_then(|(_, source)| *source)),
                current: current.map(|(value, _)| value),
            })
        };
        fn level(current: &Option<CurrentLevel>) -> Option<(String, Option<&Source>)> {
            current
                .as_ref()
                .map(|level| (level.id.clone(), level.source.as_ref()))
        }
        let provider_id = match declared.list_kept_by {
            ListKeptBy::Lithe => {
                let saved = saved::load(config, &key)?;
                active_saved(&snapshot, &saved).map(|active| active.id.clone())
            }
            ListKeptBy::Cli => None,
        };
        let provider = snapshot.provider.as_ref().map(|current| {
            (
                provider_id.unwrap_or_else(|| current.id.clone()),
                current.source.as_ref(),
            )
        });
        Ok(Some(PlanProviders {
            profile: setting(
                "setProfile",
                snapshot
                    .profile
                    .as_ref()
                    .map(|profile| (profile.name.clone(), profile.source.as_ref())),
            ),
            provider: setting("setProvider", provider),
            model: setting(
                "setModel",
                snapshot
                    .model
                    .as_ref()
                    .map(|model| (model.id.clone(), model.source.as_ref())),
            ),
            effort: setting("setEffort", level(&snapshot.effort)),
            speed: setting("setSpeed", level(&snapshot.speed)),
            lists_models: !snapshot.models.is_empty(),
            hidden: models::hidden(config, &key)?,
        }))
    }
}

#[cfg(test)]
pub(crate) fn is_endpoint_for_test(url: &str) -> bool {
    is_endpoint(url)
}

#[cfg(test)]
mod debug_tests {
    use super::ProviderChange;
    use serde_json::json;

    #[test]
    fn a_change_never_formats_its_key() {
        let change: ProviderChange = serde_json::from_value(json!({
            "op": "updateProvider",
            "provider": { "id": "gamma", "name": "Gamma" },
            "key": "test-key-not-real"
        }))
        .unwrap();
        let text = format!("{change:?} {change:#?}");
        assert!(!text.contains("test-key-not-real"));
        assert!(text.contains("<redacted>"));
    }
}
