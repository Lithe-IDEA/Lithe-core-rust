//! Resolves the editor's file tab limit and plans which tabs opening one more
//! closes (`editor.tabLimit.resolve`, `editor.tabLimit.plan`).
//!
//! The host owns the documents, their tabs and the usage clock; it reports one
//! fact row per open document and closes exactly the IDs Core returns. Core owns
//! the default limit, the clamping of a stored limit, the policy names, which
//! documents count toward the limit, which are protected from closing and the
//! order the rest are closed in, so every client evicts the same tabs.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// The limit used when none is stored.
pub const DEFAULT_LIMIT: u64 = 30;
/// Maximum number of documents in one plan request.
pub const MAX_DOCUMENTS: usize = 10_000;

/// Which tab the limit closes first.
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Policy {
    /// The least recently used tab; ties close the lowest document ID first.
    /// This is the default.
    Recent,
    /// The tab opened first, by lowest document ID, however recently it was used.
    Oldest,
}

impl Policy {
    /// The policy named by a stored value. `"oldest"` is the only alternative;
    /// anything else, including no value, the empty string a host may store for
    /// the default and a name from a newer client, is the default.
    fn of(stored: Option<&str>) -> Self {
        match stored {
            Some("oldest") => Self::Oldest,
            _ => Self::Recent,
        }
    }
}

/// The stored settings as the host persists them.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    /// The stored limit; null or absent is the default, 0 means no limit and a
    /// negative value is treated as 0.
    #[serde(default)]
    limit: Option<i64>,
    /// The stored policy name; see [`Policy::of`].
    #[serde(default)]
    policy: Option<String>,
}

/// The effective settings.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Resolved {
    /// The most tabbed documents kept open; 0 means no limit.
    limit: u64,
    policy: Policy,
    /// The values a host restores and stores as "no explicit setting".
    default_limit: u64,
    default_policy: Policy,
}

fn resolve(stored: &Stored) -> Resolved {
    Resolved {
        limit: stored
            .limit
            .map_or(DEFAULT_LIMIT, |limit| limit.max(0) as u64),
        policy: Policy::of(stored.policy.as_deref()),
        default_limit: DEFAULT_LIMIT,
        default_policy: Policy::Recent,
    }
}

/// Returns `{limit, policy, defaultLimit, defaultPolicy}` for a stored
/// `{limit?, policy?}`.
pub fn resolve_command(payload: Value) -> Result<Value, CoreError> {
    let stored: Stored = serde_json::from_value(payload)
        .map_err(|_| CoreError::new(ErrorCode::InvalidRequest, "Invalid tab limit settings"))?;
    Ok(serde_json::to_value(resolve(&stored)).expect("tab limit settings serialize"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanRequest {
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    policy: Option<String>,
    /// The document just opened or given a tab, which is never closed.
    #[serde(default)]
    keep: Option<u64>,
    /// Every document the host holds open in the project, in any order.
    documents: Vec<Document>,
}

/// The facts of one open document. Only the protection flags have defaults.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    /// The host's document ID, unique in the request. Lower IDs were opened earlier.
    id: u64,
    /// The host's usage clock at the document's last use; higher is more recent.
    last_used: u64,
    /// Whether the document has an editor tab. A document without one, such as
    /// the buffer behind a Diff tab or a preview, neither counts toward the
    /// limit nor is closed by it.
    tabbed: bool,
    #[serde(default)]
    pinned: bool,
    /// Unsaved changes.
    #[serde(default)]
    dirty: bool,
    /// A save is under way.
    #[serde(default)]
    saving: bool,
    /// An input method composition is under way.
    #[serde(default)]
    composing: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    limit: u64,
    policy: Policy,
    /// The document IDs to close, in the order to close them.
    close: Vec<u64>,
}

/// Returns `{limit, policy, close}`: the effective settings and the documents
/// the host closes so that at most `limit` tabbed documents stay open.
///
/// Only tabbed documents count. A tabbed document may close unless it is
/// `keep`, pinned, dirty, being saved or composing input; with policy `recent`
/// the least recently used closes first and equal clocks close the lowest ID
/// first, with `oldest` the lowest ID closes first. When too few documents may
/// close, all of them close and the rest stay over the limit. A limit of 0
/// closes nothing.
pub fn plan_command(payload: Value) -> Result<Value, CoreError> {
    let request: PlanRequest = serde_json::from_value(payload)
        .map_err(|_| CoreError::new(ErrorCode::InvalidRequest, "Invalid tab limit plan request"))?;
    if request.documents.len() > MAX_DOCUMENTS {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Tab limit documents exceed 10000 entries",
        ));
    }
    let mut ids = HashSet::with_capacity(request.documents.len());
    if !request
        .documents
        .iter()
        .all(|document| ids.insert(document.id))
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Tab limit document IDs are not unique",
        ));
    }
    let resolved = resolve(&Stored {
        limit: request.limit,
        policy: request.policy,
    });
    let tabbed = request
        .documents
        .iter()
        .filter(|document| document.tabbed)
        .count() as u64;
    let mut close = Vec::new();
    if resolved.limit > 0 && tabbed > resolved.limit {
        let mut candidates: Vec<&Document> = request
            .documents
            .iter()
            .filter(|document| {
                document.tabbed
                    && Some(document.id) != request.keep
                    && !document.pinned
                    && !document.dirty
                    && !document.saving
                    && !document.composing
            })
            .collect();
        match resolved.policy {
            Policy::Recent => {
                candidates.sort_unstable_by_key(|document| (document.last_used, document.id))
            }
            Policy::Oldest => candidates.sort_unstable_by_key(|document| document.id),
        }
        let excess = (tabbed - resolved.limit) as usize;
        close.extend(candidates.iter().take(excess).map(|document| document.id));
    }
    Ok(serde_json::to_value(Plan {
        limit: resolved.limit,
        policy: resolved.policy,
        close,
    })
    .expect("tab limit plan serializes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(id: u64, last_used: u64) -> Value {
        json!({"id": id, "lastUsed": last_used, "tabbed": true})
    }

    #[test]
    fn a_stored_limit_is_clamped_and_a_missing_one_is_the_default() {
        let limit = |payload: Value| resolve_command(payload).unwrap()["limit"].clone();
        assert_eq!(limit(json!({})), json!(DEFAULT_LIMIT));
        assert_eq!(limit(json!({"limit": null})), json!(DEFAULT_LIMIT));
        assert_eq!(limit(json!({"limit": -5})), json!(0));
        assert_eq!(limit(json!({"limit": 12})), json!(12));
    }

    #[test]
    fn unknown_policies_resolve_to_the_default() {
        for stored in [
            json!({}),
            json!({"policy": ""}),
            json!({"policy": "future"}),
        ] {
            assert_eq!(resolve_command(stored).unwrap()["policy"], "recent");
        }
        assert_eq!(
            resolve_command(json!({"policy": "oldest"})).unwrap()["policy"],
            "oldest"
        );
    }

    // The issue that moved the rule into Core (1lck/Lithe-IDEA#2849) decided
    // documents without a tab no longer take a place under the limit.
    #[test]
    fn documents_without_a_tab_do_not_count_toward_the_limit() {
        let plan = plan_command(json!({
            "limit": 2,
            "documents": [
                doc(1, 1),
                {"id": 2, "lastUsed": 0, "tabbed": false},
                {"id": 3, "lastUsed": 0, "tabbed": false},
                doc(4, 4),
            ],
        }))
        .unwrap();
        assert_eq!(plan["close"], json!([]));
    }

    #[test]
    fn too_few_closable_documents_close_all_of_them() {
        let plan = plan_command(json!({
            "limit": 1,
            "keep": 3,
            "documents": [
                {"id": 1, "lastUsed": 1, "tabbed": true, "pinned": true},
                doc(2, 2),
                doc(3, 3),
                {"id": 4, "lastUsed": 0, "tabbed": true, "dirty": true},
            ],
        }))
        .unwrap();
        assert_eq!(plan["close"], json!([2]));
    }

    #[test]
    fn duplicate_ids_and_oversized_requests_are_rejected() {
        let error = plan_command(json!({"documents": [doc(1, 1), doc(1, 2)]})).unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest));
        let documents: Vec<Value> = (0..=MAX_DOCUMENTS as u64).map(|id| doc(id, id)).collect();
        let error = plan_command(json!({"documents": documents})).unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest));
    }
}
