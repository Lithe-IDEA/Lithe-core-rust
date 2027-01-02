//! Creating or reusing a plugin-owned `build.run-type` configuration (`lithe/host/run/ensureConfiguration`).
//!
//! Backends call `lithe/host/run/ensureConfiguration` when a user runs a target
//! from an editor action (such as a gutter button or context menu) and the
//! plugin wants an editable, persistent configuration in the local layer
//! (`.lithe/run/plugin/<pluginID>.local.toml`). Core checks that the calling
//! plugin declared the requested type, validates all field values against that
//! type's schema, reuses an existing matching configuration without overwriting
//! user-edited arguments/environment/cwd/before-launch steps, or computes the
//! guarded [`FileChange`] set that creates a new local configuration.

use super::declared::{
    DeclaredField, DeclaredFieldKind, DeclaredRole, DeclaredRunType, RunTypeKey, RunTypeReference,
    RUN_TYPE_PROVIDER,
};
use super::process;
use super::*;
use lithe_platform::names::same_path;
use lithe_platform::paths::slash_separated;
use serde_json::Map;

const WORKSPACE_BUILD_SYSTEM_ID: &str = "@plugin";
const MAX_MATCH_FIELDS: usize = 16;

/// Request to reuse or create a local configuration of a plugin's own
/// `runConfigurationTypes` entry (`runConfig.ensurePluginConfiguration`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnsurePluginConfigurationRequest {
    /// Canonical workspace root whose run configuration layers are inspected.
    pub root: String,
    /// Calling plugin ID; only types declared by this plugin may be ensured.
    #[serde(rename = "pluginID")]
    pub plugin_id: String,
    /// Build system ID within the plugin, or `"@plugin"` (default) for a
    /// top-level workspace application type.
    #[serde(default = "default_build_system_id", rename = "buildSystemID")]
    pub build_system_id: String,
    /// Declared run configuration type ID within `build_system_id`.
    #[serde(rename = "type")]
    pub type_id: String,
    /// Display name for a newly created configuration; defaults to the type's
    /// display name and never renames a reused configuration.
    #[serde(default)]
    pub name: Option<String>,
    /// Working directory for a newly created configuration; defaults to `"."`
    /// and never overwrites a reused configuration's working directory.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Declared field values keyed by field ID (without the `field:` prefix).
    #[serde(default)]
    pub values: Map<String, Value>,
    /// Declared field IDs used to match an existing configuration to reuse.
    /// Omitted matches every visible declared field of the type.
    #[serde(default)]
    pub match_fields: Option<Vec<String>>,
    /// Currently selected title-bar configuration ID, preferred when multiple
    /// existing configurations match the same target.
    #[serde(default)]
    pub preferred_configuration_id: Option<String>,
    /// Requested launch mode (`none`, `run`, or `debug`); used to reject
    /// unsupported debug requests before creating any file changes.
    #[serde(default = "default_start_mode")]
    pub start: String,
    /// Installed, enabled plugins used to check availability and write the
    /// `[plugin]` header on newly created plugin documents.
    #[serde(default)]
    pub plugins: Option<Vec<InstalledPlugin>>,
    /// Declared run types extracted from `runTypePlugins` by the dispatcher.
    #[serde(skip)]
    pub run_types: Vec<DeclaredRunType>,
}

fn default_build_system_id() -> String {
    WORKSPACE_BUILD_SYSTEM_ID.to_string()
}

fn default_start_mode() -> String {
    "none".to_string()
}

/// Validates a plugin's `ensureConfiguration` request, reuses an existing
/// runnable configuration of the same plugin and type when one matches, or
/// returns the guarded `changes` creating a new local configuration.
pub fn ensure_plugin_configuration(
    request: EnsurePluginConfigurationRequest,
) -> Result<Value, CoreError> {
    ensure_plugin_configuration_for_platform(request, run_platform())
}

/// Platform-parameterized core logic so path matching rules are tested on both
/// `Platform::Unix` and `Platform::Windows` on every host.
pub(crate) fn ensure_plugin_configuration_for_platform(
    request: EnsurePluginConfigurationRequest,
    platform: Platform,
) -> Result<Value, CoreError> {
    let root = existing_root(&request.root)?;
    if !matches!(request.start.as_str(), "none" | "run" | "debug") {
        return Ok(rejected(
            "plugin.host.invalidParams",
            "start",
            "`start` must be `none`, `run` or `debug`.",
        ));
    }

    let key = RunTypeKey {
        plugin_id: request.plugin_id.clone(),
        build_system_id: request.build_system_id.clone(),
        type_id: request.type_id.clone(),
    };
    let Some(run_type) = request
        .run_types
        .iter()
        .find(|item| item.role == DeclaredRole::Configuration && item.key == key)
    else {
        return Ok(rejected(
            "plugin.host.notFound",
            "type",
            "The plugin does not declare this run configuration type.",
        ));
    };

    if request.start == "debug" && !run_type.supports_debug() {
        return Ok(rejected(
            "plugin.host.preconditionFailed",
            "start",
            "This run configuration type does not support debugging.",
        ));
    }

    let (stored_values, field_errors) = run_type.store_programmatic(&root, &request.values);
    if let Some(first) = field_errors.first() {
        return Ok(rejected_field(
            "plugin.host.invalidParams",
            &first.field,
            first.code,
            format!(
                "Invalid value for field `{}` ({}).",
                first.field, first.code
            ),
        ));
    }

    let match_field_ids = match &request.match_fields {
        Some(fields) => {
            if fields.is_empty() || fields.len() > MAX_MATCH_FIELDS {
                return Ok(rejected(
                    "plugin.host.invalidParams",
                    "matchFields",
                    "`matchFields` must contain 1 to 16 declared field IDs.",
                ));
            }
            let mut seen = BTreeSet::new();
            for field_id in fields {
                if !seen.insert(field_id.as_str()) {
                    return Ok(rejected(
                        "plugin.host.invalidParams",
                        "matchFields",
                        "`matchFields` must not contain duplicate field IDs.",
                    ));
                }
                if run_type.field(field_id).is_none() {
                    return Ok(rejected_field(
                        "plugin.host.invalidParams",
                        field_id,
                        "unknownField",
                        format!("`matchFields` names undeclared field `{field_id}`."),
                    ));
                }
            }
            Some(fields.as_slice())
        }
        None => None,
    };

    let name = match request.name.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => value.to_string(),
        _ => run_type.display_name.clone(),
    };
    if let Some(error) = process::name_error(&name) {
        return Ok(rejected_field(
            "plugin.host.invalidParams",
            "name",
            error.code,
            format!("Invalid configuration name ({}).", error.code),
        ));
    }

    let cwd = match request.cwd.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => match super::form::stored_directory(&root, value) {
            Ok(stored) => stored,
            Err(code) => {
                return Ok(rejected_field(
                    "plugin.host.invalidParams",
                    "cwd",
                    code,
                    format!("Invalid working directory ({code})."),
                ));
            }
        },
        _ => ".".to_string(),
    };

    let layers = read_layers(&root, None, None)?;
    let resolved = resolve_layers(&root, &layers, request.plugins.as_deref())?;
    let resolved_configurations: Vec<RunConfiguration> =
        serde_json::from_value(resolved["configurations"].clone()).map_err(|_| {
            CoreError::new(
                ErrorCode::ParseFailed,
                "Resolved run configurations could not be decoded",
            )
        })?;

    if let Some(matched_id) = select_matching_configuration(
        &resolved_configurations,
        run_type,
        &stored_values,
        match_field_ids,
        request.preferred_configuration_id.as_deref(),
        platform,
    ) {
        return Ok(json!({
            "status": "ok",
            "configurationId": matched_id,
            "created": false,
            "changes": [],
        }));
    }

    let id = unique_user_configuration_id(&name, &existing_ids(&root, &layers));
    let reference = RunTypeReference {
        plugin_id: run_type.key.plugin_id.clone(),
        build_system_id: run_type.key.build_system_id.clone(),
        type_id: run_type.key.type_id.clone(),
        values: stored_values,
    };
    let mut entry = Map::new();
    entry.insert("id".into(), json!(id));
    entry.insert("name".into(), json!(name));
    entry.insert("provider".into(), json!(RUN_TYPE_PROVIDER));
    entry.insert("confidence".into(), json!("declared"));
    if run_type.execution != Execution::default() {
        entry.insert("execution".into(), json!(run_type.execution));
    }
    if cwd != "." {
        entry.insert("cwd".into(), json!(cwd));
    }
    entry.insert(
        "extensions".into(),
        json!({ "build": serde_json::to_value(&reference).expect("run type reference encodes") }),
    );
    let entry_value = Value::Object(entry);
    let typed: RunConfiguration = serde_json::from_value(entry_value.clone())
        .map_err(|_| CoreError::new(ErrorCode::ParseFailed, "Invalid saved run configuration"))?;
    validate_configuration(&typed)?;

    let writing = write_context(&root, request.plugins.as_deref());
    let mut document = layers.layer(Scope::Local).document.clone();
    let items = document["configurations"]
        .as_array_mut()
        .expect("validated layers hold a configurations array");
    items.push(entry_value);
    items.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    let changes = layers
        .layer(Scope::Local)
        .changes(&document, &writing.context())?;

    Ok(json!({
        "status": "ok",
        "configurationId": id,
        "created": true,
        "changes": changes,
    }))
}

/// Selects the best runnable configuration matching `run_type` and the
/// requested `stored_values` on `match_fields` (or all visible fields when
/// `None`). Prefers `preferred_id`, then user-authored (`user:`) entries over
/// generated ones, preserving display order on ties.
fn select_matching_configuration<'a>(
    configurations: &'a [RunConfiguration],
    run_type: &DeclaredRunType,
    stored_values: &Map<String, Value>,
    match_fields: Option<&[String]>,
    preferred_id: Option<&str>,
    platform: Platform,
) -> Option<&'a str> {
    let mut first_user: Option<&'a str> = None;
    let mut first_generated: Option<&'a str> = None;

    for configuration in configurations {
        if configuration.disabled || configuration.availability.is_some() {
            continue;
        }
        if configuration.provider != RUN_TYPE_PROVIDER {
            continue;
        }
        let Ok(reference) = RunTypeReference::of(configuration) else {
            continue;
        };
        if reference.key() != run_type.key {
            continue;
        }
        if !values_match(
            run_type,
            stored_values,
            &reference.values,
            match_fields,
            platform,
        ) {
            continue;
        }
        if preferred_id.is_some_and(|preferred| preferred == configuration.id) {
            return Some(configuration.id.as_str());
        }
        if configuration.id.starts_with("user:") {
            first_user.get_or_insert(configuration.id.as_str());
        } else {
            first_generated.get_or_insert(configuration.id.as_str());
        }
    }

    first_user.or(first_generated)
}

/// Whether `candidate` matches `requested` for every field in `match_fields`
/// (or every field of `run_type` when `match_fields` is `None`).
fn values_match(
    run_type: &DeclaredRunType,
    requested: &Map<String, Value>,
    candidate: &Map<String, Value>,
    match_fields: Option<&[String]>,
    platform: Platform,
) -> bool {
    let fields: Vec<&DeclaredField> = match match_fields {
        Some(ids) => ids.iter().filter_map(|id| run_type.field(id)).collect(),
        None => run_type.fields.iter().collect(),
    };

    for field in fields {
        let req_visible = run_type.visible(field, requested);
        let cand_visible = run_type.visible(field, candidate);
        if req_visible != cand_visible {
            return false;
        }
        if !req_visible {
            continue;
        }
        let req_val = requested
            .get(&field.id)
            .cloned()
            .unwrap_or_else(|| field.initial());
        let cand_val = candidate
            .get(&field.id)
            .cloned()
            .unwrap_or_else(|| field.initial());
        if !field_values_equal(field.kind, &req_val, &cand_val, platform) {
            return false;
        }
    }
    true
}

fn field_values_equal(
    kind: DeclaredFieldKind,
    left: &Value,
    right: &Value,
    platform: Platform,
) -> bool {
    match (kind, left, right) {
        (
            DeclaredFieldKind::File | DeclaredFieldKind::Directory,
            Value::String(a),
            Value::String(b),
        ) => {
            let left_norm = normalize_comparable_path(a, platform);
            let right_norm = normalize_comparable_path(b, platform);
            same_path(&left_norm, &right_norm, platform)
        }
        _ => left == right,
    }
}

/// Normalizes a saved file or directory value for deterministic comparison
/// without touching the filesystem: collapses `.` segments and redundant `/`
/// separators, and translates `\` to `/` on Windows.
fn normalize_comparable_path(raw: &str, platform: Platform) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let slashed = slash_separated(trimmed, platform);
    let leading_slash = slashed.starts_with('/');
    let mut parts = Vec::new();
    for segment in slashed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        parts.push(segment);
    }
    if parts.is_empty() {
        return if leading_slash {
            "/".to_string()
        } else {
            ".".to_string()
        };
    }
    let joined = parts.join("/");
    if leading_slash {
        format!("/{joined}")
    } else {
        joined
    }
}

fn rejected(code: &str, field: &str, message: impl Into<String>) -> Value {
    json!({
        "status": "rejected",
        "code": code,
        "field": field,
        "message": message.into(),
    })
}

fn rejected_field(code: &str, field: &str, field_code: &str, message: impl Into<String>) -> Value {
    json!({
        "status": "rejected",
        "code": code,
        "field": field,
        "fieldCode": field_code,
        "message": message.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::configuration::declared::{DeclaredChoice, DeclaredCondition};

    fn sample_run_type(plugin_id: &str) -> DeclaredRunType {
        DeclaredRunType {
            key: RunTypeKey {
                plugin_id: plugin_id.to_string(),
                build_system_id: "@plugin".to_string(),
                type_id: "runner".to_string(),
            },
            role: DeclaredRole::Configuration,
            display_name: "Runner".to_string(),
            description: None,
            icon: None,
            launcher: Some(json!({ "tool": "demo", "function": "demo.launch" })),
            debug: None,
            execution: Execution::Application,
            takes_arguments: true,
            fields: vec![
                DeclaredField {
                    id: "targetKind".to_string(),
                    kind: DeclaredFieldKind::Choice,
                    title: "Target".to_string(),
                    description: None,
                    placeholder: None,
                    choices: vec![
                        DeclaredChoice {
                            value: "file".to_string(),
                            title: None,
                        },
                        DeclaredChoice {
                            value: "module".to_string(),
                            title: None,
                        },
                    ],
                    default: Some(json!("file")),
                    required: true,
                    visible_when: None,
                },
                DeclaredField {
                    id: "entry".to_string(),
                    kind: DeclaredFieldKind::File,
                    title: "Entry".to_string(),
                    description: None,
                    placeholder: None,
                    choices: vec![],
                    default: None,
                    required: true,
                    visible_when: Some(DeclaredCondition {
                        field: "targetKind".to_string(),
                        equals: json!("file"),
                    }),
                },
                DeclaredField {
                    id: "extra".to_string(),
                    kind: DeclaredFieldKind::Text,
                    title: "Extra".to_string(),
                    description: None,
                    placeholder: None,
                    choices: vec![],
                    default: None,
                    required: false,
                    visible_when: None,
                },
            ],
        }
    }

    fn make_config(
        id: &str,
        plugin_id: &str,
        entry: &str,
        extra: &str,
        unavailable: bool,
    ) -> RunConfiguration {
        let mut values = Map::new();
        values.insert("targetKind".into(), json!("file"));
        values.insert("entry".into(), json!(entry));
        if !extra.is_empty() {
            values.insert("extra".into(), json!(extra));
        }
        let reference = RunTypeReference {
            plugin_id: plugin_id.to_string(),
            build_system_id: "@plugin".to_string(),
            type_id: "runner".to_string(),
            values,
        };
        let mut cfg: RunConfiguration = serde_json::from_value(json!({
            "id": id,
            "name": id,
            "provider": RUN_TYPE_PROVIDER,
            "execution": "application",
            "confidence": "declared",
            "cwd": ".",
            "extensions": { "build": reference },
        }))
        .unwrap();
        cfg.availability =
            unavailable.then(|| Availability::unavailable("pluginMissing", "missing"));
        cfg
    }

    #[test]
    fn path_matching_respects_unix_and_windows_platform_rules() {
        let run_type = sample_run_type("dev.lithe.test.runner");
        let configs = vec![make_config(
            "user:entry",
            "dev.lithe.test.runner",
            "Pkg/App.txt",
            "",
            false,
        )];
        let mut requested = Map::new();
        requested.insert("targetKind".into(), json!("file"));
        requested.insert("entry".into(), json!("./pkg/./app.txt"));

        // Unix treats different casing as distinct files.
        assert_eq!(
            select_matching_configuration(
                &configs,
                &run_type,
                &requested,
                Some(&["targetKind".into(), "entry".into()]),
                None,
                Platform::Unix,
            ),
            None
        );

        // Windows treats case-only differences and backslashes as the same file.
        let mut windows_requested = Map::new();
        windows_requested.insert("targetKind".into(), json!("file"));
        windows_requested.insert("entry".into(), json!(r".\pkg\app.txt"));
        assert_eq!(
            select_matching_configuration(
                &configs,
                &run_type,
                &windows_requested,
                Some(&["targetKind".into(), "entry".into()]),
                None,
                Platform::Windows,
            ),
            Some("user:entry")
        );
    }

    #[test]
    fn selection_prefers_current_choice_skips_unavailable_and_isolates_plugins() {
        let run_type = sample_run_type("dev.lithe.test.a");
        let configs = vec![
            make_config(
                "user:other-plugin",
                "dev.lithe.test.b",
                "src/app.txt",
                "",
                false,
            ),
            make_config(
                "user:unavailable",
                "dev.lithe.test.a",
                "src/app.txt",
                "",
                true,
            ),
            make_config(
                "generated:run-type:1",
                "dev.lithe.test.a",
                "src/app.txt",
                "",
                false,
            ),
            make_config(
                "user:first",
                "dev.lithe.test.a",
                "src/app.txt",
                "dev",
                false,
            ),
            make_config(
                "user:second",
                "dev.lithe.test.a",
                "src/app.txt",
                "prod",
                false,
            ),
        ];
        let mut requested = Map::new();
        requested.insert("targetKind".into(), json!("file"));
        requested.insert("entry".into(), json!("src/app.txt"));
        let match_fields = vec!["targetKind".to_string(), "entry".to_string()];

        // Without preference: user configuration beats generated, skipping foreign & unavailable.
        assert_eq!(
            select_matching_configuration(
                &configs,
                &run_type,
                &requested,
                Some(&match_fields),
                None,
                Platform::Unix,
            ),
            Some("user:first")
        );

        // With preference on the second user configuration: keeps the user's selected variant.
        assert_eq!(
            select_matching_configuration(
                &configs,
                &run_type,
                &requested,
                Some(&match_fields),
                Some("user:second"),
                Platform::Unix,
            ),
            Some("user:second")
        );
    }
}
