//! The `project.*` commands: JSON in, outcome envelope out.
//!
//! Commands that take a manifest validate it again, as the `build.*`
//! commands do, so a host never has to trust its own cache of a manifest.
//! Malformed payloads fail the call; rejected declarations and inputs come
//! back as `{status: "rejected", error}`.

use super::form::{self, FormInput};
use super::manifest::{GeneratorSection, ProjectGeneratorDeclaration, FIELD_TOOL};
use super::plan;
use super::GeneratorManifest;
use super::{archive, choices};
use lithe_plugin_model::capabilities::{self, HostCapabilities};
use lithe_plugin_model::settings::LocalizationRequest;
use lithe_plugin_model::{decode_payload, outcome, PluginRejection, Validation};
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CatalogPayload {
    plugins: Vec<CatalogPlugin>,
    language: Option<String>,
    #[serde(default)]
    host_capabilities: Option<HostCapabilities>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CatalogPlugin {
    manifest: Value,
    /// Whether the user has the plugin turned on. Generators of a disabled
    /// plugin are still listed, so the host can offer to enable it.
    enabled: bool,
    localizations: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FormPayload {
    manifest: Value,
    #[serde(rename = "generatorID")]
    generator_id: String,
    form: FormInput,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanPayload {
    manifest: Value,
    #[serde(rename = "generatorID")]
    generator_id: String,
    /// Installed package directory the template files are read from.
    package_path: PathBuf,
    form: FormInput,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckNamePayload {
    project_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExtractPayload {
    archive_path: PathBuf,
    /// Existing staging directory the archive is extracted into.
    destination: PathBuf,
}

/// `project.generatorCatalog`: every generator of the given plugins, with
/// the plugins that provide each requirement. Manifests the plugin host's
/// validation (`M::validate`) rejects are reported in `issues`.
pub fn project_generator_catalog_command<M: GeneratorManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    let payload: CatalogPayload = decode_payload(payload, "project.generatorCatalog")?;
    let mut manifests = Vec::new();
    let mut issues = Vec::new();
    let mut reports = Vec::new();
    for (index, plugin) in payload.plugins.into_iter().enumerate() {
        let translations =
            LocalizationRequest::new(payload.language.as_deref(), plugin.localizations.as_ref())
                .map_err(|e| {
                    CoreError::new(
                        ErrorCode::InvalidRequest,
                        "Invalid project.generatorCatalog payload",
                    )
                    .with_details(e)
                })?;
        let plugin_id = plugin
            .manifest
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string);
        let validated = M::validate(plugin.manifest).and_then(|manifest| {
            if let Some(host) = &payload.host_capabilities {
                capabilities::check_hosted(manifest.requires(), host)?;
            }
            Ok(manifest)
        });
        match validated {
            Ok(manifest) => {
                let declared = manifest.project_generators();
                let translated = translations
                    .filter(|_| !declared.is_empty())
                    .and_then(|req| {
                        let (selected, mut report) =
                            req.select_with(|raw| crate::localization::decode(raw, declared));
                        report["pluginIndex"] = json!(index);
                        report["pluginID"] = json!(manifest.id());
                        reports.push(report);
                        selected.filter(|entries| !entries.is_empty())
                    });
                manifests.push((manifest, plugin.enabled, translated));
            }
            Err(error) => issues.push(json!({"pluginID": plugin_id, "error": error})),
        }
    }

    let providers = |matches: &dyn Fn(&M) -> bool| -> Vec<Value> {
        manifests
            .iter()
            .filter(|(manifest, _, _)| matches(manifest))
            .map(|(manifest, enabled, _)| {
                json!({
                    "pluginID": manifest.id(),
                    "pluginName": manifest.display_name(),
                    "enabled": enabled,
                })
            })
            .collect()
    };

    let mut entries: Vec<(GeneratorSection, u32, String, Value)> = Vec::new();
    for (manifest, enabled, localized) in &manifests {
        for generator in localized
            .as_deref()
            .unwrap_or_else(|| manifest.project_generators())
        {
            let requirements: Vec<Value> = generator
                .requirements
                .iter()
                .map(|requirement| {
                    let (key, id, found) =
                        match (&requirement.language_id, &requirement.build_system_id) {
                            (Some(id), _) => (
                                "languageID",
                                id,
                                providers(&|candidate| candidate.declares_language(id)),
                            ),
                            (_, Some(id)) => (
                                "buildSystemID",
                                id,
                                providers(&|candidate| candidate.declares_build_system(id)),
                            ),
                            _ => unreachable!("validated requirement names one ID"),
                        };
                    json!({ key: id, "providers": found })
                })
                .collect();
            let tools = tool_providers(generator, &providers);
            entries.push((
                generator.section,
                generator.order,
                generator.display_name.to_lowercase(),
                json!({
                    "pluginID": manifest.id(),
                    "pluginName": manifest.display_name(),
                    "pluginEnabled": enabled,
                    "generator": generator,
                    "requirements": requirements,
                    "tools": tools,
                    "usesNetwork": generator.steps.iter().any(|step| step.uses_network()),
                }),
            ));
        }
    }
    entries.sort_by(|left, right| {
        let section = |section: GeneratorSection| section != GeneratorSection::Project;
        (section(left.0), left.1, &left.2).cmp(&(section(right.0), right.1, &right.2))
    });
    let generators: Vec<Value> = entries.into_iter().map(|(_, _, _, entry)| entry).collect();
    let mut catalog = json!({"generators": generators, "issues": issues});
    if !reports.is_empty() {
        catalog["localizations"] = json!(reports);
    }
    Ok(outcome(Ok(("catalog", catalog))))
}

/// Lists the plugins whose manifest passes the given test.
type ProviderSearch<'a, M> = dyn Fn(&dyn Fn(&M) -> bool) -> Vec<Value> + 'a;

/// The plugins that declare the tool each tool field selects, so a field with
/// no installation can tell the user which plugin to enable or install. Core
/// only names declarations; whether a definition is trusted, and whether the
/// tool is installed, is the host's registry and discovery.
fn tool_providers<M: GeneratorManifest>(
    generator: &ProjectGeneratorDeclaration,
    providers: &ProviderSearch<'_, M>,
) -> Vec<Value> {
    generator
        .fields
        .iter()
        .filter(|field| field.is(FIELD_TOOL))
        .filter_map(|field| {
            let tool = field.tool.as_deref()?;
            Some(json!({
                "fieldID": field.id,
                "tool": tool,
                "providers": providers(&|candidate| candidate.declares_tool(tool)),
            }))
        })
        .collect()
}

/// `project.generatorForm`: field values, visibility, and problems.
pub fn project_generator_form_command<M: GeneratorManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    let payload: FormPayload = decode_payload(payload, "project.generatorForm")?;
    Ok(outcome(with_generator::<M>(
        payload.manifest,
        &payload.generator_id,
        |generator| choices::evaluate(generator, &payload.form).map(|value| ("form", value)),
    )))
}

/// `project.generationPlan`: the steps that create the project.
pub fn project_generation_plan_command<M: GeneratorManifest>(
    payload: Value,
) -> Result<Value, CoreError> {
    let payload: PlanPayload = decode_payload(payload, "project.generationPlan")?;
    Ok(outcome(with_generator::<M>(
        payload.manifest,
        &payload.generator_id,
        |generator| {
            let resolved = choices::resolve(generator, &payload.form)?;
            plan::plan(&resolved, &payload.package_path, &payload.form).map(|plan| ("plan", plan))
        },
    )))
}

/// `project.checkName`: whether a name can be a new project's directory.
pub fn project_check_name_command(payload: Value) -> Result<Value, CoreError> {
    let payload: CheckNamePayload = decode_payload(payload, "project.checkName")?;
    Ok(outcome(Ok((
        "name",
        json!({"problem": form::project_name_problem(&payload.project_name)}),
    ))))
}

/// `project.extractArchive`: extracts a downloaded archive into staging.
pub fn project_extract_archive_command(payload: Value) -> Result<Value, CoreError> {
    let payload: ExtractPayload = decode_payload(payload, "project.extractArchive")?;
    let result = match archive::extract(&payload.archive_path, &payload.destination) {
        Ok(files) => Ok(files),
        Err(archive::ExtractionError::Invalid(rejection)) => Err(rejection),
        // The extractor has closed its descriptors. Keep the first typed error:
        // a second cancellation check would reclassify a timeout as cancellation.
        Err(archive::ExtractionError::Interrupted(error)) => return Err(error),
    };
    Ok(outcome(
        result.map(|files| ("extracted", json!({"files": files}))),
    ))
}

fn with_generator<M: GeneratorManifest>(
    manifest: Value,
    generator_id: &str,
    run: impl FnOnce(&ProjectGeneratorDeclaration) -> Validation<(&'static str, Value)>,
) -> Validation<(&'static str, Value)> {
    let manifest = M::validate(manifest)?;
    let generator = manifest
        .project_generators()
        .iter()
        .find(|generator| generator.id == generator_id)
        .ok_or_else(|| {
            PluginRejection::new(
                "plugin.project.unavailable",
                format!("The plugin declares no project generator {generator_id}."),
            )
        })?;
    run(generator)
}
