//! `agentProviders.activateGlobalModels`: which models of Lithe's global
//! provider list (`aiProviders.*`) an agent offers.
//!
//! Lithe keeps the activated models per agent in `models.json` (see the
//! `models` module). An agent's model picker lists its own models and the
//! global models activated for it; `agentProviders.useGlobalModel` then
//! writes the one the user picks into the CLI's configuration.
//!
//! Where the CLI keeps the list of providers and its plugin declares
//! `setProviderModels`, the CLI's own entry of the global provider follows
//! the activated models too, so the CLI's own model switch offers them:
//! Core adds or updates the entry over one wire protocol the agent has a
//! preset for, and writes the activated models that protocol reaches into
//! it. A model pinned to another protocol stays activated in Lithe only,
//! until the user picks it. Deactivating every model empties the entry's
//! list and keeps the entry itself, which the user may have changed.

use super::super::{
    agent_paths, configurable_agent, require_user, user_action_required, AgentPaths, Library,
};
use super::global::{self, ListedProvider};
use super::models::{check_global_model_keys, global_model_key, state, store_state, AgentModels};
use super::presets::Preset;
use super::{
    active_saved, declaration, invalid_change, invalid_key, is_provider_id, log_change,
    not_declared, refusal, saved, unknown_model, writes_provider_models, Applied, Named, Provider,
    ProviderInput, ProviderModel, ProvidersSnapshot, Secret, MAX_MODELS, PROVIDER_MODELS_OPERATION,
};
use crate::catalog::CatalogAgent;
use crate::library::Config;
use crate::Runtime;
use lithe_plugin_agents::ListKeptBy;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Instant;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActivateRequest {
    agent: String,
    provider_id: String,
    #[serde(default)]
    activate: Vec<String>,
    #[serde(default)]
    deactivate: Vec<String>,
    /// The global provider's key, for the CLI's entry of it.
    #[serde(default)]
    key: Option<Secret>,
}

/// The CLI's entry of a global provider: the wire protocol it is reached
/// over, the agent's preset for that protocol and the endpoint.
pub(super) struct WireMatch {
    pub(super) wire: String,
    pub(super) preset: Preset,
    pub(super) base_url: String,
}

/// The agent's preset for `wire` and the global provider's endpoint for it.
pub(super) fn wire_match(
    global: &ListedProvider,
    snapshot: &ProvidersSnapshot,
    wire: &str,
) -> Option<WireMatch> {
    let base_url = global.endpoint_for(wire)?;
    let preset = snapshot
        .presets
        .iter()
        .find(|preset| preset.wire() == Some(wire))?;
    Some(WireMatch {
        wire: wire.to_string(),
        preset: preset.clone(),
        base_url: base_url.to_string(),
    })
}

/// The wire protocol the CLI's entry of `global` uses: the one the entry
/// already has when the provider still serves it, else the first the
/// provider serves that the agent has a preset for.
fn entry_wire(
    global: &ListedProvider,
    snapshot: &ProvidersSnapshot,
    existing: Option<&Provider>,
) -> Option<WireMatch> {
    let kept = existing
        .and_then(|found| found.protocol.as_deref())
        .and_then(|protocol| {
            snapshot.presets.iter().find_map(|preset| {
                (preset.protocol() == Some(protocol))
                    .then(|| preset.wire())
                    .flatten()
                    .and_then(|wire| wire_match(global, snapshot, wire))
            })
        });
    kept.or_else(|| {
        global
            .wires()
            .into_iter()
            .find_map(|wire| wire_match(global, snapshot, wire))
    })
}

/// The entry the CLI keeps for `global` over `matched`, under the ID
/// `entry_id`; `enabled` turns a disabled entry back on.
pub(super) fn cli_input(
    global: &ListedProvider,
    entry_id: &str,
    matched: &WireMatch,
    existing: Option<&Provider>,
) -> ProviderInput {
    ProviderInput {
        id: entry_id.to_string(),
        name: global.name.clone(),
        base_url: Some(matched.base_url.clone()),
        protocol: matched.preset.protocol().map(str::to_string),
        key_variable: matched.preset.key_variable().map(str::to_string),
        enabled: existing
            .is_some_and(|found| found.enabled == Some(false))
            .then_some(true),
        model: None,
        models: None,
    }
}

/// The models the CLI's entry of `global` lists over `wire`: the activated
/// ones that protocol reaches, in the order they were activated, then
/// `keep` when the entry lists it, such as the model the CLI uses.
pub(super) fn entry_models(
    global: &ListedProvider,
    active: &AgentModels,
    wire: &str,
    existing: Option<&Provider>,
    keep: Option<&str>,
) -> Vec<ProviderModel> {
    let mut models: Vec<ProviderModel> = active
        .active_of(&global.id)
        .filter(|id| global.has_model(id) && global.candidate_wires_for_model(id).contains(&wire))
        .map(|id| global.provider_model(id))
        .collect();
    let listed = existing.and_then(|found| found.models.as_deref());
    if let Some(keep) =
        keep.filter(|keep| listed.is_some_and(|ids| ids.iter().any(|id| id == keep)))
    {
        if !models.iter().any(|model| model.id == keep) {
            models.push(global.provider_model(keep));
        }
    }
    models
}

/// Never truncate a CLI entry: a successful activation must be selectable.
pub(super) fn check_capacity(
    global: &ListedProvider,
    snapshot: &ProvidersSnapshot,
    active: &AgentModels,
    current: &str,
    models: &[ProviderModel],
    adding: bool,
) -> Result<(), CoreError> {
    // An unpinned addition also consumes a slot when the CLI switches wires.
    let overflows = |wire: &str| {
        wire != current
            && wire_match(global, snapshot, wire).is_some()
            && entry_models(global, active, wire, None, None).len() > MAX_MODELS
    };
    if models.len() > MAX_MODELS || (adding && global.wires().into_iter().any(overflows)) {
        return Err(invalid_change(&format!(
            "A CLI entry lists at most {MAX_MODELS} models."
        )));
    }
    Ok(())
}

/// Whether the entry's `listed` models name the same IDs as `models`.
pub(super) fn same_models(listed: Option<&[String]>, models: &[ProviderModel]) -> bool {
    listed.is_some_and(|listed| {
        listed.iter().map(String::as_str).collect::<BTreeSet<_>>()
            == models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<BTreeSet<_>>()
    })
}

/// The change that writes the whole list of models the CLI's entry `id`
/// lists; only Core makes it.
pub(super) fn entry_models_change(id: &str, models: Vec<ProviderModel>) -> Value {
    json!({ "op": PROVIDER_MODELS_OPERATION, "id": id, "models": models })
}

pub(super) fn incompatible_protocol() -> CoreError {
    refusal(
        ErrorCode::NotSupported,
        "agentProviders.incompatibleProtocol",
        "This agent declares no preset compatible with the provider's wire protocol.",
    )
}

impl Library {
    /// `agentProviders.activateGlobalModels`: activates and deactivates
    /// models of one global provider for one agent.
    pub fn activate_global_models(
        &self,
        runtime: &Runtime,
        payload: Value,
    ) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        let request: ActivateRequest = crate::decode(payload)?;
        if !is_provider_id(&request.provider_id) {
            return Err(invalid_change("The change's providerId is invalid."));
        }
        let ids = |field: &str, ids: &[String]| {
            let keys: Vec<String> = ids
                .iter()
                .map(|id| global_model_key(&request.provider_id, id))
                .collect();
            check_global_model_keys(&keys, field, MAX_MODELS)
        };
        ids("activate", &request.activate)
            .and_then(|()| ids("deactivate", &request.deactivate))
            .map_err(|field| invalid_change(&format!("The change's {field} is invalid.")))?;
        if request.activate.is_empty() && request.deactivate.is_empty() {
            return Err(invalid_change(
                "A change activates or deactivates at least one model.",
            ));
        }
        if request
            .activate
            .iter()
            .any(|id| request.deactivate.contains(id))
        {
            return Err(invalid_change(
                "A change activates or deactivates a model, not both.",
            ));
        }
        if request.key.as_ref().is_some_and(|key| !key.is_valid()) {
            return Err(invalid_key());
        }
        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let outcome = self.activate_global_models_checked(runtime, &agent, request);
        log_change(&agent, "activateGlobalModels", started, &outcome);
        outcome.map(|applied| applied.answer())
    }

    fn activate_global_models_checked(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        request: ActivateRequest,
    ) -> Result<Applied, CoreError> {
        let _identity = self
            .renaming
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lock = self.activation_lock(&agent.record_key());
        let _activation = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ActivateRequest {
            provider_id,
            activate,
            deactivate,
            key,
            ..
        } = request;
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        let config = self.config()?;
        // Deactivating works also for a provider the list no longer has.
        let global = match global::find_provider(&config, &provider_id) {
            Ok(found) => Some(found),
            Err(error) if !activate.is_empty() => return Err(error),
            Err(_) => None,
        };
        if let Some(global) = global.as_ref().filter(|_| !activate.is_empty()) {
            if !global.enabled {
                return Err(invalid_change("The global provider is disabled."));
            }
            if activate.iter().any(|id| !global.has_model(id)) {
                return Err(unknown_model());
            }
        }

        let agent_key = agent.record_key();
        let mut after = state(&config, &agent_key)?;
        let before = after.active_global.clone();
        let removed: BTreeSet<_> = deactivate
            .iter()
            .map(|id| global_model_key(&provider_id, id))
            .collect();
        after.active_global.retain(|key| !removed.contains(key));
        for id in &activate {
            let key = global_model_key(&provider_id, id);
            if !after.active_global.contains(&key) {
                after.active_global.push(key);
            }
        }
        after.check_activation(&provider_id)?;
        let syncs = declared.list_kept_by == ListKeptBy::Cli && writes_provider_models(declared);
        let entry = if let Some(global) = global.as_ref().filter(|_| syncs) {
            let paths = agent_paths(&config, configuration);
            let snapshot = self.read_and_remember(runtime, agent, &paths)?;
            let entry_id = after.entry_id(&provider_id);
            let existing = snapshot.find(entry_id);
            let wanted = after.active_of(&provider_id).next().is_some();
            let keep = snapshot
                .provider
                .as_ref()
                .filter(|p| p.id == entry_id)
                .and_then(|_| snapshot.model.as_ref().map(|model| model.id.as_str()));
            match entry_wire(global, &snapshot, existing) {
                Some(matched) if wanted || existing.is_some() => {
                    let models = entry_models(global, &after, &matched.wire, existing, keep);
                    check_capacity(
                        global,
                        &snapshot,
                        &after,
                        &matched.wire,
                        &models,
                        !activate.is_empty(),
                    )?;
                    Some((global, matched, existing.cloned(), models))
                }
                None if wanted => return Err(incompatible_protocol()),
                _ => None,
            }
        } else {
            None
        };
        // Merge only the activation list: a concurrent visibility change is independent.
        let store = |active| {
            let _writing = self.lock_writing();
            let mut current = state(&config, &agent_key)?;
            current.active_global = active;
            store_state(&config, &agent_key, current)
        };
        let changed = before != after.active_global;
        if changed {
            store(after.active_global.clone())?;
        }
        let mut total = Applied {
            changed,
            ..Applied::default()
        };
        if let Some((global, matched, existing, models)) = entry {
            let entry_id = after.entry_id(&provider_id);
            let sync = || {
                let mut rewritten = false;
                if !models.is_empty() {
                    let update = self.ensure_cli_entry(
                        runtime,
                        agent,
                        global,
                        entry_id,
                        &matched,
                        existing.as_ref(),
                        key,
                    )?;
                    rewritten = update.changed;
                    total.absorb(update);
                }
                let listed = existing.as_ref().and_then(|found| found.models.as_deref());
                if (existing.is_some() || !models.is_empty())
                    && (rewritten || !same_models(listed, &models))
                {
                    total.absorb(self.write_entry_models(runtime, agent, entry_id, models)?);
                }
                Ok(())
            };
            if let Err(error) = sync() {
                if changed {
                    store(before)?;
                }
                return Err(error);
            }
        }
        if declared.list_kept_by == ListKeptBy::Lithe && writes_provider_models(declared) {
            if let Some(global) = global.as_ref() {
                let paths = agent_paths(&config, configuration);
                if let Err(error) = self.sync_lithe_models(
                    runtime,
                    agent,
                    &config,
                    &paths,
                    global,
                    &after,
                    !activate.is_empty(),
                ) {
                    if changed {
                        store(before)?;
                    }
                    return Err(error);
                }
            }
        }
        Ok(total)
    }

    /// Writes the activated models of `global` into the switch list of a
    /// provider Lithe keeps, when the plugin writes that list itself: the
    /// saved entry gets them for a later switch, and the plugin's active
    /// settings are updated when this provider is the one in use.
    #[allow(clippy::too_many_arguments)]
    fn sync_lithe_models(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        config: &Config,
        paths: &AgentPaths,
        global: &ListedProvider,
        after: &AgentModels,
        adding: bool,
    ) -> Result<(), CoreError> {
        let agent_key = agent.record_key();
        let snapshot = self.read_and_remember(runtime, agent, paths)?;
        let saved_before = saved::load(config, &agent_key)?;
        let entry_id = after.entry_id(&global.id);
        let Some(position) = saved_before
            .iter()
            .position(|provider| provider.id == entry_id)
        else {
            return Ok(());
        };
        let Some(matched) = entry_wire(global, &snapshot, None) else {
            return Ok(());
        };
        let active =
            active_saved(&snapshot, &saved_before).is_some_and(|entry| entry.id == entry_id);
        let old = saved_before[position].models.clone();
        let mut models = entry_models(global, after, &matched.wire, None, None);
        if active {
            if let Some(keep) = snapshot.model.as_ref().map(|model| model.id.as_str()) {
                let kept = old
                    .as_ref()
                    .is_some_and(|ids| ids.iter().any(|id| id == keep))
                    && global.has_model(keep)
                    && global
                        .candidate_wires_for_model(keep)
                        .contains(&matched.wire.as_str())
                    && !models.iter().any(|model| model.id == keep);
                if kept {
                    models.push(global.provider_model(keep));
                }
            }
            check_capacity(global, &snapshot, after, &matched.wire, &models, adding)?;
        }
        let ids: Vec<String> = models.into_iter().map(|model| model.id).collect();
        if old.as_deref() == Some(ids.as_slice()) {
            return Ok(());
        }
        if !active {
            let mut saved_after = saved_before;
            saved_after[position].models = Some(ids);
            let _writing = self.lock_writing();
            return saved::store(config, &agent_key, saved_after);
        }
        let entry = &saved_before[position];
        let input = ProviderInput {
            id: entry.id.clone(),
            name: entry.name.clone(),
            base_url: Some(entry.base_url.clone()),
            protocol: entry.protocol.clone(),
            key_variable: None,
            enabled: None,
            model: entry.model.clone(),
            models: Some(ids),
        };
        let change = json!({ "op": "updateProvider", "provider": input });
        self.apply_providers_checked(runtime, agent, "updateProvider", change, Named::default())?;
        Ok(())
    }

    /// Adds the CLI's entry `entry_id` of `global`, or updates it when it
    /// differs or a key is given.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ensure_cli_entry(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        global: &ListedProvider,
        entry_id: &str,
        matched: &WireMatch,
        existing: Option<&Provider>,
        key: Option<Secret>,
    ) -> Result<Applied, CoreError> {
        let input = cli_input(global, entry_id, matched, existing);
        let op = match existing {
            Some(found) if input.is_in(found) && key.is_none() => {
                return Ok(Applied::default());
            }
            Some(_) => "updateProvider",
            None => "addProvider",
        };
        let mut change = json!({ "op": op, "provider": input });
        if let Some(secret) = key {
            change["key"] = json!(secret);
        }
        self.apply_providers_checked(runtime, agent, op, change, Named::default())
    }

    /// Writes the whole list of models the CLI's entry `id` lists.
    pub(super) fn write_entry_models(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        id: &str,
        models: Vec<ProviderModel>,
    ) -> Result<Applied, CoreError> {
        self.apply_providers_checked(
            runtime,
            agent,
            PROVIDER_MODELS_OPERATION,
            entry_models_change(id, models),
            Named {
                from_core: true,
                ..Named::default()
            },
        )
    }
}
