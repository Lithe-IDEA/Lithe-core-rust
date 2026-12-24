//! Buttons a plugin adds to the commit message field: their declaration, and
//! `plugins.commitActions.decode`, which reads what a button's function
//! returned.
//!
//! The host draws the button, calls the function and owns the message field.
//! The function returns the message to put there, so no plugin writes into the
//! field on its own, and the host still asks before it replaces typed text.

use super::*;
use lithe_plugin_model::is_function_id;

/// Most buttons one plugin adds.
const MAX_COMMIT_ACTIONS: usize = 8;
/// Bytes of a returned commit message.
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// Code of a refused button result.
const INVALID_RESULT: &str = "plugin.ui.invalidCommitResult";

/// A button beside the commit message. Its function runs on the plugin backend
/// and may return a message.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UICommitAction {
    pub(crate) id: String,
    pub(crate) title: String,
    /// Plugin function the button calls.
    pub(crate) function: String,
    #[serde(default)]
    pub(crate) order: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) icon: Option<UIIcon>,
    /// Keeps the button disabled, and says why, while nothing is staged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) needs_staged_changes: bool,
}

/// Checks and orders the buttons. `ids` holds the plugin's other UI
/// identities, which a button must not repeat.
pub(crate) fn validate(
    actions: &mut [UICommitAction],
    plugin_id: &str,
    has_backend: bool,
    ids: &mut BTreeSet<String>,
) -> Validation<()> {
    if actions.len() > MAX_COMMIT_ACTIONS {
        return Err(invalid(
            "ui.commitActions",
            "A plugin adds at most 8 commit actions.",
        ));
    }
    let prefix = format!("{plugin_id}.");
    for (index, action) in actions.iter().enumerate() {
        let field = format!("ui.commitActions[{index}]");
        if let Some(icon) = &action.icon {
            icon.validate()?;
        }
        if !is_function_id(&action.function) {
            return Err(invalid(
                format!("{field}.function"),
                "A commit action names a plugin function ID.",
            ));
        }
        if !has_backend {
            return Err(invalid(
                field,
                "A commit action runs on the plugin backend; declare one.",
            ));
        }
        if !is_plugin_id(&action.id)
            || !action.id.starts_with(&prefix)
            || action.title.trim().is_empty()
            || action.title.len() > 256
            || !ids.insert(action.id.clone())
        {
            return Err(invalid(
                "ui.commitActions",
                "Invalid, duplicate or unowned commit-action ID, or an invalid title.",
            ));
        }
    }
    actions.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecodePayload {
    /// What the function returned.
    result: Value,
}

/// What a button's function returns; every member may be absent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionResult {
    #[serde(default)]
    message: Option<String>,
    /// Token of the staged changes the message was written for.
    #[serde(default)]
    token: Option<String>,
}

/// `plugins.commitActions.decode`: the message to put into the field, with
/// `\n` line ends and no blank lines around it, and the token that must still
/// be current when the host puts it there. A result without a message changes
/// nothing. A refused result is a rejected outcome.
pub fn commit_action_decode_command(payload: Value) -> Result<Value, CoreError> {
    let payload: DecodePayload = decode_payload(payload, "plugins.commitActions.decode")?;
    Ok(outcome(
        decode(payload.result).map(|value| ("result", value)),
    ))
}

fn decode(result: Value) -> Validation<Value> {
    if result.is_null() {
        return Ok(json!({}));
    }
    let result: ActionResult = serde_json::from_value(result).map_err(|_| {
        PluginRejection::new(
            INVALID_RESULT,
            "A commit action returns {message?, token?}.",
        )
    })?;
    let Some(message) = result.message else {
        return match result.token {
            None => Ok(json!({})),
            Some(_) => Err(PluginRejection::at(
                INVALID_RESULT,
                "token",
                "A token belongs to a message.",
            )),
        };
    };
    let message = message.replace("\r\n", "\n");
    let message = message.trim_start_matches('\n').trim_end();
    if message.is_empty()
        || message.len() > MAX_MESSAGE_BYTES
        || message
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
    {
        return Err(PluginRejection::at(
            INVALID_RESULT,
            "message",
            "A commit message is text of at most 64 KiB, and not blank.",
        ));
    }
    let mut decoded = json!({ "message": message });
    if let Some(token) = result.token {
        if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(PluginRejection::at(
                INVALID_RESULT,
                "token",
                "The token is the one git/stagedChanges returned.",
            ));
        }
        decoded["token"] = json!(token);
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_match_the_shared_cases() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../shared/plugins/contract/v1/fixtures/ui/commit-action-results.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let decoded = commit_action_decode_command(json!({"result": case["result"]})).unwrap();
            if let Some(field) = case.get("rejectedField") {
                assert_eq!(decoded["status"], "rejected", "{name}: {decoded}");
                assert_eq!(decoded["error"]["code"], INVALID_RESULT, "{name}");
                assert_eq!(&decoded["error"]["field"], field, "{name}");
            } else {
                assert_eq!(decoded["result"], case["decoded"], "{name}: {decoded}");
            }
        }
        assert!(commit_action_decode_command(json!({})).is_err());
        let long = "a".repeat(MAX_MESSAGE_BYTES + 1);
        let refused = commit_action_decode_command(json!({"result": {"message": long}}));
        assert_eq!(refused.unwrap()["status"], "rejected");
    }
}
