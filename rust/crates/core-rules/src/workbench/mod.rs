//! Workbench preferences, chrome, notification and workspace session rules.

mod chrome_layout;
mod notification_read;
mod preferences;
mod workspace_query;
mod workspace_session;

pub use chrome_layout::{
    reduce as reduce_chrome_layout, reduce_json as reduce_chrome_layout_json, Action, CatalogItem,
    Placement, Reduction, State, Surface, Zone, REDUCE_CHROME_LAYOUT,
};

pub use notification_read::{
    reduce_read_state, reduce_read_state_json, ReadAction, ReadReduction, ReadState,
    REDUCE_NOTIFICATION_READ_STATE,
};

pub use preferences::{
    resolve_preferences_json, DEFAULT_MAX_HISTORY_COMMITS, MAX_LOG_COMMITS, RESOLVE_PREFERENCES,
};

pub use workspace_query::{
    check_workspace_document, check_workspace_document_json, filter_operation_output,
    filter_operation_output_json, page_operation_output, page_operation_output_json,
    project_workspace_query, project_workspace_query_json, CheckDocumentRequest,
    FilterOutputRequest, FilterOutputResult, OutputLevel, PageOutputRequest, PageOutputResult,
    ProjectQueryRequest, SeverityFilter, WorkspaceQueryItem, WorkspaceQueryKind,
    CHECK_WORKSPACE_DOCUMENT, FILTER_OPERATION_OUTPUT, PAGE_OPERATION_OUTPUT,
    PROJECT_WORKSPACE_QUERY,
};

pub use workspace_session::{
    normalize_workspace_session, normalize_workspace_session_json, plan_workspace_session_restore,
    plan_workspace_session_restore_json, RestorePlan, SessionPlatform, WorkspaceSession,
    MAX_SAVED_PROJECTS, NORMALIZE_WORKSPACE_SESSION, PLAN_WORKSPACE_SESSION_RESTORE,
};
