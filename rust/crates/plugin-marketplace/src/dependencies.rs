//! The companion list of what a source's plugins depend on.
//!
//! Released hosts refuse an index with fields they do not know, so what a
//! listing needs from other plugins is published beside the index instead. The
//! list only informs the user before an installation; the installed package's
//! own manifest decides what it depends on.

use super::{index_invalid, MARKETPLACE_INDEX_SCHEMA_VERSION};
use lithe_plugin_extensions::{check_provider, ProviderReference, MAX_ENTRIES};
use lithe_plugin_model::{is_plugin_id, is_semantic_version, PluginRejection, Validation};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// What a plugin depends on.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    id: String,
    /// Listed version whose package names the dependencies, which tells the
    /// source when to read them again.
    version: String,
    dependencies: Vec<ProviderReference>,
}

/// Gives every listed plugin its `dependencies`, empty when the list names
/// none. A malformed list or entry is reported in `rejected` and leaves the
/// plugins as they are.
pub(crate) fn add_dependencies(
    plugins: &mut [Value],
    list: Option<Value>,
    rejected: &mut Vec<Value>,
) {
    let mut known = match list.map(entries).transpose() {
        Ok(entries) => read_entries(entries.unwrap_or_default(), rejected),
        Err(error) => {
            rejected.push(json!({ "id": Value::Null, "error": error }));
            BTreeMap::new()
        }
    };
    for plugin in plugins {
        let dependencies = plugin["id"]
            .as_str()
            .and_then(|id| known.remove(id))
            .unwrap_or_default();
        plugin["dependencies"] = json!(dependencies);
    }
}

fn entries(list: Value) -> Validation<Vec<Value>> {
    if list.get("schemaVersion").and_then(Value::as_u64) != Some(MARKETPLACE_INDEX_SCHEMA_VERSION) {
        return Err(PluginRejection::at(
            "plugin.index.schemaUnsupported",
            "dependencies.schemaVersion",
            "This version of Lithe does not support the schema of the plugin dependency list.",
        ));
    }
    match list.get("plugins") {
        Some(Value::Array(entries)) => Ok(entries.clone()),
        _ => Err(index_invalid(
            "dependencies.plugins",
            "The plugin dependency list has no plugins.",
        )),
    }
}

fn read_entries(
    entries: Vec<Value>,
    rejected: &mut Vec<Value>,
) -> BTreeMap<String, Vec<ProviderReference>> {
    let mut known = BTreeMap::new();
    for (position, raw) in entries.into_iter().enumerate() {
        let field = format!("dependencies.plugins[{position}]");
        let id = raw.get("id").and_then(Value::as_str).map(str::to_owned);
        match read_entry(raw, &field) {
            Ok(entry) if !known.contains_key(&entry.id) => {
                known.insert(entry.id, entry.dependencies);
            }
            Ok(_) => rejected.push(json!({ "id": id, "error": PluginRejection::at(
                "plugin.index.duplicate",
                format!("{field}.id"),
                "The dependencies of the plugin are listed more than once.",
            ) })),
            Err(error) => rejected.push(json!({ "id": id, "error": error })),
        }
    }
    known
}

fn read_entry(raw: Value, field: &str) -> Validation<Entry> {
    let mut entry: Entry = serde_json::from_value(raw).map_err(|error| {
        index_invalid(
            field,
            format!("The plugin dependencies are invalid: {error}"),
        )
    })?;
    if !is_plugin_id(&entry.id) {
        return Err(index_invalid(
            format!("{field}.id"),
            "The plugin ID must use lowercase letters, digits, dots, and hyphens.",
        ));
    }
    if !is_semantic_version(&entry.version) {
        return Err(index_invalid(
            format!("{field}.version"),
            "The version must use major.minor.patch.",
        ));
    }
    if entry.dependencies.len() > MAX_ENTRIES {
        return Err(index_invalid(
            format!("{field}.dependencies"),
            "The plugin depends on too many plugins.",
        ));
    }
    for (position, dependency) in entry.dependencies.iter().enumerate() {
        check_provider(dependency, &format!("{field}.dependencies[{position}]")).map_err(
            |error| PluginRejection {
                code: "plugin.index.invalid",
                ..error
            },
        )?;
    }
    // A plugin may extend several points of one other plugin.
    let mut named = BTreeSet::new();
    entry
        .dependencies
        .retain(|dependency| named.insert(dependency.id.clone()));
    Ok(entry)
}
