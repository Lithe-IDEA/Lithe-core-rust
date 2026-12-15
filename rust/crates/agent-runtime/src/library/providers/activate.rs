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

use super::super::{agent_paths, configurable_agent, require_user, user_action_required, Library};
use super::changes::Changes;
use super::global::{self, ListedProvider};
use super::models::{check_global_model_keys, global_model_key, state, AgentModels};
use super::presets::Preset;
use super::{
    active_saved, declaration, invalid_change, invalid_key, is_provider_id, log_change,
    not_declared, refusal, saved, unknown_model, writes_provider_models, Applied, Named, Provider,
    ProviderInput, ProviderModel, ProvidersSnapshot, SavedProvider, Secret, MAX_MODELS,
    PROVIDER_MODELS_OPERATION,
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
pub(super) fn entry_wire(
    global: &ListedProvider,
    snapshot: &ProvidersSnapshot,
    protocol: Option<&str>,
) -> Option<WireMatch> {
    let kept = protocol.and_then(|protocol| {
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

/// Project a saved definition onto its actual wire. A retained current model
/// belongs to the running CLI, not to the saved activation list.
pub(super) fn saved_models(
    global: &ListedProvider,
    state: &AgentModels,
    snapshot: &ProvidersSnapshot,
    entry: &SavedProvider,
    active: bool,
    adding: bool,
) -> Result<Option<Vec<String>>, CoreError> {
    let endpoint = global.wires().into_iter().find_map(|wire| {
        let matched = wire_match(global, snapshot, wire)?;
        (matched.base_url == entry.base_url
            && matched.preset.protocol() == entry.protocol.as_deref())
        .then_some(matched)
    });
    let Some(matched) =
        endpoint.or_else(|| entry_wire(global, snapshot, entry.protocol.as_deref()))
    else {
        return Ok(None);
    };
    let current = active.then(|| super::current_provider(snapshot)).flatten();
    let keep = snapshot
        .model
        .as_ref()
        .map(|model| model.id.as_str())
        .filter(|id| {
            global.has_model(id)
                && global
                    .candidate_wires_for_model(id)
                    .contains(&matched.wire.as_str())
        });
    let mut models = entry_models(global, state, &matched.wire, current, keep);
    // A direct selection may name a model not advertised by the provider.
    if let Some(id) = entry.model.as_deref().filter(|id| {
        !global.has_model(id) && state.active_of(&global.id).any(|active| active == *id)
    }) {
        models.push(global.provider_model(id));
    }
    check_capacity(global, snapshot, state, &matched.wire, &models, adding)?;
    Ok(Some(models.into_iter().map(|model| model.id).collect()))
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
        let outcome = self.provider_changes(&agent, |config, changes| {
            self.activate_global_models_checked(runtime, &agent, request, config, changes)
        });
        log_change(&agent, "activateGlobalModels", started, &outcome);
        outcome.map(|applied| applied.answer())
    }

    fn activate_global_models_checked(
        &self,
        runtime: &Runtime,
        agent: &CatalogAgent,
        request: ActivateRequest,
        config: &Config,
        changes: &mut Changes,
    ) -> Result<Applied, CoreError> {
        let ActivateRequest {
            provider_id,
            activate,
            deactivate,
            key,
            ..
        } = request;
        let (configuration, declared) = declaration(agent).ok_or_else(not_declared)?;
        // Deactivating works also for a provider the list no longer has.
        let global = match global::find_provider(config, &provider_id) {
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
        let mut after = state(config, &agent_key)?;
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
        let mut total = Applied {
            changed: before != after.active_global,
            ..Applied::default()
        };
        let after = changes.activated.insert(after);
        let Some(global) = global.as_ref().filter(|_| writes_provider_models(declared)) else {
            return Ok(total);
        };
        let entry_id = after.entry_id(&provider_id).to_owned();
        let paths = agent_paths(config, configuration);
        let snapshot = self.read_and_remember(runtime, agent, &paths)?;
        if declared.list_kept_by == ListKeptBy::Lithe {
            let saved = saved::load(config, &agent_key)?;
            let Some(entry) = saved.iter().find(|entry| entry.id == entry_id) else {
                return Ok(total);
            };
            let active = active_saved(&snapshot, &saved) == Some(entry);
            let Some(ids) = saved_models(
                global,
                after,
                &snapshot,
                entry,
                active,
                !activate.is_empty(),
            )?
            else {
                return Ok(total);
            };
            // Inactive entries are projected at read and switch time, never cached.
            if active && !super::shows_models(&snapshot, &ids) {
                let mut provider = json!(entry);
                let fields = provider.as_object_mut().expect("saved definition");
                fields.remove("keySet");
                fields.remove("model");
                let change = super::prepared_change(
                    declared,
                    "updateProvider",
                    json!({"op":"updateProvider", "provider":provider}),
                )?;
                change.check_against(&snapshot, declared.list_kept_by, &saved, false)?;
                let kept = Some(super::Kept {
                    saved: &saved,
                    in_use: true,
                    models: Some(&ids),
                });
                let params = change.plugin_params(kept, &snapshot);
                total.changed |= self.edit_providers(
                    runtime, agent, config, &paths, &snapshot, &change, params, kept, None, changes,
                )?;
            }
            return Ok(total);
        }
        let existing = snapshot.find(&entry_id);
        let wanted = after.active_of(&provider_id).next().is_some();
        let Some(matched) = entry_wire(
            global,
            &snapshot,
            existing.and_then(|found| found.protocol.as_deref()),
        ) else {
            return if wanted {
                Err(incompatible_protocol())
            } else {
                Ok(total)
            };
        };
        let keep = snapshot
            .provider
            .as_ref()
            .filter(|p| p.id == entry_id)
            .and_then(|_| snapshot.model.as_ref().map(|model| model.id.as_str()));
        let models = entry_models(global, after, &matched.wire, existing, keep);
        check_capacity(
            global,
            &snapshot,
            after,
            &matched.wire,
            &models,
            !activate.is_empty(),
        )?;
        let mut rewritten = false;
        if !models.is_empty() {
            let input = cli_input(global, &entry_id, &matched, existing);
            if existing.is_none_or(|found| !input.is_in(found)) || key.is_some() {
                let op = if existing.is_some() {
                    "updateProvider"
                } else {
                    "addProvider"
                };
                let mut change = json!({"op":op,"provider":input});
                if let Some(secret) = key {
                    change["key"] = json!(secret);
                }
                let update = self.apply_step(
                    runtime,
                    agent,
                    op,
                    change,
                    Named::default(),
                    config,
                    changes,
                )?;
                rewritten = update.changed;
                total.absorb(update);
            }
        }
        let listed = existing.and_then(|found| found.models.as_deref());
        if (existing.is_some() || !models.is_empty())
            && (rewritten || !same_models(listed, &models))
        {
            total.absorb(self.apply_step(
                runtime,
                agent,
                PROVIDER_MODELS_OPERATION,
                entry_models_change(&entry_id, models),
                Named {
                    from_core: true,
                    ..Named::default()
                },
                config,
                changes,
            )?);
        }
        Ok(total)
    }
}
