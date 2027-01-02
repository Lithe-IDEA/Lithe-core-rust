//! Command routing for the rules `lithe-core` forwards to this crate.

use crate::{
    action_search, cli, editor, file_associations, keymap, visibility, workbench, RuleError,
    RuleErrorCode,
};
use serde_json::Value;

/// Every command name this crate owns. `lithe-core` routes exactly these names here.
pub const COMMANDS: &[&str] = &[
    action_search::SEARCH_ACTIONS,
    file_associations::CATALOG,
    file_associations::PLAN,
    lithe_theme::PLAN_READ,
    lithe_theme::RESOLVE,
    lithe_theme::PLAN_EDIT,
    lithe_theme::SCHEMA,
    cli::PLAN_LAUNCH,
    cli::OPEN_TARGET,
    cli::EDIT_REGISTRATION,
    keymap::ANALYZE_CONFLICTS,
    keymap::EVALUATE_CONTEXT,
    keymap::MODIFIER_GESTURE_STEP,
    keymap::PARSE_CONTEXT,
    keymap::REDUCE_SCHEMES,
    keymap::WORKBENCH_ACTIONS,
    editor::REDUCE_WORKBENCH_STATE,
    visibility::CLASSIFY_VISIBILITY,
    visibility::VISIBILITY_DEFAULTS,
    workbench::RESOLVE_PREFERENCES,
    workbench::REDUCE_CHROME_LAYOUT,
    workbench::REDUCE_NOTIFICATION_READ_STATE,
    workbench::NORMALIZE_WORKSPACE_SESSION,
    workbench::PLAN_WORKSPACE_SESSION_RESTORE,
    workbench::PROJECT_WORKSPACE_QUERY,
    workbench::CHECK_WORKSPACE_DOCUMENT,
    workbench::FILTER_OPERATION_OUTPUT,
    workbench::PAGE_OPERATION_OUTPUT,
];

/// Runs one rule on an already decoded payload.
pub fn execute(command: &str, payload: Value) -> Result<Value, RuleError> {
    match command {
        lithe_theme::PLAN_READ
        | lithe_theme::RESOLVE
        | lithe_theme::PLAN_EDIT
        | lithe_theme::SCHEMA => lithe_theme::execute(command, payload)
            .map_err(|message| RuleError::new(RuleErrorCode::InvalidRequest, message)),
        file_associations::CATALOG => file_associations::catalog_json(payload),
        file_associations::PLAN => file_associations::plan_json(payload),
        cli::PLAN_LAUNCH => cli::plan_launch_json(payload),
        cli::OPEN_TARGET => cli::open_target_json(payload),
        cli::EDIT_REGISTRATION => cli::edit_registration_json(payload),
        action_search::SEARCH_ACTIONS => action_search::search_actions_json(payload),
        keymap::ANALYZE_CONFLICTS => keymap::analyze_conflicts_json(payload),
        keymap::EVALUATE_CONTEXT => keymap::evaluate_context_json(payload),
        keymap::MODIFIER_GESTURE_STEP => keymap::modifier_gesture_step_json(payload),
        keymap::PARSE_CONTEXT => keymap::parse_context_json(payload),
        keymap::REDUCE_SCHEMES => keymap::reduce_schemes_json(payload),
        keymap::WORKBENCH_ACTIONS => keymap::workbench_actions_json(payload),
        editor::REDUCE_WORKBENCH_STATE => editor::reduce_json(payload),
        visibility::CLASSIFY_VISIBILITY => visibility::classify_visibility_json(payload),
        visibility::VISIBILITY_DEFAULTS => visibility::visibility_defaults_json(payload),
        workbench::RESOLVE_PREFERENCES => workbench::resolve_preferences_json(payload),
        workbench::REDUCE_CHROME_LAYOUT => workbench::reduce_chrome_layout_json(payload),
        workbench::REDUCE_NOTIFICATION_READ_STATE => workbench::reduce_read_state_json(payload),
        workbench::NORMALIZE_WORKSPACE_SESSION => {
            workbench::normalize_workspace_session_json(payload)
        }
        workbench::PLAN_WORKSPACE_SESSION_RESTORE => {
            workbench::plan_workspace_session_restore_json(payload)
        }
        workbench::PROJECT_WORKSPACE_QUERY => workbench::project_workspace_query_json(payload),
        workbench::CHECK_WORKSPACE_DOCUMENT => workbench::check_workspace_document_json(payload),
        workbench::FILTER_OPERATION_OUTPUT => workbench::filter_operation_output_json(payload),
        workbench::PAGE_OPERATION_OUTPUT => workbench::page_operation_output_json(payload),
        _ => Err(RuleError::new(
            RuleErrorCode::NotSupported,
            "Unknown rule command",
        )),
    }
}
