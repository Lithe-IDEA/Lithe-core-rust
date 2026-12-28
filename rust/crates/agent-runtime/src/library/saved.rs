//! The providers the user saved for an agent whose plugin declares
//! `listKeptBy: "lithe"`.
//!
//! Such a CLI's configuration holds one active custom endpoint, so Core
//! keeps the list: `saved-providers.json` in the agent library directory,
//! owner-only, one list per agent record key. An entry has a provider's ID,
//! name, endpoint, protocol and model, and whether the plugin keeps a key
//! for it; never the key itself, which the plugin keeps in its own
//! credentials. The file lives as long as the library directory; removing
//! a saved provider removes its entry.

use super::{
    ensure_private_directory, read_bounded, unreadable_file, write_failed, write_replacing, Config,
    MAX_LIBRARY_FILE_BYTES,
};
use lithe_protocol::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SAVED_FILE: &str = "saved-providers.json";

/// One saved provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SavedProvider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Accept the obsolete cache on disk but never use or persist it.
    #[serde(
        default,
        rename = "models",
        skip_serializing,
        deserialize_with = "discard_models"
    )]
    pub legacy_models: (),
    /// Whether the plugin keeps a key for the provider.
    #[serde(default)]
    pub key_set: bool,
}

fn discard_models<'de, D: serde::Deserializer<'de>>(decoder: D) -> Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(decoder).map(|_| ())
}

/// The whole file.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    agents: BTreeMap<String, Vec<SavedProvider>>,
}

fn read_file(config: &Config) -> Result<SavedFile, CoreError> {
    let bytes = read_bounded(&config.directory.join(SAVED_FILE), MAX_LIBRARY_FILE_BYTES)
        .map_err(|_| unreadable_file())?;
    match bytes {
        None => Ok(SavedFile::default()),
        Some(bytes) => serde_json::from_slice::<SavedFile>(&bytes)
            .ok()
            .filter(|file| file.version == 0)
            .ok_or_else(unreadable_file),
    }
}

/// The agent's saved providers, in the order they were added.
pub(super) fn load(config: &Config, agent_key: &str) -> Result<Vec<SavedProvider>, CoreError> {
    Ok(read_file(config)?
        .agents
        .remove(agent_key)
        .unwrap_or_default())
}

/// Replaces the agent's saved providers; an empty list removes its entry.
pub(super) fn store(
    config: &Config,
    agent_key: &str,
    providers: Vec<SavedProvider>,
) -> Result<(), CoreError> {
    let mut file = read_file(config)?;
    if providers.is_empty() {
        file.agents.remove(agent_key);
    } else {
        file.agents.insert(agent_key.to_string(), providers);
    }
    ensure_private_directory(&config.directory)?;
    let bytes = serde_json::to_vec_pretty(&file).map_err(|_| write_failed())?;
    write_replacing(&config.directory.join(SAVED_FILE), &bytes).map_err(|_| write_failed())
}
