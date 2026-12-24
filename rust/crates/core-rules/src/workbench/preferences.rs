//! Resolve stored workbench preferences without reading or changing host settings.

use crate::{RuleError, RuleErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Resolves the limits and choices shared by the settings view and runtime.
pub const RESOLVE_PREFERENCES: &str = "workbench.preferences.resolve";
/// Commits one history stream reads when its first page names no `maxCommits`.
pub const DEFAULT_MAX_HISTORY_COMMITS: usize = 5_000;
/// Maximum stream length and input size for graph projection and workspace history merge.
pub const MAX_LOG_COMMITS: usize = 100_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    git_log_limit: Option<i64>,
    git_log_merged_limit: Option<i64>,
    terminal_scrollback: Option<i64>,
    terminal_cursor_shape: Option<String>,
    terminal_cursor_thickness: Option<String>,
    agent_alerts_mode: Option<String>,
    agent_idle_minutes: Option<String>,
}

#[derive(Serialize)]
struct Limit {
    value: i64,
    default: i64,
    min: i64,
    max: i64,
}

fn limit(stored: Option<i64>, default: i64, min: i64, max: i64) -> Limit {
    let value = match stored {
        None | Some(0) => default,
        Some(value) => value.clamp(min, max),
    };
    Limit {
        value,
        default,
        min,
        max,
    }
}

fn git_limit(stored: Option<i64>, default: usize) -> Limit {
    limit(stored, default as i64, 100, MAX_LOG_COMMITS as i64)
}

fn choice(stored: Option<&str>, default: &str, alternatives: &[&str]) -> Value {
    let value = stored
        .filter(|value| alternatives.contains(value))
        .unwrap_or(default);
    json!({ "value": value, "default": default })
}

/// Returns both effective values and reset targets. Missing, null and zero limits
/// select defaults; negative limits clamp to the minimum rather than wrapping.
pub fn resolve_preferences_json(payload: Value) -> Result<Value, RuleError> {
    let stored: Stored = serde_json::from_value(payload).map_err(|error| {
        RuleError::new(
            RuleErrorCode::InvalidRequest,
            "Invalid workbench preferences",
        )
        .with_details(error.to_string())
    })?;
    Ok(json!({
        "gitLogLimit": git_limit(stored.git_log_limit, DEFAULT_MAX_HISTORY_COMMITS),
        "gitLogMergedLimit": git_limit(stored.git_log_merged_limit, 20_000),
        "terminalScrollback": limit(stored.terminal_scrollback, 2_000, 100, 50_000),
        "terminalCursorShape": choice(stored.terminal_cursor_shape.as_deref(), "", &["bar", "underline"]),
        "terminalCursorThickness": choice(stored.terminal_cursor_thickness.as_deref(), "", &["thin", "thick"]),
        "agentAlertsMode": choice(stored.agent_alerts_mode.as_deref(), "indicators", &["panel", "toast"]),
        "agentIdleMinutes": choice(stored.agent_idle_minutes.as_deref(), "15", &["off", "5", "30", "60"]),
    }))
}
