//! Argv plans for tasks, tests, model and dependency commands, and the run
//! entries derived from a model.
//!
//! Every plan is the build system's global arguments followed by the
//! command's own, expanded for one selection and one set of option values.
//! Plans always run at the instance root: build tools address nested
//! projects with their own flags, which the templates spell out. Model and
//! dependency sources answered by a provider get a request for that process
//! instead of an argv plan.

use super::decode::{self, join_relative};
use super::manifest::{
    BuildExecution, BuildSystemDeclaration, DependenciesSource, ExecutableCandidate, ModelSource,
    OutputChannel, ProviderDeclaration, RunDeclaration, RunTypeRole, Scope, TaskSource,
    TestDeclaration, TestFilter, TestResultsSource, WorkingDirectory,
};
use super::model::{entry_id, BuildModel, ModelProject};
use super::options::{self, OptionContribution};
use super::template::{self, BuildArgument, Selected, Values, Variable};
use lithe_platform::{paths::is_absolute_path, Platform};
use lithe_plugin_model::{PluginRejection, Validation};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_USER_ARGUMENTS: usize = 64;
const MAX_USER_ARGUMENT: usize = 4_096;
const MAX_SELECTION_TEXT: usize = 1_024;
/// Bounds the report globs a workspace test plan lists; the model's own
/// project limit.
const MAX_REPORT_PROJECTS: usize = super::model::MAX_PROJECTS;
/// Provider methods; their results are the canonical formats of the same
/// name that commands may print.
const PROVIDER_MODEL_METHOD: &str = "lithe/build/model";
const PROVIDER_DEPENDENCIES_METHOD: &str = "lithe/build/dependencies";

pub(crate) fn invalid_selection(message: impl Into<String>) -> PluginRejection {
    PluginRejection::new("plugin.build.invalidSelection", message)
}

pub(crate) fn unavailable(build_system: &BuildSystemDeclaration, what: &str) -> PluginRejection {
    PluginRejection::new(
        "plugin.build.unavailable",
        format!("{} does not declare {what}.", build_system.display_name),
    )
}

/// A project, target, or task the host selected from the model.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SelectedEntity {
    /// Workspace-relative directory; a target or task defaults to its
    /// project's, and a project is required to have one.
    #[serde(default)]
    pub(crate) path: Option<String>,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) tags: Vec<String>,
    /// For model tasks: the execution the model recorded.
    #[serde(default)]
    pub(crate) execution: Option<BuildExecution>,
    #[serde(default)]
    pub(crate) properties: BTreeMap<String, String>,
}

/// Fields every plan request shares.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanBase {
    /// Host-resolved public input snapshot, validated against declared slots.
    #[serde(default)]
    pub(crate) model_inputs: Option<Value>,
    /// Instance root, workspace-relative.
    pub(crate) root: String,
    /// Stored option values by option ID.
    #[serde(default)]
    pub(crate) options: BTreeMap<String, Value>,
    /// Absolute installed plugin directory, for `${pluginDir}`.
    #[serde(default)]
    pub(crate) plugin_directory: Option<String>,
    /// Absolute writable directory of this plugin for this workspace.
    #[serde(default)]
    pub(crate) workspace_state_directory: Option<String>,
    /// Whether the user trusts the workspace, from `toolchains.catalogState`.
    /// Absent means untrusted: a plan that runs project code is then refused
    /// with [`UNTRUSTED_WORKSPACE`].
    #[serde(default)]
    pub(crate) project_code_allowed: bool,
}

/// Refusal of a plan that would run project code in a workspace the user has
/// not trusted. The host asks for trust before a user action and leaves an
/// automatic load undone.
pub(crate) const UNTRUSTED_WORKSPACE: &str = "plugin.build.untrustedWorkspace";

fn untrusted(build_system: &BuildSystemDeclaration) -> PluginRejection {
    PluginRejection::new(
        UNTRUSTED_WORKSPACE,
        format!(
            "{} would run project code; the workspace is not trusted.",
            build_system.display_name
        ),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskPlanRequest {
    #[serde(flatten)]
    pub(crate) base: PlanBase,
    /// A task declaration ID.
    pub(crate) task: String,
    #[serde(default)]
    pub(crate) project: Option<SelectedEntity>,
    #[serde(default)]
    pub(crate) target: Option<SelectedEntity>,
    /// The model task, when `task` is a `fromModel` template.
    #[serde(default)]
    pub(crate) model_task: Option<SelectedEntity>,
    #[serde(default)]
    pub(crate) user_arguments: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TestPlanRequest {
    #[serde(flatten)]
    pub(crate) base: PlanBase,
    #[serde(flatten)]
    pub(crate) run: TestRunRequest,
}

/// Selection, arguments and report roots of one test run.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TestRunRequest {
    #[serde(default)]
    pub(crate) project: Option<SelectedEntity>,
    #[serde(default)]
    pub(crate) target: Option<SelectedEntity>,
    #[serde(default)]
    pub(crate) suite: Option<String>,
    #[serde(default)]
    pub(crate) case: Option<String>,
    #[serde(default)]
    pub(crate) user_arguments: Vec<String>,
    /// Workspace-relative project directories from the current model; a
    /// workspace run collects reports from each of them.
    #[serde(default)]
    pub(crate) projects: Vec<String>,
    /// One declared public namespace; values remain opaque to Core.
    #[serde(default)]
    pub(crate) selector_kind: Option<String>,
    #[serde(default)]
    pub(crate) selectors: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutputPlanRequest {
    #[serde(flatten)]
    pub(crate) base: PlanBase,
    #[serde(default)]
    pub(crate) project: Option<SelectedEntity>,
    /// Fresh absolute host-owned path, for `"output": "outputFile"` commands.
    #[serde(default)]
    pub(crate) output_file: Option<String>,
    /// Provider sources only: the user asked to reload, or the host reloads
    /// after a sync file changed, so the provider must not answer from a
    /// snapshot of its own. Command sources ignore it.
    #[serde(default)]
    pub(crate) refresh: bool,
    /// Provider sources only: the build tool the host resolved for this
    /// build system's invocation. Absent when resolution failed; the provider
    /// then looks the tool up itself. Command sources ignore it.
    #[serde(default)]
    pub(crate) tool: Option<ProviderTool>,
}

/// The build tool the host resolved for a provider request.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderTool {
    /// Absolute path of the executable, after the host applied wrappers,
    /// environment variables, `PATH`, and the user's override.
    pub(crate) executable: String,
    /// Selected runtime inputs, independent of the runtime the backend
    /// process itself runs on.
    #[serde(default)]
    pub(crate) environment: BTreeMap<String, String>,
}

/// Validates what the host adds to a provider request and returns the
/// params it contributes: `refresh` only when set and `tool` only when
/// resolved, so a request without them matches a host that predates both.
pub(crate) fn provider_hints(request: &OutputPlanRequest) -> Validation<Map<String, Value>> {
    let mut params = Map::new();
    if request.refresh {
        params.insert("refresh".to_string(), json!(true));
    }
    if let Some(tool) = &request.tool {
        let executable = &tool.executable;
        // The provider starts this file; surrounding whitespace or control
        // characters would make it run something other than what the host
        // resolved.
        let usable = !executable.is_empty()
            && executable.trim() == executable
            && !executable.chars().any(char::is_control)
            && is_absolute_path(executable, launch_platform());
        if !usable {
            return Err(invalid_selection(
                "tool.executable must be an absolute path.",
            ));
        }
        params.insert("tool".to_string(), json!({ "executable": executable }));
        if tool.environment.len() > 64
            || tool.environment.iter().any(|(key, value)| {
                !lithe_plugin_model::is_environment_name(key)
                    || value.len() > 32768
                    || value.contains('\0')
            })
        {
            return Err(invalid_selection(
                "The resolved tool environment is invalid or too large.",
            ));
        }
        if !tool.environment.is_empty() {
            params.insert("environment".to_string(), json!(tool.environment));
        }
    }
    Ok(params)
}

/// A selection resolved against the instance root.
pub(crate) struct Selection {
    pub(crate) name: String,
    /// Workspace-relative directory.
    pub(crate) path: String,
    /// Directory relative to the instance root.
    pub(crate) relative: String,
    pub(crate) tags: Vec<String>,
    pub(crate) execution: Option<BuildExecution>,
    pub(crate) properties: BTreeMap<String, String>,
}

impl Selection {
    /// Typed test selectors retain the workspace-relative path across round trips.
    pub(crate) fn test_selector(&self) -> Value {
        json!({
            "name": self.name, "path": self.path,
            "tags": self.tags, "properties": self.properties,
        })
    }

    fn selected(&self) -> Selected<'_> {
        Selected {
            name: &self.name,
            path: &self.relative,
            properties: &self.properties,
        }
    }
}

fn selection_text(value: &str, what: &str) -> Validation<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || value.len() > MAX_SELECTION_TEXT || value.chars().any(char::is_control)
    {
        return Err(invalid_selection(format!(
            "The {what} is empty or not printable."
        )));
    }
    Ok(value.to_string())
}

pub(crate) fn selection(
    entity: &SelectedEntity,
    root: &str,
    default_path: Option<&str>,
    what: &str,
) -> Validation<Selection> {
    let path = match (&entity.path, default_path) {
        (Some(path), _) => decode::request_path(path, what)?,
        (None, Some(path)) => path.to_string(),
        (None, None) => return Err(invalid_selection(format!("The {what} needs a path."))),
    };
    let relative = decode::relative_to(root, &path).ok_or_else(|| {
        invalid_selection(format!("The {what} is outside the build-system root."))
    })?;
    for value in entity.properties.values() {
        if value.contains('\0') || value.len() > MAX_SELECTION_TEXT {
            return Err(invalid_selection(format!("A {what} property is invalid.")));
        }
    }
    Ok(Selection {
        name: selection_text(&entity.name, &format!("{what} name"))?,
        path,
        relative,
        tags: entity.tags.clone(),
        execution: entity.execution,
        properties: entity.properties.clone(),
    })
}

/// Options and directories of one plan request.
pub(crate) struct PlanContext<'a> {
    pub(crate) build_system: &'a BuildSystemDeclaration,
    pub(crate) root: String,
    pub(crate) contribution: OptionContribution,
    pub(crate) fingerprint: String,
    /// Effective option values by option ID.
    option_values: BTreeMap<String, Value>,
    model_inputs: Option<Value>,
    plugin_directory: Option<String>,
    workspace_state_directory: Option<String>,
    project_code_allowed: bool,
}

/// The OS interpreting launch paths can differ from the client OS.
fn launch_platform() -> Platform {
    if lithe_workspace::is_remote() {
        Platform::Unix
    } else {
        Platform::HOST
    }
}

fn host_directory(value: &Option<String>, name: &str) -> Validation<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let trimmed = value.trim_end_matches(['/', '\\']);
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || !is_absolute_path(trimmed, launch_platform())
    {
        return Err(invalid_selection(format!(
            "The {name} must be an absolute path."
        )));
    }
    Ok(Some(trimmed.to_string()))
}

impl<'a> PlanContext<'a> {
    pub(crate) fn new(
        build_system: &'a BuildSystemDeclaration,
        base: &PlanBase,
    ) -> Validation<Self> {
        match (&base.model_inputs, build_system.model_inputs.is_empty()) {
            (None, true) => {}
            (Some(value), false) => super::model_inputs::check_snapshot(build_system, value)?,
            _ => {
                return Err(invalid_selection(
                    "The provider needs exactly its declared shared model inputs.",
                ))
            }
        }
        Self::with_model_options(build_system, base, options::ModelOptionFacts::default())
    }

    fn with_model_options(
        build_system: &'a BuildSystemDeclaration,
        base: &PlanBase,
        facts: options::ModelOptionFacts<'_>,
    ) -> Validation<Self> {
        let resolved = options::resolve_with_facts(build_system, &base.options, facts);
        let contribution = options::contribution(build_system, &resolved)?;
        let fingerprint = options::fingerprint(build_system, &resolved);
        Ok(Self {
            build_system,
            model_inputs: base.model_inputs.clone(),
            root: decode::request_path(&base.root, "root")?,
            contribution,
            fingerprint,
            option_values: resolved.values,
            plugin_directory: host_directory(&base.plugin_directory, "pluginDirectory")?,
            workspace_state_directory: host_directory(
                &base.workspace_state_directory,
                "workspaceStateDirectory",
            )?,
            project_code_allowed: base.project_code_allowed,
        })
    }

    /// This context for plans that are only checked and never returned to the
    /// host, which therefore run nothing and need no trusted workspace.
    pub(crate) fn validating(mut self) -> Self {
        self.project_code_allowed = true;
        self
    }

    pub(crate) fn values<'v>(&'v self, user_arguments: &'v [String]) -> Values<'v> {
        Values {
            root: &self.root,
            option_arguments: &self.contribution.arguments,
            user_arguments,
            plugin_dir: self.plugin_directory.as_deref(),
            workspace_state_dir: self.workspace_state_directory.as_deref(),
            ..Values::default()
        }
    }

    /// Global arguments followed by `arguments`, as one plan.
    pub(crate) fn plan(
        &self,
        arguments: &[BuildArgument],
        values: &Values<'_>,
        execution: BuildExecution,
        extra: Map<String, Value>,
    ) -> Validation<Value> {
        let mut argv = template::expand(&self.build_system.invocation.global_arguments, values)?;
        argv.extend(template::expand(arguments, values)?);
        self.plan_with_arguments(argv, execution, extra)
    }

    pub(crate) fn plan_with_arguments(
        &self,
        arguments: Vec<String>,
        execution: BuildExecution,
        extra: Map<String, Value>,
    ) -> Validation<Value> {
        // A model or dependency command states whether it runs project code; any
        // other command runs the build tool on the project, so it does.
        let executes = extra
            .get("executesProjectCode")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if executes && !self.project_code_allowed {
            return Err(untrusted(self.build_system));
        }
        let mut plan = json!({
            "buildSystemID": self.build_system.id,
            "root": self.root,
            "arguments": arguments,
            "environment": self.contribution.environment,
            "workingDirectory": self.root,
            "execution": execution,
            "optionFingerprint": self.fingerprint,
        });
        if let Value::Object(object) = &mut plan {
            object.extend(extra);
        }
        Ok(plan)
    }

    /// A request for the provider process. Paths in `params` are relative
    /// to the workspace folder the host sent in `initialize`; options come
    /// as their effective values and as the arguments and environment they
    /// would contribute to a command line, so the provider can hand either
    /// to the tool. `params` already holds the source's own fields and the
    /// host's `refresh` and `tool` hints.
    ///
    /// An execution (`execution`) or a run preparation runs the project, so it
    /// needs a trusted workspace whatever the provider declares; a request that
    /// only reads the project needs it when the provider runs project code.
    pub(crate) fn provider_plan(
        &self,
        provider: &ProviderDeclaration,
        method: &str,
        decoder: &str,
        mut params: Map<String, Value>,
    ) -> Validation<Value> {
        let runs = matches!(decoder, "execution" | "litheRunPreparation");
        if (runs || provider.executes_project_code()) && !self.project_code_allowed {
            return Err(untrusted(self.build_system));
        }
        let option_arguments: Vec<&String> = self
            .contribution
            .arguments
            .iter()
            .flat_map(|(_, arguments)| arguments)
            .collect();
        params.insert("buildSystemID".to_string(), json!(self.build_system.id));
        params.insert("root".to_string(), json!(self.root));
        params.insert("options".to_string(), json!(self.option_values));
        params.insert("optionArguments".to_string(), json!(option_arguments));
        let mut environment = params
            .remove("environment")
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        environment.extend(
            self.contribution
                .environment
                .iter()
                .map(|(key, value)| (key.clone(), json!(value))),
        );
        params.insert("environment".to_string(), json!(environment));
        if let Some(inputs) = &self.model_inputs {
            params.insert("modelInputs".into(), inputs.clone());
        }
        Ok(json!({
            "buildSystemID": self.build_system.id,
            "root": self.root,
            "provider": { "method": method, "params": params },
            "decoder": decoder,
            "executesProjectCode": provider.executes_project_code(),
            "mayUseNetwork": provider.may_use_network(),
            "optionFingerprint": self.fingerprint,
        }))
    }
}

/// The provider a validated declaration names for one of its sources.
fn declared_provider(build_system: &BuildSystemDeclaration) -> Validation<&ProviderDeclaration> {
    build_system
        .provider
        .as_ref()
        .ok_or_else(|| unavailable(build_system, "a provider"))
}

pub(crate) fn check_user_arguments(
    arguments: &[String],
    declared: &[BuildArgument],
) -> Validation<()> {
    if arguments.is_empty() {
        return Ok(());
    }
    if !template::uses(declared, &template::Variable::UserArguments) {
        return Err(invalid_selection("This command takes no extra arguments."));
    }
    check_argument_limits(arguments)
}

/// Provider calls accept raw argument values without a CLI placeholder.
pub(crate) fn check_argument_limits(arguments: &[String]) -> Validation<()> {
    if arguments.len() > MAX_USER_ARGUMENTS
        || arguments
            .iter()
            .any(|argument| argument.contains('\0') || argument.len() > MAX_USER_ARGUMENT)
    {
        return Err(invalid_selection(
            "The extra arguments are too long or contain NUL.",
        ));
    }
    Ok(())
}

/// Validates a host-allocated output file path.
pub(crate) fn output_file(
    value: Option<&str>,
    channel: OutputChannel,
) -> Validation<Option<String>> {
    match (channel, value) {
        (OutputChannel::Stdout, _) => Ok(None),
        (OutputChannel::OutputFile, None) => Err(invalid_selection(
            "This command writes to a file; pass outputFile.",
        )),
        (OutputChannel::OutputFile, Some(path)) => {
            // The path becomes part of an argument; surrounding whitespace or
            // control characters would change which file the tool writes.
            let usable = !path.is_empty()
                && path.trim() == path
                && !path.chars().any(char::is_control)
                && is_absolute_path(path, launch_platform());
            if !usable {
                return Err(invalid_selection("outputFile must be an absolute path."));
            }
            Ok(Some(path.to_string()))
        }
    }
}

/// Which scope a selection addresses.
fn selected_scope(project: bool, target: bool) -> Scope {
    match (project, target) {
        (_, true) => Scope::Target,
        (true, false) => Scope::Project,
        (false, false) => Scope::Workspace,
    }
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Workspace => "the workspace",
        Scope::Project => "a project",
        Scope::Target => "a target",
    }
}

/// `build.taskPlan`.
pub(crate) fn task_plan(
    build_system: &BuildSystemDeclaration,
    request: &TaskPlanRequest,
) -> Validation<Value> {
    let context = PlanContext::new(build_system, &request.base)?;
    let declaration = build_system.task(&request.task).ok_or_else(|| {
        invalid_selection(format!(
            "{} has no task {}.",
            build_system.display_name, request.task
        ))
    })?;
    if declaration.source == TaskSource::Provider {
        check_argument_limits(&request.user_arguments)?;
    } else {
        check_user_arguments(&request.user_arguments, &declaration.arguments)?;
    }
    let project = request
        .project
        .as_ref()
        .map(|project| selection(project, &context.root, None, "project"))
        .transpose()?;
    let mut values = context.values(&request.user_arguments);
    let execution;
    let target;
    let task;
    if declaration.from_model {
        let (Some(project), Some(model_task)) = (&project, &request.model_task) else {
            return Err(invalid_selection(
                "A model task needs its project and modelTask.",
            ));
        };
        if request.target.is_some() {
            return Err(invalid_selection("A model task does not take a target."));
        }
        let selected = selection(model_task, &context.root, Some(&project.path), "task")?;
        execution = selected.execution.unwrap_or(declaration.execution);
        task = Some(selected);
        target = None;
    } else {
        if request.model_task.is_some() {
            return Err(invalid_selection(format!(
                "{} is not a model task.",
                declaration.id
            )));
        }
        target = request
            .target
            .as_ref()
            .map(|entity| {
                let project = project
                    .as_ref()
                    .ok_or_else(|| invalid_selection("A target needs its project."))?;
                selection(entity, &context.root, Some(&project.path), "target")
            })
            .transpose()?;
        let scope = selected_scope(project.is_some(), target.is_some());
        if !declaration.scopes.contains(&scope) {
            return Err(invalid_selection(format!(
                "The task {} does not run on {}.",
                declaration.id,
                scope_name(scope)
            )));
        }
        if !target_matches(target.as_ref(), &declaration.target_tags) {
            return Err(invalid_selection(format!(
                "The task {} does not apply to this target.",
                declaration.id
            )));
        }
        execution = declaration.execution;
        task = None;
    }
    values.project = project.as_ref().map(Selection::selected);
    values.target = target.as_ref().map(Selection::selected);
    values.task = task.as_ref().map(Selection::selected);
    if declaration.source == TaskSource::Provider {
        // A model may override the template execution; do not turn an
        // unbounded application/service into a single bounded RPC task.
        if execution != BuildExecution::Task {
            return Err(invalid_selection(
                "A provider task supports task execution only.",
            ));
        }
        let mut params = Map::new();
        params.insert("task".to_string(), json!(request.task));
        params.insert("userArguments".to_string(), json!(request.user_arguments));
        for (name, selected) in [
            ("project", &project),
            ("target", &target),
            ("modelTask", &task),
        ] {
            if let Some(selected) = selected {
                params.insert(
                    name.to_string(),
                    json!({
                        "name": selected.name, "path": selected.path,
                        "tags": selected.tags, "properties": selected.properties
                    }),
                );
            }
        }
        return context.provider_plan(
            declared_provider(build_system)?,
            "lithe/build/execute",
            "execution",
            params,
        );
    }
    context.plan(&declaration.arguments, &values, execution, Map::new())
}

fn check_test_text(value: &Option<String>, what: &str) -> Validation<()> {
    if let Some(value) = value {
        selection_text(value, what)?;
    }
    Ok(())
}

/// Discovers the instance's tests; individual selectors are validated on decode.
pub(crate) fn test_discovery_plan(
    build_system: &BuildSystemDeclaration,
    request: &OutputPlanRequest,
) -> Validation<Value> {
    let test = build_system
        .test
        .as_ref()
        .filter(|test| test.discovers_tests())
        .ok_or_else(|| unavailable(build_system, "test discovery"))?;
    if request.project.is_some() {
        return Err(invalid_selection(
            "Test discovery addresses the whole instance.",
        ));
    }
    let context = PlanContext::new(build_system, &request.base)?;
    if let Some(command) = &test.discovery_command {
        let output = OutputChannel::OutputFile;
        let output_file = output_file(request.output_file.as_deref(), output)?;
        let mut values = context.values(&[]);
        values.output_file = output_file.as_deref();
        return context.plan(
            &command.arguments,
            &values,
            BuildExecution::Task,
            output_extra(
                output,
                json!("litheTestDiscovery"),
                command.executes_project_code,
                command.may_use_network,
            ),
        );
    }
    if request.output_file.is_some() {
        return Err(invalid_selection(
            "A provider returns test discovery directly.",
        ));
    }
    context.provider_plan(
        declared_provider(build_system)?,
        "lithe/build/discoverTests",
        "litheTestDiscovery",
        provider_hints(request)?,
    )
}

/// Whether a selected target carries one of the declared tags; no tags
/// accept every target.
fn target_matches(target: Option<&Selection>, tags: &[String]) -> bool {
    target.is_none_or(|target| tags.is_empty() || target.tags.iter().any(|tag| tags.contains(tag)))
}

/// `build.testPlan`: the command and where its results will be.
pub(crate) fn test_plan(
    build_system: &BuildSystemDeclaration,
    request: &TestPlanRequest,
) -> Validation<Value> {
    let test = build_system
        .test
        .as_ref()
        .ok_or_else(|| unavailable(build_system, "tests"))?;
    let context = PlanContext::new(build_system, &request.base)?;
    test_plan_with_selection(&context, test, &request.run).map(|(plan, _)| plan)
}

/// Normalized test selections shared by command and provider plans.
pub(crate) struct TestSelection {
    pub(crate) project: Option<Selection>,
    pub(crate) target: Option<Selection>,
}

/// Validates and expands the plan before returning its normalized selection.
pub(crate) fn test_plan_with_selection(
    context: &PlanContext<'_>,
    test: &TestDeclaration,
    request: &TestRunRequest,
) -> Validation<(Value, TestSelection)> {
    let build_system = context.build_system;
    if test.source == TaskSource::Provider {
        check_argument_limits(&request.user_arguments)?;
    } else {
        check_user_arguments(&request.user_arguments, &test.arguments)?;
    }
    if let Some(kind) = &request.selector_kind {
        if !test.selector_kinds.contains(kind)
            || request.suite.is_some()
            || request.case.is_some()
            || request.selectors.len() > 64
            || request.selectors.iter().any(|value| {
                value.is_empty() || value.len() > 4096 || value.chars().any(char::is_control)
            })
        {
            return Err(invalid_selection(
                "Unsupported, conflicting or invalid opaque test selectors.",
            ));
        }
    } else if !request.selectors.is_empty() {
        return Err(invalid_selection(
            "Opaque test selectors need their declared namespace.",
        ));
    }
    check_test_text(&request.suite, "test suite")?;
    check_test_text(&request.case, "test case")?;
    for (requested, filter) in [
        (request.suite.is_some(), TestFilter::Suite),
        (request.case.is_some(), TestFilter::Case),
    ] {
        if requested && !test.filters.contains(&filter) {
            return Err(invalid_selection(format!(
                "{} cannot select a single test {filter:?}.",
                build_system.display_name
            )));
        }
    }
    let project = request
        .project
        .as_ref()
        .map(|project| selection(project, &context.root, None, "project"))
        .transpose()?;
    let target = request
        .target
        .as_ref()
        .map(|entity| {
            let project = project
                .as_ref()
                .ok_or_else(|| invalid_selection("A target needs its project."))?;
            selection(entity, &context.root, Some(&project.path), "target")
        })
        .transpose()?;
    let scope = selected_scope(project.is_some(), target.is_some());
    if !test.scopes.contains(&scope) {
        return Err(invalid_selection(format!(
            "{} does not run tests on {}.",
            build_system.display_name,
            scope_name(scope)
        )));
    }
    if !target_matches(target.as_ref(), &test.target_tags) {
        return Err(invalid_selection(format!(
            "{} does not run tests on this target.",
            build_system.display_name
        )));
    }
    let mut values = context.values(&request.user_arguments);
    values.project = project.as_ref().map(Selection::selected);
    values.target = target.as_ref().map(Selection::selected);
    values.suite = request.suite.as_deref();
    values.case = request.case.as_deref();
    // Declaring a filter does not make every combination expressible: a
    // case that only means something inside its suite (`-Dtest=Suite#case`,
    // `--tests Suite.case`) would otherwise silently widen to every test.
    for (requested, variables, what) in [
        (
            request.suite.is_some(),
            &[Variable::TestSuite][..],
            "a test suite",
        ),
        (
            request.case.is_some(),
            &[Variable::TestCase, Variable::TestCaseRegex][..],
            "this test case without its suite",
        ),
    ] {
        if test.source != TaskSource::Provider
            && requested
            && !template::applies_any(&test.arguments, &values, variables)
        {
            return Err(invalid_selection(format!(
                "{} cannot select {what}.",
                build_system.display_name
            )));
        }
    }
    let directories = match &project {
        Some(project) => vec![project.path.clone()],
        None => {
            let mut directories = BTreeSet::from([context.root.clone()]);
            for path in request.projects.iter().take(MAX_REPORT_PROJECTS) {
                let path = decode::request_path(path, "project")?;
                if decode::contains(&context.root, &path) {
                    directories.insert(path);
                }
            }
            directories.into_iter().collect()
        }
    };
    let reports = |globs: &[String]| -> Vec<String> {
        directories
            .iter()
            .flat_map(|directory| globs.iter().map(|glob| join_relative(directory, glob)))
            .collect()
    };
    let results = match &test.results {
        None => Value::Null,
        Some(TestResultsSource::JunitXml { reports: globs }) => json!({
            "decoder": "junitXml",
            "reports": reports(globs),
        }),
        Some(TestResultsSource::LitheTestResults { reports: globs }) => json!({
            "decoder": "litheTestResults",
            "reports": reports(globs),
        }),
        Some(TestResultsSource::Provider) => json!({ "decoder": "provider" }),
    };
    let mut extra = Map::new();
    extra.insert("results".to_string(), results);
    if test.source == TaskSource::Provider {
        let mut params = Map::new();
        params.insert("userArguments".to_string(), json!(request.user_arguments));
        if let Some(kind) = &request.selector_kind {
            params.insert("selectorKind".to_string(), json!(kind));
            params.insert("selectors".to_string(), json!(request.selectors));
        }

        if matches!(test.results, Some(TestResultsSource::Provider)) {
            params.insert("testResults".to_string(), json!(true));
        }
        // Filters stay separate values; the owning backend interprets them
        // using its upstream test engine, never a host-generated CLI string.
        for (name, value) in [("suite", &request.suite), ("case", &request.case)] {
            if let Some(value) = value {
                params.insert(name.to_string(), json!(value));
            }
        }
        for (name, selected) in [("project", &project), ("target", &target)] {
            if let Some(selected) = selected {
                params.insert(name.to_string(), selected.test_selector());
            }
        }
        let mut plan = context.provider_plan(
            declared_provider(build_system)?,
            "lithe/build/test",
            "execution",
            params,
        )?;
        plan.as_object_mut()
            .expect("provider plan is an object")
            .extend(extra);
        return Ok((plan, TestSelection { project, target }));
    }
    let plan = context.plan(&test.arguments, &values, BuildExecution::Task, extra)?;
    Ok((plan, TestSelection { project, target }))
}

fn output_extra(
    output: OutputChannel,
    decoder: Value,
    executes_project_code: bool,
    may_use_network: bool,
) -> Map<String, Value> {
    let mut extra = Map::new();
    extra.insert("output".to_string(), json!(output));
    extra.insert("decoder".to_string(), decoder);
    extra.insert(
        "executesProjectCode".to_string(),
        json!(executes_project_code),
    );
    extra.insert("mayUseNetwork".to_string(), json!(may_use_network));
    extra
}

/// `build.modelPlan`: the command that prints the model, or the provider
/// request that returns it. Static and integration models need neither;
/// `build.decodeModel` reads them.
pub(crate) fn model_plan(
    build_system: &BuildSystemDeclaration,
    request: &OutputPlanRequest,
) -> Validation<Value> {
    if matches!(build_system.model, Some(ModelSource::Provider)) {
        if request.project.is_some() {
            return Err(invalid_selection(
                "The model request covers the whole instance.",
            ));
        }
        let context = PlanContext::new(build_system, &request.base)?;
        return context.provider_plan(
            declared_provider(build_system)?,
            PROVIDER_MODEL_METHOD,
            "litheBuildModel",
            provider_hints(request)?,
        );
    }
    let Some(ModelSource::Command {
        arguments,
        output,
        decoder,
        executes_project_code,
        may_use_network,
        ..
    }) = &build_system.model
    else {
        return Err(PluginRejection::new(
            "plugin.build.unavailable",
            format!(
                "{} reads its model without a command; use build.decodeModel.",
                build_system.display_name
            ),
        ));
    };
    if request.project.is_some() {
        return Err(invalid_selection(
            "The model command covers the whole instance.",
        ));
    }
    let context = PlanContext::new(build_system, &request.base)?;
    let output_file = output_file(request.output_file.as_deref(), *output)?;
    let mut values = context.values(&[]);
    values.output_file = output_file.as_deref();
    if lithe_workspace::is_remote() {
        if *executes_project_code && !request.base.project_code_allowed {
            return Err(untrusted(build_system));
        }
        let paths = template::package_inputs(arguments, &values)?;
        if !paths.is_empty() && values.plugin_dir.is_none() {
            return Ok(json!({"requiredPackagePaths": paths}));
        }
    }
    context.plan(
        arguments,
        &values,
        BuildExecution::Task,
        output_extra(
            *output,
            json!(decoder),
            *executes_project_code,
            *may_use_network,
        ),
    )
}

/// `build.dependencyPlan`.
pub(crate) fn dependency_plan(
    build_system: &BuildSystemDeclaration,
    request: &OutputPlanRequest,
) -> Validation<Value> {
    let source = build_system
        .dependencies
        .as_ref()
        .ok_or_else(|| unavailable(build_system, "dependencies"))?;
    let context = PlanContext::new(build_system, &request.base)?;
    let project = request
        .project
        .as_ref()
        .map(|project| selection(project, &context.root, None, "project"))
        .transpose()?;
    let check_scope = |scopes: &[Scope]| {
        let scope = selected_scope(project.is_some(), false);
        if !scopes.contains(&scope) {
            return Err(invalid_selection(format!(
                "{} does not list dependencies of {}.",
                build_system.display_name,
                scope_name(scope)
            )));
        }
        Ok(())
    };
    match source {
        DependenciesSource::Command {
            scopes,
            arguments,
            output,
            decoder,
            executes_project_code,
            may_use_network,
            ..
        } => {
            check_scope(scopes)?;
            let output_file = output_file(request.output_file.as_deref(), *output)?;
            let mut values = context.values(&[]);
            values.project = project.as_ref().map(Selection::selected);
            values.output_file = output_file.as_deref();
            context.plan(
                arguments,
                &values,
                BuildExecution::Task,
                output_extra(
                    *output,
                    json!(decoder),
                    *executes_project_code,
                    *may_use_network,
                ),
            )
        }
        DependenciesSource::Provider { scopes } => {
            check_scope(scopes)?;
            let mut params = provider_hints(request)?;
            params.insert(
                "project".to_string(),
                project.as_ref().map_or(
                    Value::Null,
                    |project| json!({ "name": project.name, "path": project.path }),
                ),
            );
            context.provider_plan(
                declared_provider(build_system)?,
                PROVIDER_DEPENDENCIES_METHOD,
                "litheDependencies",
                params,
            )
        }
    }
}

// MARK: Run entries

/// The bare command of a build system whose only candidate is one; run
/// entries then need no executable resolution of their own.
fn sole_command(build_system: &BuildSystemDeclaration) -> Option<&str> {
    match build_system.invocation.executables.as_slice() {
        [ExecutableCandidate {
            source: super::manifest::ExecutableSource::Command { command },
            platforms,
            ..
        }] if platforms.is_empty() => Some(command),
        _ => None,
    }
}

fn project_selection(project: &ModelProject, root: &str) -> Option<Selection> {
    Some(Selection {
        name: project.name.clone(),
        path: project.path.clone(),
        relative: decode::relative_to(root, &project.path)?,
        tags: Vec::new(),
        execution: None,
        properties: project.properties.clone(),
    })
}

struct EntryParts<'a> {
    run: &'a RunDeclaration,
    project: &'a ModelProject,
    name: String,
    arguments: Vec<String>,
    execution: BuildExecution,
    extension: Map<String, Value>,
    run_type: Option<Value>,
    binding: (&'static str, String),
}

/// Run entries at the given options, from every run declaration. Entries
/// whose templates need a value the model did not record are left out.
pub(crate) fn run_entries(
    plugin_id: &str,
    build_system: &BuildSystemDeclaration,
    model: &BuildModel,
    root: &str,
    stored_options: &BTreeMap<String, Value>,
    source: Option<&str>,
) -> Validation<Vec<Value>> {
    if build_system.run.is_empty() {
        return Ok(Vec::new());
    }
    let base = PlanBase {
        model_inputs: None,
        root: root.to_string(),
        options: stored_options.clone(),
        plugin_directory: None,
        workspace_state_directory: None,
        // Entries only expand templates for the run list; starting one asks for
        // a plan of its own, which checks trust.
        project_code_allowed: false,
    };
    let context = PlanContext::with_model_options(
        build_system,
        &base,
        options::ModelOptionFacts {
            values: Some(&model.option_values),
            defaults: Some(&model.option_defaults),
            exclude_prefixes: Some(&model.option_exclude_prefixes),
        },
    )?;
    let projects: BTreeMap<&str, &ModelProject> = model
        .projects
        .iter()
        .map(|project| (project.id.as_str(), project))
        .collect();
    let mut parts = Vec::new();
    for run in &build_system.run {
        // A provider-owned launch is prepared on demand; it must not be
        // persisted as a command or emitted with an empty argument list.
        if run.source == TaskSource::Provider {
            continue;
        }
        if let Some(from) = &run.from_targets {
            for target in model
                .targets
                .iter()
                .filter(|target| target.tags.iter().any(|tag| from.tags.contains(tag)))
            {
                let Some(project) = projects.get(target.project_id.as_str()) else {
                    continue;
                };
                let (Some(project_selection), Some(relative)) = (
                    project_selection(project, &context.root),
                    decode::relative_to(&context.root, &target.path),
                ) else {
                    continue;
                };
                let target_selection = Selection {
                    name: target.name.clone(),
                    path: target.path.clone(),
                    relative,
                    tags: target.tags.clone(),
                    execution: None,
                    properties: target.properties.clone(),
                };
                let mut values = context.values(&[]);
                values.project = Some(project_selection.selected());
                values.target = Some(target_selection.selected());
                if let Some(type_id) = run.configuration_type.as_deref() {
                    if let Some(entry) = run_type_entry_parts(
                        plugin_id,
                        build_system,
                        run,
                        type_id,
                        project,
                        &values,
                        &target.name,
                        ("targetID", target.id.clone()),
                    ) {
                        parts.push(entry);
                    }
                    continue;
                }
                if let Some(entry) = entry_parts(
                    &context,
                    run,
                    project,
                    &run.arguments,
                    &values,
                    &target.name,
                    run.execution.unwrap_or(BuildExecution::Application),
                    ("targetID", target.id.clone()),
                ) {
                    parts.push(entry);
                }
            }
        }
        if let Some(from) = &run.from_tasks {
            for task in model.tasks.iter().filter(|task| {
                (from.templates.is_empty() || from.templates.contains(&task.template))
                    && (from.executions.is_empty() || from.executions.contains(&task.execution))
            }) {
                let (Some(project), Some(declaration)) = (
                    projects.get(task.project_id.as_str()),
                    build_system.task(&task.template),
                ) else {
                    continue;
                };
                let (Some(project_selection), Some(relative)) = (
                    project_selection(project, &context.root),
                    decode::relative_to(&context.root, &task.path),
                ) else {
                    continue;
                };
                let task_selection = Selection {
                    name: task.name.clone(),
                    path: task.path.clone(),
                    relative,
                    tags: Vec::new(),
                    execution: Some(task.execution),
                    properties: task.properties.clone(),
                };
                let mut values = context.values(&[]);
                values.project = Some(project_selection.selected());
                values.task = Some(task_selection.selected());
                if let Some(entry) = entry_parts(
                    &context,
                    run,
                    project,
                    &declaration.arguments,
                    &values,
                    &task.name,
                    run.execution.unwrap_or(task.execution),
                    ("taskID", task.id.clone()),
                ) {
                    parts.push(entry);
                }
            }
        }
    }

    let command = sole_command(build_system);
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for part in parts {
        let cwd = match part.run.working_directory {
            WorkingDirectory::Project => part.project.path.clone(),
            WorkingDirectory::Root => context.root.clone(),
        };
        let id_namespace = format!("{}.{}", build_system.id, part.run.id);
        let provider = if part.run_type.is_some() {
            lithe_execution::RUN_TYPE_PROVIDER.to_string()
        } else {
            id_namespace.clone()
        };
        let id = entry_id(&id_namespace, &cwd, &part.name);
        if !seen.insert(id.clone()) {
            continue;
        }
        let mut entry = json!({
            "id": id,
            "name": part.name,
            "provider": provider,
            "execution": part.execution,
            "command": if part.run_type.is_some() { None } else { command },
            "args": part.arguments,
            "cwd": cwd,
            "env": if part.run_type.is_some() { json!({}) } else { json!(context.contribution.environment) },
            "source": source,
            "buildSystem": {
                "id": build_system.id,
                "root": context.root,
                "projectID": part.project.id,
                part.binding.0: part.binding.1,
                "optionFingerprint": context.fingerprint,
            },
        });
        if let Some(run_type) = part.run_type {
            entry["runType"] = run_type;
        }
        if !part.extension.is_empty() {
            entry["extensions"] = json!({ build_system.id.clone(): part.extension });
        }
        entries.push((cwd.matches('/').count(), cwd, part.name, entry));
    }
    entries.sort_by(|left, right| (left.0, &left.1, &left.2).cmp(&(right.0, &right.1, &right.2)));
    Ok(entries.into_iter().map(|(_, _, _, entry)| entry).collect())
}

#[allow(clippy::too_many_arguments)]
fn run_type_entry_parts<'a>(
    plugin_id: &str,
    build_system: &BuildSystemDeclaration,
    run: &'a RunDeclaration,
    type_id: &str,
    project: &'a ModelProject,
    values: &Values<'_>,
    default_name: &str,
    binding: (&'static str, String),
) -> Option<EntryParts<'a>> {
    let declared = build_system.run_type(RunTypeRole::Configuration, type_id)?;
    let name = match &run.name {
        Some(name) => template::expand_text(name, values).ok()?,
        None => default_name.to_string(),
    };
    let mut expanded_values = Map::new();
    for (field_id, raw) in &run.values {
        let expanded = match raw {
            Value::String(text) => Value::String(template::expand_text(text, values).ok()?),
            Value::Bool(flag) => Value::Bool(*flag),
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let text = item.as_str()?;
                    out.push(Value::String(template::expand_text(text, values).ok()?));
                }
                Value::Array(out)
            }
            _ => return None,
        };
        expanded_values.insert(field_id.clone(), expanded);
    }
    let run_type = json!({
        "pluginID": plugin_id,
        "buildSystemID": build_system.id,
        "type": type_id,
        "values": expanded_values,
    });
    Some(EntryParts {
        run,
        project,
        name,
        arguments: Vec::new(),
        execution: declared.execution.unwrap_or(BuildExecution::Application),
        extension: Map::new(),
        run_type: Some(run_type),
        binding,
    })
}

#[allow(clippy::too_many_arguments)]
fn entry_parts<'a>(
    context: &PlanContext<'_>,
    run: &'a RunDeclaration,
    project: &'a ModelProject,
    arguments: &[BuildArgument],
    values: &Values<'_>,
    default_name: &str,
    execution: BuildExecution,
    binding: (&'static str, String),
) -> Option<EntryParts<'a>> {
    let mut argv =
        template::expand(&context.build_system.invocation.global_arguments, values).ok()?;
    argv.extend(template::expand(arguments, values).ok()?);
    let name = match &run.name {
        Some(name) => template::expand_text(name, values).ok()?,
        None => default_name.to_string(),
    };
    let mut extension = Map::new();
    for (key, value) in &run.extension {
        extension.insert(
            key.clone(),
            json!(template::expand_text(value, values).ok()?),
        );
    }
    Some(EntryParts {
        run,
        project,
        name,
        arguments: argv,
        execution,
        extension,
        run_type: None,
        binding,
    })
}
