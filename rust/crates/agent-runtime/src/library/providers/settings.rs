//! Agent-specific settings declared by a plugin in its `litheAgentProviders`
//! snapshot (`settings[]`) and updated through the `setSetting` operation.
//!
//! Host and Core never branch on concrete agent IDs: any plugin may declare
//! extra toggles, option menus or text settings for its CLI, and Core validates
//! each value and writes it through the plugin's ordinary `edit` function on a
//! staged copy with backup and post-edit verification.

use super::{
    check_description, check_name, is_provider_id, is_token, refusal, Check, Layer, Level, Source,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Most extra settings one agent plugin may declare in its snapshot.
const MAX_SETTINGS: usize = 32;
/// Most options one `select` setting may list.
const MAX_SETTING_OPTIONS: usize = 64;
/// Maximum character length of a `text` setting value.
const MAX_SETTING_TEXT_CHARS: usize = 256;

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// Control type of a plugin-declared agent-specific setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum SettingKind {
    /// Boolean switch whose string value is `"true"` or `"false"`.
    Toggle,
    /// Choice among `options` by option `id`.
    Select,
    /// Single-line non-secret text value (at most 256 characters, no control chars).
    Text,
}

/// One agent-specific setting declared by a plugin in its providers `read`
/// snapshot. Never carries a secret.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentSetting {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub kind: SettingKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Level>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// Whether the user may edit this setting when `setSetting` is declared.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub editable: bool,
}

/// Validates every plugin-declared agent setting in a providers snapshot.
pub(super) fn check(settings: &[AgentSetting], files: &BTreeSet<&str>) -> Check {
    if settings.len() > MAX_SETTINGS {
        return Err("settings".into());
    }
    let mut ids = BTreeSet::new();
    for (index, setting) in settings.iter().enumerate() {
        let field = format!("settings[{index}]");
        if !is_provider_id(&setting.id) || !ids.insert(setting.id.as_str()) {
            return Err(format!("{field}.id"));
        }
        check_name(&setting.label, &format!("{field}.label"))?;
        check_description(
            setting.description.as_deref(),
            &format!("{field}.description"),
        )?;
        if let Some(source) = &setting.source {
            source.check(&format!("{field}.source"), files)?;
        }
        match setting.kind {
            SettingKind::Toggle => {
                if !setting.options.is_empty() {
                    return Err(format!("{field}.options"));
                }
                if let Some(val) = setting.value.as_deref() {
                    if !matches!(val, "true" | "false") {
                        return Err(format!("{field}.value"));
                    }
                }
            }
            SettingKind::Select => {
                if setting.options.is_empty() || setting.options.len() > MAX_SETTING_OPTIONS {
                    return Err(format!("{field}.options"));
                }
                let mut option_ids = BTreeSet::new();
                for (opt_idx, opt) in setting.options.iter().enumerate() {
                    if !is_token(&opt.id) || !option_ids.insert(opt.id.as_str()) {
                        return Err(format!("{field}.options[{opt_idx}].id"));
                    }
                    if let Some(name) = &opt.name {
                        check_name(name, &format!("{field}.options[{opt_idx}].name"))?;
                    }
                }
                if let Some(val) = setting.value.as_deref().filter(|v| !v.is_empty()) {
                    if !option_ids.contains(val) {
                        return Err(format!("{field}.value"));
                    }
                }
            }
            SettingKind::Text => {
                if !setting.options.is_empty() {
                    return Err(format!("{field}.options"));
                }
                if let Some(val) = setting.value.as_deref() {
                    if !is_setting_text(val) {
                        return Err(format!("{field}.value"));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Validates a `setSetting` value syntactically before checking against the
/// snapshot's declared setting kind.
pub(super) fn check_change_fields(id: &str, value: &str) -> Check {
    if !is_provider_id(id) {
        return Err("id".into());
    }
    if !is_setting_text(value) {
        return Err("value".into());
    }
    Ok(())
}

/// Checks a `setSetting` change against the agent's current `settings`
/// snapshot: the setting must exist, be editable, not be overridden by an
/// environment variable, and accept `value` for its kind.
pub(super) fn check_against(
    settings: &[AgentSetting],
    id: &str,
    value: &str,
) -> Result<(), CoreError> {
    let Some(setting) = settings.iter().find(|s| s.id == id) else {
        return Err(refusal(
            ErrorCode::EntryNotFound,
            "agentProviders.unknownSetting",
            "The agent has no setting with this ID.",
        ));
    };
    if !setting.editable {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agentProviders.unsupportedOperation",
            "This agent setting is read-only.",
        ));
    }
    if setting
        .source
        .as_ref()
        .is_some_and(|source| source.layer == Layer::Environment)
    {
        return Err(refusal(
            ErrorCode::NotSupported,
            "agentProviders.overridden",
            "An environment variable sets this, so changing the file would not take effect.",
        ));
    }
    let valid = match setting.kind {
        SettingKind::Toggle => matches!(value, "true" | "false"),
        SettingKind::Select => setting.options.iter().any(|opt| opt.id == value),
        SettingKind::Text => is_setting_text(value),
    };
    if !valid {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agentProviders.invalidChange",
            "The setting value does not match the declared setting kind or options.",
        ));
    }
    Ok(())
}

/// Reports whether a re-read snapshot now reflects `setSetting(id, value)`.
pub(super) fn shows_in(settings: &[AgentSetting], id: &str, value: &str) -> bool {
    settings
        .iter()
        .find(|s| s.id == id)
        .is_some_and(|s| s.value.as_deref() == Some(value))
}

fn is_setting_text(value: &str) -> bool {
    value.chars().count() <= MAX_SETTING_TEXT_CHARS && !value.chars().any(char::is_control)
}
