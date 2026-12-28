//! Which build systems a workspace uses, and where each instance is rooted.
//!
//! Detection is one bounded walk shared by every enabled plugin: a plugin
//! names marker files and a nesting rule, never code that walks the tree.
//! The walk skips the workspace's ignored paths, a Build option that by
//! default names every directory whose name starts with a dot.
//! Instances whose model needs no process (a static file or a host
//! integration) come back with their model, so opening a workspace shows
//! projects without running a build tool.

use super::decode::Workspace;
use super::manifest::{BuildSystemDeclaration, ModelSource, Nesting, OptionKind, OptionScope};
use super::outputs::{model_value, read_model, source_marker};
use super::{ignored_paths, options, project_options, BuildManifest};
use lithe_plugin_model::{invalid, PluginRejection, Validation};
use lithe_protocol::CoreError;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::Path;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DetectRequest {
    /// Absolute workspace root.
    pub(crate) workspace_root: String,
    /// Manifests of the enabled plugins, in any order.
    pub(crate) plugins: Vec<DetectPlugin>,
    /// Stored option values by build-system ID, for run entries.
    #[serde(default)]
    pub(crate) options: BTreeMap<String, BTreeMap<String, Value>>,
    /// Values by build-system ID and normalized instance root. Only options
    /// declared with instance scope may read this map.
    #[serde(default)]
    pub(crate) instance_options: BTreeMap<String, BTreeMap<String, BTreeMap<String, Value>>>,
    /// Team-owned defaults for instance-scoped options, before root overrides.
    #[serde(default)]
    pub(crate) instance_defaults: BTreeMap<String, BTreeMap<String, Value>>,
    /// Explicit per-root empty workspace multi-selections, preserving values
    /// needed by sibling models. Unknown or changed option kinds ignore markers.
    #[serde(default)]
    pub(crate) empty_selections: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// Directories the walk does not enter, as `build.resolveStoredOptions`
    /// reports them; omitted, the default of every dot-named directory.
    #[serde(default)]
    pub(crate) ignored_paths: Option<Vec<String>>,
    /// Workspace-relative build roots manually linked per build-system ID.
    /// Linked roots bypass nesting pruning, scan depth limits, and ignored paths.
    #[serde(default)]
    pub(crate) linked_roots: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DetectPlugin {
    pub(crate) manifest: Value,
}

/// The declaration that answers for one build-system ID.
struct Owner<'a> {
    /// The plugin's position in the request, as `rejected` reports it.
    index: usize,
    /// The declaration's position in the manifest's `buildSystems`.
    position: usize,
    plugin_id: &'a str,
    declaration: &'a BuildSystemDeclaration,
    /// Whether detecting an instance of this declaration should activate the
    /// plugin's `backend` on demand.
    activates_backend: bool,
}

fn model_source_name(source: Option<&ModelSource>) -> Value {
    match source {
        None => Value::Null,
        Some(ModelSource::Static { .. }) => json!("static"),
        Some(ModelSource::Command { .. }) => json!("command"),
        Some(ModelSource::Provider) => json!("provider"),
    }
}

fn is_below(path: &str, ancestor: &str) -> bool {
    ancestor == "." && path != "." || path.starts_with(&format!("{ancestor}/"))
}

/// Candidate roots of one build system: directories holding any marker,
/// with nested ones removed when the build system nests its projects.
fn roots(
    declaration: &BuildSystemDeclaration,
    directories: &[lithe_execution::DirectoryContext],
    workspace_root: &Path,
    workspace_rules: &lithe_execution::IgnoredPaths,
    plugin_rules: Option<&lithe_execution::IgnoredPaths>,
) -> Vec<(String, Vec<String>)> {
    let mut candidates: Vec<(String, Vec<String>)> = directories
        .iter()
        .filter_map(|directory| {
            let markers: Vec<String> = declaration
                .detection
                .markers
                .iter()
                .filter(|marker| directory.has(marker))
                .map(|marker| directory.join_relative(marker))
                .collect();
            if markers.is_empty() {
                return None;
            }
            // A pruned ancestor also excludes its descendants. The shared walk has
            // already applied workspace and Git rules, so only the plugin can add exclusions.
            if let Some(plugin_rules) = plugin_rules {
                let path = workspace_root.join(&directory.relative);
                if path
                    .ancestors()
                    .take_while(|p| *p != workspace_root)
                    .any(|p| {
                        workspace_rules
                            .decides(p)
                            .or_else(|| plugin_rules.decides(p))
                            == Some(true)
                    })
                {
                    return None;
                }
            }
            Some((directory.relative.clone(), markers))
        })
        .collect();
    candidates.sort_by(|left, right| left.0.cmp(&right.0));
    if declaration.detection.nesting == Nesting::Outermost {
        let all: Vec<String> = candidates.iter().map(|(root, _)| root.clone()).collect();
        candidates.retain(|(root, _)| !all.iter().any(|other| is_below(root, other)));
    }
    candidates
}

fn linked_root_markers(
    workspace: &Workspace,
    declaration: &BuildSystemDeclaration,
    root: &str,
) -> Option<Vec<String>> {
    let dir = workspace.read_path(root)?;
    if !dir.is_dir() {
        return None;
    }
    let mut found = Vec::new();
    for marker in &declaration.detection.markers {
        let rel = if root == "." {
            marker.clone()
        } else {
            format!("{root}/{marker}")
        };
        if workspace.read_path(&rel).is_some_and(|path| path.is_file()) {
            found.push(rel);
        }
    }
    (!found.is_empty()).then_some(found)
}

fn instance(
    owner: &Owner<'_>,
    workspace: &Workspace,
    root: &str,
    markers: Vec<String>,
    stored: &BTreeMap<String, Value>,
    linked: bool,
) -> Value {
    let declaration = owner.declaration;
    let mut instance = json!({
        "id": format!("{}:{root}", declaration.id),
        "pluginID": owner.plugin_id,
        "buildSystemID": declaration.id,
        "displayName": declaration.display_name,
        "root": root,
        "markers": markers,
        "modelSource": model_source_name(declaration.model.as_ref()),
        "linked": linked,
    });
    let mut model_values = None;
    let mut model_defaults = None;
    let mut model_exclude_prefixes = None;
    if matches!(declaration.model, Some(ModelSource::Static { .. })) {
        let source = source_marker(declaration, workspace, root);
        match read_model(declaration, workspace, root, None, None, None).and_then(|model| {
            let value = model_value(
                owner.plugin_id,
                declaration,
                &model,
                root,
                stored,
                source.as_deref(),
            )?;
            Ok((model, value))
        }) {
            Ok((model, value)) => {
                model_values = Some(model.option_values);
                model_defaults = Some(model.option_defaults);
                model_exclude_prefixes = Some(model.option_exclude_prefixes);
                instance["model"] = value;
            }
            Err(error) => {
                instance["modelError"] = json!({ "code": error.code, "message": error.message });
            }
        }
    }
    let resolved = options::resolve_with_facts(
        declaration,
        stored,
        options::ModelOptionFacts {
            values: model_values.as_ref(),
            defaults: model_defaults.as_ref(),
            exclude_prefixes: model_exclude_prefixes.as_ref(),
        },
    );
    // Hosts must not recreate scope/default/root merging when handing this
    // exact instance to a provider. Explicit empty selections remain chosen.
    instance["options"] = json!(resolved.chosen_values);
    instance["droppedOptions"] = json!(resolved.dropped);
    instance["optionFingerprint"] = json!(options::fingerprint(declaration, &resolved));
    instance
}

// Detection historically accepts absent/non-directory roots as an empty view.
// Keep that boundary local: scans of real directories must still report I/O
// failures, and the shared run scanner retains its required-root semantics.
// The check goes through workspace I/O so a remote root, including one opened
// through a host symbolic link, is examined on the owning host rather than in
// the unmaterialized local projection.
fn scan_directory_root(
    root: &Path,
    scan: impl FnOnce(&Path) -> Result<Vec<lithe_execution::DirectoryContext>, CoreError>,
) -> Validation<Vec<lithe_execution::DirectoryContext>> {
    match lithe_workspace::fs::metadata(root) {
        Ok(metadata) if !metadata.is_dir() => return Ok(Vec::new()),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(Vec::new());
        }
        Err(error) => {
            return Err(PluginRejection::new(
                "plugin.build.invalidSelection",
                error.to_string(),
            ));
        }
        Ok(_) => {}
    }
    scan(root).map_err(|error| PluginRejection::new("plugin.build.invalidSelection", error.message))
}

/// `build.detect`: every instance of every build system the enabled plugins
/// declare. Invalid manifests are reported, not fatal; when two plugins
/// declare one build-system ID, the higher priority answers for it.
pub(crate) fn detect<M: BuildManifest>(request: DetectRequest) -> Validation<Value> {
    let workspace = Workspace::new(&request.workspace_root)?;
    let ignored = ignored_paths::compile(&workspace.path, request.ignored_paths.as_deref())?;
    if request.linked_roots.len() > project_options::MAX_EFFECTIVE_SYSTEMS {
        return Err(PluginRejection::new(
            "plugin.build.invalidOptionsDocument",
            "Too many build systems in linkedRoots.",
        ));
    }
    let mut linked_by_system: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (system_id, roots) in &request.linked_roots {
        if !project_options::system_id_valid(system_id) {
            return Err(PluginRejection::new(
                "plugin.build.invalidSelection",
                "Invalid build-system identifier.",
            ));
        }
        if roots.len() > project_options::MAX_EFFECTIVE_ROOTS {
            return Err(PluginRejection::new(
                "plugin.build.invalidOptionsDocument",
                "Too many linked roots for one build system.",
            ));
        }
        let mut unique = BTreeSet::new();
        for root in roots {
            if !project_options::root_valid(root) {
                return Err(PluginRejection::new(
                    "plugin.build.invalidRoot",
                    "The root must be a normalized workspace-relative path.",
                ));
            }
            unique.insert(root.clone());
        }
        if !unique.is_empty() {
            linked_by_system.insert(system_id.clone(), unique);
        }
    }
    let mut rejected = Vec::new();
    let mut manifests = Vec::new();
    for (index, plugin) in request.plugins.into_iter().enumerate() {
        match M::validate(plugin.manifest) {
            Ok(manifest) => manifests.push((index, manifest)),
            Err(error) => rejected.push(json!({ "index": index, "error": error })),
        }
    }

    let mut owners: BTreeMap<&str, Owner<'_>> = BTreeMap::new();
    let mut shadowed = Vec::new();
    for (index, manifest) in &manifests {
        for (position, declaration) in manifest.build_systems().iter().enumerate() {
            let candidate = Owner {
                index: *index,
                position,
                plugin_id: manifest.id(),
                declaration,
                activates_backend: manifest.activates_backend_on_build_system(&declaration.id),
            };
            let Some(current) = owners.get(declaration.id.as_str()) else {
                owners.insert(&declaration.id, candidate);
                continue;
            };
            let wins = (
                std::cmp::Reverse(candidate.declaration.detection.priority),
                candidate.plugin_id,
            ) < (
                std::cmp::Reverse(current.declaration.detection.priority),
                current.plugin_id,
            );
            let (winner, loser) = if wins {
                (
                    candidate,
                    owners.remove(declaration.id.as_str()).expect("present"),
                )
            } else {
                (
                    owners.remove(declaration.id.as_str()).expect("present"),
                    candidate,
                )
            };
            shadowed.push(json!({
                "pluginID": loser.plugin_id,
                "buildSystemID": declaration.id,
                "by": winner.plugin_id,
            }));
            owners.insert(&declaration.id, winner);
        }
    }

    if owners.is_empty() {
        return Ok(json!({
            "instances": [],
            "systems": [],
            "rejected": rejected,
            "shadowed": shadowed,
            "pluginIgnoredPaths": [],
            "backendActivations": [],
        }));
    }
    let directories = scan_directory_root(&workspace.path, |root| {
        lithe_execution::scan_ignoring(root, &ignored)
    })?;
    let empty = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut instances = Vec::new();
    let mut systems = Vec::new();
    let mut plugin_ignored_paths = Vec::new();
    let mut backend_activations: BTreeMap<(&str, usize), BTreeSet<&str>> = BTreeMap::new();
    for owner in owners.values() {
        systems.push(json!({
            "pluginID": owner.plugin_id,
            "buildSystemID": owner.declaration.id,
            "displayName": owner.declaration.display_name,
            "markers": owner.declaration.detection.markers,
        }));
        let patterns = &owner.declaration.detection.ignored_paths;
        let plugin_rules = if patterns.is_empty() {
            None
        } else {
            // Manifest validation has compiled these patterns, and compiling
            // does not depend on the root. Should it fail anyway, the fault is
            // this declaration's: reject it as manifest validation would, instead of
            // failing every build system or blaming the workspace's own rules.
            match ignored_paths::compile(&workspace.path, Some(patterns)) {
                Ok(rules) => {
                    plugin_ignored_paths.push(json!({
                        "pluginID": owner.plugin_id,
                        "buildSystemID": owner.declaration.id,
                        "displayName": owner.declaration.display_name,
                        "patterns": patterns,
                    }));
                    Some(rules)
                }
                Err(error) => {
                    let field = format!(
                        "buildSystems[{}].detection.{}",
                        owner.position,
                        error.field().unwrap_or("ignoredPaths")
                    );
                    rejected.push(json!({
                        "index": owner.index,
                        "error": invalid(field, error.message),
                    }));
                    continue;
                }
            }
        };
        let stored = request.options.get(&owner.declaration.id).unwrap_or(&empty);
        let linked_set = linked_by_system.get(&owner.declaration.id);
        let mut candidate_roots = roots(
            owner.declaration,
            &directories,
            &workspace.path,
            &ignored,
            plugin_rules.as_ref(),
        );
        if let Some(linked_roots) = linked_set {
            let mut present: BTreeSet<String> = candidate_roots
                .iter()
                .map(|(root, _)| root.clone())
                .collect();
            for linked_root in linked_roots {
                if present.contains(linked_root) {
                    continue;
                }
                if let Some(markers) =
                    linked_root_markers(&workspace, owner.declaration, linked_root)
                {
                    present.insert(linked_root.clone());
                    candidate_roots.push((linked_root.clone(), markers));
                }
            }
            candidate_roots.sort_by(|left, right| left.0.cmp(&right.0));
        }
        for (root, markers) in candidate_roots {
            if seen.insert((owner.declaration.id.clone(), root.clone())) {
                let linked = linked_set.is_some_and(|roots| roots.contains(&root));
                let local = request
                    .instance_options
                    .get(&owner.declaration.id)
                    .and_then(|roots| roots.get(&root));
                let mut values = BTreeMap::new();
                for option in &owner.declaration.options {
                    let value = match option.scope {
                        OptionScope::Workspace => stored.get(&option.id),
                        OptionScope::Instance => {
                            local.and_then(|values| values.get(&option.id)).or_else(|| {
                                request
                                    .instance_defaults
                                    .get(&owner.declaration.id)
                                    .and_then(|values| values.get(&option.id))
                            })
                        }
                    };
                    if let Some(value) = value {
                        values.insert(option.id.clone(), value.clone());
                    }
                    if option.scope == OptionScope::Workspace
                        && option.kind == OptionKind::MultiSelect
                        && request
                            .empty_selections
                            .get(&owner.declaration.id)
                            .and_then(|roots| roots.get(&root))
                            .is_some_and(|ids| ids.contains(&option.id))
                    {
                        values.insert(option.id.clone(), json!([]));
                    }
                }
                // A value saved for an option the build system no longer
                // declares (a plugin update dropped it) is passed on too: it
                // contributes nothing, and option resolution names it in the
                // instance's droppedOptions so the host can show and clear it.
                let defaults = request.instance_defaults.get(&owner.declaration.id);
                for (id, value) in stored
                    .iter()
                    .chain(local.into_iter().flatten())
                    .chain(defaults.into_iter().flatten())
                {
                    if owner.declaration.option(id).is_none() {
                        values.entry(id.clone()).or_insert_with(|| value.clone());
                    }
                }
                instances.push(instance(owner, &workspace, &root, markers, &values, linked));
                if owner.activates_backend {
                    backend_activations
                        .entry((owner.plugin_id, owner.index))
                        .or_default()
                        .insert(owner.declaration.id.as_str());
                }
            }
        }
    }
    shadowed.sort_by_key(|entry| entry.to_string());
    let backend_activations: Vec<Value> = backend_activations
        .into_iter()
        .map(|((plugin_id, index), build_system_ids)| {
            json!({
                "index": index,
                "pluginID": plugin_id,
                "buildSystemIDs": build_system_ids.into_iter().collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "instances": instances,
        "systems": systems,
        "rejected": rejected,
        "shadowed": shadowed,
        "pluginIgnoredPaths": plugin_ignored_paths,
        "backendActivations": backend_activations,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_directory_scan_errors_are_not_empty_detections() {
        // A real readable directory passes metadata. Inject the subsequent
        // failure so ACL differences and elevated test users cannot bypass it.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(root.is_dir());
        for kind in [
            ErrorKind::PermissionDenied,
            ErrorKind::NotFound,
            ErrorKind::Other,
        ] {
            let error = scan_directory_root(root, |scanned| {
                assert_eq!(scanned, root);
                Err(std::io::Error::new(kind, "controlled directory scan failure").into())
            })
            .expect_err("an existing directory's scan failure must reject detection");
            assert_eq!(error.code, "plugin.build.invalidSelection");
            assert_eq!(error.message, "controlled directory scan failure");
        }
    }
}
