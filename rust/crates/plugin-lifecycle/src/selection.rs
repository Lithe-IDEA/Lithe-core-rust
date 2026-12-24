//! Selection of native installed-version facts without filesystem access.
//!
//! Core reuses its existing compatibility version comparator. The host keeps
//! paths and maps the returned indices back to the native records it supplied.
//!
//! The selection is also where a plugin that lacks a plugin it depends on is
//! stopped: only here are the version in use and the enablement of every
//! plugin known together.

use lithe_plugin_extensions::{InstalledDeclaration, PluginExtensionsDeclaration, UnmetDependency};
use lithe_plugin_model::{is_semantic_version, PluginVersion};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Bound one metadata inventory and every returned selection/diagnostic list.
const MAX_INSTALLED_ENTRIES: usize = 4096;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InstalledFact {
    #[serde(rename = "pluginID")]
    plugin_id: String,
    version: String,
    enabled: bool,
    /// The package's `pluginExtensions` as `plugins.installed.contributions`
    /// reports it; absent when it declares none or could not be read.
    #[serde(default)]
    plugin_extensions: Option<PluginExtensionsDeclaration>,
}

/// A dependency the selected version of a plugin lacks.
#[derive(Serialize)]
struct UnmetRecord {
    /// Index of the plugin's selected record.
    index: usize,
    #[serde(flatten)]
    dependency: UnmetDependency,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SelectionRequest {
    entries: Vec<InstalledFact>,
    #[serde(default)]
    include_disabled: bool,
}

/// Selects the numeric newest version per opaque native plugin identity.
///
/// Invalid and duplicate records are returned as indexed diagnostics while
/// healthy plugins remain available. Enablement filters the selected version,
/// never reviving an older enabled record behind a disabled newest one.
///
/// An enabled plugin that extends a point no other enabled plugin offers is
/// not selected to run. `unmetDependencies` says what each such plugin lacks,
/// also when the request lists disabled plugins, which leaves it selected.
pub fn select_command(payload: Value) -> Result<Value, CoreError> {
    let request: SelectionRequest = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid installed plugin facts.")
            .with_details(error.to_string())
    })?;
    if request.entries.len() > MAX_INSTALLED_ENTRIES {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Installed plugin inventory exceeds its limit.",
        ));
    }
    let mut newest: BTreeMap<&str, (usize, PluginVersion, bool)> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut rejected = Vec::new();
    for (index, entry) in request.entries.iter().enumerate() {
        if entry.plugin_id.is_empty()
            || entry.plugin_id.len() > 256
            || entry.plugin_id.trim() != entry.plugin_id
        {
            rejected.push(json!({"index":index,"code":"plugin.installed.invalidIdentity"}));
            continue;
        }
        let Some(version) = is_semantic_version(&entry.version)
            .then(|| PluginVersion::parse(&entry.version))
            .flatten()
        else {
            rejected.push(json!({"index":index,"code":"plugin.installed.invalidVersion"}));
            continue;
        };
        if !seen.insert((&entry.plugin_id, &entry.version)) {
            rejected.push(json!({"index":index,"code":"plugin.installed.duplicateVersion"}));
            continue;
        }
        let selected = newest
            .entry(&entry.plugin_id)
            .or_insert((index, version, entry.enabled));
        if version > selected.1 {
            *selected = (index, version, entry.enabled);
        }
    }
    let current: Vec<_> = newest.into_values().collect();
    let declarations: Vec<_> = current
        .iter()
        .map(|&(index, _, enabled)| InstalledDeclaration {
            section: request.entries[index].plugin_extensions.as_ref(),
            enabled,
        })
        .collect();
    let mut selected = Vec::with_capacity(current.len());
    let mut unmet_dependencies = Vec::new();
    for ((index, _, enabled), unmet) in current
        .into_iter()
        .zip(lithe_plugin_extensions::unmet_dependencies(&declarations))
    {
        if request.include_disabled || (enabled && unmet.is_empty()) {
            selected.push(index);
        }
        unmet_dependencies.extend(
            unmet
                .into_iter()
                .map(|dependency| UnmetRecord { index, dependency }),
        );
    }
    Ok(json!({
        "selected": selected,
        "rejected": rejected,
        "unmetDependencies": unmet_dependencies,
        "maximumEntries": MAX_INSTALLED_ENTRIES,
    }))
}
