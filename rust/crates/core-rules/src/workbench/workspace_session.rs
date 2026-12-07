//! Workspace session normalization and startup restoration planning.
//!
//! Native hosts own storing and reading the saved session file, probing which
//! directories still exist, and opening or closing project tabs. This module
//! owns deduplication, capacity bounds, active tab resolution, and whether a
//! startup launch restores the saved session.

use crate::{RuleError, RuleErrorCode};
use lithe_platform::paths::slash_separated;
use lithe_platform::Platform;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// Normalizes and bounds a window's saved workspace session.
pub const NORMALIZE_WORKSPACE_SESSION: &str = "workbench.workspaceSession.normalize";

/// Computes which saved workspaces to reopen when a window starts.
pub const PLAN_WORKSPACE_SESSION_RESTORE: &str = "workbench.workspaceSession.planRestore";

/// Maximum entries accepted in one request across wire boundaries.
const MAX_INPUT_PROJECTS: usize = 256;

/// Maximum workspaces retained in a normalized session.
pub const MAX_SAVED_PROJECTS: usize = 32;

/// Upper bound in UTF-8 bytes for one path string.
const MAX_PATH_BYTES: usize = 4096;

/// Platform rules selector for callers verifying Unix or Windows behavior explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionPlatform {
    /// Unix path comparison rules (exact case, `/` separator).
    Unix,
    /// Windows path comparison rules (ASCII-insensitive case, `/` and `\` separators).
    Windows,
}

impl SessionPlatform {
    fn into_platform(self) -> Platform {
        match self {
            Self::Unix => Platform::Unix,
            Self::Windows => Platform::Windows,
        }
    }
}

/// Ordered project roots and the active tab of one workbench window.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceSession {
    /// Distinct project root paths in tab strip order.
    #[serde(default)]
    pub projects: Vec<String>,
    /// Active project root in the tab strip, omitted when `projects` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
}

/// Startup restore decision derived from a saved session and current launch flags.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestorePlan {
    /// Whether startup should reopen saved workspaces instead of staying on the welcome screen.
    pub restore: bool,
    /// Surviving project roots to reopen in tab strip order.
    pub projects: Vec<String>,
    /// Active project root among `projects`, omitted when `projects` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NormalizeRequest {
    #[serde(default)]
    projects: Vec<String>,
    #[serde(default)]
    active: Option<String>,
    #[serde(default)]
    platform: Option<SessionPlatform>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RestorePlanRequest {
    #[serde(default)]
    saved: WorkspaceSession,
    #[serde(default)]
    existing_projects: Vec<String>,
    #[serde(default)]
    open_path: Option<String>,
    #[serde(default)]
    open_file: Option<String>,
    #[serde(default)]
    new_window: bool,
    #[serde(default)]
    platform: Option<SessionPlatform>,
}

fn invalid(reason: &str) -> RuleError {
    RuleError::new(RuleErrorCode::InvalidRequest, reason)
}

fn validate_path(value: &str) -> Result<(), RuleError> {
    if value.len() > MAX_PATH_BYTES || value.contains('\0') {
        return Err(invalid("Workspace path exceeds bounds or contains NUL"));
    }
    Ok(())
}

fn validate_path_list(paths: &[String]) -> Result<(), RuleError> {
    if paths.len() > MAX_INPUT_PROJECTS {
        return Err(invalid("Workspace project list exceeds wire bounds"));
    }
    for path in paths {
        validate_path(path)?;
    }
    Ok(())
}

fn validate_optional_path(path: Option<&str>) -> Result<(), RuleError> {
    if let Some(value) = path {
        validate_path(value)?;
    }
    Ok(())
}

/// Normalizes a path into a comparison key so duplicate spellings collapse
/// consistently per platform without mutating the host-supplied display path.
fn path_comparison_key(path: &str, platform: Platform) -> String {
    let slashed = slash_separated(path, platform);
    match platform {
        Platform::Unix => {
            let trimmed = slashed.trim_end_matches('/');
            if trimmed.is_empty() && !slashed.is_empty() {
                "/".to_owned()
            } else {
                trimmed.to_owned()
            }
        }
        Platform::Windows => {
            if slashed == "//" {
                return "//".to_owned();
            }
            let trimmed = slashed.trim_end_matches('/');
            let bytes = trimmed.as_bytes();
            let normalized =
                if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                    // Preserve the drive root slash (`X:/`) so `X:\` matches `X:/` without dropping to bare `X:`.
                    format!("{trimmed}/")
                } else if trimmed.is_empty() && slashed.starts_with("//") {
                    "//".to_owned()
                } else {
                    trimmed.to_owned()
                };
            normalized.to_lowercase()
        }
    }
}

fn deduplicate_projects(projects: Vec<String>, platform: Platform) -> Vec<String> {
    let mut seen = HashSet::with_capacity(projects.len().min(MAX_SAVED_PROJECTS));
    let mut out = Vec::with_capacity(projects.len().min(MAX_SAVED_PROJECTS));
    for path in projects {
        if path.is_empty() {
            continue;
        }
        let key = path_comparison_key(&path, platform);
        if seen.insert(key) {
            out.push(path);
            if out.len() == MAX_SAVED_PROJECTS {
                break;
            }
        }
    }
    out
}

fn resolve_active(projects: &[String], active: Option<&str>, platform: Platform) -> Option<String> {
    if let Some(target) = active.filter(|s| !s.is_empty()) {
        let target_key = path_comparison_key(target, platform);
        if let Some(matched) = projects
            .iter()
            .find(|candidate| path_comparison_key(candidate, platform) == target_key)
        {
            return Some(matched.clone());
        }
    }
    projects.first().cloned()
}

/// Deduplicates `projects`, caps the list at [`MAX_SAVED_PROJECTS`], and resolves `active`.
pub fn normalize_workspace_session(
    projects: Vec<String>,
    active: Option<String>,
    platform: Platform,
) -> Result<WorkspaceSession, RuleError> {
    validate_path_list(&projects)?;
    validate_optional_path(active.as_deref())?;
    let projects = deduplicate_projects(projects, platform);
    let active = resolve_active(&projects, active.as_deref(), platform);
    Ok(WorkspaceSession { projects, active })
}

/// Plans which saved workspaces to reopen at startup after checking explicit launch overrides and
/// filtering out directories that no longer exist.
pub fn plan_workspace_session_restore(
    saved: WorkspaceSession,
    existing_projects: Vec<String>,
    open_path: Option<String>,
    open_file: Option<String>,
    new_window: bool,
    platform: Platform,
) -> Result<RestorePlan, RuleError> {
    validate_path_list(&saved.projects)?;
    validate_optional_path(saved.active.as_deref())?;
    validate_path_list(&existing_projects)?;
    validate_optional_path(open_path.as_deref())?;
    validate_optional_path(open_file.as_deref())?;

    let has_open_path = open_path.as_deref().is_some_and(|s| !s.is_empty());
    let has_open_file = open_file.as_deref().is_some_and(|s| !s.is_empty());
    if new_window || has_open_path || has_open_file {
        return Ok(RestorePlan {
            restore: false,
            projects: Vec::new(),
            active: None,
        });
    }

    let normalized = deduplicate_projects(saved.projects, platform);
    let existing_keys: HashSet<String> = existing_projects
        .into_iter()
        .filter(|path| !path.is_empty())
        .map(|path| path_comparison_key(&path, platform))
        .collect();

    let surviving: Vec<String> = normalized
        .into_iter()
        .filter(|path| existing_keys.contains(&path_comparison_key(path, platform)))
        .collect();
    let active = resolve_active(&surviving, saved.active.as_deref(), platform);
    let restore = !surviving.is_empty();
    Ok(RestorePlan {
        restore,
        projects: surviving,
        active,
    })
}

/// Decodes and executes [`NORMALIZE_WORKSPACE_SESSION`].
pub fn normalize_workspace_session_json(payload: Value) -> Result<Value, RuleError> {
    let request: NormalizeRequest = serde_json::from_value(payload)
        .map_err(|_| invalid("Invalid workspace session normalize request"))?;
    let platform = request
        .platform
        .map_or(Platform::HOST, SessionPlatform::into_platform);
    let result = normalize_workspace_session(request.projects, request.active, platform)?;
    serde_json::to_value(result).map_err(|_| invalid("Failed to encode workspace session"))
}

/// Decodes and executes [`PLAN_WORKSPACE_SESSION_RESTORE`].
pub fn plan_workspace_session_restore_json(payload: Value) -> Result<Value, RuleError> {
    let request: RestorePlanRequest = serde_json::from_value(payload)
        .map_err(|_| invalid("Invalid workspace session restore request"))?;
    let platform = request
        .platform
        .map_or(Platform::HOST, SessionPlatform::into_platform);
    let result = plan_workspace_session_restore(
        request.saved,
        request.existing_projects,
        request.open_path,
        request.open_file,
        request.new_window,
        platform,
    )?;
    serde_json::to_value(result).map_err(|_| invalid("Failed to encode restore plan"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_empty_and_single_project() {
        for platform in Platform::ALL {
            let empty = normalize_workspace_session(vec![], None, platform).unwrap();
            assert_eq!(
                empty,
                WorkspaceSession {
                    projects: vec![],
                    active: None
                }
            );

            let one = normalize_workspace_session(
                vec!["/work/alpha".to_owned()],
                Some("/work/alpha".to_owned()),
                platform,
            )
            .unwrap();
            assert_eq!(
                one,
                WorkspaceSession {
                    projects: vec!["/work/alpha".to_owned()],
                    active: Some("/work/alpha".to_owned()),
                }
            );
        }
    }

    #[test]
    fn normalize_preserves_order_deduplicates_and_resolves_active() {
        let unix = normalize_workspace_session(
            vec![
                String::new(),
                "/work/alpha/".to_owned(),
                "/work/beta".to_owned(),
                "/work/alpha".to_owned(),
                "/work/Alpha".to_owned(),
            ],
            Some("/work/beta/".to_owned()),
            Platform::Unix,
        )
        .unwrap();
        assert_eq!(
            unix,
            WorkspaceSession {
                projects: vec![
                    "/work/alpha/".to_owned(),
                    "/work/beta".to_owned(),
                    "/work/Alpha".to_owned(),
                ],
                active: Some("/work/beta".to_owned()),
            }
        );

        let windows = normalize_workspace_session(
            vec![
                r"C:\Work\Alpha\".to_owned(),
                r"C:\Work\Beta".to_owned(),
                "c:/work/alpha".to_owned(),
                r"C:\".to_owned(),
                "c:/".to_owned(),
            ],
            Some("c:/work/alpha".to_owned()),
            Platform::Windows,
        )
        .unwrap();
        assert_eq!(
            windows,
            WorkspaceSession {
                projects: vec![
                    r"C:\Work\Alpha\".to_owned(),
                    r"C:\Work\Beta".to_owned(),
                    r"C:\".to_owned(),
                ],
                active: Some(r"C:\Work\Alpha\".to_owned()),
            }
        );
    }

    #[test]
    fn normalize_falls_back_active_and_caps_capacity() {
        let fallback = normalize_workspace_session(
            vec!["/work/alpha".to_owned(), "/work/beta".to_owned()],
            Some("/work/gamma".to_owned()),
            Platform::Unix,
        )
        .unwrap();
        assert_eq!(fallback.active, Some("/work/alpha".to_owned()));

        let many: Vec<String> = (0..40).map(|i| format!("/work/p{i}")).collect();
        let capped =
            normalize_workspace_session(many, Some("/work/p39".to_owned()), Platform::Unix)
                .unwrap();
        assert_eq!(capped.projects.len(), MAX_SAVED_PROJECTS);
        assert_eq!(capped.active, Some("/work/p0".to_owned()));
    }

    #[test]
    fn plan_restore_filters_missing_directories_and_updates_active() {
        let plan = plan_workspace_session_restore(
            WorkspaceSession {
                projects: vec![
                    "/work/alpha".to_owned(),
                    "/work/beta".to_owned(),
                    "/work/gamma".to_owned(),
                ],
                active: Some("/work/beta".to_owned()),
            },
            vec!["/work/alpha".to_owned(), "/work/gamma/".to_owned()],
            None,
            None,
            false,
            Platform::Unix,
        )
        .unwrap();
        assert_eq!(
            plan,
            RestorePlan {
                restore: true,
                projects: vec!["/work/alpha".to_owned(), "/work/gamma".to_owned()],
                active: Some("/work/alpha".to_owned()),
            }
        );

        let none_exist = plan_workspace_session_restore(
            WorkspaceSession {
                projects: vec![r"C:\Work\Alpha".to_owned()],
                active: Some(r"C:\Work\Alpha".to_owned()),
            },
            vec![],
            None,
            None,
            false,
            Platform::Windows,
        )
        .unwrap();
        assert_eq!(
            none_exist,
            RestorePlan {
                restore: false,
                projects: vec![],
                active: None,
            }
        );

        let win_match = plan_workspace_session_restore(
            WorkspaceSession {
                projects: vec![r"C:\Work\Alpha".to_owned(), r"C:\Work\Beta".to_owned()],
                active: Some("c:/work/beta".to_owned()),
            },
            vec!["c:/work/beta/".to_owned()],
            None,
            None,
            false,
            Platform::Windows,
        )
        .unwrap();
        assert_eq!(
            win_match,
            RestorePlan {
                restore: true,
                projects: vec![r"C:\Work\Beta".to_owned()],
                active: Some(r"C:\Work\Beta".to_owned()),
            }
        );
    }

    #[test]
    fn plan_restore_suppresses_when_launch_overrides_are_set() {
        let saved = WorkspaceSession {
            projects: vec!["/work/alpha".to_owned()],
            active: Some("/work/alpha".to_owned()),
        };
        let existing = vec!["/work/alpha".to_owned()];

        for (open_path, open_file, new_window) in [
            (Some("/work/other".to_owned()), None, false),
            (None, Some("/work/alpha/main.rs".to_owned()), false),
            (None, None, true),
        ] {
            let plan = plan_workspace_session_restore(
                saved.clone(),
                existing.clone(),
                open_path,
                open_file,
                new_window,
                Platform::Unix,
            )
            .unwrap();
            assert!(!plan.restore);
            assert!(plan.projects.is_empty());
            assert_eq!(plan.active, None);
        }
    }

    #[test]
    fn rejects_over_bound_or_nul_inputs() {
        let too_many: Vec<String> = (0..=MAX_INPUT_PROJECTS).map(|i| format!("/p{i}")).collect();
        assert_eq!(
            normalize_workspace_session(too_many, None, Platform::Unix)
                .unwrap_err()
                .code,
            RuleErrorCode::InvalidRequest
        );

        let too_long = "a".repeat(MAX_PATH_BYTES + 1);
        assert_eq!(
            normalize_workspace_session(vec![too_long], None, Platform::Unix)
                .unwrap_err()
                .code,
            RuleErrorCode::InvalidRequest
        );

        assert_eq!(
            plan_workspace_session_restore(
                WorkspaceSession::default(),
                vec![],
                Some("/bad\0path".to_owned()),
                None,
                false,
                Platform::Unix,
            )
            .unwrap_err()
            .code,
            RuleErrorCode::InvalidRequest
        );
    }
}
