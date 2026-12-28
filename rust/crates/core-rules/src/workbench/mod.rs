//! Workbench preferences, chrome, notification and workspace session rules.

mod chrome_layout;
mod notification_read;
mod preferences;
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

pub use workspace_session::{
    normalize_workspace_session, normalize_workspace_session_json, plan_workspace_session_restore,
    plan_workspace_session_restore_json, RestorePlan, SessionPlatform, WorkspaceSession,
    MAX_SAVED_PROJECTS, NORMALIZE_WORKSPACE_SESSION, PLAN_WORKSPACE_SESSION_RESTORE,
};
