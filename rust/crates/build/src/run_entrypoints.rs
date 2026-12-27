//! Entrypoints a provider finds in one source file (`buildProviders` 1).
//!
//! A run declared with `entrypoints: true` starts an entrypoint the provider
//! names, such as a class with a `main` method, in one of its projects. Core
//! never reads the source: the provider answers `lithe/build/runEntrypoints`
//! for a file and Core checks that every answer is something the run can
//! start, so the host can save and start it as an ordinary provider run.

use super::decode::{invalid_output, MAX_OUTPUT_BYTES};
use super::manifest::{BuildSystemDeclaration, TaskSource};
use super::plans::{self, OutputPlanRequest, PlanBase, SelectedEntity};
use lithe_plugin_model::Validation;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Version of the `litheRunEntrypoints` document a provider returns.
const ENTRYPOINTS_VERSION: u64 = 0;

/// Most entrypoints one file may name.
const MAX_ENTRYPOINTS: usize = 64;

/// Longest entrypoint name, in bytes.
const MAX_NAME: usize = 256;

/// Longest opaque entrypoint, in bytes, as `launchOptions.entrypoint` allows.
const MAX_ENTRYPOINT: usize = 4096;

/// Detected instances in host order, before loading any provider models.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CandidatesRequest {
    file: String,
    debug: bool,
    instances: Vec<CandidateInstance>,
}

/// Only the declaration facts needed to order providers, never a launch authority.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CandidateInstance {
    root: String,
    provider: bool,
    #[serde(default)]
    entrypoint_runs: Vec<CandidateRun>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CandidateRun {
    debug_configuration_type: Option<String>,
}

/// `build.runEntrypointCandidates`: deepest enclosing roots first, preserving
/// detection order for ties. Actual plans still revalidate the manifest and trust.
pub(crate) fn candidates(request: CandidatesRequest) -> Validation<Value> {
    if request.instances.len() > super::run_types::MAX_INSTANCES {
        return Err(plans::invalid_selection("Too many build instances."));
    }
    let file = super::decode::request_path(&request.file, "file")?;
    let mut matches = Vec::new();
    for (index, instance) in request.instances.iter().enumerate() {
        if !instance.provider
            || !instance.entrypoint_runs.iter().any(|run| {
                !request.debug
                    || run
                        .debug_configuration_type
                        .as_deref()
                        .is_some_and(|id| !id.is_empty())
            })
        {
            continue;
        }
        let root = super::decode::request_path(&instance.root, "root")?;
        if root != file && super::decode::contains(&root, &file) {
            let depth = if root == "." {
                0
            } else {
                root.split('/').count()
            };
            matches.push((std::cmp::Reverse(depth), index));
        }
    }
    matches.sort_by_key(|&(depth, _)| depth);
    Ok(json!(matches
        .into_iter()
        .map(|(_, index)| index)
        .collect::<Vec<_>>()))
}

/// Model paths are workspace-relative and keep their original indices.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    debug: bool,
    project_paths: Vec<String>,
}

impl Selection {
    fn projects(&self) -> Validation<BTreeMap<String, usize>> {
        if self.project_paths.len() > super::model::MAX_PROJECTS {
            return Err(plans::invalid_selection("Too many model projects."));
        }
        let mut paths = BTreeMap::new();
        for (index, path) in self.project_paths.iter().enumerate() {
            let path = super::decode::request_path(path, "project")?;
            paths.entry(path).or_insert(index);
        }
        Ok(paths)
    }
}

/// The source file whose entrypoints the host asks for.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunEntrypointsPlanRequest {
    #[serde(flatten)]
    pub(crate) base: OutputPlanRequest,
    /// Workspace-relative file inside the instance root.
    pub(crate) file: String,
}

/// The plan's configuration and the provider's answer.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecodeRunEntrypointsRequest {
    #[serde(flatten)]
    pub(crate) base: PlanBase,
    pub(crate) result: Value,
    selection: Option<Selection>,
}

/// One entrypoint as the provider names it.
#[derive(Deserialize)]
struct Entrypoint {
    run: String,
    name: String,
    entrypoint: String,
    project: SelectedEntity,
}

fn has_entrypoint_run(build_system: &BuildSystemDeclaration) -> bool {
    build_system
        .run
        .iter()
        .any(|run| run.entrypoints && run.source == TaskSource::Provider)
}

/// `build.runEntrypointsPlan`: asks the provider which entrypoints `file` holds.
pub(crate) fn plan(
    build_system: &BuildSystemDeclaration,
    request: &RunEntrypointsPlanRequest,
) -> Validation<Value> {
    if !has_entrypoint_run(build_system) {
        return Err(plans::unavailable(build_system, "run entrypoints"));
    }
    if request.base.project.is_some() || request.base.output_file.is_some() {
        return Err(plans::invalid_selection(
            "Run entrypoints are found by file, not by project.",
        ));
    }
    let context = plans::PlanContext::new(build_system, &request.base.base)?;
    let file = super::decode::request_path(&request.file, "file")?;
    if super::decode::relative_to(&context.root, &file).is_none_or(|relative| relative == ".") {
        return Err(plans::invalid_selection(
            "The file is outside the build-system root.",
        ));
    }
    let mut params = plans::provider_hints(&request.base)?;
    params.insert("file".to_string(), json!(file));
    let provider = build_system
        .provider
        .as_ref()
        .ok_or_else(|| plans::unavailable(build_system, "a provider"))?;
    context.provider_plan(
        provider,
        "lithe/build/runEntrypoints",
        "litheRunEntrypoints",
        params,
    )
}

/// `build.decodeRunEntrypoints`: the entrypoints the host may save and start, in
/// the provider's order without duplicates. A malformed answer is refused whole.
pub(crate) fn decode(
    build_system: &BuildSystemDeclaration,
    request: &DecodeRunEntrypointsRequest,
) -> Validation<Value> {
    if !has_entrypoint_run(build_system) {
        return Err(plans::unavailable(build_system, "run entrypoints"));
    }
    let context = plans::PlanContext::new(build_system, &request.base)?;
    let result = &request.result;
    if serde_json::to_vec(result).map_or(usize::MAX, |bytes| bytes.len()) > MAX_OUTPUT_BYTES
        || result["format"] != "litheRunEntrypoints"
        || result["version"] != ENTRYPOINTS_VERSION
    {
        return Err(invalid_output("Invalid run entrypoints document."));
    }
    let items = result["entrypoints"]
        .as_array()
        .filter(|items| items.len() <= MAX_ENTRYPOINTS)
        .ok_or_else(|| invalid_output("Run entrypoints hold at most 64 entries."))?;
    let projects = request
        .selection
        .as_ref()
        .map(Selection::projects)
        .transpose()?;
    let debug = request.selection.as_ref().is_some_and(|s| s.debug);
    let mut entrypoints: Vec<Value> = Vec::new();
    for item in items {
        let entry: Entrypoint = serde_json::from_value(item.clone())
            .map_err(|_| invalid_output("Invalid run entrypoint."))?;
        let runnable = build_system.run.iter().find(|run| {
            run.id == entry.run && run.entrypoints && run.source == TaskSource::Provider
        });
        let name = entry.name.trim();
        if runnable.is_none()
            || name.is_empty()
            || name.len() > MAX_NAME
            || name.chars().any(char::is_control)
            || entry.entrypoint.is_empty()
            || entry.entrypoint.len() > MAX_ENTRYPOINT
            || entry.entrypoint.contains('\0')
        {
            return Err(invalid_output(
                "A run entrypoint names a run, a name or an entrypoint this build system cannot start.",
            ));
        }
        let project =
            plans::selection(&entry.project, &context.root, None, "project").map_err(|_| {
                invalid_output("A run entrypoint's project is outside the build-system root.")
            })?;
        let mut decoded = json!({
            "run": entry.run,
            "name": name,
            "entrypoint": entry.entrypoint,
            "project": {"name": project.name, "path": project.path},
        });
        if let Some(projects) = &projects {
            // Even after selecting a match, validate every remaining provider row.
            if !entrypoints.is_empty()
                || (debug
                    && runnable
                        .and_then(|run| run.debug.as_ref()?.configuration_type.as_ref())
                        .is_none())
            {
                continue;
            }
            let Some(index) = projects.get(&project.path) else {
                continue;
            };
            decoded["projectIndex"] = json!(index);
        }
        if !entrypoints.contains(&decoded) {
            entrypoints.push(decoded);
        }
    }
    Ok(json!({ "entrypoints": entrypoints }))
}
