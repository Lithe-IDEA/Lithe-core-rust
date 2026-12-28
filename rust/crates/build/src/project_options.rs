//! Validates the existing team Build options document for native stores.
//! This is storage syntax only: declarations still own option types, scope,
//! defaults and contributions, and platforms own file access and publication.
//! Besides per-system values, a document may carry the workspace's ignored
//! paths for build detection (see `ignored_paths`).

use super::ignored_paths;
use lithe_plugin_model::{decode_payload, outcome, PluginRejection, Validation};
use lithe_protocol::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum number of systems tracked in stored Build preferences.
pub(super) const MAX_STORED_SYSTEMS: usize = 32;
/// Maximum number of per-system instances or linked roots in stored Build preferences.
pub(super) const MAX_STORED_ROOTS: usize = 256;
/// Maximum number of systems across merged team and machine-local preferences.
pub(super) const MAX_EFFECTIVE_SYSTEMS: usize = MAX_STORED_SYSTEMS * 2;
/// Maximum number of per-system linked roots across merged team and machine-local preferences.
pub(super) const MAX_EFFECTIVE_ROOTS: usize = MAX_STORED_ROOTS * 2;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    document: Value,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    // JSON Schema's numeric const 1 also accepts 1.0, as the existing native
    // document validator does. Booleans must never become the version number.
    version: f64,
    systems: BTreeMap<String, System>,
    /// Absent leaves ignored paths to the layer below: the team document for
    /// a local one, the default for the team's.
    #[serde(
        default,
        rename = "ignoredPaths",
        skip_serializing_if = "Option::is_none"
    )]
    ignored_paths: Option<Vec<String>>,
    /// Workspace-relative build roots manually linked per build-system ID.
    #[serde(
        default,
        rename = "linkedRoots",
        skip_serializing_if = "Option::is_none"
    )]
    linked_roots: Option<BTreeMap<String, Vec<String>>>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct System {
    #[serde(default)]
    options: BTreeMap<String, StoredValue>,
    #[serde(default)]
    instance_defaults: BTreeMap<String, StoredValue>,
    #[serde(default)]
    instances: BTreeMap<String, BTreeMap<String, StoredValue>>,
    #[serde(default)]
    saved_choices: BTreeMap<String, Vec<String>>,
}

/// No null or numeric option is part of the persisted v1 document.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum StoredValue {
    Boolean(bool),
    Text(String),
    List(Vec<String>),
}

fn invalid() -> PluginRejection {
    PluginRejection::new(
        "plugin.build.invalidOptionsDocument",
        "The saved build options are invalid. The original configuration has been kept.",
    )
}

fn values_valid(values: &BTreeMap<String, StoredValue>) -> bool {
    values.len() <= 256
        && values.keys().all(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
}

/// Reports whether a build-system ID meets the stored preference identifier rules.
pub(super) fn system_id_valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

pub(super) fn root_valid(root: &str) -> bool {
    root == "."
        || !root.is_empty()
            && root.chars().count() <= 1024
            && !root.contains(['\\', ':'])
            && !root.chars().any(char::is_control)
            && root
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Validates and normalizes `linkedRoots` entries into sorted unique workspace-relative roots.
pub(super) fn normalize_linked_roots(
    linked_roots: BTreeMap<String, Vec<String>>,
) -> Result<BTreeMap<String, Vec<String>>, PluginRejection> {
    if linked_roots.len() > MAX_STORED_SYSTEMS {
        return Err(invalid());
    }
    let mut normalized = BTreeMap::new();
    for (id, roots) in linked_roots {
        if !system_id_valid(&id) || roots.len() > MAX_STORED_ROOTS {
            return Err(invalid());
        }
        let mut unique = BTreeSet::new();
        for root in roots {
            if !root_valid(&root) {
                return Err(invalid());
            }
            unique.insert(root);
        }
        if !unique.is_empty() {
            normalized.insert(id, unique.into_iter().collect());
        }
    }
    Ok(normalized)
}

pub(super) fn validate(value: Value) -> Validation<Value> {
    if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > 2 * 1024 * 1024) {
        return Err(invalid());
    }
    let document: Document = serde_json::from_value(value).map_err(|_| invalid())?;
    if document.version != 1.0 || document.systems.len() > MAX_STORED_SYSTEMS {
        return Err(invalid());
    }
    for (id, system) in &document.systems {
        if !system_id_valid(id)
            || !values_valid(&system.options)
            || !values_valid(&system.instance_defaults)
            || system.instances.len() > MAX_STORED_ROOTS
            || system
                .instances
                .iter()
                .any(|(root, values)| !root_valid(root) || !values_valid(values))
        {
            return Err(invalid());
        }
    }
    if let Some(patterns) = &document.ignored_paths {
        ignored_paths::check(patterns).map_err(|_| invalid())?;
    }
    let linked_roots = match document.linked_roots {
        Some(roots) => normalize_linked_roots(roots)?,
        None => BTreeMap::new(),
    };
    let mut normalized = json!({"version":1,"systems":document.systems});
    if let Some(patterns) = document.ignored_paths {
        normalized["ignoredPaths"] = json!(patterns);
    }
    if !linked_roots.is_empty() {
        normalized["linkedRoots"] = json!(linked_roots);
    }
    Ok(normalized)
}

/// Validates storage without dropping values belonging to inactive plugins or
/// treating malformed documents as empty defaults. Never reads or writes a file.
pub fn project_options_command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = decode_payload(payload, "build.projectOptions")?;
    Ok(outcome(
        validate(request.document).map(|document| ("document", document)),
    ))
}
