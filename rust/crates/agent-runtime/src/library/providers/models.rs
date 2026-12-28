//! Which listed models Lithe's pickers show for each agent
//! (`agentProviders.showModels`), which models of Lithe's global provider
//! list each agent offers (`agentProviders.activateGlobalModels`), and an
//! agent's model settings as one group (`agentProviders.readModelSettings`
//! and `agentProviders.applyModelSettings`).
//!
//! A plugin may list the models an agent offers in its providers `read`
//! answer. Core keeps the models the user hid, in `models.json` in the
//! library directory, owner-only: one entry per agent record key with the
//! IDs hidden, in the order they were hidden. Every listed model the user did
//! not hide is shown, so a model the plugin adds later is shown, and a hidden
//! model the plugin stops listing keeps its record for when it comes back.
//! A change drops the oldest records of models no longer listed once an
//! agent has more than [`MAX_HIDDEN`]. The file lives as long as the library
//! directory and holds no secret.
//!
//! A plugin that declares `setModelMenu` writes the shown models into the
//! CLI's own model menu: Core saves the switches, then hands the plugin's
//! `edit` the shown models through a staged copy, and puts the switches back
//! when the edit fails. Without it, the switches change only Lithe's pickers.
//!
//! Core remembers the model IDs each agent's plugin last listed, in memory
//! ([`Catalogs`]), so a switch the user flips is checked without asking the
//! plugin again; a plugin that writes the menu is always read again. It
//! remembers their context windows too, which the session records use to
//! tell how full a call's context was.
//!
//! A model of Lithe's global provider list is offered to an agent only once
//! the user activates it for that agent: the same file keeps, per agent, the
//! activated `"<providerId>/<modelId>"` keys in the order they were
//! activated. A plugin that declares `setProviderModels` also gets them
//! written into the CLI's own entry of the provider (`activate` module).

use super::super::{
    agent_paths, check_name, configurable_agent, ensure_private_directory, read_bounded,
    require_user, unreadable_file, user_action_required, write_failed, write_replacing, Config,
    Library, MAX_LIBRARY_FILE_BYTES,
};
use super::{
    check_level_value, check_model_ids, declaration, global, global::check_model_id,
    invalid_change, is_provider_id, log_change, not_declared, prepared_change, unknown_model,
    writes_model_menu, Applied, Named, ProviderChange, ProvidersSnapshot,
};
use crate::catalog::CatalogAgent;
use crate::Runtime;
use lithe_protocol::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

const MODELS_FILE: &str = "models.json";
/// Most hidden built-in models Core keeps for one agent.
pub(in crate::library) const MAX_HIDDEN: usize = 1024;
/// Most global provider models one agent has activated.
pub(super) const MAX_ACTIVE_GLOBAL: usize = 1024;

// ---------------------------------------------------------------------------
// The switches Core keeps.

/// One agent's model-visibility switches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentModels {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) hidden: Vec<String>,
    /// The old exclusion list is not an opt-in. Drop it on the next write.
    #[serde(default, skip_serializing)]
    hidden_global: Vec<String>,
    /// Only explicit renames can make an agent entry differ from the global ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) global_entries: BTreeMap<String, String>,
    /// Global provider models activated for this agent, in the order they
    /// were activated, each `"<providerId>/<modelId>"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) active_global: Vec<String>,
    /// Whether the agent's built-in models are hidden in Lithe's pickers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) hide_builtin: bool,
}

impl AgentModels {
    fn is_empty(&self) -> bool {
        self.hidden.is_empty()
            && self.active_global.is_empty()
            && self.global_entries.is_empty()
            && !self.hide_builtin
    }

    pub(super) fn entry_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.global_entries.get(id).map_or(id, String::as_str)
    }

    pub(super) fn check_activation(&self, id: &str) -> Result<(), CoreError> {
        if self
            .global_entries
            .iter()
            .any(|(owner, entry)| owner != id && entry == id)
        {
            return Err(super::provider_exists());
        }
        if self.active_global.len() > MAX_ACTIVE_GLOBAL {
            return Err(invalid_change(&format!(
                "An agent has at most {MAX_ACTIVE_GLOBAL} activated global models."
            )));
        }
        Ok(())
    }

    /// The model IDs activated for `provider_id`, in the order they were
    /// activated.
    pub(super) fn active_of<'a>(&'a self, provider_id: &'a str) -> impl Iterator<Item = &'a str> {
        self.active_global.iter().filter_map(move |key| {
            key.split_once('/')
                .filter(|(provider, _)| *provider == provider_id)
                .map(|(_, model)| model)
        })
    }

    /// The IDs of the providers whose global models include `model_id`, in
    /// the order they were activated.
    pub(super) fn providers_of<'a>(&'a self, model_id: &'a str) -> impl Iterator<Item = &'a str> {
        self.active_global.iter().filter_map(move |key| {
            key.split_once('/')
                .filter(|(_, model)| *model == model_id)
                .map(|(provider, _)| provider)
        })
    }
}

/// The key a global provider model is activated under.
pub(super) fn global_model_key(provider_id: &str, model_id: &str) -> String {
    format!("{provider_id}/{model_id}")
}

pub(super) fn check_global_model_keys(
    keys: &[String],
    field: &str,
    max: usize,
) -> Result<(), String> {
    if keys.len() > max {
        return Err(field.to_string());
    }
    let mut seen = BTreeSet::new();
    for key in keys {
        let Some((provider_id, model_id)) = key.split_once('/') else {
            return Err(field.to_string());
        };
        if !is_provider_id(provider_id) {
            return Err(field.to_string());
        }
        check_model_id(model_id, field)?;
        if !seen.insert(key.as_str()) {
            return Err(field.to_string());
        }
    }
    Ok(())
}

/// The whole file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    agents: BTreeMap<String, AgentModels>,
}

fn read_file(config: &Config) -> Result<ModelsFile, CoreError> {
    let bytes = read_bounded(&config.directory.join(MODELS_FILE), MAX_LIBRARY_FILE_BYTES)
        .map_err(|_| unreadable_file())?;
    match bytes {
        None => Ok(ModelsFile::default()),
        Some(bytes) => serde_json::from_slice::<ModelsFile>(&bytes)
            .ok()
            .filter(|file| {
                file.version == 0
                    && file.agents.values().all(|agent| {
                        check_model_ids(&agent.hidden, "hidden", MAX_HIDDEN).is_ok()
                            && agent
                                .global_entries
                                .iter()
                                .all(|(id, entry)| is_provider_id(id) && is_provider_id(entry))
                            && check_global_model_keys(
                                &agent.active_global,
                                "activeGlobal",
                                MAX_ACTIVE_GLOBAL,
                            )
                            .is_ok()
                    })
            })
            .ok_or_else(unreadable_file),
    }
}

/// All visibility switches Core keeps for the agent.
pub(super) fn state(config: &Config, agent_key: &str) -> Result<AgentModels, CoreError> {
    Ok(read_file(config)?
        .agents
        .remove(agent_key)
        .unwrap_or_default())
}

/// The models the user hid for the agent, in the order they were hidden.
pub(super) fn hidden(config: &Config, agent_key: &str) -> Result<Vec<String>, CoreError> {
    Ok(state(config, agent_key)?.hidden)
}

/// Replaces the agent's visibility state; an empty state removes its entry.
pub(super) fn store_state(
    config: &Config,
    agent_key: &str,
    entry: AgentModels,
) -> Result<(), CoreError> {
    let mut file = read_file(config)?;
    if entry.is_empty() {
        file.agents.remove(agent_key);
    } else {
        file.agents.insert(agent_key.to_string(), entry);
    }
    write_file(config, &file)
}

/// The caller holds the library write lock. Save the original switches for
/// rollback if the provider list cannot be committed.
pub(super) fn rename_provider(
    config: &Config,
    old: &str,
    new: &str,
    commit: impl FnOnce() -> Result<(), CoreError>,
) -> Result<(), CoreError> {
    let original = read_file(config)?;
    let mut file = original.clone();
    let mut changed = false;
    for state in file.agents.values_mut() {
        if state.active_of(old).next().is_none() && !state.global_entries.contains_key(old) {
            continue;
        }
        let entry = state
            .global_entries
            .remove(old)
            .unwrap_or_else(|| old.to_string());
        if state.global_entries.contains_key(new)
            || state.global_entries.values().any(|id| id == new)
        {
            return Err(super::provider_exists());
        }
        if entry != new {
            state.global_entries.insert(new.to_string(), entry);
        }
        let mut seen = BTreeSet::new();
        state.active_global.retain_mut(|key| {
            if let Some((id, model)) = key.split_once('/') {
                if id == old {
                    *key = global_model_key(new, model);
                }
            }
            seen.insert(key.clone())
        });
        changed = true;
    }
    if !changed {
        return commit();
    }
    write_file(config, &file)?;
    if let Err(error) = commit() {
        write_file(config, &original)?;
        return Err(error);
    }
    Ok(())
}

fn write_file(config: &Config, file: &ModelsFile) -> Result<(), CoreError> {
    ensure_private_directory(&config.directory)?;
    let bytes = serde_json::to_vec_pretty(file).map_err(|_| write_failed())?;
    if bytes.len() as u64 > MAX_LIBRARY_FILE_BYTES {
        return Err(write_failed());
    }
    write_replacing(&config.directory.join(MODELS_FILE), &bytes).map_err(|_| write_failed())
}

/// Replaces the agent's hidden built-in models while preserving its global-model switches.
fn store(config: &Config, agent_key: &str, hidden: &[String]) -> Result<(), CoreError> {
    let mut entry = state(config, agent_key)?;
    entry.hidden = hidden.to_vec();
    store_state(config, agent_key, entry)
}

/// Keeps at most [`MAX_HIDDEN`] records, dropping the oldest of the models
/// the plugin no longer lists first. `listed` holds at most `MAX_MODELS`
/// IDs, fewer than `MAX_HIDDEN`, so this always fits.
fn pruned(mut hidden: Vec<String>, listed: &BTreeSet<&str>) -> Vec<String> {
    let mut excess = hidden.len().saturating_sub(MAX_HIDDEN);
    hidden.retain(|id| {
        let drop = excess > 0 && !listed.contains(id.as_str());
        if drop {
            excess -= 1;
        }
        !drop
    });
    hidden
}

/// Adds `shown` to each listed model and gives an `agentProviders.read` entry
/// the agent's activated global models (`activeGlobalModels`) and whether
/// its listed models are hidden as a whole (`hideBuiltinModels`).
pub(super) fn shown_view(view: &mut Value, entry: &AgentModels) {
    if let Some(Value::Array(models)) = view.get_mut("models") {
        for model in models.iter_mut() {
            let shown = model["id"]
                .as_str()
                .is_none_or(|id| !entry.hidden.iter().any(|hidden| hidden == id));
            model["shown"] = json!(shown);
        }
    }
    view["activeGlobalModels"] = json!(entry.active_global);
    if !entry.global_entries.is_empty() {
        view["globalEntries"] = json!(entry.global_entries);
    }
    if entry.hide_builtin {
        view["hideBuiltinModels"] = json!(true);
    }
}

// ---------------------------------------------------------------------------
// The models each plugin last listed.

/// The models each agent's plugin last listed, by agent record key, from
/// the last snapshot Core read for the agent itself (never from a staged
/// copy). At most one list of at most `MAX_MODELS` models per agent the
/// catalog has.
#[derive(Default)]
pub(in crate::library) struct Catalogs(Mutex<BTreeMap<String, Listed>>);

/// The IDs of the models one snapshot listed, and the context windows of
/// those that report one.
#[derive(Default)]
struct Listed {
    ids: Vec<String>,
    context_windows: BTreeMap<String, u64>,
}

impl Catalogs {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Listed>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers the models a snapshot of the agent lists.
    pub(super) fn remember(&self, agent_key: &str, snapshot: &ProvidersSnapshot) {
        let context_windows = snapshot
            .models
            .iter()
            .filter_map(|model| Some((model.id.clone(), model.context_window?)))
            .collect();
        self.lock().insert(
            agent_key.to_string(),
            Listed {
                ids: listed_ids(snapshot),
                context_windows,
            },
        );
    }

    /// Forgets the agents not in `keys`, such as those of a removed plugin.
    pub(super) fn retain(&self, keys: &BTreeSet<String>) {
        self.lock().retain(|key, _| keys.contains(key));
    }

    fn get(&self, agent_key: &str) -> Option<Vec<String>> {
        self.lock().get(agent_key).map(|listed| listed.ids.clone())
    }
}

impl Library {
    /// The context window in tokens of each model the agent's plugin last
    /// listed with one, by model ID; empty when Core has not read the
    /// agent's models in this run.
    pub(crate) fn context_windows(&self, agent_key: &str) -> BTreeMap<String, u64> {
        self.catalogs
            .lock()
            .get(agent_key)
            .map(|listed| listed.context_windows.clone())
            .unwrap_or_default()
    }
}

fn listed_ids(snapshot: &ProvidersSnapshot) -> Vec<String> {
    snapshot
        .models
        .iter()
        .map(|model| model.id.clone())
        .collect()
}

// ---------------------------------------------------------------------------
// The settings as one group.

/// An agent's model settings as one group: the models Lithe's pickers hide,
/// and the model, reasoning effort and speed the CLI uses, as
/// `agentProviders.readModelSettings` answers it and
/// `agentProviders.applyModelSettings` takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelSettings {
    /// Every record the agent keeps, also of models no longer listed.
    hidden: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    speed: Option<String>,
}

/// Model settings to apply as one group. A value left out stays as it is:
/// `agentProviders.applyModelSettings` always gives `hidden`, and a plan
/// gives only what it keeps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::library) struct ModelGroup {
    /// Every record the agent keeps; empty hides no model.
    pub hidden: Option<Vec<String>>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub speed: Option<String>,
    /// The provider a plan requires, even when only one other provider
    /// has activated a model with this ID (see [`activated_global_provider`]).
    pub global_provider: Option<String>,
}

impl From<ModelSettings> for ModelGroup {
    fn from(settings: ModelSettings) -> Self {
        Self {
            hidden: Some(settings.hidden),
            model: settings.model,
            effort: settings.effort,
            speed: settings.speed,
            global_provider: None,
        }
    }
}

impl ModelGroup {
    fn check(&self) -> Result<(), CoreError> {
        self.hidden
            .as_deref()
            .map_or(Ok(()), |hidden| {
                check_model_ids(hidden, "hidden", MAX_HIDDEN)
            })
            .and_then(|()| match &self.model {
                Some(model) => check_name(model, "model"),
                None => Ok(()),
            })
            .and_then(|()| check_level_value(self.effort.as_deref(), "effort"))
            .and_then(|()| check_level_value(self.speed.as_deref(), "speed"))
            .map_err(|field| invalid_change(&format!("The settings' {field} is invalid.")))
    }

    /// The changes that make the CLI use the group's model, effort and
    /// speed, in order: one `setModel` that carries the effort and speed
    /// that change with it, or a `setEffort` and a `setSpeed`. A value the
    /// group leaves out, or that is already in use, changes nothing.
    fn selection_changes(&self, snapshot: &ProvidersSnapshot) -> Vec<(&'static str, Value)> {
        let differs = |wanted: &Option<String>, now: Option<&str>| {
            wanted.clone().filter(|wanted| Some(wanted.as_str()) != now)
        };
        let model = differs(&self.model, snapshot.model.as_ref().map(|m| m.id.as_str()));
        let effort = differs(
            &self.effort,
            snapshot.effort.as_ref().map(|e| e.id.as_str()),
        );
        let speed = differs(&self.speed, snapshot.speed.as_ref().map(|s| s.id.as_str()));
        if let Some(model) = model {
            let change = ProviderChange::SetModel {
                model,
                effort,
                speed,
            };
            return vec![("setModel", json!(change))];
        }
        let mut changes = Vec::new();
        if let Some(effort) = effort {
            changes.push(("setEffort", json!(ProviderChange::SetEffort { effort })));
        }
        if let Some(speed) = speed {
            changes.push(("setSpeed", json!(ProviderChange::SetSpeed { speed })));
        }
        changes
    }
}

// ---------------------------------------------------------------------------
// Commands.

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShowRequest {
    agent: String,
    #[serde(default)]
    show: Vec<String>,
    #[serde(default)]
    hide: Vec<String>,
    #[serde(default)]
    hide_builtin: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsRequest {
    agent: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplySettingsRequest {
    agent: String,
    settings: ModelSettings,
}

impl Library {
    /// `agentProviders.showModels`: shows and hides listed models in Lithe's
    /// pickers, one by one or as a whole, and in the CLI's own menu when the
    /// plugin writes it.
    pub fn show_models(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        let request: ShowRequest = crate::decode(payload)?;
        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let outcome = self
            .show_models_checked(runtime, &agent, request)
            .map(|changed| Applied {
                changed,
                ..Applied::default()
            });
        log_change(&agent, "showModels", started, &outcome);
        outcome.map(|applied| applied.answer())
    }

    fn show_models_checked(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        request: ShowRequest,
    ) -> Result<bool, CoreError> {
        let ShowRequest {
            show,
            hide,
            hide_builtin,
            ..
        } = request;
        check_model_ids(&show, "show", super::MAX_MODELS)
            .and_then(|()| check_model_ids(&hide, "hide", super::MAX_MODELS))
            .map_err(|field| invalid_change(&format!("The change's {field} is invalid.")))?;
        let has_builtin = !show.is_empty() || !hide.is_empty();
        if !has_builtin && hide_builtin.is_none() {
            return Err(invalid_change(
                "A change shows or hides at least one model.",
            ));
        }
        if show.iter().any(|id| hide.contains(id)) {
            return Err(invalid_change("A change shows or hides a model, not both."));
        }
        let mut changed = false;
        if has_builtin {
            changed |= self.change_hidden(runtime, agent, |listed, mut hidden| {
                if show
                    .iter()
                    .chain(&hide)
                    .any(|id| !listed.contains(id.as_str()))
                {
                    return Err(unknown_model());
                }
                hidden.retain(|id| !show.contains(id));
                for id in hide {
                    if !hidden.contains(&id) {
                        hidden.push(id);
                    }
                }
                Ok(pruned(hidden, listed))
            })?;
        }
        if let Some(hide_flag) = hide_builtin {
            let _ = declaration(agent).ok_or_else(not_declared)?;
            let config = self.config()?;
            let key = agent.record_key();
            let _writing = self.lock_writing();
            let mut entry = state(&config, &key)?;
            if entry.hide_builtin != hide_flag {
                entry.hide_builtin = hide_flag;
                store_state(&config, &key, entry)?;
                changed = true;
            }
        }
        Ok(changed)
    }

    /// Replaces the agent's hidden models with what `change` makes of them,
    /// given the listed model IDs, and has the CLI's menu follow when the
    /// plugin writes it. Answers whether anything changed.
    fn change_hidden(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        change: impl FnOnce(&BTreeSet<&str>, Vec<String>) -> Result<Vec<String>, CoreError>,
    ) -> Result<bool, CoreError> {
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let config = self.config()?;
        let paths = agent_paths(&config, configuration);
        let key = agent.record_key();
        // The menu is written from the configuration as it is now.
        let snapshot = if writes_model_menu(declared) {
            Some(self.read_and_remember(runtime, agent, &paths)?)
        } else {
            None
        };
        let ids = match (&snapshot, self.catalogs.get(&key)) {
            (Some(snapshot), _) => listed_ids(snapshot),
            (None, Some(ids)) => ids,
            (None, None) => listed_ids(&self.read_and_remember(runtime, agent, &paths)?),
        };
        let listed: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        let (before, after) = {
            let _writing = self.lock_writing();
            let before = hidden(&config, &key)?;
            let after = change(&listed, before.clone())?;
            if after != before {
                store(&config, &key, &after)?;
            }
            (before, after)
        };
        let saved = after != before;
        let Some(snapshot) = snapshot else {
            return Ok(saved);
        };
        let shown: Vec<String> = ids
            .iter()
            .filter(|id| !after.contains(id))
            .cloned()
            .collect();
        let in_menu: Option<BTreeSet<&String>> = snapshot
            .model_menu
            .as_ref()
            .map(|menu| menu.iter().collect());
        if in_menu == Some(shown.iter().collect()) {
            return Ok(saved);
        }
        let menu = ProviderChange::SetModelMenu { models: shown };
        let edited = self.edit_providers(
            runtime,
            agent,
            &config,
            &paths,
            &snapshot,
            &menu,
            json!(menu),
            None,
            None,
            &mut super::Changes::default(),
        );
        if edited.is_err() && saved {
            let _writing = self.lock_writing();
            // The plugin's refusal is what the user needs to see; switches
            // that cannot be put back read as the user just set them.
            // log-exempt: Same failure already recorded: this put-back follows the menu edit failure returned below, which the command logs as agent.providers.change_failed and the request trace records; switches it cannot put back stay as the user set them, and Lithe's pickers show them.
            let _ = store(&config, &key, &before);
        }
        edited.map(|changed| changed || saved)
    }

    /// `agentProviders.readModelSettings`: the agent's switches and the
    /// model, effort and speed it uses, as one group.
    pub fn read_model_settings(
        &self,
        runtime: &Runtime,
        payload: Value,
    ) -> Result<Value, CoreError> {
        let request: SettingsRequest = crate::decode(payload)?;
        let agent = configurable_agent(runtime, &request.agent)?;
        let (configuration, _) = declaration(&agent).ok_or_else(not_declared)?;
        let config = self.config()?;
        let paths = agent_paths(&config, configuration);
        let snapshot = self.read_and_remember(runtime, &agent, &paths)?;
        let settings = ModelSettings {
            hidden: hidden(&config, &agent.record_key())?,
            model: snapshot.model.map(|model| model.id),
            effort: snapshot.effort.map(|effort| effort.id),
            speed: snapshot.speed.map(|speed| speed.id),
        };
        Ok(json!({ "settings": settings }))
    }

    /// `agentProviders.applyModelSettings`: makes the agent use the
    /// settings' model, effort and speed, then replaces its switches.
    pub fn apply_model_settings(
        &self,
        runtime: &Runtime,
        payload: Value,
    ) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        let request: ApplySettingsRequest = crate::decode(payload)?;
        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let outcome = self.apply_model_group(runtime, &agent, request.settings.into());
        log_change(&agent, "applyModelSettings", started, &outcome);
        outcome.map(|applied| applied.answer())
    }

    /// Applies `group`: every model, effort and speed change is checked
    /// before the first is made, so a refused one leaves the configuration
    /// as it was; then the changes are made, and the hidden models replaced
    /// when the group gives them.
    pub(in crate::library) fn apply_model_group(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        group: ModelGroup,
    ) -> Result<Applied, CoreError> {
        group.check()?;
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let config = self.config()?;
        let paths = agent_paths(&config, configuration);
        let snapshot = self.read_and_remember(runtime, agent, &paths)?;
        let mut applied = Applied::default();
        // A model the plugin does not list may still be one of Lithe's
        // global provider models, which the user activated for the agent:
        // that one is written as `agentProviders.useGlobalModel` writes it,
        // out of the global list, which is what says the agent can use it.
        // A model of neither is refused by the changes below as before.
        let global = match group.model.as_deref() {
            Some(model) if snapshot.listed(model).is_none() => activated_global_provider(
                &config,
                &agent.record_key(),
                model,
                group.global_provider.as_deref(),
            )?,
            _ => None,
        };
        if let Some(provider_id) = global {
            // An effort or speed the group gives goes in the one `setModel`
            // the global selection writes; one already in use changes
            // nothing (see [`ModelGroup::selection_changes`]).
            let differs = |wanted: &Option<String>, now: Option<&str>| {
                wanted.clone().filter(|wanted| Some(wanted.as_str()) != now)
            };
            let selection = super::GlobalSelection {
                provider_id: &provider_id,
                model_id: group.model.as_deref().unwrap_or_default(),
                effort: differs(
                    &group.effort,
                    snapshot.effort.as_ref().map(|e| e.id.as_str()),
                ),
                speed: differs(&group.speed, snapshot.speed.as_ref().map(|s| s.id.as_str())),
            };
            let (made, _, _, _) = self.use_global_model_checked(runtime, agent, selection, None)?;
            applied.absorb(made);
        } else {
            // An effort or speed the settings give is the user's, also when it
            // is the one in use and so no change carries it: Core never
            // replaces it with the new model's default.
            let named = Named {
                effort: group.effort.is_some(),
                speed: group.speed.is_some(),
                ..Named::default()
            };
            // Every change is checked before the first is made, so a refused
            // one leaves the configuration as it was.
            let changes = group.selection_changes(&snapshot);
            for (op, change) in &changes {
                let mut prepared = prepared_change(declared, op, change.clone())?;
                // Checked as it will be made; the change below carries the
                // same defaults again and answers them.
                prepared.carry_defaults(&snapshot, declared, named);
                prepared.check_against(&snapshot, declared.list_kept_by, &[], false)?;
            }
            for (op, change) in changes {
                applied.absorb(self.apply_providers_checked(runtime, agent, op, change, named)?);
            }
        }
        if let Some(hidden) = group.hidden {
            applied.changed |= self.change_hidden(runtime, agent, |_, _| Ok(hidden))?;
        }
        Ok(applied)
    }
}

/// A plan's provider constrains the selection, including its retained CLI
/// ID after a rename. Without a provider, only an unambiguous match works.
fn activated_global_provider(
    config: &Config,
    agent_key: &str,
    model_id: &str,
    preferred: Option<&str>,
) -> Result<Option<String>, CoreError> {
    let active = state(config, agent_key)?;
    let mut candidates = active
        .providers_of(model_id)
        .filter(|id| preferred.is_none_or(|wanted| wanted == *id || wanted == active.entry_id(id)))
        .filter(|id| {
            global::find_provider(config, id)
                .is_ok_and(|provider| provider.enabled && provider.has_model(model_id))
        });
    let first = candidates.next();
    Ok(if candidates.next().is_none() {
        first.map(str::to_owned)
    } else {
        None
    })
}
