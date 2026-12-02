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

use super::backups;
use super::saved::{self, SavedProvider};
use super::{
    agent_paths, backend_unavailable, check_name, configurable_agent, files_param, path_text,
    refusal, require_user, with_staged, AgentPaths, Check, Config, Library, FUNCTION_TIMEOUT,
};
use crate::backend::BackendLink;
use crate::catalog::CatalogAgent;
use crate::{log, Runtime};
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    header_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    query_parameter_names: Vec<String>,
    /// Absent when the CLI has no on/off switch for providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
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

/// The declared file a plugin changes for each kind of change.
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
            check_names(
                &provider.header_names,
                &format!("{field}.headerNames"),
                is_parameter_name,
            )?;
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
        for (field, target) in [
            ("targets.providers", &self.targets.providers),
            ("targets.model", &self.targets.model),
            ("targets.provider", &self.targets.provider),
            ("targets.profile", &self.targets.profile),
        ] {
            if target.as_deref().is_some_and(|id| !file_ids.contains(id)) {
                return Err(field.into());
            }
        }
        Ok(())
    }

    fn find(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|provider| provider.id == id)
    }
}

// ---------------------------------------------------------------------------
// Changes.

/// A provider as a change gives it: no headers or query parameters, which
/// the plugin keeps as they are, and no key, which the change carries
/// beside it.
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
    },
    UpdateProvider {
        provider: ProviderInput,
        /// A new key; none keeps the current one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<Secret>,
        /// Removes the key.
        #[serde(default, rename = "clearKey", skip_serializing_if = "is_false")]
        clear_key: bool,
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
    },
    SetProvider {
        id: String,
    },
    SetProfile {
        name: String,
    },
}

/// The file a change goes to.
#[derive(Debug, Clone, Copy)]
enum Target {
    Providers,
    Model,
    Provider,
    Profile,
}

impl ProviderChange {
    fn target(&self) -> Target {
        match self {
            Self::AddProvider { .. }
            | Self::UpdateProvider { .. }
            | Self::RemoveProvider { .. }
            | Self::SetProviderEnabled { .. } => Target::Providers,
            Self::SetModel { .. } => Target::Model,
            Self::SetProvider { .. } => Target::Provider,
            Self::SetProfile { .. } => Target::Profile,
        }
    }

    /// Checks the change's own fields; a bad endpoint and a bad key have
    /// their own codes. Where Lithe keeps the list, a provider has an
    /// endpoint and may name a model; elsewhere it names none.
    fn check(&self, kept_by: ListKeptBy) -> Result<(), CoreError> {
        let (key, clear_key) = match self {
            Self::AddProvider { key, .. } => (key.as_ref(), false),
            Self::UpdateProvider { key, clear_key, .. } => (key.as_ref(), *clear_key),
            _ => (None, false),
        };
        if key.is_some_and(|key| !key.is_valid()) {
            return Err(invalid_key());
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
            Self::SetModel { model } => check_name(model, "model"),
            Self::SetProfile { name } => check_name(name, "name"),
        };
        fields.map_err(|field| invalid_change(&format!("The change's {field} is invalid.")))
    }

    /// Refuses a change the current snapshot rules out, before the plugin
    /// is asked. `saved` is the list Lithe keeps, empty where the CLI keeps
    /// it.
    fn check_against(
        &self,
        snapshot: &ProvidersSnapshot,
        kept_by: ListKeptBy,
        saved: &[SavedProvider],
    ) -> Result<(), CoreError> {
        let changeable = |id: &str| -> Result<&Provider, CoreError> {
            let provider = snapshot.find(id).ok_or_else(unknown_provider)?;
            if provider.built_in {
                return Err(built_in_provider());
            }
            Ok(provider)
        };
        // A value an environment variable sets would hide the file's.
        let overridden = |source: Option<&Source>| {
            if source.is_some_and(|source| source.layer == Layer::Environment) {
                Err(refusal(
                    ErrorCode::NotSupported,
                    "agentProviders.overridden",
                    "An environment variable sets this, so changing the file would not take effect.",
                ))
            } else {
                Ok(())
            }
        };
        if kept_by == ListKeptBy::Lithe {
            if let Some(checked) = self.check_against_saved(snapshot, saved) {
                return checked;
            }
        }
        match self {
            Self::AddProvider { provider, .. } => {
                if snapshot.find(&provider.id).is_some() {
                    return Err(provider_exists());
                }
            }
            Self::UpdateProvider { provider, .. } => {
                changeable(&provider.id)?;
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
            Self::SetModel { .. } => {
                overridden(snapshot.model.as_ref().and_then(|m| m.source.as_ref()))?;
            }
            Self::SetProvider { id } => {
                if !saved.iter().any(|provider| provider.id == *id) {
                    snapshot.find(id).ok_or_else(unknown_provider)?;
                }
                overridden(snapshot.provider.as_ref().and_then(|p| p.source.as_ref()))?;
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
                overridden(snapshot.profile.as_ref().and_then(|p| p.source.as_ref()))?;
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
            Self::AddProvider { provider, key } => after.push(provider.saved(key.is_some())),
            Self::UpdateProvider {
                provider,
                key,
                clear_key,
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

    /// Whether a re-read staged copy holds the change. `saved` is the list
    /// Lithe keeps after the change, none where the CLI keeps it.
    fn shows_in(&self, snapshot: &ProvidersSnapshot, saved: Option<&[SavedProvider]>) -> bool {
        let key_shows = |found: &Provider, key: &Option<Secret>, clear_key: bool| {
            (key.is_none() || found.key_set) && (!clear_key || !found.key_set)
        };
        if let Some(saved) = saved {
            return match self {
                // A saved provider that is not in use has nothing in the
                // configuration to show.
                Self::AddProvider { .. } | Self::RemoveProvider { .. } => true,
                Self::UpdateProvider {
                    provider,
                    key,
                    clear_key,
                } => active_saved(snapshot, saved).is_some_and(|active| {
                    active.id == provider.id
                        && current_provider(snapshot)
                            .is_some_and(|found| key_shows(found, key, *clear_key))
                }),
                Self::SetProvider { id } if saved.iter().any(|provider| provider.id == *id) => {
                    active_saved(snapshot, saved).is_some_and(|active| active.id == *id)
                }
                _ => self.shows_in(snapshot, None),
            };
        }
        match self {
            Self::AddProvider { provider, key } => snapshot
                .find(&provider.id)
                .is_some_and(|found| provider.is_in(found) && key_shows(found, key, false)),
            Self::UpdateProvider {
                provider,
                key,
                clear_key,
            } => snapshot
                .find(&provider.id)
                .is_some_and(|found| provider.is_in(found) && key_shows(found, key, *clear_key)),
            Self::RemoveProvider { id } => snapshot.find(id).is_none(),
            Self::SetProviderEnabled { id, enabled } => snapshot
                .find(id)
                .is_some_and(|found| found.enabled == Some(*enabled)),
            Self::SetModel { model } => snapshot.model.as_ref().is_some_and(|m| m.id == *model),
            Self::SetProvider { id } => snapshot.provider.as_ref().is_some_and(|p| p.id == *id),
            Self::SetProfile { name } => snapshot.profile.as_ref().is_some_and(|p| p.name == *name),
        }
    }
}

/// The provider the configuration currently uses, as the plugin listed it.
fn current_provider(snapshot: &ProvidersSnapshot) -> Option<&Provider> {
    snapshot
        .provider
        .as_ref()
        .and_then(|current| snapshot.find(&current.id))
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
fn list_view(view: &mut Value, snapshot: &ProvidersSnapshot, saved: Option<&[SavedProvider]>) {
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
    }
    let Some(saved) = saved else {
        return;
    };
    let listed: Vec<Value> = saved
        .iter()
        .filter(|provider| active.is_none_or(|active| active.id != provider.id))
        .map(|provider| {
            let mut entry = json!(provider);
            entry["saved"] = json!(true);
            entry["origin"] = json!("lithe");
            entry
        })
        .collect();
    match view.get_mut("providers") {
        Some(Value::Array(providers)) => providers.extend(listed),
        _ => view["providers"] = json!(listed),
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RestoreRequest {
    agent: String,
    #[serde(default)]
    discard_later_changes: bool,
}

/// No `Debug`: `change` may carry a key.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplyRequest {
    agent: String,
    change: Value,
}

impl Library {
    /// `agentProviders.read`: each agent that declares providers (or the one
    /// `agent` names) with its model, providers, profiles and account label.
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
            None => runtime
                .catalog
                .configurable()
                .into_iter()
                .filter(|agent| declaration(agent).is_some())
                .collect(),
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
                });
                if !agent.may_configure {
                    return entry;
                }
                let paths = agent_paths(&config, configuration);
                entry["files"] = json!(files_param(&paths.files));
                if let Some(backup) = backups::status(&config, &agent.record_key(), &paths.files) {
                    entry["backup"] = json!({
                        "savedAtMs": backup.saved_at_ms,
                        "modifiedSince": backup.modified_since,
                    });
                }
                let read =
                    read_providers(&*runtime.link, agent, configuration, declared, &paths.files)
                        .and_then(|snapshot| match declared.list_kept_by {
                            ListKeptBy::Lithe => saved::load(&config, &agent.record_key())
                                .map(|saved| (snapshot, Some(saved))),
                            ListKeptBy::Cli => Ok((snapshot, None)),
                        });
                match read {
                    Ok((snapshot, saved)) => {
                        let mut view = snapshot_view(&snapshot, &paths.files);
                        list_view(&mut view, &snapshot, saved.as_deref());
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
        require_user()?;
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
        let outcome = self.apply_providers_checked(runtime, &agent, &op, request.change);
        match &outcome {
            Ok(changed) => log(
                "agent.providers.change_applied",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    ("change", json!(op)),
                    ("changed", json!(changed)),
                    ("duration_ms", json!(elapsed_ms(started))),
                ],
            ),
            Err(error) => log(
                "agent.providers.change_failed",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    ("change", json!(op)),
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
        outcome.map(|changed| json!({ "changed": changed }))
    }

    fn apply_providers_checked(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        op: &str,
        change: Value,
    ) -> Result<bool, CoreError> {
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        if op == "invalid" {
            return Err(invalid_change(
                "A change's op is one of addProvider, updateProvider, removeProvider, setProviderEnabled, setModel, setProvider or setProfile.",
            ));
        }
        if declared.edit.is_none() || !declared.operations.iter().any(|declared| declared == op) {
            return Err(refusal(
                ErrorCode::NotSupported,
                "agentProviders.unsupportedOperation",
                "The agent plugin does not declare this change.",
            ));
        }
        let change: ProviderChange = serde_json::from_value(change)
            .map_err(|_| invalid_change("The change does not have the fields its op takes."))?;
        let kept_by = declared.list_kept_by;
        change.check(kept_by)?;

        let config = self.config()?;
        let paths = agent_paths(&config, configuration);
        let link = &*runtime.link;
        let agent_key = agent.record_key();
        let snapshot = read_providers(link, agent, configuration, declared, &paths.files)?;
        let saved_before = match kept_by {
            ListKeptBy::Lithe => Some(saved::load(&config, &agent_key)?),
            ListKeptBy::Cli => None,
        };
        change.check_against(
            &snapshot,
            kept_by,
            saved_before.as_deref().unwrap_or_default(),
        )?;
        let Some(saved_before) = saved_before else {
            let params = json!(change);
            return self.edit_providers(
                runtime, agent, &config, &paths, &snapshot, &change, params, None,
            );
        };

        // Lithe keeps the list: the saved providers change first, and go
        // back as they were when the plugin's part fails.
        let saved_after = change.saved_after(&saved_before);
        let mut params = json!(change);
        let calls_plugin = match &change {
            ProviderChange::AddProvider { key, .. } => key.is_some(),
            ProviderChange::UpdateProvider {
                provider,
                key,
                clear_key,
            } => {
                let active = active_saved(&snapshot, &saved_before)
                    .is_some_and(|active| active.id == provider.id);
                params["active"] = json!(active);
                key.is_some() || *clear_key || active
            }
            ProviderChange::SetProvider { id } => {
                if let Some(chosen) = saved_before.iter().find(|provider| provider.id == *id) {
                    let mut definition = json!(chosen);
                    if let Value::Object(fields) = &mut definition {
                        fields.remove("keySet");
                    }
                    params["provider"] = definition;
                }
                true
            }
            _ => true,
        };
        let listed = saved_after != saved_before;
        if listed {
            let _writing = self.lock_writing();
            saved::store(&config, &agent_key, saved_after.clone())?;
        }
        let edited = if calls_plugin {
            self.edit_providers(
                runtime,
                agent,
                &config,
                &paths,
                &snapshot,
                &change,
                params,
                Some(&saved_after),
            )
        } else {
            Ok(false)
        };
        if edited.is_err() && listed {
            let _writing = self.lock_writing();
            // The plugin's refusal is what the user needs to see; a list
            // that cannot be put back reads as it was written.
            let _ = saved::store(&config, &agent_key, saved_before);
        }
        edited.map(|changed| changed || listed)
    }

    /// Hands `change` (as `params`, which may carry more than the change)
    /// to the plugin's `edit` on a staged copy of the change's target file,
    /// and writes the copy when a re-read shows the change. `saved` is the
    /// list Lithe keeps after the change, none where the CLI keeps it.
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
        saved: Option<&[SavedProvider]>,
    ) -> Result<bool, CoreError> {
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let edit = declared.edit.as_deref().ok_or_else(not_declared)?;
        let link = &*runtime.link;
        let target = match change.target() {
            Target::Providers => snapshot.targets.providers.as_deref(),
            Target::Model => snapshot.targets.model.as_deref(),
            Target::Provider => snapshot.targets.provider.as_deref(),
            Target::Profile => snapshot.targets.profile.as_deref(),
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

        let edit_file = |staging: &Path, exists: bool| -> Result<bool, CoreError> {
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
        let shows_change = |staging: &Path| -> Result<(), CoreError> {
            let staged_files = with_staged(&paths.files, &target_id, staging);
            let staged = read_providers(link, agent, configuration, declared, &staged_files)?;
            if change.shows_in(&staged, saved) {
                Ok(())
            } else {
                Err(refusal(
                    ErrorCode::ParseFailed,
                    "agentProviders.editNotApplied",
                    "The agent plugin's edit did not make the change.",
                ))
            }
        };
        let agent_key = agent.record_key();
        self.edit_staged(
            config,
            &target_path,
            Some((&agent_key, &target_id)),
            edit_file,
            shows_change,
        )
    }

    /// `agentProviders.restore`: puts the agent's files back as they were
    /// before Lithe's first change since the last restore. Refuses when a
    /// file changed after Lithe's last write, unless `discardLaterChanges`.
    pub fn restore_providers(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        require_user()?;
        let request: RestoreRequest = crate::decode(payload)?;
        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let outcome = (|| {
            let (configuration, _) = declaration(&agent).ok_or_else(not_declared)?;
            let config = self.config()?;
            let paths = agent_paths(&config, configuration);
            let _writing = self.lock_writing();
            backups::restore(
                &config,
                &agent.record_key(),
                &paths.files,
                request.discard_later_changes,
            )
            .map_err(|refused| backups::restore_error(&refused))
        })();
        match &outcome {
            Ok(files) => log(
                "agent.providers.restore_applied",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    ("files", json!(files)),
                    ("discarded", json!(request.discard_later_changes)),
                    ("duration_ms", json!(elapsed_ms(started))),
                ],
            ),
            Err(error) => log(
                "agent.providers.restore_failed",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    (
                        "reason",
                        json!(error
                            .details
                            .as_deref()
                            .unwrap_or("agentProviders.restoreFailed")),
                    ),
                    ("duration_ms", json!(elapsed_ms(started))),
                ],
            ),
        }
        outcome.map(|_| json!({ "restored": true }))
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
