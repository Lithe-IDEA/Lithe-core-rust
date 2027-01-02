//! A backend can plan an application without a build instance. The same
//! form, typed fields and plugin documents as build-backed kinds are used.
//! The launcher is looked up from the live manifest, never a project file.
use super::*;
use lithe_plugin_model::{is_function_id, process::RuntimeTools};

/// Scope for kinds outside a build system. This cannot be a build-system ID.
pub(crate) const WORKSPACE_SCOPE: &str = "@plugin";

/// A plugin-owned application editor with an on-demand launch planner.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackendRunType {
    pub(crate) id: String,
    display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<UIIcon>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fields: Vec<RunFieldDeclaration>,
    pub(crate) launcher: Launcher,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Launcher {
    tool: String,
    function: String,
    #[serde(
        rename = "languageID",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    language_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    debug_configuration_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    targets: Option<Targets>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime_version_field: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Targets {
    field: String,
    function: String,
}

impl BackendRunType {
    pub(crate) fn tool(&self) -> &str {
        &self.launcher.tool
    }

    pub(crate) fn target_field(&self) -> Option<&str> {
        self.launcher
            .targets
            .as_ref()
            .map(|choice| choice.field.as_str())
    }

    pub(crate) fn suggestible(&self, id: &str) -> bool {
        self.runtime_version_field() != Some(id)
            && self
                .fields
                .iter()
                .any(|v| v.id == id && v.kind == RunFieldKind::Text && v.visible_when.is_none())
    }

    pub(crate) fn runtime_version_field(&self) -> Option<&str> {
        self.launcher.runtime_version_field.as_deref()
    }

    /// A connection debugger is used only when requested by the user.
    pub fn supports_debug(&self) -> bool {
        self.launcher.debug_configuration_type.is_some()
    }

    pub(crate) fn editor(&self) -> RunTypeDeclaration {
        RunTypeDeclaration {
            id: self.id.clone(),
            display_name: self.display_name.clone(),
            description: self.description.clone(),
            icon: self.icon.clone(),
            fields: self.fields.clone(),
            execution: Some(BuildExecution::Application),
            arguments: vec![],
            debug: None,
        }
    }
}

/// Reuse the declarative editor validation. A runtime dependency must be
/// declared, and a language server must belong to this very plugin.
pub fn validate_backend_run_types(
    entries: &[BackendRunType],
    tools: RuntimeTools<'_>,
    servers: &BTreeSet<String>,
) -> Validation<()> {
    if entries.len() > MAX_RUN_TYPES {
        return Err(invalid(
            "runConfigurationTypes",
            "Too many configuration types.",
        ));
    }
    let mut ids = BTreeSet::new();
    for (index, entry) in entries.iter().enumerate() {
        let field = format!("runConfigurationTypes[{index}]");
        if !is_entry_identifier(&entry.id) || !ids.insert(&entry.id) {
            return Err(invalid(
                format!("{field}.id"),
                "Expected a unique configuration type ID.",
            ));
        }
        entry
            .editor()
            .validate_fields(&field, RunTypeRole::Configuration)?;
        if entry.fields.iter().any(|value| !value.arguments.is_empty()) {
            return Err(invalid(
                format!("{field}.fields"),
                "A backend accepts field values, not argument templates.",
            ));
        }
        let launcher = &entry.launcher;
        let key = format!("{field}.launcher");
        tools.check(&launcher.tool, format!("{key}.tool"))?;
        if !is_function_id(&launcher.function) {
            return Err(invalid(
                format!("{key}.function"),
                "Expected a backend function ID.",
            ));
        }
        if launcher
            .language_id
            .as_ref()
            .is_some_and(|id| !servers.contains(id))
        {
            return Err(invalid(
                format!("{key}.languageID"),
                "Choose a language server this plugin declares.",
            ));
        }
        if launcher
            .debug_configuration_type
            .as_ref()
            .is_some_and(|id| !is_entry_identifier(id))
        {
            return Err(invalid(
                format!("{key}.debugConfigurationType"),
                "Expected a debug configuration type.",
            ));
        }
        if let Some(id) = entry.runtime_version_field() {
            if !entry.fields.iter().any(|v| {
                v.id == id
                    && v.kind == RunFieldKind::Text
                    && !v.required
                    && v.default.is_none()
                    && v.visible_when.is_none()
            }) {
                return Err(invalid(
                    format!("{key}.runtimeVersionField"),
                    "Choose an optional, always visible text field without a default.",
                ));
            }
        }
        if let Some(picker) = &launcher.targets {
            if !is_function_id(&picker.function)
                || picker.function == launcher.function
                || !entry.suggestible(&picker.field)
            {
                return Err(invalid(
                    format!("{key}.targets"),
                    "Choose a separate listing function and an always-visible text field.",
                ));
            }
        }
    }
    Ok(())
}
