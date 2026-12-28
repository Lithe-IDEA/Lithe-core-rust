//! Project wizard text is a catalog projection only. The original manifest
//! remains the source of every ID, value, condition, and generation step.

use crate::manifest::{validate_declarations, ProjectGeneratorDeclaration};
use lithe_plugin_model::settings::{parse_localization_file, present};
use lithe_plugin_model::{PluginRejection, Validation};
use serde::Deserialize;
use std::collections::BTreeMap;

const INVALID: &str = "plugin.project.invalidLocalization";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    #[serde(default)]
    project_generators: BTreeMap<String, GeneratorText>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GeneratorText {
    #[serde(default, deserialize_with = "present")]
    display_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    description: Option<String>,
    #[serde(default)]
    fields: BTreeMap<String, FieldText>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldText {
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    description: Option<String>,
    #[serde(default, deserialize_with = "present")]
    placeholder: Option<String>,
    #[serde(default)]
    options: BTreeMap<String, OptionText>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OptionText {
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present")]
    description: Option<String>,
    #[serde(default, deserialize_with = "present")]
    group: Option<String>,
}

fn missing(field: String) -> PluginRejection {
    PluginRejection::at(
        INVALID,
        field,
        "The plugin declares no such generator, field or option.",
    )
}

pub(crate) fn decode(
    text: &str,
    declared: &[ProjectGeneratorDeclaration],
) -> Validation<Vec<ProjectGeneratorDeclaration>> {
    let file: File = parse_localization_file(text, INVALID)?;
    if file.project_generators.is_empty() {
        return Ok(Vec::new());
    }
    let mut localized = declared.to_vec();
    for (id, labels) in file.project_generators {
        let generator = localized
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| missing(format!("projectGenerators.{id}")))?;
        if let Some(name) = labels.display_name {
            generator.display_name = name;
        }
        if labels.description.is_some() {
            generator.description = labels.description;
        }
        for (key, text) in labels.fields {
            let field = generator
                .fields
                .iter_mut()
                .find(|f| f.id == key)
                .ok_or_else(|| missing(format!("projectGenerators.{id}.fields.{key}")))?;
            if let Some(title) = text.title {
                field.title = title;
            }
            if text.placeholder.is_some() {
                field.placeholder = text.placeholder;
            }
            if text.description.is_some() {
                field.description = text.description;
            }
            for (value, titles) in text.options {
                let opt = field
                    .options
                    .iter_mut()
                    .find(|opt| opt.value == value)
                    .ok_or_else(|| {
                        missing(format!(
                            "projectGenerators.{id}.fields.{key}.options.{value}"
                        ))
                    })?;
                if let Some(title) = titles.title {
                    opt.title = title;
                }
                if titles.description.is_some() {
                    opt.description = titles.description;
                }
                if titles.group.is_some() {
                    if opt.group.is_none() {
                        return Err(missing(format!(
                            "projectGenerators.{id}.fields.{key}.options.{value}.group"
                        )));
                    }
                    opt.group = titles.group;
                }
            }
        }
    }
    validate_declarations(&localized).map_err(|error| PluginRejection {
        code: INVALID,
        ..error
    })?;
    Ok(localized)
}
