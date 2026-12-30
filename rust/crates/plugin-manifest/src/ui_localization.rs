//! Plugin-supplied translations of declared UI contribution titles, agent
//! display names and build-system labels.
//!
//! A package may carry `l10n/<language>.json` with a `ui` section translating
//! the titles of its `ui.toolWindows`, `ui.windows`, `ui.commands`,
//! `ui.newItems`, `ui.commitActions` and `ui.customEditors` entries, and of the
//! items of its `ui.fileMenus`, by ID; an `agents` section translating the
//! `displayName` of its `agents[]` entries by ID; and `buildSystems` /
//! `buildOptions` / `buildRunEditors` sections translating build-system labels.
//! Core validates every file against the plugin's validated manifest and
//! applies the most specific valid file in `plugins.installed.contributions`;
//! an invalid file is refused whole with `plugin.ui.invalidLocalization` (or
//! `plugin.build.invalidLocalization` for build sections) and reported
//! alongside the catalog so the host falls back to the next candidate or the
//! manifest text.

use super::{DeclarativePluginManifest, UIContributions};
use lithe_build::{decode_build_localization, BuildLocalization};
use lithe_plugin_agents::AgentDeclaration;
use lithe_plugin_model::settings::{parse_localization_file, present};
use lithe_plugin_model::{PluginRejection, Validation};
use lithe_protocol::json_document::UniqueMap;
use serde::Deserialize;
use std::collections::BTreeMap;

/// Error code of a UI translation file Core did not apply.
const INVALID_UI_LOCALIZATION: &str = "plugin.ui.invalidLocalization";

/// Maximum byte length of a translated UI title, matching manifest validation.
const MAX_UI_TITLE_BYTES: usize = 256;

/// The parts of a translation file this module reads: `ui` and `agents`.
/// Other top-level keys belong to other surfaces.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalizationFile {
    #[serde(default, deserialize_with = "present")]
    ui: Option<UiLocalizationFile>,
    #[serde(default, deserialize_with = "present")]
    agents: Option<UniqueMap<AgentDisplayNameText>>,
}

/// Translated display name of one `agents[]` entry.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentDisplayNameText {
    #[serde(default, deserialize_with = "present")]
    display_name: Option<String>,
}

/// Translated UI titles grouped by manifest section.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UiLocalizationFile {
    #[serde(default)]
    tool_windows: UniqueMap<UiTitleText>,
    #[serde(default)]
    windows: UniqueMap<UiTitleText>,
    #[serde(default)]
    commands: UniqueMap<UiTitleText>,
    #[serde(default)]
    commit_actions: UniqueMap<UiTitleText>,
    #[serde(default)]
    new_items: UniqueMap<UiTitleText>,
    #[serde(default)]
    custom_editors: UniqueMap<UiTitleText>,
    #[serde(default)]
    file_menus: UniqueMap<UiTitleText>,
}

/// Translated text of one UI contribution entry.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UiTitleText {
    #[serde(default, deserialize_with = "present")]
    title: Option<String>,
}

/// Checked translated titles for one plugin's UI contributions, agents and
/// build systems.
#[derive(Debug, Default)]
pub(crate) struct UiLocalization {
    tool_windows: BTreeMap<String, String>,
    windows: BTreeMap<String, String>,
    commands: BTreeMap<String, String>,
    commit_actions: BTreeMap<String, String>,
    new_items: BTreeMap<String, String>,
    custom_editors: BTreeMap<String, String>,
    file_menus: BTreeMap<String, String>,
    agents: BTreeMap<String, String>,
    build: Option<BuildLocalization>,
}

impl UiLocalization {
    /// Translated title for tool window `id`, when the file supplied one.
    pub(crate) fn tool_window_title(&self, id: &str) -> Option<&str> {
        self.tool_windows.get(id).map(String::as_str)
    }

    /// Translated title for application window `id`, when the file supplied one.
    pub(crate) fn window_title(&self, id: &str) -> Option<&str> {
        self.windows.get(id).map(String::as_str)
    }

    /// Translated title for command `id`, when the file supplied one.
    pub(crate) fn command_title(&self, id: &str) -> Option<&str> {
        self.commands.get(id).map(String::as_str)
    }

    /// Action titles and their choices share a namespace.
    pub(crate) fn new_item_title(&self, id: &str) -> Option<&str> {
        self.new_items.get(id).map(String::as_str)
    }

    /// Translated title for commit action `id`, when the file supplied one.
    pub(crate) fn commit_action_title(&self, id: &str) -> Option<&str> {
        self.commit_actions.get(id).map(String::as_str)
    }

    /// Translated title for custom editor `id`, when the file supplied one.
    pub(crate) fn custom_editor_title(&self, id: &str) -> Option<&str> {
        self.custom_editors.get(id).map(String::as_str)
    }

    /// Translated title for the file-menu item `id`, when the file supplied one.
    pub(crate) fn file_menu_item_title(&self, id: &str) -> Option<&str> {
        self.file_menus.get(id).map(String::as_str)
    }

    /// Translated display name for agent `id`, when the file supplied one.
    pub(crate) fn agent_display_name(&self, id: &str) -> Option<&str> {
        self.agents.get(id).map(String::as_str)
    }

    /// Checked build-system translations, when the manifest declares any build
    /// system.
    pub(crate) fn build(&self) -> Option<&BuildLocalization> {
        self.build.as_ref()
    }
}

/// Reports whether `manifest` declares at least one UI contribution, agent or
/// build system whose text can be localized through `l10n/<language>.json`.
pub(crate) fn has_localizable_contributions(manifest: &DeclarativePluginManifest) -> bool {
    manifest.ui.as_ref().is_some_and(has_localizable_ui)
        || !manifest.agents.is_empty()
        || !manifest.build_systems.is_empty()
}

/// Reports whether `ui` declares at least one contribution whose title can be
/// localized through `l10n/<language>.json`.
fn has_localizable_ui(ui: &UIContributions) -> bool {
    !ui.tool_windows.is_empty()
        || !ui.windows.is_empty()
        || !ui.commands.is_empty()
        || !ui.commit_actions.is_empty()
        || !ui.new_items.is_empty()
        || !ui.custom_editors.is_empty()
        || !ui.file_menus.is_empty()
}

/// Parses one translation file and validates the `ui`, `agents` and build
/// sections against `manifest`. Any invalid section refuses the whole file.
/// When a manifest declares only build systems, top-level parse errors use
/// `plugin.build.invalidLocalization` and the file is parsed once.
pub(crate) fn decode_contributions_localization(
    text: &str,
    manifest: &DeclarativePluginManifest,
) -> Validation<UiLocalization> {
    let has_ui = manifest.ui.as_ref().is_some_and(has_localizable_ui);
    let has_agents = !manifest.agents.is_empty();
    let has_build = !manifest.build_systems.is_empty();
    let mut localized = UiLocalization::default();
    if has_ui || has_agents {
        let file: LocalizationFile = parse_localization_file(text, INVALID_UI_LOCALIZATION)?;
        if let (Some(ui), Some(section)) = (manifest.ui.as_ref(), file.ui) {
            fill_ui_titles(section, ui, &mut localized)?;
        }
        if has_agents {
            if let Some(section) = file.agents {
                fill_agent_names(section, &manifest.agents, &mut localized.agents)?;
            }
        }
    }
    if has_build {
        let systems: Vec<_> = manifest.build_systems.iter().collect();
        localized.build = Some(decode_build_localization(text, &systems)?);
    }
    Ok(localized)
}

/// Parses one translation file and validates its `ui` section against `ui`.
/// Every ID must exist in the manifest and every title must be non-empty,
/// free of control characters and within the manifest's 256-byte bound.
#[cfg(test)]
pub(crate) fn decode_ui_localization(
    text: &str,
    ui: &UIContributions,
) -> Validation<UiLocalization> {
    let file: LocalizationFile = parse_localization_file(text, INVALID_UI_LOCALIZATION)?;
    let Some(section) = file.ui else {
        return Ok(UiLocalization::default());
    };
    let mut localized = UiLocalization::default();
    fill_ui_titles(section, ui, &mut localized)?;
    Ok(localized)
}

fn fill_ui_titles(
    section: UiLocalizationFile,
    ui: &UIContributions,
    localized: &mut UiLocalization,
) -> Validation<()> {
    collect_titles(
        section.tool_windows,
        "ui.toolWindows",
        |id| ui.tool_windows.iter().any(|entry| entry.id == id),
        &mut localized.tool_windows,
    )?;
    collect_titles(
        section.windows,
        "ui.windows",
        |id| ui.windows.iter().any(|entry| entry.id == id),
        &mut localized.windows,
    )?;
    collect_titles(
        section.commands,
        "ui.commands",
        |id| ui.commands.iter().any(|entry| entry.id == id),
        &mut localized.commands,
    )?;
    collect_titles(
        section.commit_actions,
        "ui.commitActions",
        |id| ui.commit_actions.iter().any(|entry| entry.id == id),
        &mut localized.commit_actions,
    )?;
    collect_titles(
        section.custom_editors,
        "ui.customEditors",
        |id| ui.custom_editors.iter().any(|entry| entry.id == id),
        &mut localized.custom_editors,
    )?;
    collect_titles(
        section.file_menus,
        "ui.fileMenus",
        |id| {
            ui.file_menus
                .iter()
                .flat_map(|menu| menu.all_items())
                .any(|item| item.id == id)
        },
        &mut localized.file_menus,
    )?;
    collect_titles(
        section.new_items,
        "ui.newItems",
        |id| {
            ui.new_items.iter().any(|entry| {
                entry.id == id
                    || id
                        .strip_prefix(&entry.id)
                        .and_then(|v| v.strip_prefix('.'))
                        .is_some_and(|suffix| {
                            entry.variants.iter().any(|variant| variant.id == suffix)
                        })
            })
        },
        &mut localized.new_items,
    )?;
    Ok(())
}

fn fill_agent_names(
    entries: UniqueMap<AgentDisplayNameText>,
    agents: &[AgentDeclaration],
    target: &mut BTreeMap<String, String>,
) -> Validation<()> {
    for (id, entry) in entries.0 {
        let field = format!("agents.{id}");
        if !agents.iter().any(|agent| agent.id == id) {
            return Err(rejection(
                field,
                "The plugin declares no agent under this ID.",
            ));
        }
        if let Some(name) = entry.display_name {
            lithe_plugin_agents::check_display_name(&name, &format!("{field}.displayName"))
                .map_err(|error| PluginRejection {
                    code: INVALID_UI_LOCALIZATION,
                    ..error
                })?;
            target.insert(id, name);
        }
    }
    Ok(())
}

fn collect_titles(
    entries: UniqueMap<UiTitleText>,
    prefix: &str,
    exists: impl Fn(&str) -> bool,
    target: &mut BTreeMap<String, String>,
) -> Validation<()> {
    for (id, entry) in entries.0 {
        let field = format!("{prefix}.{id}");
        if !exists(&id) {
            return Err(rejection(
                field,
                "The plugin declares no UI contribution under this ID.",
            ));
        }
        if let Some(title) = entry.title {
            check_ui_title(&title, &format!("{field}.title"))?;
            target.insert(id, title);
        }
    }
    Ok(())
}

fn check_ui_title(title: &str, field: &str) -> Validation<()> {
    if title.trim().is_empty()
        || title.len() > MAX_UI_TITLE_BYTES
        || title.chars().any(char::is_control)
    {
        return Err(rejection(
            field,
            "UI title must be 1..=256 UTF-8 bytes without control characters or only whitespace.",
        ));
    }
    Ok(())
}

fn rejection(field: impl Into<String>, message: impl Into<String>) -> PluginRejection {
    PluginRejection::at(INVALID_UI_LOCALIZATION, field, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate_manifest_value;
    use serde_json::json;

    fn sample_ui() -> UIContributions {
        let manifest = validate_manifest_value(json!({
            "schemaVersion": 0,
            "id": "dev.lithe.test.uil10n",
            "displayName": "Sample UI",
            "version": "0.1.0",
            "pluginAPIVersion": 0,
            "requires": { "ui": 0, "backend": 0 },
            "vendor": { "id": "dev.lithe", "displayName": "Lithe", "signatureRequirement": "publisherPackage" },
            "permissions": ["ui.contribute", "backend.launch", "documents.read"],
            "activationEvents": ["onView:dev.lithe.test.uil10n.editor", "onView:dev.lithe.test.uil10n.panel", "onView:dev.lithe.test.uil10n.window", "onCommand:dev.lithe.test.uil10n.open"],
            "ui": {
                "toolWindows": [{
                    "id": "dev.lithe.test.uil10n.panel",
                    "title": "Sample Panel",
                    "placement": "right",
                    "text": "hello"
                }],
                "windows": [{
                    "id": "dev.lithe.test.uil10n.window",
                    "title": "Sample Window",
                    "processView": { "function": "window.open", "protocol": 1 }
                }],
                "commands": [{
                    "id": "dev.lithe.test.uil10n.open",
                    "title": "Open Sample Window",
                    "windowID": "dev.lithe.test.uil10n.window",
                    "placements": ["commandPalette", "menu"]
                }],
                "commitActions": [{
                    "id": "dev.lithe.test.uil10n.commit",
                    "title": "Generate Commit",
                    "function": "commit.generate"
                }],
                "customEditors": [{
                    "id": "dev.lithe.test.uil10n.editor",
                    "title": "Sample Editor",
                    "files": ["*.sample"],
                    "processView": { "function": "editor.open", "protocol": 1 }
                }],
                "fileMenus": [{
                    "id": "dev.lithe.test.uil10n.menu",
                    "files": ["*.sample"],
                    "places": ["editor"],
                    "items": [{
                        "id": "dev.lithe.test.uil10n.insert",
                        "title": "Insert",
                        "items": [{ "id": "dev.lithe.test.uil10n.table", "title": "Table", "function": "insert.table" }]
                    }]
                }]
            },
            "backend": { "launch": { "kind": "packaged", "path": "bin/backend" } }
        }))
        .unwrap();
        manifest.ui.unwrap()
    }

    #[test]
    fn decodes_valid_ui_translations_and_ignores_other_sections() {
        let ui = sample_ui();
        let text = json!({
            "settings": { "ignoredHere": { "title": "Other surface" } },
            "ui": {
                "toolWindows": { "dev.lithe.test.uil10n.panel": { "title": "示例面板" } },
                "windows": { "dev.lithe.test.uil10n.window": { "title": "示例窗口" } },
                "commands": { "dev.lithe.test.uil10n.open": { "title": "打开示例窗口" } },
                "commitActions": { "dev.lithe.test.uil10n.commit": { "title": "生成提交" } },
                "customEditors": { "dev.lithe.test.uil10n.editor": { "title": "示例编辑器" } },
                "fileMenus": {
                    "dev.lithe.test.uil10n.insert": { "title": "插入" },
                    "dev.lithe.test.uil10n.table": { "title": "表格" }
                }
            }
        })
        .to_string();
        let localized = decode_ui_localization(&text, &ui).unwrap();
        assert_eq!(
            localized.tool_window_title("dev.lithe.test.uil10n.panel"),
            Some("示例面板")
        );
        assert_eq!(
            localized.window_title("dev.lithe.test.uil10n.window"),
            Some("示例窗口")
        );
        assert_eq!(
            localized.command_title("dev.lithe.test.uil10n.open"),
            Some("打开示例窗口")
        );
        assert_eq!(
            localized.commit_action_title("dev.lithe.test.uil10n.commit"),
            Some("生成提交")
        );
        assert_eq!(
            localized.custom_editor_title("dev.lithe.test.uil10n.editor"),
            Some("示例编辑器")
        );
        assert_eq!(
            localized.file_menu_item_title("dev.lithe.test.uil10n.insert"),
            Some("插入")
        );
        assert_eq!(
            localized.file_menu_item_title("dev.lithe.test.uil10n.table"),
            Some("表格")
        );
    }

    #[test]
    fn rejects_unknown_ids_null_ui_and_invalid_titles() {
        let ui = sample_ui();
        let unknown = json!({
            "ui": { "commands": { "dev.lithe.test.uil10n.missing": { "title": "不存在" } } }
        })
        .to_string();
        let err = decode_ui_localization(&unknown, &ui).unwrap_err();
        assert_eq!(err.code, INVALID_UI_LOCALIZATION);
        assert_eq!(
            err.field.as_deref(),
            Some("ui.commands.dev.lithe.test.uil10n.missing")
        );

        let blank = json!({
            "ui": { "toolWindows": { "dev.lithe.test.uil10n.panel": { "title": "   " } } }
        })
        .to_string();
        let err = decode_ui_localization(&blank, &ui).unwrap_err();
        assert_eq!(err.code, INVALID_UI_LOCALIZATION);
        assert_eq!(
            err.field.as_deref(),
            Some("ui.toolWindows.dev.lithe.test.uil10n.panel.title")
        );

        let newline = json!({
            "ui": { "windows": { "dev.lithe.test.uil10n.window": { "title": "Line1\nLine2" } } }
        })
        .to_string();
        let err = decode_ui_localization(&newline, &ui).unwrap_err();
        assert_eq!(err.code, INVALID_UI_LOCALIZATION);

        let null_ui = r#"{"ui":null}"#;
        let err = decode_ui_localization(null_ui, &ui).unwrap_err();
        assert_eq!(err.code, INVALID_UI_LOCALIZATION);
    }

    #[test]
    fn decodes_and_validates_agent_display_names() {
        let manifest: DeclarativePluginManifest = validate_manifest_value(
            serde_json::from_str(include_str!(
                "../../../../shared/plugins/contract/v1/fixtures/agents/agents.plugin.json"
            ))
            .unwrap(),
        )
        .unwrap();
        let fixture = include_str!(
            "../../../../shared/plugins/contract/v1/fixtures/agents/l10n/zh-Hans.json"
        );
        let localized = decode_contributions_localization(fixture, &manifest).unwrap();
        assert_eq!(localized.agent_display_name("example"), Some("示例智能体"));

        for (broken, expected_field) in [
            (
                json!({ "agents": { "missing": { "displayName": "不存在" } } }),
                Some("agents.missing"),
            ),
            (
                json!({ "agents": { "example": { "displayName": "   " } } }),
                Some("agents.example.displayName"),
            ),
            (
                json!({ "agents": { "example": { "displayName": " leading" } } }),
                Some("agents.example.displayName"),
            ),
            (
                json!({ "agents": { "example": { "displayName": "x".repeat(65) } } }),
                Some("agents.example.displayName"),
            ),
            (
                json!({ "agents": { "example": { "displayName": "bad\nname" } } }),
                Some("agents.example.displayName"),
            ),
            (
                json!({ "agents": { "example": { "title": "wrong field" } } }),
                None,
            ),
            (
                json!({ "agents": { "example": { "displayName": 42 } } }),
                None,
            ),
            (json!({ "agents": null }), None),
        ] {
            let err =
                decode_contributions_localization(&broken.to_string(), &manifest).unwrap_err();
            assert_eq!(err.code, INVALID_UI_LOCALIZATION, "{broken}");
            assert_eq!(err.field.as_deref(), expected_field, "{broken}");
        }
    }

    #[test]
    fn build_only_plugin_reports_build_invalid_localization_on_parse_errors() {
        let manifest: DeclarativePluginManifest = validate_manifest_value(
            serde_json::from_str(include_str!(
                "../../../../shared/plugins/contract/v1/fixtures/build-providers/build-provider-run-options.plugin.json"
            ))
            .unwrap(),
        )
        .unwrap();
        for invalid in [
            "{not json",
            r#"["not", "an", "object"]"#,
            r#"{"buildSystems":{},"buildSystems":{}}"#,
        ] {
            let err = decode_contributions_localization(invalid, &manifest).unwrap_err();
            assert_eq!(err.code, "plugin.build.invalidLocalization", "{invalid}");
        }
    }
}
