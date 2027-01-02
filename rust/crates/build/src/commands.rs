//! The `build.*` commands: JSON in, outcome envelope out.
//!
//! Commands operating on a declared build system take `{manifest, buildSystemID,
//! request}` and validate the manifest again, as the `plugins.declarative.*`
//! commands do, so a host never has to trust its own cache of a manifest.
//! Malformed payloads fail the call; rejected declarations and requests come
//! back as `{status: "rejected", error}`.

use super::detect::{self, DetectRequest};
use super::invocation::{self, InvocationRequest, VersionCheckRequest};
use super::manifest::BuildSystemDeclaration;
use super::options;
use super::outputs::{
    self, DecodeDependenciesRequest, DecodeDiagnosticsRequest, DecodeModelRequest,
    DecodeTestResultsRequest, SyncFingerprintRequest,
};
use super::plans::{self, OutputPlanRequest, TaskPlanRequest, TestPlanRequest};
use super::run_types::{self, BeforeLaunchTaskPlanRequest, RunConfigurationPlanRequest};
use super::test_discovery::{self, DecodeTestDiscoveryRequest};
use super::tree::{self, ModelTreeRequest};
use super::BuildManifest;
use lithe_plugin_model::{decode_payload, outcome, PluginRejection, Validation};
use lithe_protocol::{CoreError, ErrorCode};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BuildPayload<T> {
    manifest: Value,
    #[serde(rename = "buildSystemID")]
    build_system_id: String,
    /// Routing identity for plans that otherwise contain only relative
    /// paths; the workspace whose saved run configurations
    /// `build.runConfigurationPlan` reads.
    #[serde(default, rename = "workspaceRoot")]
    workspace_root: Option<String>,
    request: T,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResolveOptionsRequest {
    /// Stored option values by option ID.
    #[serde(default)]
    options: BTreeMap<String, Value>,
    /// Lower-priority instance options when editing per-run overrides.
    #[serde(default)]
    inherited_options: BTreeMap<String, Value>,
    /// Positive choices checked in an option editor, encoded into `options`
    /// before resolution.
    #[serde(default)]
    selected_choices: BTreeMap<String, Vec<String>>,
    /// The loaded model's `optionValues`; absent before a model exists, so
    /// values only the model can confirm are kept rather than dropped.
    #[serde(default)]
    model_values: Option<BTreeMap<String, Vec<String>>>,
    /// The loaded model's `optionDefaults`.
    #[serde(default)]
    model_defaults: Option<BTreeMap<String, Vec<String>>>,
    /// The loaded model's `optionExcludePrefixes`.
    #[serde(default)]
    model_exclude_prefixes: Option<BTreeMap<String, String>>,
    /// The loaded model's observed choices, valid for its option fingerprint.
    #[serde(default)]
    model_selection: Option<options::ModelOptionSelection>,
}

fn with_build_system<M: BuildManifest, T: DeserializeOwned>(
    payload: Value,
    command: &str,
    key: &'static str,
    run: impl FnOnce(&BuildSystemDeclaration, &T) -> Validation<Value>,
) -> Result<Value, CoreError> {
    with_manifest::<M, T>(payload, command, key, |build_system, request, _| {
        run(build_system, request)
    })
}

fn with_manifest<M: BuildManifest, T: DeserializeOwned>(
    payload: Value,
    command: &str,
    key: &'static str,
    run: impl FnOnce(&BuildSystemDeclaration, &T, &M) -> Validation<Value>,
) -> Result<Value, CoreError> {
    let payload: BuildPayload<T> = decode_payload(payload, command)?;
    Ok(outcome(M::validate(payload.manifest).and_then(
        |manifest| {
            let build_system = find_build_system(&manifest, &payload.build_system_id)?;
            run(build_system, &payload.request, &manifest).map(|value| (key, value))
        },
    )))
}

fn find_build_system<'m, M: BuildManifest>(
    manifest: &'m M,
    id: &str,
) -> Validation<&'m BuildSystemDeclaration> {
    manifest
        .build_systems()
        .iter()
        .find(|build_system| build_system.id == id)
        .ok_or_else(|| {
            PluginRejection::new(
                "plugin.build.unavailable",
                format!("The plugin declares no build system {id}."),
            )
        })
}

/// `build.runConfigurationPlan`: the argv plan of a saved configuration of a
/// run configuration type the build system declares. It reads the saved
/// configuration from `workspaceRoot`, which it requires; a configuration
/// that is missing, disabled, unavailable or of another provider fails the
/// call, and values the type cannot run are rejected.
pub fn build_run_configuration_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    let command = "build.runConfigurationPlan";
    let payload: BuildPayload<RunConfigurationPlanRequest> = decode_payload(payload, command)?;
    let workspace_root = payload.workspace_root.as_deref().ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "build.runConfigurationPlan needs workspaceRoot",
        )
    })?;
    let request = &payload.request;
    let launch = lithe_execution::declared_launch(
        workspace_root,
        &request.configuration_id,
        request.local_document.clone(),
    )?;
    Ok(outcome(M::validate(payload.manifest).and_then(
        |manifest| {
            if payload.build_system_id == super::manifest::WORKSPACE_SCOPE {
                return run_types::workspace_launch_plan(&manifest, &launch, request)
                    .map(|plan| ("plan", plan));
            }
            let build_system = find_build_system(&manifest, &payload.build_system_id)?;
            run_types::run_configuration_plan(
                manifest.id(),
                manifest.debug_adapters(),
                build_system,
                &launch,
                request,
                &launch.root,
            )
            .map(|plan| ("plan", plan))
        },
    )))
}

/// `build.beforeLaunchTaskPlan`: the argv plan of a before-launch task step
/// as `runConfig.beforeLaunch` returned it, in `workspaceRoot`, which it
/// requires. A task the build system no longer declares, a working directory
/// outside the project, or values the task cannot run fail the call.
pub fn build_before_launch_task_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    let command = "build.beforeLaunchTaskPlan";
    let payload: BuildPayload<BeforeLaunchTaskPlanRequest> = decode_payload(payload, command)?;
    let workspace_root = payload.workspace_root.as_deref().ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "build.beforeLaunchTaskPlan needs workspaceRoot",
        )
    })?;
    let request = &payload.request;
    let launch = lithe_execution::declared_task_launch(
        workspace_root,
        request.task.clone(),
        &request.working_directory,
    )?;
    Ok(outcome(M::validate(payload.manifest).and_then(
        |manifest| {
            let build_system = find_build_system(&manifest, &payload.build_system_id)?;
            run_types::before_launch_task_plan(
                manifest.id(),
                build_system,
                &launch,
                request,
                &launch.root,
            )
            .map(|plan| ("plan", plan))
        },
    )))
}

/// `build.detect`: build-system instances of a workspace, with the models
/// that need no process.
pub fn build_detect_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    let request: DetectRequest = decode_payload(payload, "build.detect")?;
    Ok(outcome(
        detect::detect::<M>(request).map(|detection| ("detection", detection)),
    ))
}

/// `build.invocationPlan`: executable candidates and version probes.
pub fn build_invocation_plan_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_manifest::<M, _>(
        payload,
        "build.invocationPlan",
        "invocation",
        |build_system, request: &InvocationRequest, manifest| {
            invocation::invocation_plan(build_system, request, manifest)
        },
    )
}

/// `build.checkToolVersion`: compares probe output with a declared minimum.
pub fn build_check_tool_version_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.checkToolVersion",
        "version",
        |build_system, request: &VersionCheckRequest| {
            invocation::check_version(build_system, request)
        },
    )
}

/// `build.resolveOptions`: effective option values, choices, and the
/// fingerprint of the configuration.
pub fn build_resolve_options_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.resolveOptions",
        "options",
        |build_system, request: &ResolveOptionsRequest| {
            let facts = options::ModelOptionFacts {
                values: request.model_values.as_ref(),
                defaults: request.model_defaults.as_ref(),
                exclude_prefixes: request.model_exclude_prefixes.as_ref(),
            };
            let mut stored = request.inherited_options.clone();
            stored.extend(request.options.clone());
            let previous = options::resolve_with_facts(build_system, &stored, facts);
            let observation = options::ChoiceObservation::new(
                request.model_selection.as_ref(),
                build_system,
                &previous,
            );
            for (id, selected) in &request.selected_choices {
                let option = build_system.option(id).ok_or_else(|| {
                    PluginRejection::new("plugin.build.invalidOption", "Unknown declared option")
                })?;
                let encoded = options::encode_selected_choices(
                    option,
                    selected,
                    request.inherited_options.contains_key(id),
                    &facts,
                    &previous,
                    observation,
                )?;
                if encoded.is_null() {
                    stored.remove(id);
                } else {
                    stored.insert(id.clone(), encoded);
                }
            }
            let resolved = options::resolve_with_facts(build_system, &stored, facts);
            Ok(options::describe_with_facts(
                build_system,
                &resolved,
                facts,
                request.model_selection.as_ref(),
            ))
        },
    )
}

/// `build.resolveStoredInstanceOptions`: returns validated options for one instance without scanning the workspace.
pub fn build_resolve_stored_instance_options_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.resolveStoredInstanceOptions",
        "options",
        super::stored_options::resolve_instance,
    )
}

/// `build.editStoredOption`: checks a local preference edit against its declaration.
pub fn build_edit_stored_option_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.editStoredOption",
        "edit",
        super::stored_options::edit,
    )
}

/// `build.modelPlan`: the command that prints a command-sourced model.
pub fn build_model_plan_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.modelPlan",
        "plan",
        |build_system, request: &OutputPlanRequest| plans::model_plan(build_system, request),
    )
}

/// `build.taskPlan`: one declared or model task as an argv plan.
pub fn build_task_plan_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.taskPlan",
        "plan",
        |build_system, request: &TaskPlanRequest| plans::task_plan(build_system, request),
    )
}

/// `build.testPlan`: a test run and where its results will be.
pub fn build_test_plan_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.testPlan",
        "plan",
        |build_system, request: &TestPlanRequest| plans::test_plan(build_system, request),
    )
}

/// `build.testDiscoveryPlan`: a command plan or provider request for test discovery.
pub fn build_test_discovery_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.testDiscoveryPlan",
        "plan",
        |build_system, request: &OutputPlanRequest| {
            plans::test_discovery_plan(build_system, request)
        },
    )
}

/// `build.decodeTestDiscovery`: validated, deterministic selectors for native UI.
pub fn build_decode_test_discovery_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeTestDiscovery",
        "discovery",
        |build_system, request: &DecodeTestDiscoveryRequest| {
            test_discovery::decode(build_system, request)
        },
    )
}

/// `build.runEntrypointCandidates`: orders detected providers for a source file.
pub fn build_run_entrypoint_candidates_command(payload: Value) -> Result<Value, CoreError> {
    let request = decode_payload(payload, "build.runEntrypointCandidates")?;
    Ok(outcome(
        super::run_entrypoints::candidates(request).map(|indices| ("candidates", indices)),
    ))
}

/// `build.runEntrypointsPlan`: asks the provider which entrypoints a file holds.
pub fn build_run_entrypoints_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.runEntrypointsPlan",
        "plan",
        |build_system, request: &super::run_entrypoints::RunEntrypointsPlanRequest| {
            super::run_entrypoints::plan(build_system, request)
        },
    )
}

/// `build.decodeRunEntrypoints`: the entrypoints the host may save and start.
pub fn build_decode_run_entrypoints_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeRunEntrypoints",
        "entrypoints",
        |build_system, request: &super::run_entrypoints::DecodeRunEntrypointsRequest| {
            super::run_entrypoints::decode(build_system, request)
        },
    )
}

/// `build.prepareRunPlan`: validates a provider-owned target launch request.
pub fn build_prepare_run_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_manifest::<M, _>(
        payload,
        "build.prepareRunPlan",
        "plan",
        |build_system, request: &super::run_preparation::PrepareRunRequest, _manifest| {
            super::run_preparation::plan(build_system, request)
        },
    )
}

/// `build.decodeRunPreparation`: validates portable process launch data.
pub fn build_decode_run_preparation_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_manifest::<M, _>(
        payload,
        "build.decodeRunPreparation",
        "launch",
        |build_system, request: &super::run_preparation::DecodeRunPreparationRequest, _manifest| {
            super::run_preparation::decode(build_system, request)
        },
    )
}

/// `build.dependencyPlan`: the command that prints a project's dependencies.
pub fn build_dependency_plan_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.dependencyPlan",
        "plan",
        |build_system, request: &OutputPlanRequest| plans::dependency_plan(build_system, request),
    )
}

/// `build.decodeModel`: the normalized model and its run entries.
pub fn build_decode_model_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_manifest::<M, _>(
        payload,
        "build.decodeModel",
        "model",
        |build_system, request: &DecodeModelRequest, manifest| {
            outputs::decode_model(manifest.id(), build_system, request)
        },
    )
}

/// `build.decodeTestResults`: per-case outcomes and a summary.
pub fn build_decode_test_results_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeTestResults",
        "results",
        |build_system, request: &DecodeTestResultsRequest| {
            outputs::decode_test_results(build_system, request)
        },
    )
}

/// Decodes a standalone runner's inline canonical report under its workspace root.
pub fn build_decode_inline_test_results_command(payload: Value) -> Result<Value, CoreError> {
    let results = if payload.get("tests").is_none() {
        Err(super::decode::invalid_output(
            "The standalone test report is missing its tests array.",
        ))
    } else {
        outputs::inline_test_results(&payload, ".")
    };
    Ok(outcome(results.map(|results| ("results", results))))
}

/// `build.decodeDiagnostics`: file diagnostics from process output.
pub fn build_decode_diagnostics_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeDiagnostics",
        "diagnostics",
        |build_system, request: &DecodeDiagnosticsRequest| {
            outputs::decode_diagnostics(build_system, request)
        },
    )
}

/// `build.decodeDependencies`: one project's dependency tree.
pub fn build_decode_dependencies_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeDependencies",
        "dependencies",
        |build_system, request: &DecodeDependenciesRequest| {
            outputs::decode_dependencies(build_system, request)
        },
    )
}

/// `build.syncFingerprint`: a digest of the files the model depends on.
pub fn build_sync_fingerprint_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.syncFingerprint",
        "sync",
        |build_system, request: &SyncFingerprintRequest| {
            outputs::sync_fingerprint(build_system, request)
        },
    )
}

/// `build.modelTree`: a loaded model's projects nested by parent, each with
/// its tasks filed in folders, its dependencies, and its targets.
pub fn build_model_tree_command<M: BuildManifest>(payload: Value) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.modelTree",
        "tree",
        |build_system, request: &ModelTreeRequest| tree::model_tree(build_system, request),
    )
}

/// `build.prepareDebugPlan`: a selected provider run's native debug preparation.
pub fn build_prepare_debug_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.prepareDebugPlan",
        "plan",
        |build, request: &super::run_preparation::PrepareRunRequest| {
            super::debug_preparation::plan(build, request)
        },
    )
}

/// `build.decodeDebugPreparation`: validates portable native debug target facts.
pub fn build_decode_debug_preparation_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeDebugPreparation",
        "preparation",
        |build, request: &super::debug_preparation::DecodeDebugPreparationRequest| {
            super::debug_preparation::decode(build, request)
        },
    )
}

/// `build.resolveModelInputs`: filters optional public models for one consumer.
pub fn build_resolve_model_inputs_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.resolveModelInputs",
        "modelInputs",
        |build, request: &super::model_inputs::ResolveRequest| {
            super::model_inputs::resolve::<M>(build, request)
        },
    )
}

/// `build.configurationPlan`: read native facts through the owning provider.
pub fn build_configuration_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.configurationPlan",
        "plan",
        |declaration, request: &OutputPlanRequest| super::configuration::plan(declaration, request),
    )
}

/// `build.decodeConfiguration`: non-sensitive facts and bounded write bindings.
pub fn build_decode_configuration_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeConfiguration",
        "configuration",
        |declaration, request: &super::configuration::DecodeConfigurationRequest| {
            super::configuration::decode(declaration, request)
        },
    )
}

/// `build.configurationEditPlan`: format-independent provider-owned editing.
pub fn build_configuration_edit_plan_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.configurationEditPlan",
        "plan",
        |declaration, request: &super::configuration::EditPlanRequest| {
            super::configuration::edit_plan(declaration, request)
        },
    )
}

/// `build.decodeConfigurationEdit`: validates a receipt without document bytes.
pub fn build_decode_configuration_edit_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    with_build_system::<M, _>(
        payload,
        "build.decodeConfigurationEdit",
        "edit",
        |declaration, request: &super::configuration::DecodeEditRequest| {
            super::configuration::decode_edit(declaration, request)
        },
    )
}
