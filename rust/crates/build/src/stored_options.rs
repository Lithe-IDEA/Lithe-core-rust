//! Pure team/local Build preference merging and declaration-checked edits.
//! Platforms own reads, conflict checks and atomic publication; no tool is run.

use super::manifest::{BuildSystemDeclaration, OptionKind, OptionScope};
use super::{ignored_paths, options, project_options};
use lithe_plugin_model::{decode_payload, outcome, PluginRejection, Validation};
use lithe_protocol::CoreError;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type EmptySelections = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

/// Machine-local overrides use the existing document syntax, plus explicit
/// per-instance empty workspace selections needed to preserve sibling values.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Local {
    version: u32,
    document: Value,
    #[serde(default)]
    empty_selections: EmptySelections,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolveRequest {
    document: Value,
    local: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct EditRequest {
    document: Value,
    local: Value,
    root: String,
    #[serde(rename = "optionID")]
    option_id: String,
    #[serde(default, deserialize_with = "optional_value")]
    value: Option<Value>,
    #[serde(default)]
    selected_choices: Option<Vec<String>>,
    #[serde(default)]
    model_values: Option<BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    model_defaults: Option<BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    model_exclude_prefixes: Option<BTreeMap<String, String>>,
    #[serde(default)]
    model_selection: Option<options::ModelOptionSelection>,
}

fn optional_value<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(input).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditIgnoredPathsRequest {
    document: Value,
    local: Value,
    /// Required: `null` removes the local list rather than meaning "unchanged".
    #[serde(deserialize_with = "required")]
    patterns: Option<Vec<String>>,
}

fn required<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Vec<String>>, D::Error> {
    Option::deserialize(input)
}

fn invalid() -> PluginRejection {
    PluginRejection::new(
        "plugin.build.invalidOptionsDocument",
        "Invalid Build preferences",
    )
}

fn validate_local(value: Value) -> Validation<Local> {
    let mut local: Local = serde_json::from_value(value).map_err(|_| invalid())?;
    if local.version != 1 || local.empty_selections.len() > 32 {
        return Err(invalid());
    }
    local.document = project_options::validate(local.document)?;
    for (system, roots) in &local.empty_selections {
        if !local.document["systems"]
            .get(system)
            .is_some_and(Value::is_object)
            || roots.len() > 256
            || roots.iter().any(|(root, ids)| {
                !project_options::root_valid(root)
                    || ids.len() > 256
                    || ids.iter().any(|id| {
                        id.is_empty()
                            || id.len() > 128
                            || !id
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                    })
            })
        {
            return Err(invalid());
        }
    }
    if serde_json::to_vec(&local).map_or(true, |bytes| bytes.len() > 2 * 1024 * 1024) {
        return Err(invalid());
    }
    Ok(local)
}

fn merge(team: &Value, local: &Local) -> Value {
    let mut document = team.clone();
    let systems = document["systems"]
        .as_object_mut()
        .expect("validated document");
    for (id, patch) in local.document["systems"]
        .as_object()
        .expect("validated local document")
    {
        let target = systems.entry(id.clone()).or_insert_with(|| {
            json!({
                "options":{},"instanceDefaults":{},"instances":{},"savedChoices":{}
            })
        });
        for key in ["options", "instanceDefaults", "savedChoices"] {
            target[key]
                .as_object_mut()
                .expect("normalized map")
                .extend(patch[key].as_object().expect("normalized map").clone());
        }
        for (root, values) in patch["instances"].as_object().expect("normalized roots") {
            let roots = target["instances"]
                .as_object_mut()
                .expect("normalized roots");
            roots
                .entry(root.clone())
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("normalized values")
                .extend(values.as_object().expect("normalized values").clone());
        }
    }
    if let Some(patterns) = local.document.get("ignoredPaths") {
        document["ignoredPaths"] = patterns.clone();
    }
    document
}

/// The ignored paths detection uses, and which layer set them.
fn effective_ignored_paths(team: &Value, local: &Local) -> Value {
    let (patterns, source) = match (local.document.get("ignoredPaths"), team.get("ignoredPaths")) {
        (Some(patterns), _) => (patterns.clone(), "local"),
        (None, Some(patterns)) => (patterns.clone(), "team"),
        (None, None) => (json!(ignored_paths::DEFAULT), "default"),
    };
    json!({"patterns":patterns,"source":source})
}

fn effective(
    system: &BuildSystemDeclaration,
    document: &Value,
    local: &Local,
    root: &str,
) -> BTreeMap<String, Value> {
    let stored = &document["systems"][&system.id];
    let mut values: BTreeMap<_, _> = system
        .options
        .iter()
        .filter_map(|option| {
            let value = if option.scope == OptionScope::Instance {
                stored["instances"][root]
                    .get(&option.id)
                    .or_else(|| stored["instanceDefaults"].get(&option.id))
            } else if option.kind == OptionKind::MultiSelect
                && local
                    .empty_selections
                    .get(&system.id)
                    .and_then(|roots| roots.get(root))
                    .is_some_and(|ids| ids.contains(&option.id))
            {
                return Some((option.id.clone(), json!([])));
            } else {
                stored["options"].get(&option.id)
            };
            value.map(|value| (option.id.clone(), value.clone()))
        })
        .collect();
    // Detection also reports obsolete keys from all three layers visible at
    // this root. Preserve them until option resolution records them as dropped.
    for layer in [
        &stored["options"],
        &stored["instanceDefaults"],
        &stored["instances"][root],
    ] {
        if let Some(entries) = layer.as_object() {
            for (id, value) in entries {
                if system.option(id).is_none() {
                    values.entry(id.clone()).or_insert_with(|| value.clone());
                }
            }
        }
    }
    values
}

/// Resolves storage only, retaining inactive systems and custom choices.
pub fn resolve_stored_options_command(payload: Value) -> Result<Value, CoreError> {
    let request: ResolveRequest = decode_payload(payload, "build.resolveStoredOptions")?;
    Ok(outcome((|| {
        let team = project_options::validate(request.document)?;
        let local = validate_local(request.local)?;
        Ok((
            "storage",
            json!({
                "document":merge(&team,&local),
                "local":local,
                "emptySelections":local.empty_selections,
                "ignoredPaths":effective_ignored_paths(&team,&local),
            }),
        ))
    })()))
}

/// Selects the effective stored values for one declared build instance.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResolveInstanceRequest {
    document: Value,
    local: Value,
    root: String,
    #[serde(default, rename = "instanceState")]
    instance_state: bool,
}

pub(super) fn resolve_instance(
    system: &BuildSystemDeclaration,
    request: &ResolveInstanceRequest,
) -> Validation<Value> {
    if !project_options::root_valid(&request.root) {
        return Err(PluginRejection::new(
            "plugin.build.invalidRoot",
            "The root must be a normalized workspace-relative path.",
        ));
    }
    let team = project_options::validate(request.document.clone())?;
    let local = validate_local(request.local.clone())?;
    let stored = effective(system, &merge(&team, &local), &local, &request.root);
    let resolved = options::resolve(system, &stored, None);
    if request.instance_state {
        return Ok(
            json!({"options": resolved.chosen_values, "droppedOptions": resolved.dropped,
            "optionFingerprint": options::fingerprint(system, &resolved)}),
        );
    }
    Ok(json!(resolved.values))
}

/// Produces one local document; the supplied team document is never edited.
pub(super) fn edit(system: &BuildSystemDeclaration, request: &EditRequest) -> Validation<Value> {
    if !project_options::root_valid(&request.root) {
        return Err(invalid());
    }
    let team = project_options::validate(request.document.clone())?;
    let mut local = validate_local(request.local.clone())?;
    let facts = options::ModelOptionFacts {
        values: request.model_values.as_ref(),
        defaults: request.model_defaults.as_ref(),
        exclude_prefixes: request.model_exclude_prefixes.as_ref(),
    };
    let Some(option) = system
        .options
        .iter()
        .find(|option| option.id == request.option_id)
    else {
        // A plugin update may drop an option the user had set (detection
        // reports it in droppedOptions). Its value can only be removed, so
        // the host can clear what no longer applies.
        if request.value != Some(Value::Null) || request.selected_choices.is_some() {
            return Err(PluginRejection::new(
                "plugin.build.invalidOption",
                "Unknown declared option",
            ));
        }
        remove_undeclared(&mut local, &system.id, &request.root, &request.option_id);
        return finish_edit(system, &team, local, request, facts);
    };
    let before = merge(&team, &local);
    let workspace_multi =
        option.scope == OptionScope::Workspace && option.kind == OptionKind::MultiSelect;
    let mut sibling_values = Vec::new();
    let mut sibling_clear = false;
    let current = effective(system, &before, &local, &request.root);
    let previous = options::resolve_with_facts(system, &current, facts);
    if workspace_multi {
        let visible = previous
            .chosen_values
            .get(&option.id)
            .and_then(Value::as_array);
        if let Some(raw) = before["systems"][&system.id]["options"][&option.id].as_array() {
            sibling_values.extend(
                raw.iter()
                    .filter(|value| visible.is_none_or(|values| !values.contains(value)))
                    .cloned(),
            );
        }
        sibling_clear = local.empty_selections.get(&system.id).is_some_and(|roots| {
            roots
                .iter()
                .any(|(root, ids)| root != &request.root && ids.contains(&option.id))
        });
    }
    let mut next = match (&request.value, &request.selected_choices) {
        (Some(value), None) => value.clone(),
        (None, Some(selected)) => {
            let team_system = &team["systems"][&system.id];
            // Reset only if the current root inherits the model's defaults
            // and removing the workspace value cannot erase sibling state.
            let keep_override = if option.scope == OptionScope::Instance {
                team_system["instances"][&request.root]
                    .get(&option.id)
                    .is_some()
                    || before["systems"][&system.id]["instanceDefaults"]
                        .get(&option.id)
                        .is_some()
            } else {
                team_system["options"].get(&option.id).is_some()
                    || !sibling_values.is_empty()
                    || sibling_clear
            };
            let observation = options::ChoiceObservation::new(
                request.model_selection.as_ref(),
                system,
                &previous,
            );
            options::encode_selected_choices(
                option,
                selected,
                keep_override,
                &facts,
                &previous,
                observation,
            )?
        }
        _ => {
            return Err(PluginRejection::new(
                "plugin.build.invalidOption",
                "Pass either value or selectedChoices",
            ));
        }
    };
    if !next.is_null() {
        let resolved = options::resolve_with_facts(
            system,
            &BTreeMap::from([(option.id.clone(), next)]),
            facts,
        );
        next = resolved
            .chosen_values
            .get(&option.id)
            .filter(|_| resolved.dropped.is_empty())
            .cloned()
            .ok_or_else(|| {
                PluginRejection::new(
                    "plugin.build.invalidOption",
                    "The option value is not accepted by its declaration",
                )
            })?;
    }
    let systems = local.document["systems"]
        .as_object_mut()
        .expect("normalized systems");
    let target = systems.entry(system.id.clone()).or_insert_with(|| {
        json!({
            "options":{},"instanceDefaults":{},"instances":{},"savedChoices":{}
        })
    });
    let values = if option.scope == OptionScope::Instance {
        target["instances"]
            .as_object_mut()
            .expect("normalized roots")
            .entry(request.root.clone())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("normalized values")
    } else {
        target["options"]
            .as_object_mut()
            .expect("normalized options")
    };
    if next.is_null() {
        values.remove(&option.id);
        if let Some(roots) = local.empty_selections.get_mut(&system.id) {
            for ids in roots.values_mut() {
                ids.remove(&option.id);
            }
        }
    } else {
        if workspace_multi {
            let exclude_prefix = options::effective_exclude_prefix(option, &facts);
            for value in next.as_array().expect("checked multi-select") {
                if let (Some(prefix), Some(text)) = (exclude_prefix, value.as_str()) {
                    let opposite = match text.strip_prefix(prefix) {
                        Some(rest) => rest.to_string(),
                        None => format!("{prefix}{text}"),
                    };
                    sibling_values.retain(|entry| entry.as_str() != Some(opposite.as_str()));
                }
                if !sibling_values.contains(value) {
                    sibling_values.push(value.clone());
                }
            }
            let ids = local
                .empty_selections
                .entry(system.id.clone())
                .or_default()
                .entry(request.root.clone())
                .or_default();
            if next.as_array().is_some_and(Vec::is_empty) {
                ids.insert(option.id.clone());
            } else {
                ids.remove(&option.id);
            }
            next = json!(sibling_values);
        }
        values.insert(option.id.clone(), next);
    }
    for roots in local.empty_selections.values_mut() {
        roots.retain(|_, ids| !ids.is_empty());
    }
    local.empty_selections.retain(|_, roots| !roots.is_empty());
    finish_edit(system, &team, local, request, facts)
}

/// Removes the machine-local value of an option the declaration no longer
/// has, wherever this root reads it: the workspace value, the instance
/// default, this root's value, and an explicit empty selection.
fn remove_undeclared(local: &mut Local, system_id: &str, root: &str, option_id: &str) {
    if let Some(target) = local.document["systems"].get_mut(system_id) {
        for key in ["options", "instanceDefaults"] {
            if let Some(values) = target[key].as_object_mut() {
                values.remove(option_id);
            }
        }
        if let Some(values) = target["instances"]
            .get_mut(root)
            .and_then(Value::as_object_mut)
        {
            values.remove(option_id);
        }
    }
    if let Some(roots) = local.empty_selections.get_mut(system_id) {
        for ids in roots.values_mut() {
            ids.remove(option_id);
        }
        roots.retain(|_, ids| !ids.is_empty());
    }
    local.empty_selections.retain(|_, roots| !roots.is_empty());
}

/// Prunes what the edit left empty, checks the local document again, and
/// describes the options as the edited root now reads them.
fn finish_edit(
    system: &BuildSystemDeclaration,
    team: &Value,
    mut local: Local,
    request: &EditRequest,
    facts: options::ModelOptionFacts<'_>,
) -> Validation<Value> {
    if local.document["systems"].get(&system.id).is_none() {
        let local = validate_local(serde_json::to_value(local).map_err(|_| invalid())?)?;
        let document = merge(team, &local);
        let stored = effective(system, &document, &local, &request.root);
        let resolved = options::resolve_with_facts(system, &stored, facts);
        return Ok(json!({
            "local": local,
            "options": options::describe_with_facts(system, &resolved, facts, request.model_selection.as_ref())
        }));
    }
    // A no-op reset must not materialize an empty machine override. Limit
    // pruning to the edited system/root; dormant user data stays untouched.
    let target = &mut local.document["systems"][&system.id];
    if target["instances"]
        .get(&request.root)
        .is_some_and(|values| values.as_object().is_some_and(serde_json::Map::is_empty))
    {
        target["instances"]
            .as_object_mut()
            .expect("normalized roots")
            .remove(&request.root);
    }
    if ["options", "instanceDefaults", "instances", "savedChoices"]
        .iter()
        .all(|key| {
            target[*key]
                .as_object()
                .is_some_and(serde_json::Map::is_empty)
        })
        && !local.empty_selections.contains_key(&system.id)
    {
        local.document["systems"]
            .as_object_mut()
            .expect("normalized systems")
            .remove(&system.id);
    }
    // Revalidate aggregate bounds after insertion, without pruning unrelated data.
    let local = validate_local(serde_json::to_value(local).map_err(|_| invalid())?)?;
    let document = merge(team, &local);
    let stored = effective(system, &document, &local, &request.root);
    let resolved = options::resolve_with_facts(system, &stored, facts);
    Ok(json!({
        "local": local,
        "options": options::describe_with_facts(system, &resolved, facts, request.model_selection.as_ref())
    }))
}

/// `build.editIgnoredPaths`: replaces or removes the local ignored-path list.
/// The team document is only read, to report what applies after the edit.
pub fn edit_ignored_paths_command(payload: Value) -> Result<Value, CoreError> {
    let request: EditIgnoredPathsRequest = decode_payload(payload, "build.editIgnoredPaths")?;
    Ok(outcome((|| {
        let team = project_options::validate(request.document)?;
        let mut local = validate_local(request.local)?;
        let document = local
            .document
            .as_object_mut()
            .expect("validated local document");
        match request.patterns {
            Some(patterns) => {
                ignored_paths::check(&patterns)?;
                document.insert("ignoredPaths".to_owned(), json!(patterns));
            }
            None => {
                document.remove("ignoredPaths");
            }
        }
        // Revalidate the aggregate size bound after the insertion.
        let local = validate_local(serde_json::to_value(local).map_err(|_| invalid())?)?;
        let ignored = effective_ignored_paths(&team, &local);
        Ok(("edit", json!({"local":local,"ignoredPaths":ignored})))
    })()))
}
