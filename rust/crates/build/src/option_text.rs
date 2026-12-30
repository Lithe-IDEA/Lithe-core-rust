//! Translated text of build systems: `build.localizeOptions` and
//! `plugins.installed.contributions`.
//!
//! A build plugin's display names, run entry names, task display names,
//! options and run-editor labels are named in its manifest, in the plugin's
//! language. The host shows them in the Build window, option dialogs, run
//! configuration editor, toolbar toggles and tree nodes, all read from the
//! manifest or its presentation. So the translation is applied to the
//! manifest before detection (`build.localizeOptions`) and to projected
//! build-system presentations (`plugins.installed.contributions`): the host
//! sends the enabled build plugins' manifests with the interface language,
//! Core names the translation files each may read (`l10n/<language>.json`,
//! as for settings and run configuration types), the host reads them from
//! the installed package and asks again, and Core returns the labels in
//! `buildSystems`, `buildOptions` and `buildRunEditors` replaced.
//!
//! A translation replaces only text the manifest has: a build system's
//! `displayName`, a run entry's `name` (when declared), a task's
//! `displayName`, an option's `displayName`, its `description` and the
//! titles of its declared choices, and declared run-editor labels.
//! It never renames, adds or reorders anything, and every text keeps the
//! manifest's limits, so a translated manifest validates and plans exactly
//! as the original. A file that does not fit is refused whole and reported;
//! the manifest keeps its wording.

use super::manifest::{
    check_description, check_text, BuildSystemDeclaration, OptionDeclaration, RunDeclaration,
    TaskSource,
};
use super::template::{self, Allowed, Availability};
use super::BuildManifest;
use lithe_plugin_model::settings::{parse_localization_file, present, LocalizationRequest};
use lithe_plugin_model::{PluginRejection, Validation};
use lithe_protocol::json_document::UniqueMap;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Error code of a translation file Core did not apply.
const INVALID_LOCALIZATION: &str = "plugin.build.invalidLocalization";
/// Most plugins one request may name.
const MAX_PLUGINS: usize = 512;

/// The `build.localizeOptions` request: the enabled build plugins and the
/// interface language.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalizeOptionsRequest {
    /// Interface language; absent returns the manifests unchanged.
    #[serde(default)]
    language: Option<String>,
    plugins: Vec<OptionPlugin>,
}

/// One enabled plugin.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OptionPlugin {
    manifest: Value,
    /// The translation files the native adapter read, by package-relative
    /// path; absent until it has read the candidates a report names.
    #[serde(default)]
    localizations: Option<BTreeMap<String, String>>,
}

/// `build.localizeOptions`: `{manifests, localizations}`. `manifests` has
/// one entry per plugin, in request order: the manifest with its build-system
/// text translated, or as sent when there is nothing to translate or it does
/// not validate (detection skips such a manifest anyway). `localizations` has
/// one report per plugin that declares a build system, when a language is
/// named: `{pluginID, language, candidates, maximumBytes, readRequired,
/// applied, rejected}`, the report of `plugins.settings`.
pub fn build_localize_options_command<M: BuildManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    let request: LocalizeOptionsRequest =
        lithe_plugin_model::decode_payload(payload, "build.localizeOptions")?;
    if request.plugins.len() > MAX_PLUGINS {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many plugins in the build option localization request",
        ));
    }
    let mut manifests = Vec::with_capacity(request.plugins.len());
    let mut reports = Vec::new();
    for plugin in request.plugins {
        let localization =
            LocalizationRequest::new(request.language.as_deref(), plugin.localizations.as_ref())
                .map_err(|message| {
                    CoreError::new(
                        ErrorCode::InvalidRequest,
                        "Invalid build option localization request",
                    )
                    .with_details(message)
                })?;
        let Some(localization) = localization else {
            manifests.push(plugin.manifest);
            continue;
        };
        let Ok(validated) = M::validate(plugin.manifest.clone()) else {
            manifests.push(plugin.manifest);
            continue;
        };
        let systems: Vec<&BuildSystemDeclaration> = validated.build_systems().iter().collect();
        if systems.is_empty() {
            manifests.push(plugin.manifest);
            continue;
        }
        let (chosen, mut report) =
            localization.select_with(|text| decode_build_localization(text, &systems));
        report["pluginID"] = json!(validated.id());
        reports.push(report);
        let mut manifest = plugin.manifest;
        if let Some(texts) = chosen {
            texts.apply_to_manifest(&mut manifest);
        }
        manifests.push(manifest);
    }
    Ok(json!({ "manifests": manifests, "localizations": reports }))
}

/// The parts of a translation file this module reads: `buildSystems`,
/// `buildOptions` and `buildRunEditors`. Other top-level keys belong to
/// other surfaces.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalizationFile {
    #[serde(default, deserialize_with = "present")]
    build_systems: Option<UniqueMap<BuildSystemText>>,
    #[serde(default, deserialize_with = "present")]
    build_options: Option<UniqueMap<UniqueMap<OptionText>>>,
    #[serde(default, deserialize_with = "present")]
    build_run_editors: Option<UniqueMap<UniqueMap<RunEditorText>>>,
}

/// Translated labels of one build system declaration. Option text stays
/// under `buildOptions` and run editor labels stay under `buildRunEditors`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BuildSystemText {
    #[serde(default, deserialize_with = "present")]
    display_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    run: Option<UniqueMap<BuildRunText>>,
    #[serde(default, deserialize_with = "present")]
    tasks: Option<UniqueMap<BuildTaskText>>,
}

/// Translated label of one `buildSystems[].run[]` entry.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BuildRunText {
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
}

/// Translated label of one `buildSystems[].tasks[]` entry.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BuildTaskText {
    #[serde(default, deserialize_with = "present")]
    display_name: Option<String>,
}

/// Translated text of one option, by the manifest field it replaces.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OptionText {
    #[serde(default, deserialize_with = "present")]
    display_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    description: Option<String>,
    /// Choice titles by declared choice value.
    #[serde(default, deserialize_with = "present")]
    choices: Option<UniqueMap<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RunEditorText {
    #[serde(default, deserialize_with = "present")]
    display_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    entrypoint_title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    runtime_arguments_title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    options_tab: Option<String>,
    #[serde(default, deserialize_with = "present")]
    configuration_tab: Option<String>,
    #[serde(default)]
    environment_fields: UniqueMap<String>,
}

impl RunEditorText {
    fn labels(&self) -> [(&'static str, Option<&str>); 5] {
        [
            ("displayName", self.display_name.as_deref()),
            ("entrypointTitle", self.entrypoint_title.as_deref()),
            (
                "runtimeArgumentsTitle",
                self.runtime_arguments_title.as_deref(),
            ),
            ("configurationTab", self.configuration_tab.as_deref()),
            ("optionsTab", self.options_tab.as_deref()),
        ]
    }
}

/// Checked build-system labels by build system and declaration ID.
/// Translation never inserts or removes build systems, runs, tasks, launch
/// fields, options or their keys.
#[derive(Debug, Default)]
pub struct BuildLocalization {
    system_names: BTreeMap<String, String>,
    run_names: BTreeMap<(String, String), String>,
    task_names: BTreeMap<(String, String), String>,
    options: BTreeMap<(String, String), OptionText>,
    editors: BTreeMap<(String, String), RunEditorText>,
}

impl BuildLocalization {
    /// Translated `displayName` for build system `system_id`, when supplied.
    pub fn system_display_name(&self, system_id: &str) -> Option<&str> {
        self.system_names.get(system_id).map(String::as_str)
    }

    /// Translated `name` for run entry `run_id` of `system_id`, when supplied.
    pub fn run_name(&self, system_id: &str, run_id: &str) -> Option<&str> {
        self.run_names
            .get(&(system_id.to_owned(), run_id.to_owned()))
            .map(String::as_str)
    }

    /// Translated `displayName` for task `task_id` of `system_id`, when supplied.
    pub fn task_display_name(&self, system_id: &str, task_id: &str) -> Option<&str> {
        self.task_names
            .get(&(system_id.to_owned(), task_id.to_owned()))
            .map(String::as_str)
    }

    /// Replaces the build-system text of `manifest` in place. The manifest
    /// validated, so its build systems, runs, tasks and options are the
    /// objects the checks read.
    pub fn apply_to_manifest(&self, manifest: &mut Value) {
        let Some(systems) = manifest
            .get_mut("buildSystems")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        for system in systems {
            let Some(system_id) = system.get("id").and_then(Value::as_str).map(str::to_owned)
            else {
                continue;
            };
            if let Some(name) = self.system_names.get(&system_id) {
                system["displayName"] = json!(name);
            }
            for task in system
                .get_mut("tasks")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let Some(id) = task.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(name) = self.task_names.get(&(system_id.clone(), id.to_owned())) {
                    task["displayName"] = json!(name);
                }
            }
            for run in system
                .get_mut("run")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let Some(id) = run.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let key = (system_id.clone(), id.to_owned());
                if let Some(name) = self.run_names.get(&key) {
                    run["name"] = json!(name);
                }
                if let Some(text) = self.editors.get(&key) {
                    apply_run_editor(&mut run["editor"], text);
                }
            }
            let Some(options) = system.get_mut("options").and_then(Value::as_array_mut) else {
                continue;
            };
            for option in options {
                let Some(option_id) = option.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(text) = self.options.get(&(system_id.clone(), option_id.to_owned()))
                else {
                    continue;
                };
                apply_option(option, text);
            }
        }
    }

    /// Replaces the localized text of one `BuildSystemDeclaration::presentation`
    /// JSON object in place.
    pub fn apply_to_presentation(&self, system_id: &str, presentation: &mut Value) {
        if let Some(name) = self.system_names.get(system_id) {
            presentation["displayName"] = json!(name);
        }
        for task in presentation
            .get_mut("tasks")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(id) = task.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(name) = self.task_names.get(&(system_id.to_owned(), id.to_owned())) {
                task["displayName"] = json!(name);
            }
        }
        for list in ["runs", "entrypointRuns"] {
            for run in presentation
                .get_mut(list)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let Some(id) = run.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let key = (system_id.to_owned(), id.to_owned());
                if let Some(name) = self.run_names.get(&key) {
                    run["name"] = json!(name);
                }
                if let Some(text) = self.editors.get(&key) {
                    if let Some(editor) = run.get_mut("editor") {
                        apply_run_editor(editor, text);
                    }
                }
            }
        }
        for option in presentation
            .get_mut("options")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(option_id) = option.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(text) = self
                .options
                .get(&(system_id.to_owned(), option_id.to_owned()))
            else {
                continue;
            };
            apply_option(option, text);
        }
    }
}

/// Parses one translation file and validates its `buildSystems`,
/// `buildOptions` and `buildRunEditors` sections against `systems`.
/// Any undeclared ID, missing manifest label, unknown field, `null`,
/// duplicate key or invalid text rejects the whole file with
/// `plugin.build.invalidLocalization`.
pub fn decode_build_localization(
    text: &str,
    systems: &[&BuildSystemDeclaration],
) -> Validation<BuildLocalization> {
    let file: LocalizationFile = parse_localization_file(text, INVALID_LOCALIZATION)?;
    let mut texts = BuildLocalization::default();
    if let Some(build_systems) = file.build_systems {
        for (system_id, text) in build_systems.0 {
            let field = format!("buildSystems.{system_id}");
            let system = systems
                .iter()
                .find(|s| s.id == system_id)
                .ok_or_else(|| rejection(&field, "The plugin declares no such build system."))?;
            if let Some(name) = text.display_name {
                relabel(check_text(
                    &name,
                    &format!("{field}.displayName"),
                    "display name",
                ))?;
                texts.system_names.insert(system_id.clone(), name);
            }
            if let Some(runs) = text.run {
                for (run_id, run_text) in runs.0 {
                    let path = format!("{field}.run.{run_id}");
                    let declaration =
                        system.run.iter().find(|r| r.id == run_id).ok_or_else(|| {
                            rejection(&path, "The build system declares no run with this ID.")
                        })?;
                    if let Some(name) = run_text.name {
                        let name_path = format!("{path}.name");
                        check_run_name(&name, declaration, &name_path)?;
                        texts.run_names.insert((system_id.clone(), run_id), name);
                    }
                }
            }
            if let Some(tasks) = text.tasks {
                for (task_id, task_text) in tasks.0 {
                    let path = format!("{field}.tasks.{task_id}");
                    if !system.tasks.iter().any(|t| t.id == task_id) {
                        return Err(rejection(
                            &path,
                            "The build system declares no task with this ID.",
                        ));
                    }
                    if let Some(name) = task_text.display_name {
                        relabel(check_text(
                            &name,
                            &format!("{path}.displayName"),
                            "display name",
                        ))?;
                        texts.task_names.insert((system_id.clone(), task_id), name);
                    }
                }
            }
        }
    }
    if let Some(build_run_editors) = file.build_run_editors {
        for (system_id, editors) in build_run_editors.0 {
            let field = format!("buildRunEditors.{system_id}");
            let system = systems
                .iter()
                .find(|s| s.id == system_id)
                .ok_or_else(|| rejection(&field, "The plugin declares no such build system."))?;
            for (id, text) in editors.0 {
                let field = format!("{field}.{id}");
                let declaration = system
                    .run
                    .iter()
                    .find(|r| r.id == id)
                    .and_then(|r| r.editor.as_ref())
                    .ok_or_else(|| rejection(&field, "The run has no declared editor."))?;
                for (key, label) in text.labels() {
                    if let Some(value) = label {
                        let path = format!("{field}.{key}");
                        let present = match key {
                            "entrypointTitle" => declaration.entrypoint_title.is_some(),
                            "runtimeArgumentsTitle" => {
                                declaration.runtime_arguments_title.is_some()
                            }
                            "configurationTab" => declaration.configuration_tab.is_some(),
                            "optionsTab" => declaration.options_tab.is_some(),
                            _ => true,
                        };
                        if !present {
                            return Err(rejection(path, "The editor declares no such label."));
                        }
                        relabel(check_text(value, &path, "label"))?;
                    }
                }
                for (variable, label) in &text.environment_fields.0 {
                    let path = format!("{field}.environmentFields.{variable}");
                    if !declaration
                        .environment_fields
                        .iter()
                        .any(|f| f.variable == *variable)
                    {
                        return Err(rejection(
                            path,
                            "The editor declares no such environment field.",
                        ));
                    }
                    relabel(check_text(label, &path, "label"))?;
                }
                texts.editors.insert((system_id.clone(), id), text);
            }
        }
    }
    if let Some(build_options) = file.build_options {
        for (system_id, options) in build_options.0 {
            let field = format!("buildOptions.{system_id}");
            let system = systems
                .iter()
                .find(|system| system.id == system_id)
                .ok_or_else(|| {
                    rejection(
                        &field,
                        "The plugin declares no build system with options under this ID.",
                    )
                })?;
            for (option_id, text) in options.0 {
                let field = format!("{field}.{option_id}");
                let declaration = system.option(&option_id).ok_or_else(|| {
                    rejection(&field, "The build system declares no option with this ID.")
                })?;
                check_option_text(&text, declaration, &field)?;
                texts.options.insert((system_id.clone(), option_id), text);
            }
        }
    }
    Ok(texts)
}

fn check_run_name(name: &str, declaration: &RunDeclaration, field: &str) -> Validation<()> {
    if declaration.name.is_none() {
        return Err(rejection(
            field,
            "The manifest has no text here to translate.",
        ));
    }
    relabel(check_text(name, field, "run name"))?;
    if declaration.entrypoints || declaration.source == TaskSource::Provider {
        if name.contains("${") {
            return Err(rejection(
                field,
                "Provider and entrypoint run names must not contain template variables.",
            ));
        }
        return Ok(());
    }
    let from_tasks = declaration.configuration_type.is_none() && declaration.from_tasks.is_some();
    let allowed = Allowed {
        root: true,
        project: Availability::Always,
        target: if from_tasks {
            Availability::Never
        } else {
            Availability::Always
        },
        task: from_tasks,
        user_arguments: false,
        options: None,
        ..Allowed::none()
    };
    relabel(template::validate_text(name, &allowed, field))
}

fn check_option_text(
    text: &OptionText,
    declaration: &OptionDeclaration,
    field: &str,
) -> Validation<()> {
    if let Some(name) = &text.display_name {
        relabel(check_text(
            name,
            &format!("{field}.displayName"),
            "display name",
        ))?;
    }
    if let Some(description) = &text.description {
        let field = format!("{field}.description");
        if declaration.description.is_none() {
            return Err(rejection(
                field,
                "The manifest has no text here to translate.",
            ));
        }
        relabel(check_description(description, &field))?;
    }
    for (value, title) in text.choices.iter().flat_map(|choices| &choices.0) {
        let field = format!("{field}.choices.{value}");
        if !declaration
            .choices
            .iter()
            .any(|choice| &choice.value == value)
        {
            return Err(rejection(
                &field,
                "The option declares no choice with this value.",
            ));
        }
        relabel(check_text(title, &field, "title"))?;
    }
    Ok(())
}

fn apply_run_editor(editor: &mut Value, text: &RunEditorText) {
    for (key, label) in text.labels() {
        if let Some(value) = label {
            editor[key] = json!(value);
        }
    }
    for field in editor
        .get_mut("environmentFields")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(title) = field["variable"]
            .as_str()
            .and_then(|name| text.environment_fields.0.get(name))
        {
            field["displayName"] = json!(title);
        }
    }
}

fn apply_option(option: &mut Value, text: &OptionText) {
    if let Some(name) = &text.display_name {
        option["displayName"] = json!(name);
    }
    if let Some(description) = &text.description {
        option["description"] = json!(description);
    }
    let Some(titles) = &text.choices else {
        return;
    };
    for choice in option
        .get_mut("choices")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let title = choice
            .get("value")
            .and_then(Value::as_str)
            .and_then(|value| titles.0.get(value))
            .cloned();
        if let Some(title) = title {
            choice["title"] = json!(title);
        }
    }
}

/// A manifest check's rejection, as a rejection of the translation file.
fn relabel(result: Validation<()>) -> Validation<()> {
    result.map_err(|error| PluginRejection {
        code: INVALID_LOCALIZATION,
        ..error
    })
}

fn rejection(field: impl Into<String>, message: impl Into<String>) -> PluginRejection {
    PluginRejection::at(INVALID_LOCALIZATION, field, message)
}
