//! Decides which changes of the active change list a toolbar rollback asks about.
//!
//! The toolbar rollback has no clicked row of its own, so its scope comes from what the user
//! already chose: the changes staged in the real index first, then the rows of the change
//! list's multi-selection, then every change of the list. Hosts send the active list's changes
//! of one repository in the order they show them and the row selection they keep, and present
//! the changes at the returned positions in the rollback confirmation. Nothing reads or changes
//! a repository.
//! Fixtures live in `rust/fixtures/git/rollback-targets-v1.json`.

use std::collections::{BTreeSet, HashSet};

use lithe_protocol::{CoreError, ErrorCode};
use lithe_row_selection::{ancestors, targets, Selection, MAX_ROWS};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One change of the active change list, in the order the host shows it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    /// Repository-relative path, the same path the change's row carries in the selection.
    /// A summarized untracked directory ends with `/`. A path appears at most once staged and
    /// once unstaged, as a staged deletion with its untracked copy after `git rm --cached`.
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
/// rows are marked, else the selected row; a selected or marked folder, with or without the
/// trailing `/` of an untracked directory summary, stands for the changes inside it. A selection
/// that covers none of `changes`, as when its rows went away or belong to another list, counts
/// as no selection, and the scope is every change. The result is empty only when `changes` is.
/// Two staged or two unstaged changes with one path are refused: the request must hold one
/// repository's changes.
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
    // One repository reports a path at most twice: a staged deletion and the untracked copy
    // left on disk. Staged changes win before any row is matched, so the selection only ever
    // looks at unstaged changes, whose paths are then unique. A second staged or unstaged change
    // at one path (as from two repositories) could not be told apart from the first, and a
    // click on one would roll back both, so such a request is refused rather than widened.
    let mut seen = HashSet::with_capacity(request.changes.len());
    if !request
        .changes
        .iter()
        .all(|change| seen.insert((change.path.as_str(), change.staged)))
    {
        return Err(invalid(
            "Rollback target changes must come from one repository: a path at most once staged and once unstaged",
        ));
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
        // A summarized untracked directory's row ends with `/` ("src/"), while the paths above
        // a change carry no trailing slash ("src"). The slashless form only covers the changes
        // below it, never a change whose own path is "src", such as a deleted file of that name.
        // Drop `""` so a bare `"/"` selection cannot match every change's root ancestor `""`.
        let folders: HashSet<&str> = chosen
            .iter()
            .filter_map(|path| path.strip_suffix('/'))
            .filter(|folder| !folder.is_empty())
            .collect();
        indices = positions(&|change| {
            chosen.contains(change.path.as_str())
                || ancestors(&change.path)
                    .any(|above| chosen.contains(above) || folders.contains(above))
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
