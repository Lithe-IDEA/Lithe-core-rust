//! A plugin can suggest one new file or directory for the host to create.
//! It never chooses a workspace, an absolute destination or a write mode.

use super::*;
use lithe_platform::{paths::invalid_entry_path, Platform};
use lithe_plugin_model::is_function_id;

const MAX_ACTIONS: usize = 16;
const MAX_VARIANTS: usize = 16;
const MAX_TITLE_BYTES: usize = 256;
const MAX_PATH_BYTES: usize = 1024;
const MAX_COMPONENTS: usize = 32;
const MAX_TEXT_BYTES: usize = 128 * 1024;
const MAX_PROBLEM_BYTES: usize = 1024;
const INVALID_RESULT: &str = "plugin.ui.invalidNewItem";

/// The entry type is fixed in the declaration, before the user invokes it.
#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    File,
    Directory,
}

/// A choice in the name prompt. The first choice is initially selected.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Variant {
    pub(crate) id: String,
    pub(crate) title: String,
}

/// One item in the project tree's New submenu.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewItem {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) kind: Kind,
    pub(crate) function: String,
    #[serde(default)]
    pub(crate) order: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) variants: Vec<Variant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<UIIcon>,
}

fn valid_title(title: &str) -> bool {
    !title.trim().is_empty()
        && title.len() <= MAX_TITLE_BYTES
        && !title.chars().any(char::is_control)
}

/// Validate action and variant identities together with the other UI IDs.
pub(crate) fn validate(
    actions: &mut [NewItem],
    plugin_id: &str,
    has_backend: bool,
    ids: &mut BTreeSet<String>,
) -> Validation<()> {
    if actions.is_empty() {
        return Ok(());
    }
    if !has_backend || actions.len() > MAX_ACTIONS {
        return Err(invalid(
            "ui.newItems",
            "A plugin declares at most 16 new items and must have a backend.",
        ));
    }
    let prefix = format!("{plugin_id}.");
    for (i, action) in actions.iter().enumerate() {
        if let Some(icon) = &action.icon {
            icon.validate()?;
        }
        if !is_plugin_id(&action.id)
            || action.id.len() > 128
            || !action.id.starts_with(&prefix)
            || action.id[prefix.len()..].split('.').any(str::is_empty)
            || !valid_title(&action.title)
            || !is_function_id(&action.function)
            || action.variants.len() > MAX_VARIANTS
            || !ids.insert(action.id.clone())
        {
            return Err(invalid(
                format!("ui.newItems[{i}]"),
                "Invalid new item ID, title, function or variant count.",
            ));
        }
        for (j, v) in action.variants.iter().enumerate() {
            if v.id.is_empty()
                || v.id.len() > 64
                || !v.id.starts_with(|c: char| c.is_ascii_lowercase())
                || !v
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !valid_title(&v.title)
                || !ids.insert(format!("{}.{}", action.id, v.id))
            {
                return Err(invalid(
                    format!("ui.newItems[{i}].variants[{j}]"),
                    "Invalid or duplicate variant ID or title.",
                ));
            }
        }
    }
    actions.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecodePayload {
    kind: Kind,
    result: Value,
}

/// A result either supplies one complete proposal or explains why the
/// user should edit the name. The two outcomes cannot be mixed.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Proposal {
    File { path: String, text: String },
    Directory { path: String },
    Problem { error: String },
}

/// Validate a backend proposal before the window resolves it under the selected
/// directory. No filesystem access or executable steps are involved.
pub fn new_item_decode_command(payload: Value) -> Result<Value, CoreError> {
    let payload: DecodePayload = decode_payload(payload, "plugins.newItems.decode")?;
    Ok(outcome(decode(payload).map(|v| ("result", v))))
}

fn decode(payload: DecodePayload) -> Validation<Value> {
    let invalid_shape = || {
        PluginRejection::new(
            INVALID_RESULT,
            "Expected one new item matching its declared kind or a short validation error.",
        )
    };
    let proposal: Proposal = serde_json::from_value(payload.result).map_err(|_| invalid_shape())?;
    let (path, text) = match (payload.kind, proposal) {
        (_, Proposal::Problem { error })
            if !error.trim().is_empty()
                && error.len() <= MAX_PROBLEM_BYTES
                && !error.chars().any(char::is_control) =>
        {
            return Ok(json!({"error":error}))
        }
        (Kind::Directory, Proposal::Directory { path }) => (path, None),
        (Kind::File, Proposal::File { path, text })
            if text.len() <= MAX_TEXT_BYTES && !text.contains('\0') =>
        {
            (path, Some(text))
        }
        _ => return Err(invalid_shape()),
    };
    // Portable even when a workspace moves between operating systems.
    if path.len() > MAX_PATH_BYTES
        || path.split('/').count() > MAX_COMPONENTS
        || path.chars().any(char::is_control)
        || path.contains('\\')
        || invalid_entry_path(&path, Platform::Windows)
        || invalid_entry_path(&path, Platform::Unix)
    {
        return Err(PluginRejection::at(
            INVALID_RESULT,
            "path",
            "Expected a portable path below the chosen directory.",
        ));
    }
    Ok(match text {
        Some(text) => json!({"path":path,"text":text}),
        None => json!({"path":path}),
    })
}
