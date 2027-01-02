//! `runConfigurationTypes[].debug`: how Debug starts a configuration of a type.
//!
//! Either an adapter of the same plugin launches the program from DAP
//! arguments the declaration fills with the configuration's values, or the
//! build tool runs another command line whose program listens on a port the
//! host chose, and the host attaches a registered adapter to it.

use super::*;
use crate::template::Variable;
use lithe_debug::adapters::{DebugAdapterDeclaration, DebugRequest};
use lithe_plugin_model::TemplatePart;

/// Most nested objects and lists in `configuration`.
const MAX_DEPTH: usize = 8;
/// Largest serialized `configuration` template.
const MAX_CONFIGURATION_BYTES: usize = 16 * 1024;

/// Exactly one of `adapter` and `configurationType` is set, each with its own
/// companion field.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RunTypeDebug {
    /// A debug adapter this plugin declares; it launches the program itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) adapter: Option<String>,
    /// DAP launch arguments of `adapter`, with templates in their strings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) configuration: Option<Map<String, Value>>,
    /// Public type of a registered adapter that attaches over a connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) configuration_type: Option<String>,
    /// The command line that replaces the type's `arguments` and passes
    /// `${debugPort}` to the program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) arguments: Option<Vec<BuildArgument>>,
}

impl RunTypeDebug {
    /// What the host needs to offer Debug: the adapter or the public type.
    pub(crate) fn presentation(&self, plugin_id: &str) -> Value {
        match &self.adapter {
            Some(adapter) => json!({ "adapter": format!("{plugin_id}/{adapter}") }),
            None => json!({ "configurationType": self.configuration_type }),
        }
    }

    pub(super) fn validate(
        &self,
        field: &str,
        run_type: &RunTypeDeclaration,
        options: &BTreeSet<String>,
        adapters: &[DebugAdapterDeclaration],
    ) -> Validation<()> {
        match (
            &self.adapter,
            &self.configuration,
            &self.configuration_type,
            &self.arguments,
        ) {
            (Some(adapter), Some(configuration), None, None) => {
                if !adapters.iter().any(|declared| {
                    &declared.id == adapter && declared.requests.contains(&DebugRequest::Launch)
                }) {
                    return Err(invalid(
                        format!("{field}.adapter"),
                        "Debug names a debug adapter of this plugin that serves launch.",
                    ));
                }
                let field = format!("{field}.configuration");
                if configuration.is_empty()
                    || serde_json::to_vec(configuration).map_or(usize::MAX, |bytes| bytes.len())
                        > MAX_CONFIGURATION_BYTES
                {
                    return Err(invalid(field, "Debug needs 1 byte to 16 KiB of launch arguments."));
                }
                if let Some(key) = configuration
                    .keys()
                    .find(|key| lithe_debug::is_host_argument(key))
                {
                    return Err(invalid(
                        format!("{field}.{key}"),
                        "The key belongs to the host and cannot be set by a plugin.",
                    ));
                }
                for (key, value) in configuration {
                    validate_value(value, run_type, options, &format!("{field}.{key}"), 1)?;
                }
                require_user_arguments(
                    run_type,
                    configuration.values().any(passes_user_arguments),
                    field,
                )
            }
            (None, None, Some(kind), Some(arguments)) => {
                if !crate::run_preparation::valid_configuration_type(kind) {
                    return Err(invalid(
                        format!("{field}.configurationType"),
                        "Expected a debug configuration type.",
                    ));
                }
                let field = format!("{field}.arguments");
                run_type.validate_templates(arguments, &field, options, RunTypeRole::Configuration, true)?;
                if !template::uses(arguments, &Variable::DebugPort) {
                    return Err(template_error(
                        field,
                        "The program never learns where to listen; pass ${debugPort}.",
                    ));
                }
                require_user_arguments(
                    run_type,
                    template::uses(arguments, &Variable::UserArguments),
                    field,
                )
            }
            _ => Err(invalid(
                field,
                "Debug needs an adapter with its configuration, or a configurationType with its arguments.",
            )),
        }
    }
}

/// The dialog shows program arguments for the type, so Debug must not drop
/// what the user typed there.
fn require_user_arguments(
    run_type: &RunTypeDeclaration,
    passed: bool,
    field: String,
) -> Validation<()> {
    if run_type.takes_arguments() && !passed {
        return Err(template_error(
            field,
            "The type takes program arguments, so Debug must pass ${userArguments} too.",
        ));
    }
    Ok(())
}

fn passes_user_arguments(value: &Value) -> bool {
    match value {
        Value::Object(entries) => entries.values().any(passes_user_arguments),
        Value::Array(items) => items.iter().any(passes_user_arguments),
        Value::String(text) => template::parse(text)
            .is_some_and(|parts| parts == [TemplatePart::Variable(Variable::UserArguments)]),
        _ => false,
    }
}

fn validate_value(
    value: &Value,
    run_type: &RunTypeDeclaration,
    options: &BTreeSet<String>,
    field: &str,
    depth: usize,
) -> Validation<()> {
    if depth > MAX_DEPTH {
        return Err(invalid(
            field,
            "The launch arguments are nested too deeply.",
        ));
    }
    match value {
        Value::Object(entries) => entries.iter().try_for_each(|(key, value)| {
            validate_value(
                value,
                run_type,
                options,
                &format!("{field}.{key}"),
                depth + 1,
            )
        }),
        Value::Array(items) => items.iter().enumerate().try_for_each(|(index, item)| {
            let field = format!("{field}[{index}]");
            match item {
                Value::String(text) => validate_string(text, true, run_type, options, &field),
                item => validate_value(item, run_type, options, &field, depth + 1),
            }
        }),
        Value::String(text) => validate_string(text, false, run_type, options, field),
        _ => Ok(()),
    }
}

/// `element` says the string is an item of a list, where a variable that
/// stands for several arguments may be the whole item.
fn validate_string(
    text: &str,
    element: bool,
    run_type: &RunTypeDeclaration,
    options: &BTreeSet<String>,
    field: &str,
) -> Validation<()> {
    let parts = template::parse(text).ok_or_else(|| {
        template_error(
            field,
            "The value uses an unknown or unterminated template variable.",
        )
    })?;
    let whole = parts.len() == 1;
    for part in &parts {
        let TemplatePart::Variable(variable) = part else {
            continue;
        };
        match variable {
            Variable::WorkingDirectory => {}
            Variable::UserArguments if element && whole && run_type.takes_arguments() => {}
            Variable::OptionArguments(id)
                if element && whole && id.as_ref().is_none_or(|id| options.contains(id)) => {}
            Variable::Field(id) => {
                let Some(declared) = run_type.fields.iter().find(|entry| &entry.id == id) else {
                    return Err(template_error(
                        field,
                        format!("${{field:{id}}} names an undeclared field."),
                    ));
                };
                let fits = match declared.kind {
                    RunFieldKind::Arguments => element && whole,
                    RunFieldKind::Checkbox => whole,
                    _ => true,
                };
                if !fits {
                    return Err(template_error(
                        field,
                        format!("${{field:{id}}} must be a whole value, and a list of arguments a whole list item."),
                    ));
                }
            }
            _ => {
                return Err(template_error(
                    field,
                    "Launch arguments take ${workingDirectory}, ${field:<id>}, and as whole list items ${userArguments} and ${optionArguments}.",
                ))
            }
        }
    }
    Ok(())
}
