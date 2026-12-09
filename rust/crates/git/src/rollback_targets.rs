//! Decides which changes of the active change list a toolbar rollback asks about.
//!
//! The toolbar rollback has no clicked row of its own, so its scope comes from what the user
//! already chose: the changes staged in the real index first, then the rows of the change
//! list's multi-selection, then every change of the list. Hosts send the active list's changes
//! in the order they show them and the row selection they keep, and present the changes at the
//! returned positions in the rollback confirmation. Nothing reads or changes a repository.
//! Fixtures live in `rust/fixtures/git/rollback-targets-v1.json`.

use std::collections::BTreeSet;

use lithe_protocol::{CoreError, ErrorCode};
use lithe_row_selection::{ancestors, targets, Selection, MAX_ROWS};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One change of the active change list, in the order the host shows it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    /// Repository-relative path, the same path the change's row carries in the selection.
    path: String,
    /// True when the change has something staged in the real index.
    #[serde(default)]
    staged: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    changes: Vec<Change>,
    /// The change list's row selection, as `workspace.rowSelection.reduce` returned it.
    #[serde(default)]
    selection: Selection,
}

/// Positions in `changes` of the changes the rollback asks about, ascending, so hosts keep
/// their own change records.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    indices: Vec<usize>,
}

fn invalid(message: &str) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, message)
}

/// Handles `git.rollbackTargets`.
///
/// Staged changes win: the commit checkboxes are the real index and say what the user put in
/// scope. Without them, the changes the selection covers are the scope: the batch targets when
/// rows are marked, else the selected row; a selected or marked folder stands for the changes
/// inside it. A selection that covers none of `changes`, as when its rows went away or belong
/// to another list, counts as no selection, and the scope is every change. The result is empty
/// only when `changes` is.
pub fn command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        invalid("Invalid Git rollback target request").with_details(error.to_string())
    })?;
    if request.changes.len() > MAX_ROWS {
        return Err(invalid("Too many changes for one rollback target request"));
    }
    if request.changes.iter().any(|change| change.path.is_empty()) {
        return Err(invalid("A rollback target change needs a path"));
    }
    request.selection.validate()?;
    let positions = |keep: &dyn Fn(&Change) -> bool| -> Vec<usize> {
        request
            .changes
            .iter()
            .enumerate()
            .filter(|(_, change)| keep(change))
            .map(|(index, _)| index)
            .collect()
    };
    let mut indices = positions(&|change| change.staged);
    if indices.is_empty() {
        let chosen = chosen_paths(&request.selection);
        indices = positions(&|change| {
            std::iter::once(change.path.as_str())
                .chain(ancestors(&change.path))
                .any(|path| chosen.contains(path))
        });
    }
    if indices.is_empty() {
        indices = (0..request.changes.len()).collect();
    }
    Ok(serde_json::to_value(Response { indices }).expect("rollback target indices encode"))
}

/// The paths the selection acts on: the batch targets, or the selected row when nothing is
/// marked.
fn chosen_paths(selection: &Selection) -> BTreeSet<String> {
    let batch = targets(selection);
    if !batch.is_empty() {
        return batch.into_iter().collect();
    }
    selection.selected.iter().cloned().collect()
}
