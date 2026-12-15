//! Provider steps can depend on earlier writes to the real configuration.
//! Keep their receipts until the last read succeeds. Library state is committed last.

use super::super::StagedWrite;
use super::{
    activate, current_provider, global, models, saved, CatalogAgent, Config, CoreError, Library,
    ProviderChange, ProviderModel, ProvidersSnapshot, SavedProvider,
};

impl ProvidersSnapshot {
    pub(super) fn separate_catalog(&self) -> bool {
        self.targets.model_catalog.is_some() && self.targets.model_catalog != self.targets.provider
    }

    /// The catalog editor projects the provider selected on disk, while the
    /// config editor binds a catalog that already exists. Neither receives
    /// a path or provider hint beyond its declared operation.
    pub(super) fn catalog_follow_up(
        &self,
        config: &Config,
        key: &str,
        changes: &Changes,
        change: &ProviderChange,
    ) -> Result<Option<ProviderChange>, CoreError> {
        match change {
            // Reconcile the binding after both the first and the last model.
            ProviderChange::SetProviderModels { id, .. }
                if current_provider(self).is_some_and(|p| p.id == *id) =>
            {
                Ok(Some(ProviderChange::SetProvider { id: id.clone() }))
            }
            ProviderChange::SetProvider { id } => {
                let Some(entry) = self.find(id).filter(|p| !p.built_in) else {
                    return Ok(None);
                };
                let Some(listed) = entry.models.as_ref() else {
                    return Ok(None);
                };
                let state = changes.state(config, key)?;
                let globals = global::providers(config)?;
                let global = globals
                    .iter()
                    .find(|global| state.entry_id(&global.id) == id);
                // A plain switch also repairs stale caches for activated providers.
                // A global selection has already prepared the exact list for its wire.
                if let Some(global) = global.filter(|global| {
                    changes.activated.is_none() && state.active_of(&global.id).next().is_some()
                }) {
                    if let Some(matched) =
                        activate::entry_wire(global, self, entry.protocol.as_deref())
                    {
                        let keep = current_provider(self)
                            .filter(|current| current.id == *id)
                            .and_then(|_| self.model.as_ref().map(|model| model.id.as_str()));
                        let models = activate::entry_models(
                            global,
                            &state,
                            &matched.wire,
                            Some(entry),
                            keep,
                        );
                        return Ok(Some(ProviderChange::SetProviderModels {
                            id: id.clone(),
                            models,
                        }));
                    }
                }
                // Unmanaged caches have no activation record. Preserve their IDs.
                let models = listed
                    .iter()
                    .map(|model| match global {
                        Some(global) => global.provider_model(model),
                        None => ProviderModel {
                            id: model.clone(),
                            name: None,
                            context_window: None,
                        },
                    })
                    .collect();
                Ok(Some(ProviderChange::SetProviderModels {
                    id: id.clone(),
                    models,
                }))
            }
            _ => Ok(None),
        }
    }
}

#[derive(Default)]
pub(super) struct Changes {
    pub(super) files: Vec<StagedWrite>,
    pub(super) saved: Option<Vec<SavedProvider>>,
    pub(super) activated: Option<models::AgentModels>,
}

impl Changes {
    fn state(&self, config: &Config, key: &str) -> Result<models::AgentModels, CoreError> {
        match &self.activated {
            Some(state) => Ok(state.clone()),
            None => models::state(config, key),
        }
    }

    /// The pending activation, if any, is also the source for a switch in this command.
    pub(super) fn projection(
        &self,
        config: &Config,
        key: &str,
        snapshot: &ProvidersSnapshot,
        entry: &SavedProvider,
        active: bool,
    ) -> Result<Option<Vec<String>>, CoreError> {
        let state = self.state(config, key)?;
        let Some(global) = global::providers(config)?
            .into_iter()
            .find(|global| state.entry_id(&global.id) == entry.id)
        else {
            return Ok(None);
        };
        activate::saved_models(&global, &state, snapshot, entry, active, false)
    }

    pub(super) fn saved(
        &self,
        config: &Config,
        key: &str,
    ) -> Result<Vec<SavedProvider>, CoreError> {
        match &self.saved {
            Some(entries) => Ok(entries.clone()),
            None => saved::load(config, key),
        }
    }

    fn commit(&mut self, config: &Config, key: &str) -> Result<(), CoreError> {
        let previous = if let Some(entries) = self.saved.take() {
            let previous = saved::load(config, key)?;
            saved::store(config, key, entries)?;
            Some(previous)
        } else {
            None
        };
        if let Some(after) = self.activated.take() {
            // A concurrent visibility change is independent of activation.
            let store = || {
                let mut current = models::state(config, key)?;
                if current.active_global != after.active_global {
                    current.active_global = after.active_global;
                    models::store_state(config, key, current)?;
                }
                Ok(())
            };
            if let Err(error) = store() {
                if let Some(before) = previous {
                    saved::store(config, key, before)?;
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Library {
    pub(super) fn provider_changes<T>(
        &self,
        agent: &CatalogAgent,
        run: impl FnOnce(&Config, &mut Changes) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let _identity = self
            .renaming
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = agent.record_key();
        let lock = self.activation_lock(&key);
        let _activation = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let config = self.config()?;
        let mut changes = Changes::default();
        let result = run(&config, &mut changes);
        let _writing = self.lock_writing();
        let result = result.and_then(|answer| changes.commit(&config, &key).map(|()| answer));
        if result.is_err() {
            // Even if one target was externally changed, revert the others.
            let mut rollback = Ok(());
            for file in changes.files.into_iter().rev() {
                rollback = rollback.and(file.backup.revert(
                    file.id,
                    file.path,
                    file.original,
                    file.digest,
                ));
            }
            rollback?;
        }
        result
    }
}
