//! `presentation`: the catalog part of a validated build system that a host's
//! Build window lists before any command runs.
//!
//! Core still validates and plans every request; this view only says which
//! tasks, runs, tests and dependency scopes the window may offer. Empty lists
//! and absent strings are left out, so a host reads them as empty.

use super::*;

/// Catalog view of one build system, as `plugins.installed.contributions`
/// returns it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemView<'a> {
    id: &'a str,
    display_name: &'a str,
    /// `detection.nesting` is `outermost`: markers nested inside an instance
    /// root belong to that enclosing build.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    outermost: bool,
    /// The system declares a provider process. Each request still names its
    /// own source, so this does not decide how a request runs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    provider: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tasks: Vec<TaskView<'a>>,
    markers: &'a [String],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    packaged_provider: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    options: Vec<Value>,
    /// Provider runs derived from targets, offered per matching target.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    runs: Vec<RunView<'a>>,
    /// Provider runs that start entrypoints found in files (`buildProviders`
    /// 1). They apply to no target, so they never appear among `runs`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    entrypoint_runs: Vec<RunView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    test: Option<TestView<'a>>,
    /// Present only when the system declares at least one dependency scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    dependencies: Option<DependenciesView<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskView<'a> {
    id: &'a str,
    display_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    group: TaskGroup,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    category: &'a [String],
    #[serde(skip_serializing_if = "<[Scope]>::is_empty")]
    scopes: &'a [Scope],
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    target_tags: &'a [String],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    requires_user_arguments: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    from_model: bool,
    /// Left out for a command task, as in the manifest.
    #[serde(skip_serializing_if = "TaskSource::is_command")]
    source: TaskSource,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunView<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    editor: Option<&'a ProviderRunEditor>,
    /// The declared entry name; absent names each entry after its target.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    execution: Option<BuildExecution>,
    /// `fromTargets.tags` of a target run; empty for an entrypoint run.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    tags: &'a [String],
    /// Local adapter for native debug preparation (`debug.adapter`).
    #[serde(skip_serializing_if = "Option::is_none")]
    debug_adapter: Option<&'a str>,
    /// Public adapter type for connection debugging (`debug.configurationType`).
    #[serde(skip_serializing_if = "Option::is_none")]
    debug_configuration_type: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TestView<'a> {
    scopes: &'a [Scope],
    #[serde(skip_serializing_if = "<[TestFilter]>::is_empty")]
    filters: &'a [TestFilter],
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    target_tags: &'a [String],
    #[serde(skip_serializing_if = "TaskSource::is_command")]
    source: TaskSource,
    /// The system can list tests, through its provider or a command.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    discovery: bool,
    /// Discovery runs a command rather than asking the provider.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    discovery_command: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DependenciesView<'a> {
    scopes: &'a [Scope],
    /// `command` or `provider`: where the tree comes from.
    source: &'static str,
}

/// The option editor needs labels and static choices, not command templates.
/// Only a package icon can be read by the toolbar's asset loader.
fn option_view(option: &OptionDeclaration) -> Value {
    let mut view = json!({
        "id": option.id, "displayName": option.display_name, "kind": option.kind,
    });
    if let Some(description) = &option.description {
        view["description"] = json!(description);
    }
    if !option.choices.is_empty() {
        view["choices"] = Value::Array(
            option
                .choices
                .iter()
                .map(|choice| {
                    json!({
                        "value": choice.value,
                        "title": choice.title.as_ref().unwrap_or(&choice.value),
                    })
                })
                .collect(),
        );
    }
    if let (Some(OptionPresentation::Toolbar), OptionKind::Boolean, Some(icon)) =
        (option.presentation, option.kind, &option.icon)
    {
        let icon = json!(icon);
        if icon.get("path").is_some() {
            view["toolbarIcon"] = icon;
        }
    }
    view
}

impl BuildSystemDeclaration {
    /// Name shown for the build system.
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// Number of declared tasks, `fromModel` templates included.
    pub fn task_count(&self) -> usize {
        self.tasks.len()
    }

    /// Whether the system declares any run, command or provider.
    pub fn declares_runs(&self) -> bool {
        !self.run.is_empty()
    }

    /// Whether the system declares a test entry.
    pub fn declares_tests(&self) -> bool {
        self.test.is_some()
    }

    /// The catalog part of this validated build system that a host's Build
    /// window presents: tasks, provider runs split into target runs and
    /// entrypoint runs, the test entry and the dependency scopes. Command runs
    /// are left out because they become plain command entries the host never
    /// lists from here.
    pub fn presentation(&self) -> Value {
        let mut runs = Vec::new();
        let mut entrypoint_runs = Vec::new();
        for run in self
            .run
            .iter()
            .filter(|run| run.source == TaskSource::Provider)
        {
            let view = |execution| RunView {
                id: &run.id,
                name: run.name.as_deref(),
                editor: run.editor.as_ref(),
                execution,
                tags: &[],
                debug_adapter: run
                    .debug
                    .as_ref()
                    .and_then(|debug| debug.adapter.as_deref()),
                debug_configuration_type: run
                    .debug
                    .as_ref()
                    .and_then(|debug| debug.configuration_type.as_deref()),
            };
            if run.entrypoints {
                // An entrypoint starts an application in its project.
                entrypoint_runs.push(view(Some(BuildExecution::Application)));
            } else if let Some(targets) = &run.from_targets {
                runs.push(RunView {
                    tags: &targets.tags,
                    ..view(run.execution)
                });
            }
        }
        let dependencies = self.dependencies.as_ref().and_then(|source| {
            let (scopes, source) = match source {
                DependenciesSource::Command { scopes, .. } => (scopes, "command"),
                DependenciesSource::Provider { scopes } => (scopes, "provider"),
            };
            (!scopes.is_empty()).then_some(DependenciesView { scopes, source })
        });
        let view = SystemView {
            id: &self.id,
            display_name: &self.display_name,
            outermost: self.detection.nesting == Nesting::Outermost,
            provider: self.provider.is_some(),
            packaged_provider: matches!(&self.provider, Some(ProviderDeclaration::Process(own))
                if matches!(own.process.launch, lithe_plugin_model::process::LanguageServerLaunch::Packaged { .. })),
            markers: &self.detection.markers,
            options: self.options.iter().map(option_view).collect(),
            tasks: self
                .tasks
                .iter()
                .map(|task| TaskView {
                    id: &task.id,
                    display_name: &task.display_name,
                    description: task.description.as_deref(),
                    group: task.group,
                    category: &task.category,
                    scopes: &task.scopes,
                    target_tags: &task.target_tags,
                    requires_user_arguments: task.requires_user_arguments,
                    from_model: task.from_model,
                    source: task.source,
                })
                .collect(),
            runs,
            entrypoint_runs,
            test: self.test.as_ref().map(|test| TestView {
                scopes: &test.scopes,
                filters: &test.filters,
                target_tags: &test.target_tags,
                source: test.source,
                discovery: test.discovers_tests(),
                discovery_command: test.discovery_command.is_some(),
            }),
            dependencies,
        };
        // Serializing borrowed strings, enums and lists cannot fail.
        serde_json::to_value(view).unwrap_or_default()
    }
}
