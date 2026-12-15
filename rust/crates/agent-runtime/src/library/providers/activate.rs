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

use super::super::saved::SavedProvider;
use super::super::{
    agent_paths, configurable_agent, require_user, user_action_required, AgentPaths, Library,
};
use super::global::{self, ListedProvider};
use super::models::{
    check_global_model_keys, global_model_key, state, store_state, AgentModels, MAX_ACTIVE_GLOBAL,
};
use super::presets::Preset;
use super::{
    declaration, invalid_change, invalid_key, is_provider_id, log_change, not_declared, refusal,
    unknown_model, writes_provider_models, Applied, Named, Provider, ProviderInput, ProviderModel,
    ProvidersSnapshot, Secret, MAX_MODELS, PROVIDER_MODELS_OPERATION,
};
use crate::catalog::CatalogAgent;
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

/// The ID of the entry the agent itself keeps for `global` over `wires`: the
/// global provider's own ID when the agent keeps an entry under it, else the
/// ID of an entry it already keeps for an endpoint the provider serves over
/// one of `wires`, which is the entry the global provider had before the
/// user renamed it. Renaming the global list keeps the agents' entries as
/// they are, and a second entry for the same endpoint is refused
/// (`agentProviders.endpointExists`), so the entry the agent keeps is
/// reused: it stays the agent's own entry, under the ID it has, with the
/// credentials the agent's plugin keeps for it. Answers the ID of the entry,
/// which is the global provider's ID when the agent keeps none.
pub(super) fn agent_entry_id(
    global: &ListedProvider,
    snapshot: &ProvidersSnapshot,
    saved: Option<&[SavedProvider]>,
    wires: &[&str],
) -> String {
    let endpoints: Vec<&str> = wires
        .iter()
        .filter_map(|wire| global.endpoint_for(wire))
        .collect();
    let found = match saved {
        Some(saved) => saved
            .iter()
            .find(|provider| provider.id == global.id)
            .or_else(|| {
                saved
                    .iter()
                    .find(|provider| endpoints.contains(&provider.base_url.as_str()))
            })
            .map(|provider| provider.id.clone()),
        None => snapshot
            .find(&global.id)
            .or_else(|| {
                snapshot.providers.iter().find(|provider| {
                    !provider.built_in
                        && provider
                            .base_url
                            .as_deref()
                            .is_some_and(|url| endpoints.contains(&url))
                })
            })
            .map(|provider| provider.id.clone()),
    };
    found.unwrap_or_else(|| global.id.clone())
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
        .take(MAX_MODELS)
        .collect();
    let listed = existing.and_then(|found| found.models.as_deref());
    if let Some(keep) =
        keep.filter(|keep| listed.is_some_and(|ids| ids.iter().any(|id| id == keep)))
    {
        if models.len() < MAX_MODELS && !models.iter().any(|model| model.id == keep) {
            models.push(global.provider_model(keep));
        }
    }
    models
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
        let (before, after) = {
            let _writing = self.lock_writing();
            let before = state(&config, &agent_key)?;
            let mut after = before.clone();
            after.active_global.retain(|key| {
                !deactivate
                    .iter()
                    .any(|id| *key == global_model_key(&provider_id, id))
            });
            for id in &activate {
                let key = global_model_key(&provider_id, id);
                if !after.active_global.contains(&key) {
                    after.active_global.push(key);
                }
            }
            if after.active_global.len() > MAX_ACTIVE_GLOBAL {
                return Err(invalid_change(&format!(
                    "An agent has at most {MAX_ACTIVE_GLOBAL} activated global models."
                )));
            }
            if after != before {
                store_state(&config, &agent_key, after.clone())?;
            }
            (before, after)
        };
        let mut total = Applied {
            changed: after != before,
            ..Applied::default()
        };

        let syncs = declared.list_kept_by == ListKeptBy::Cli && writes_provider_models(declared);
        if let (true, Some(global)) = (syncs, global.as_ref()) {
            let paths = agent_paths(&config, configuration);
            match self.sync_entry(runtime, agent, &paths, global, &after, key) {
                Ok(synced) => total.absorb(synced),
                Err(error) => {
                    // The activation follows the CLI's entry: put it back.
                    // Should that fail too, the next activation writes the
                    // entry again.
                    if after != before {
                        let _writing = self.lock_writing();
                        if let Ok(mut current) = state(&config, &agent_key) {
                            current.active_global = before.active_global;
                            let _ = store_state(&config, &agent_key, current);
                        }
                    }
                    return Err(error);
                }
            }
        }
        Ok(total)
    }

    /// Has the CLI's entry of `global` list the models activated for it.
    fn sync_entry(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        paths: &AgentPaths,
        global: &ListedProvider,
        active: &AgentModels,
        key: Option<Secret>,
    ) -> Result<Applied, CoreError> {
        let snapshot = self.read_and_remember(runtime, agent, paths)?;
        // The CLI's entry is the one it keeps under the global ID, else the
        // one it keeps for the same endpoint, which the global provider had
        // before a rename (see [`agent_entry_id`]).
        let entry_id = agent_entry_id(global, &snapshot, None, &global.wires());
        let existing = snapshot.find(&entry_id);
        let wanted = active.active_of(&global.id).next().is_some();
        if existing.is_none() && !wanted {
            return Ok(Applied::default());
        }
        let Some(matched) = entry_wire(global, &snapshot, existing) else {
            return if wanted {
                Err(incompatible_protocol())
            } else {
                Ok(Applied::default())
            };
        };
        let in_use = snapshot
            .provider
            .as_ref()
            .is_some_and(|current| current.id == entry_id);
        let keep = in_use
            .then(|| snapshot.model.as_ref().map(|model| model.id.as_str()))
            .flatten();
        let models = entry_models(global, active, &matched.wire, existing, keep);

        let mut total = Applied::default();
        let mut rewritten = false;
        if !models.is_empty() {
            total.absorb(
                self.ensure_cli_entry(runtime, agent, global, &entry_id, &matched, existing, key)?,
            );
            rewritten = total.changed;
        }
        if existing.is_some() || !models.is_empty() {
            let listed = existing.and_then(|found| found.models.as_deref());
            if rewritten || !same_models(listed, &models) {
                total.absorb(self.write_entry_models(runtime, agent, &entry_id, models)?);
            }
        }
        Ok(total)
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
