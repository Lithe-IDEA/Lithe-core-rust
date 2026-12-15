//! Lithe's own list of model providers (`aiProviders.*`), shared by every agent.
//!
//! A provider here is an address the user set up once: its name, its
//! protocol and endpoints, its accounts and the models it serves. Which
//! model an agent uses is a separate choice made on the agent's page; this
//! list only says what can be reached.
//!
//! The list is `ai-providers.json` in the agent library directory,
//! owner-only. It never holds a key: an account is an ID the host keeps the
//! key under, in its own store. An icon the user picked or fetched is a file
//! in `ai-provider-icons/`, checked to be an image Lithe draws.
//!
//! Only a request the user made changes the list. Reaching a provider over
//! the network is the host's: `ai.providerProbe.*` plans each request.

use super::super::{
    check_name, ensure_private_directory, leftover_kept, read_bounded, remove_leftover,
    require_user, unreadable_file, write_failed, write_owner_only, Check, Config, Leftover,
    Library, MAX_LIBRARY_FILE_BYTES,
};
use super::{is_probe_endpoint, is_provider_id, refusal, MAX_CONTEXT_WINDOW};
use crate::log;
use base64::Engine as _;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

const LIST_FILE: &str = "ai-providers.json";
const ICON_DIRECTORY: &str = "ai-provider-icons";
/// The image formats a stored icon may have, by their canonical name.
const ICON_FORMATS: [&str; 5] = ["png", "jpeg", "ico", "webp", "gif"];
/// Most characters of a provider ID an icon file name keeps for readability.
const MAX_ICON_NAME_PREFIX: usize = 32;
const MAX_LIST_PROVIDERS: usize = 256;
const MAX_ENDPOINTS: usize = 3;
const MAX_ACCOUNTS: usize = 32;
const MAX_PROVIDER_MODELS: usize = 4096;
const MAX_ICON_BYTES: usize = 256 * 1024;
/// The wire protocols Core plans requests for; see `ai.providerProbe.plan`.
const PROTOCOLS: [&str; 4] = [
    "responses",
    "chatCompletions",
    "anthropicMessages",
    "geminiGenerateContent",
];

pub(super) fn is_protocol(name: &str) -> bool {
    PROTOCOLS.contains(&name)
}

fn is_true(value: &bool) -> bool {
    *value
}

fn yes() -> bool {
    true
}

/// An address for one protocol other than the provider's main one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Endpoint {
    protocol: String,
    base_url: String,
}

/// One key the host keeps for the provider, under `(provider id, account id)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Account {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    /// The protocol this key is for; none means every protocol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
}

/// One model the provider serves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Model {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    context_window: Option<u64>,
    /// The protocol to reach this model with; none uses the provider's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
    /// Whether the user ticked it, so agent pickers offer it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    selected: bool,
}

/// How the provider is drawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Icon {
    /// One of the host's own icons, by name.
    Builtin { name: String },
    /// An image file `aiProviders.setIcon` saved; only that command sets it.
    File { format: String },
}

/// One provider of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListedProvider {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) base_url: String,
    pub(super) protocol: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub(super) enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    endpoints: Vec<Endpoint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    accounts: Vec<Account>,
    /// The account in use; required when there are accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<Icon>,
    /// Sends requests without checking the server's certificate.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    skip_tls_verify: bool,
    /// Whether "fetch models" replaces the list from the provider's own.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    fetch_models: bool,
    /// The model protocol detection and tests try.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trial_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    models: Vec<Model>,
}

impl ListedProvider {
    /// Returns the endpoint URL configured for `wire`, or `None` when the
    /// provider has no endpoint configured for that protocol.
    pub(super) fn endpoint_for(&self, wire: &str) -> Option<&str> {
        if self.protocol == wire {
            return Some(self.base_url.as_str());
        }
        self.endpoints
            .iter()
            .find(|ep| ep.protocol == wire)
            .map(|ep| ep.base_url.as_str())
    }

    /// Returns candidate base wire protocols for `model_id` in priority order.
    /// When `model_id` explicitly pins a protocol on this provider, only that
    /// protocol is returned; otherwise the provider's primary protocol comes
    /// first followed by its additional configured endpoints.
    pub(super) fn candidate_wires_for_model(&self, model_id: &str) -> Vec<&str> {
        if let Some(model) = self.models.iter().find(|m| m.id == model_id) {
            if let Some(proto) = model.protocol.as_deref() {
                return vec![proto];
            }
        }
        self.wires()
    }

    /// The wire protocols the provider serves: its primary protocol first,
    /// then those of its additional endpoints.
    pub(super) fn wires(&self) -> Vec<&str> {
        let mut wires = vec![self.protocol.as_str()];
        for ep in &self.endpoints {
            if !wires.contains(&ep.protocol.as_str()) {
                wires.push(ep.protocol.as_str());
            }
        }
        wires
    }

    /// Whether the provider lists a model with this ID.
    pub(super) fn has_model(&self, model_id: &str) -> bool {
        self.models.iter().any(|model| model.id == model_id)
    }

    /// The model with this ID as a `setProviderModels` lists it; only its
    /// ID when the provider no longer lists it.
    pub(super) fn provider_model(&self, model_id: &str) -> super::ProviderModel {
        let found = self.models.iter().find(|model| model.id == model_id);
        super::ProviderModel {
            id: model_id.to_string(),
            name: found.and_then(|model| model.name.clone()),
            context_window: found.and_then(|model| model.context_window),
        }
    }
}

/// The ID of a model of Lithe's global provider list.
///
/// A model of the list reaches an agent only by being written into the
/// agent's own configuration, where Core checks a model ID by the name rule
/// ([`check_name`]) and the CLI may hold any ID that rule takes. The global
/// list holds a model of the list by that rule and no whitespace, so that
/// every model `aiProviders.save` takes is one `agentProviders.*` can
/// select, write and read back, and one it could not is refused before the
/// user saves it.
pub(super) fn check_model_id(id: &str, field: &str) -> Check {
    check_name(id, field)?;
    if id.chars().any(char::is_whitespace) {
        return Err(field.to_string());
    }
    Ok(())
}

impl ListedProvider {
    /// Version zero also admitted up to 256 bytes before the CLI name limit.
    /// Keep those records editable, without accepting them in a new save.
    fn check(&self, stored: bool) -> Check {
        let check_id = |id: &str, field: &str| {
            if stored
                && !id.is_empty()
                && id.len() <= 256
                && !id.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Ok(());
            }
            check_model_id(id, field)
        };
        if !is_provider_id(&self.id) {
            return Err("id".into());
        }
        check_name(&self.name, "name")?;
        if !is_probe_endpoint(&self.base_url) {
            return Err("baseUrl".into());
        }
        if !is_protocol(&self.protocol) {
            return Err("protocol".into());
        }
        if self.endpoints.len() > MAX_ENDPOINTS {
            return Err("endpoints".into());
        }
        let mut protocols = BTreeSet::new();
        for (index, endpoint) in self.endpoints.iter().enumerate() {
            if !is_protocol(&endpoint.protocol)
                || endpoint.protocol == self.protocol
                || !protocols.insert(endpoint.protocol.as_str())
            {
                return Err(format!("endpoints[{index}].protocol"));
            }
            if !is_probe_endpoint(&endpoint.base_url) {
                return Err(format!("endpoints[{index}].baseUrl"));
            }
        }
        if self.accounts.len() > MAX_ACCOUNTS {
            return Err("accounts".into());
        }
        let mut accounts = BTreeSet::new();
        for (index, account) in self.accounts.iter().enumerate() {
            if !is_provider_id(&account.id) || !accounts.insert(account.id.as_str()) {
                return Err(format!("accounts[{index}].id"));
            }
            if let Some(label) = &account.label {
                check_name(label, &format!("accounts[{index}].label"))?;
            }
            if account.protocol.as_deref().is_some_and(|p| !is_protocol(p)) {
                return Err(format!("accounts[{index}].protocol"));
            }
        }
        match &self.active_account {
            Some(active) if !accounts.contains(active.as_str()) => {
                return Err("activeAccount".into())
            }
            None if !accounts.is_empty() => return Err("activeAccount".into()),
            _ => {}
        }
        match &self.icon {
            Some(Icon::Builtin { name }) if !is_provider_id(name) => return Err("icon".into()),
            Some(Icon::File { format }) if image_extension(format).is_none() => {
                return Err("icon".into())
            }
            _ => {}
        }
        if let Some(model) = &self.trial_model {
            check_id(model, "trialModel")?;
        }
        if self.models.len() > MAX_PROVIDER_MODELS {
            return Err("models".into());
        }
        let mut models = BTreeSet::new();
        for (index, model) in self.models.iter().enumerate() {
            let field = format!("models[{index}]");
            check_id(&model.id, &format!("{field}.id"))?;
            if !models.insert(model.id.as_str()) {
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
            if model.protocol.as_deref().is_some_and(|p| !is_protocol(p)) {
                return Err(format!("{field}.protocol"));
            }
        }
        Ok(())
    }
}

/// The whole file.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    providers: Vec<ListedProvider>,
}

// ---------------------------------------------------------------------------
// Icons.

/// The file extension of an image format Lithe draws; SVG is left out
/// because it can carry scripts.
fn image_extension(format: &str) -> Option<&'static str> {
    match format {
        "png" => Some("png"),
        "jpeg" => Some("jpg"),
        "ico" => Some("ico"),
        "webp" => Some("webp"),
        "gif" => Some("gif"),
        _ => None,
    }
}

/// The format the bytes start like, if Lithe draws it.
fn image_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpeg")
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        Some("ico")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else {
        None
    }
}

/// The file name an icon of `id` is stored under: a lowercase prefix of the ID for
/// readability, then a digest of the ID's bytes. The digest keeps two IDs that differ
/// only in case apart, since a case-insensitive volume would otherwise give them one
/// file, and the whole name is ASCII with no character a host refuses in a file name.
fn icon_file_name(id: &str, extension: &str) -> String {
    let prefix: String = id
        .chars()
        .take(MAX_ICON_NAME_PREFIX)
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let digest: String = Sha256::digest(id.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{prefix}-{digest}.{extension}")
}

/// The file of `id`'s icon at `format`. Saving, removing and setting a provider and
/// showing it all ask here, so they agree on one name per ID and format.
fn icon_path(config: &Config, id: &str, format: &str) -> Option<PathBuf> {
    let extension = image_extension(format)?;
    Some(
        config
            .directory
            .join(ICON_DIRECTORY)
            .join(icon_file_name(id, extension)),
    )
}

/// Removes the icon file of `id` at `format`, when there is one.
fn remove_format_icon(config: &Config, id: &str, format: &str) {
    if let Some(path) = icon_path(config, id, format) {
        remove_leftover(&path, Leftover::ProviderIcon);
    }
}

/// Removes every icon file of `id`, whatever its format.
fn remove_icons(config: &Config, id: &str) {
    for format in ICON_FORMATS {
        remove_format_icon(config, id, format);
    }
}

/// Removes every icon file of `id` but the one at `format`, which the list names.
fn remove_other_icons(config: &Config, id: &str, format: &str) {
    for other in ICON_FORMATS {
        if other != format {
            remove_format_icon(config, id, other);
        }
    }
}

// ---------------------------------------------------------------------------
// The file.

fn invalid_list() -> CoreError {
    refusal(
        ErrorCode::ParseFailed,
        "aiProviders.invalidFile",
        "Lithe's provider list could not be read.",
    )
}

pub(super) fn find_provider(config: &Config, id: &str) -> Result<ListedProvider, CoreError> {
    let file = read_list(config)?;
    file.providers
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(unknown_provider)
}

fn read_list(config: &Config) -> Result<ListFile, CoreError> {
    let bytes = read_bounded(&config.directory.join(LIST_FILE), MAX_LIBRARY_FILE_BYTES)
        .map_err(|_| unreadable_file())?;
    let Some(bytes) = bytes else {
        return Ok(ListFile::default());
    };
    let file: ListFile = serde_json::from_slice(&bytes).map_err(|_| invalid_list())?;
    if file.version != 0 || file.providers.iter().any(|p| p.check(true).is_err()) {
        return Err(invalid_list());
    }
    Ok(file)
}

fn write_list(config: &Config, file: &ListFile) -> Result<(), CoreError> {
    ensure_private_directory(&config.directory)?;
    let bytes = serde_json::to_vec_pretty(file).map_err(|_| write_failed())?;
    if bytes.len() as u64 > MAX_LIBRARY_FILE_BYTES {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "aiProviders.listTooLarge",
            "The provider list would be larger than Lithe reads back.",
        ));
    }
    write_owner_only(&config.directory.join(LIST_FILE), &bytes).map_err(|_| write_failed())
}

/// The list as the host shows it: each provider with the path of its icon
/// file, when it has one.
fn view(config: &Config, file: &ListFile) -> Value {
    let providers: Vec<Value> = file
        .providers
        .iter()
        .map(|provider| {
            let mut row = json!(provider);
            if let Some(Icon::File { format }) = &provider.icon {
                if let Some(path) = icon_path(config, &provider.id, format) {
                    row["iconPath"] = json!(path.to_string_lossy());
                }
            }
            row
        })
        .collect();
    json!({ "providers": providers })
}

fn refused_change() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "aiProviders.userActionRequired",
        "Only the user changes Lithe's provider list.",
    )
}

fn invalid_provider(field: &str) -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        format!("The provider breaks a rule at {field}."),
    )
    .with_details("aiProviders.invalidProvider")
}

fn unknown_provider() -> CoreError {
    refusal(
        ErrorCode::EntryNotFound,
        "aiProviders.unknownProvider",
        "Lithe's provider list has no provider with that ID.",
    )
}

fn decode<T: serde::de::DeserializeOwned>(payload: Value) -> Result<T, CoreError> {
    serde_json::from_value(payload).map_err(|_| {
        refusal(
            ErrorCode::InvalidRequest,
            "aiProviders.invalidPayload",
            "The request does not match the aiProviders command.",
        )
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaveRequest {
    provider: ListedProvider,
    /// The ID the provider had, when the user renamed it.
    #[serde(default)]
    previous_id: Option<String>,
}

/// Drops the `iconPath` a listed row carries from a save request, so the host can send
/// the row back whole. The path is derived from the stored icon format and ID and is
/// never read from a request; every other field a provider does not store still fails
/// [`decode`].
fn save_payload(mut payload: Value) -> Value {
    if let Some(provider) = payload.get_mut("provider").and_then(Value::as_object_mut) {
        provider.remove("iconPath");
    }
    payload
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IdRequest {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReorderRequest {
    ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IconRequest {
    id: String,
    /// The image, base64; none removes the icon file.
    #[serde(default)]
    data: Option<String>,
}

impl Library {
    /// `aiProviders.list`.
    pub(crate) fn list_ai_providers(&self) -> Result<Value, CoreError> {
        let config = self.config()?;
        Ok(view(&config, &read_list(&config)?))
    }

    /// `aiProviders.save`: adds a provider, or replaces the one with its ID
    /// (or `previousId`) in place.
    pub(crate) fn save_ai_provider(&self, payload: Value) -> Result<Value, CoreError> {
        require_user(refused_change)?;
        let request: SaveRequest = decode(save_payload(payload))?;
        let mut provider = request.provider;
        provider
            .check(false)
            .map_err(|field| invalid_provider(&field))?;
        let config = self.config()?;
        let _rename = request
            .previous_id
            .as_ref()
            .filter(|id| **id != provider.id)
            .map(|_| {
                self.renaming
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            });
        let _writing = self.lock_writing();
        let mut file = read_list(&config)?;
        let previous = request
            .previous_id
            .as_deref()
            .unwrap_or(&provider.id)
            .to_owned();
        let at = file.providers.iter().position(|p| p.id == previous);
        if request.previous_id.is_some() && at.is_none() {
            return Err(unknown_provider());
        }
        if file
            .providers
            .iter()
            .enumerate()
            .any(|(index, p)| p.id == provider.id && Some(index) != at)
        {
            return Err(refusal(
                ErrorCode::EntryExists,
                "aiProviders.duplicateId",
                "Another provider of the list has that ID.",
            ));
        }
        // Only `setIcon` puts a file in place; a save keeps the one there is.
        let kept_file = at.and_then(|index| match &file.providers[index].icon {
            Some(icon @ Icon::File { .. }) => Some(icon.clone()),
            _ => None,
        });
        if matches!(provider.icon, Some(Icon::File { .. })) {
            provider.icon = kept_file.clone();
        }
        let renamed = previous != provider.id;
        match at {
            Some(index) => file.providers[index] = provider.clone(),
            None if file.providers.len() >= MAX_LIST_PROVIDERS => {
                return Err(invalid_provider("providers"))
            }
            None => file.providers.push(provider.clone()),
        }
        let keeps = matches!(provider.icon, Some(Icon::File { .. }));
        // The icon file follows a kept icon to the new ID before the list names it, and
        // goes back when the list cannot be written, so the list never names a file an
        // interrupted save left behind.
        let moved = match &kept_file {
            Some(Icon::File { format }) if renamed && keeps => {
                let from = icon_path(&config, &previous, format);
                let to = icon_path(&config, &provider.id, format);
                match (from, to) {
                    (Some(from), Some(to)) if from.is_file() => {
                        // A file under the target name is one no provider names any more.
                        remove_icons(&config, &provider.id);
                        match fs::rename(&from, &to) {
                            Ok(()) => Some((from, to)),
                            Err(error) => {
                                leftover_kept(Leftover::ProviderIcon, &error);
                                None
                            }
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let committed = if renamed {
            super::models::rename_provider(&config, &previous, &provider.id, || {
                write_list(&config, &file)
            })
        } else {
            write_list(&config, &file)
        };
        if let Err(error) = committed {
            if let Some((from, to)) = moved {
                if let Err(error) = fs::rename(&to, &from) {
                    leftover_kept(Leftover::ProviderIcon, &error);
                }
            }
            return Err(error);
        }
        // Only a list that went in is what the host reads: an icon it no longer names
        // is removed now.
        if let Some(Icon::File { format }) = &kept_file {
            if !keeps {
                remove_icons(&config, &previous);
            } else if renamed {
                remove_other_icons(&config, &previous, format);
            }
        }
        log(
            "agent.providers.list_updated",
            [
                ("added", json!(at.is_none())),
                ("renamed", json!(renamed)),
                ("providers", json!(file.providers.len())),
            ],
        );
        Ok(view(&config, &file))
    }

    /// `aiProviders.remove`: removes a provider and its icon file. The host
    /// removes the keys of its accounts.
    pub(crate) fn remove_ai_provider(&self, payload: Value) -> Result<Value, CoreError> {
        require_user(refused_change)?;
        let request: IdRequest = decode(payload)?;
        let config = self.config()?;
        let _writing = self.lock_writing();
        let mut file = read_list(&config)?;
        let before = file.providers.len();
        file.providers.retain(|provider| provider.id != request.id);
        if file.providers.len() == before {
            return Err(unknown_provider());
        }
        write_list(&config, &file)?;
        remove_icons(&config, &request.id);
        Ok(view(&config, &file))
    }

    /// `aiProviders.reorder`: puts the list in the order of `ids`, which
    /// names every provider once.
    pub(crate) fn reorder_ai_providers(&self, payload: Value) -> Result<Value, CoreError> {
        require_user(refused_change)?;
        let request: ReorderRequest = decode(payload)?;
        let config = self.config()?;
        let _writing = self.lock_writing();
        let mut file = read_list(&config)?;
        let named: BTreeSet<&str> = request.ids.iter().map(String::as_str).collect();
        let listed: BTreeSet<&str> = file.providers.iter().map(|p| p.id.as_str()).collect();
        if named.len() != request.ids.len() || named != listed {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "aiProviders.invalidOrder",
                "A new order names every provider of the list once.",
            ));
        }
        let mut providers = std::mem::take(&mut file.providers);
        for id in &request.ids {
            if let Some(index) = providers.iter().position(|p| &p.id == id) {
                file.providers.push(providers.swap_remove(index));
            }
        }
        write_list(&config, &file)?;
        Ok(view(&config, &file))
    }

    /// `aiProviders.setIcon`: saves the image the user picked or fetched as
    /// the provider's icon, or removes it.
    pub(crate) fn set_ai_provider_icon(&self, payload: Value) -> Result<Value, CoreError> {
        require_user(refused_change)?;
        let request: IconRequest = decode(payload)?;
        let image =
            match &request.data {
                None => None,
                Some(data) => {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .ok()
                        .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_ICON_BYTES);
                    let format = bytes.as_deref().and_then(image_format);
                    match (bytes, format) {
                        (Some(bytes), Some(format)) => Some((bytes, format)),
                        _ => return Err(refusal(
                            ErrorCode::InvalidRequest,
                            "aiProviders.invalidIcon",
                            "An icon is a PNG, JPEG, ICO, WebP or GIF image of at most 256 KiB.",
                        )),
                    }
                }
            };
        let config = self.config()?;
        let _writing = self.lock_writing();
        let mut file = read_list(&config)?;
        let position = file
            .providers
            .iter()
            .position(|provider| provider.id == request.id)
            .ok_or_else(unknown_provider)?;
        let previous = match &file.providers[position].icon {
            Some(Icon::File { format }) => Some(format.clone()),
            _ => None,
        };
        // The new image is written before the list names it, staged next to its target
        // by `write_owner_only`, and the icon the list names stays until the list goes
        // in: a write that fails loses neither the list nor the icon it points at.
        let icon = match image {
            None => None,
            Some((bytes, format)) => {
                let directory = config.directory.join(ICON_DIRECTORY);
                ensure_private_directory(&directory)?;
                let path = icon_path(&config, &request.id, format).ok_or_else(write_failed)?;
                write_owner_only(&path, &bytes).map_err(|_| write_failed())?;
                Some(Icon::File {
                    format: format.to_string(),
                })
            }
        };
        file.providers[position].icon = icon.clone();
        if let Err(error) = write_list(&config, &file) {
            // The unchanged list names no new file; the one this call wrote is not a
            // replacement of the icon it names, so it is not left behind.
            if let Some(Icon::File { format }) = &icon {
                if previous.as_deref() != Some(format.as_str()) {
                    remove_format_icon(&config, &request.id, format);
                }
            }
            return Err(error);
        }
        // The list is what the host reads, so only now are the files it no longer
        // names removed.
        match &icon {
            Some(Icon::File { format }) => remove_other_icons(&config, &request.id, format),
            _ => remove_icons(&config, &request.id),
        }
        Ok(view(&config, &file))
    }
}

/// The name `aiProviders.*` stores the icon of `id` at `format` under.
#[cfg(test)]
pub(crate) fn icon_file_name_for_test(id: &str, format: &str) -> Option<String> {
    image_extension(format).map(|extension| icon_file_name(id, extension))
}
