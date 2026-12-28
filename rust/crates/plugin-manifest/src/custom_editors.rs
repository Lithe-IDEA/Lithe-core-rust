//! Editors a plugin offers for files: their declaration, and the commands that
//! tell a host which of them a file has (`plugins.customEditors.resolve`) and
//! remember the user's choice (`plugins.customEditors.choose`).
//!
//! Installing a plugin never changes how a file opens. A custom editor is
//! offered beside the text editor, and opens by itself only for the files the
//! user chose it for. The document stays the host's: its text, undo history,
//! unsaved state and saving are those of any other open file.

use super::*;
use lithe_core_rules::file_patterns::{FilePattern, FileTarget, Specificity};
use lithe_protocol::ErrorCode;

/// Most custom editors one plugin declares.
const MAX_CUSTOM_EDITORS: usize = 16;
/// Most file patterns of one editor.
const MAX_FILES: usize = 32;
/// Most choices a host keeps; the oldest go first.
const MAX_CHOICES: usize = 256;

/// An editor for the files its patterns name. The plugin draws the body.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UICustomEditor {
    pub(crate) id: String,
    pub(crate) title: String,
    /// File names or workspace-relative paths, with `*`, `?` and `**`.
    pub(crate) files: Vec<String>,
    #[serde(default)]
    pub(crate) order: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<UIIcon>,
    /// Package library and digest of a native body.
    #[serde(
        default,
        deserialize_with = "NativeView::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) native_view: Option<NativeView>,
    /// Body the plugin's own process draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) process_view: Option<ProcessView>,
}

/// Checks and orders the editors. `ids` holds the plugin's other UI
/// identities, which an editor must not repeat.
pub(crate) fn validate(
    editors: &mut [UICustomEditor],
    plugin_id: &str,
    has_backend: bool,
    ids: &mut BTreeSet<String>,
) -> Validation<()> {
    if editors.len() > MAX_CUSTOM_EDITORS {
        return Err(invalid(
            "ui.customEditors",
            "A plugin declares at most 16 custom editors.",
        ));
    }
    let prefix = format!("{plugin_id}.");
    for (index, editor) in editors.iter().enumerate() {
        let field = format!("ui.customEditors[{index}]");
        if let Some(icon) = &editor.icon {
            icon.validate()?;
        }
        validate_files(&editor.files, &field)?;
        match (&editor.native_view, &editor.process_view) {
            (Some(native), None) => native.validate(&format!("{field}.nativeView"))?,
            (None, Some(process)) => process.validate(&format!("{field}.processView"))?,
            _ => {
                return Err(invalid(
                    field,
                    "A custom editor shows exactly one of nativeView and processView.",
                ))
            }
        }
        if !has_backend {
            return Err(invalid(
                field,
                "A custom editor reads and changes its document through the plugin backend; declare one.",
            ));
        }
        if !is_plugin_id(&editor.id)
            || !editor.id.starts_with(&prefix)
            || editor.title.trim().is_empty()
            || editor.title.len() > 256
            || !ids.insert(editor.id.clone())
        {
            return Err(invalid(
                "ui.customEditors",
                "Invalid, duplicate or unowned custom-editor ID, or an invalid title.",
            ));
        }
    }
    editors.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    Ok(())
}

/// Every pattern is written the way it is matched, and once.
pub(crate) fn validate_files(files: &[String], field: &str) -> Validation<()> {
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(invalid(
            format!("{field}.files"),
            "A contribution for files names 1 to 32 file patterns.",
        ));
    }
    let mut seen = BTreeSet::new();
    for (index, file) in files.iter().enumerate() {
        let normalized = FilePattern::parse(file).is_some_and(|pattern| pattern.as_str() == file);
        if !normalized || file.chars().any(char::is_control) {
            return Err(invalid(
                format!("{field}.files[{index}]"),
                "A file pattern is a file name or a relative path with '/', at most 256 bytes and 4 wildcards.",
            ));
        }
        if !seen.insert(file.to_ascii_lowercase()) {
            return Err(invalid(
                format!("{field}.files[{index}]"),
                "A file pattern is listed once.",
            ));
        }
    }
    Ok(())
}

/// A declared editor as the host has it from the contribution catalog.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    id: String,
    files: Vec<String>,
}

/// The user's choice of an editor for the files of one pattern.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    pattern: String,
    #[serde(rename = "editorID")]
    editor_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolvePayload {
    path: String,
    editors: Vec<Offer>,
    #[serde(default)]
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChoosePayload {
    path: String,
    editors: Vec<Offer>,
    #[serde(default)]
    choices: Vec<Choice>,
    /// The editor files like this one open in; null for the text editor.
    #[serde(rename = "editorID")]
    editor_id: Option<String>,
}

/// The editors that have a pattern for `target`, each with its closest one.
/// The closest pattern comes first; equals keep the order of `offers`.
fn matching<'a>(offers: &'a [Offer], target: &FileTarget) -> Vec<(&'a str, FilePattern)> {
    let mut found: Vec<(Specificity, &str, FilePattern)> = offers
        .iter()
        .filter_map(|offer| {
            offer
                .files
                .iter()
                .filter_map(|file| FilePattern::parse(file))
                .filter(|pattern| pattern.matches(target))
                .map(|pattern| (pattern.specificity(), offer.id.as_str(), pattern))
                .max_by_key(|(specificity, _, _)| *specificity)
        })
        .collect();
    found.sort_by_key(|(specificity, _, _)| std::cmp::Reverse(*specificity));
    found
        .into_iter()
        .map(|(_, id, pattern)| (id, pattern))
        .collect()
}

/// Whether `choice` is about `target`. One the user broke by hand is about
/// no file.
fn choice_matches(choice: &Choice, target: &FileTarget) -> Option<Specificity> {
    FilePattern::parse(&choice.pattern)
        .filter(|pattern| pattern.matches(target))
        .map(|pattern| pattern.specificity())
}

/// `plugins.customEditors.resolve`: the custom editors a file can open in, and
/// the one the user chose for it, if any. A choice of an editor that is not
/// offered, such as that of a disabled plugin, is passed over.
pub fn custom_editors_resolve_command(payload: Value) -> Result<Value, CoreError> {
    let payload: ResolvePayload = decode_payload(payload, "plugins.customEditors.resolve")?;
    let Some(target) = FileTarget::parse(&payload.path) else {
        return Ok(json!({ "editors": [], "editorID": null }));
    };
    let editors = matching(&payload.editors, &target);
    let mut chosen: Option<(Specificity, &str)> = None;
    for choice in &payload.choices {
        let Some(specificity) = choice_matches(choice, &target) else {
            continue;
        };
        let offered = editors.iter().any(|(id, _)| *id == choice.editor_id);
        if offered && chosen.is_none_or(|(best, _)| specificity > best) {
            chosen = Some((specificity, &choice.editor_id));
        }
    }
    let editors: Vec<Value> = editors
        .iter()
        .map(|(id, pattern)| json!({ "id": id, "pattern": pattern.as_str() }))
        .collect();
    Ok(json!({ "editors": editors, "editorID": chosen.map(|(_, id)| id) }))
}

/// `plugins.customEditors.choose`: the choices after the user picked the
/// editor for files like this one. Whatever decided about the file before is
/// replaced, so the pick always takes effect; other choices stay.
pub fn custom_editors_choose_command(payload: Value) -> Result<Value, CoreError> {
    let refused = |message: &str| CoreError::new(ErrorCode::InvalidRequest, message);
    let payload: ChoosePayload = decode_payload(payload, "plugins.customEditors.choose")?;
    let target =
        FileTarget::parse(&payload.path).ok_or_else(|| refused("The path names no file."))?;
    let mut choices: Vec<Choice> = payload
        .choices
        .iter()
        .filter(|choice| choice_matches(choice, &target).is_none())
        .cloned()
        .collect();
    if let Some(id) = payload.editor_id {
        let pattern = matching(&payload.editors, &target)
            .into_iter()
            .find(|(offered, _)| *offered == id)
            .map(|(_, pattern)| pattern.into_string())
            .ok_or_else(|| refused("The editor does not offer to open this file."))?;
        choices.push(Choice {
            pattern,
            editor_id: id,
        });
    }
    let excess = choices.len().saturating_sub(MAX_CHOICES);
    choices.drain(..excess);
    Ok(json!({ "choices": choices }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_resolve_as_the_shared_cases_say() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/plugins/custom-editors.json"
        ))
        .unwrap();
        for case in fixture["resolve"].as_array().unwrap() {
            let mut payload = case["payload"].clone();
            payload["editors"] = fixture["editors"].clone();
            let result = custom_editors_resolve_command(payload).unwrap();
            assert_eq!(result, case["result"], "{}", case["name"]);
        }
        for case in fixture["choose"].as_array().unwrap() {
            let mut payload = case["payload"].clone();
            payload["editors"] = fixture["editors"].clone();
            let result = custom_editors_choose_command(payload);
            match case.get("result") {
                Some(expected) => assert_eq!(&result.unwrap(), expected, "{}", case["name"]),
                None => assert!(result.is_err(), "{}", case["name"]),
            }
        }
    }
}
