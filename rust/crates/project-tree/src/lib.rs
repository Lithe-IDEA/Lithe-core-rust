//! The rows the project tree shows, and its selection kept in step with them.
//!
//! The host lists folders with `workspace.listDirectories` and keeps the nodes it listed, which
//! folders are open, focus, scrolling and painting. When the shape of the tree changes (a
//! folder opens or closes, a listing arrives, a node goes away) it sends
//! `workspace.projectTree.rows` the loaded nodes in preorder with their depth and whether each
//! folder is open, the selection, and the path of the row at the top of the view. Core answers
//! with the rows to show, the selection repaired, and the row the top one is now; the host asks
//! once per change, never per paint, and nothing here reads the disk. A folder's children are
//! only what the host listed, so opening a folder never enumerates what is under it.
//!
//! A row shows when every folder above it is open; the root, the project folder, always shows.
//! A selected node that went away gives the selection to the nearest folder above it that is
//! still loaded, and a selected node a closed folder hides gives it to the nearest row above it
//! that shows, so the selection is always on a row the user sees. Marks and an anchor whose
//! node went away are dropped; marks inside a closed folder stay. The selection itself follows
//! `lithe-row-selection`. Fixtures live in `rust/fixtures/workspace/project-tree-rows-v1.json`.
//!
//! With `compact`, a folder other than the root that is listed and holds nothing but one folder
//! shares its row with that folder, as IntelliJ IDEA's compact middle packages and VS Code's
//! compact folders show them: the chain from its first folder (the head) down to the first
//! folder that holds anything else is one row, the last node of the chain. The head decides
//! whether the row is open, and `heads` says each row's head so the host can name the row
//! after the chain and keep every folder of the chain open or closed with it; `depths` says how
//! deep each row is indented, since a chain takes one level whatever its length. A folder that
//! is not listed yet ends a chain, since nothing says what is in it, and a folder the host
//! says is `alone` (a module root, a marked source root) is never part of one, so what marks
//! it stays on a row of its own, as IntelliJ IDEA keeps them.

use std::collections::HashMap;

use lithe_protocol::{CoreError, ErrorCode};
use lithe_row_selection::{ancestors, targets, Selection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Upper bound of nodes in one request.
const MAX_NODES: usize = 1 << 20;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    /// The loaded nodes in preorder; the first is the root.
    nodes: Vec<Node>,
    #[serde(default)]
    selection: Selection,
    /// The path of the row at the top of the view, which should stay there.
    #[serde(default)]
    top: Option<String>,
    /// Folders that hold nothing but one folder share a row with it.
    #[serde(default)]
    compact: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Node {
    /// Workspace-relative with `/` separators; empty for the root.
    path: String,
    /// 0 for the root, and one more than the folder the node is in.
    depth: usize,
    /// The node is a folder the user opened.
    #[serde(default)]
    open: bool,
    /// The node is a folder. Only `compact` reads it.
    #[serde(default)]
    folder: bool,
    /// The node is a folder the host listed, so the nodes after it at one more depth are all
    /// that is in it. Only `compact` reads it.
    #[serde(default)]
    listed: bool,
    /// The node is a folder that keeps a row of its own, such as one the host shows as a
    /// module root or marks as a source root: it shares its row with no folder above it or
    /// inside it. Only `compact` reads it.
    #[serde(default)]
    alone: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    /// The positions in `nodes` of the rows to show, top to bottom.
    rows: Vec<usize>,
    selection: Selection,
    /// The selected row is not the one the request selected, because that node went away or
    /// a closed folder hides it.
    selection_moved: bool,
    /// The row `top` names, while it shows.
    top_row: Option<usize>,
    /// What a batch acts on, as `lithe-row-selection` says.
    targets: Vec<String>,
    /// With `compact`, the position in `nodes` of the first folder of each row's chain, one
    /// per row; the row itself when it shares its row with no folder above it. Empty without
    /// `compact`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    heads: Vec<usize>,
    /// With `compact`, how deep each row is indented, one per row: the depth of its node less
    /// the folders above it that share their row with the folder inside them. Empty without
    /// `compact`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    depths: Vec<usize>,
}

/// Handles `workspace.projectTree.rows`.
pub fn command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid project tree request")
            .with_details(error.to_string())
    })?;
    request.selection.validate()?;
    let nodes = &request.nodes;
    if nodes.len() > MAX_NODES {
        return Err(invalid("Too many project tree nodes for one request"));
    }
    match nodes.first() {
        Some(root) if root.path.is_empty() && root.depth == 0 => {}
        _ => return Err(invalid("The first project tree node must be the root")),
    }
    let mut position = HashMap::with_capacity(nodes.len());
    // `parent[i]` is the folder node `i` is in; the root has none.
    let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
    // `folders[d]` is the node at depth `d` above the current one.
    let mut folders: Vec<usize> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        if index > 0 {
            if node.depth == 0 || node.depth > folders.len() {
                return Err(invalid("A project tree node skips a depth"));
            }
            folders.truncate(node.depth);
            let above = folders[node.depth - 1];
            if !is_child(&nodes[above].path, &node.path) {
                return Err(invalid("A project tree node is not in the folder above it"));
            }
            parent[index] = Some(above);
        }
        if position.insert(node.path.as_str(), index).is_some() {
            return Err(invalid("A project tree path is listed twice"));
        }
        folders.push(index);
    }
    let joins = if request.compact {
        joined_folders(nodes, &parent)
    } else {
        vec![false; nodes.len()]
    };

    // `row_of[i]` is the row node `i` shows on: itself, or the last node of its chain.
    let mut row_of: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut rows = Vec::new();
    let mut heads = Vec::new();
    let mut depths = Vec::new();
    // `head[i]` is the first folder of the chain node `i` is in.
    let mut head: Vec<usize> = (0..nodes.len()).collect();
    // `level[i]` is how deep the row of node `i` is indented: a folder that shares its row with
    // the one inside it adds no level.
    let mut level = vec![0usize; nodes.len()];
    // `closed` is the depth of the shallowest row above the current node that is closed.
    let mut closed: Option<usize> = None;
    // `chain` is the nodes of the chain being walked, which take the row its last node makes.
    let mut chain: Vec<usize> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        if closed.is_some_and(|depth| node.depth <= depth) {
            closed = None;
        }
        if closed.is_some() {
            continue;
        }
        if let Some(above) = parent[index] {
            level[index] = level[above] + usize::from(!joins[above]);
            if joins[above] {
                head[index] = head[above];
            }
        }
        chain.push(index);
        if joins[index] {
            // The one folder inside comes next in preorder and carries the row on.
            continue;
        }
        for &member in &chain {
            row_of[member] = Some(index);
        }
        chain.clear();
        rows.push(index);
        if request.compact {
            heads.push(head[index]);
            depths.push(level[index]);
        }
        if !nodes[head[index]].open {
            closed = Some(node.depth);
        }
    }

    let loaded = |path: &str| position.contains_key(path);
    // The path of the row the node at `path` shows on, when it shows.
    let row_path = |path: &str| {
        position
            .get(path)
            .and_then(|&index| row_of[index])
            .map(|row| nodes[row].path.as_str())
    };
    let mut selection = request.selection;
    let before = selection.selected.clone();
    if let Some(path) = &selection.selected {
        // The root always shows, so there is always one.
        let row = row_path(path)
            .or_else(|| ancestors(path).find_map(&row_path))
            .unwrap_or_default();
        if row != path {
            selection.selected = Some(row.to_string());
        }
    }
    selection.marked.retain(|path| loaded(path));
    if selection
        .anchor
        .as_deref()
        .is_some_and(|path| !loaded(path))
    {
        selection.anchor = None;
    }
    let line_of: HashMap<usize, usize> = rows
        .iter()
        .enumerate()
        .map(|(line, &node)| (node, line))
        .collect();
    let top_row = request
        .top
        .as_deref()
        .and_then(|path| position.get(path))
        .and_then(|&node| row_of[node])
        .and_then(|row| line_of.get(&row).copied());
    let targets = targets(&selection);
    let selection_moved = selection.selected != before;
    Ok(serde_json::to_value(Response {
        rows,
        selection,
        selection_moved,
        top_row,
        targets,
        heads,
        depths,
    })
    .expect("project tree response encodes"))
}

/// Which nodes share their row with the one folder inside them: a folder other than the root
/// that is listed and holds exactly one node, a folder, when neither keeps a row of its own.
fn joined_folders(nodes: &[Node], parent: &[Option<usize>]) -> Vec<bool> {
    let mut inside = vec![0usize; nodes.len()];
    for above in parent.iter().flatten() {
        inside[*above] += 1;
    }
    let mut joins = vec![false; nodes.len()];
    for (index, above) in parent.iter().enumerate() {
        if let Some(above) = *above {
            let folder = &nodes[above];
            // In preorder the only node in a folder comes right after it.
            joins[above] = above != 0
                && folder.folder
                && folder.listed
                && !folder.alone
                && inside[above] == 1
                && index == above + 1
                && nodes[index].folder
                && !nodes[index].alone;
        }
    }
    joins
}

/// Whether `path` names an entry directly inside the folder at `parent`.
fn is_child(parent: &str, path: &str) -> bool {
    let name = if parent.is_empty() {
        path
    } else {
        match path
            .strip_prefix(parent)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            Some(name) => name,
            None => return false,
        }
    };
    !name.is_empty() && !name.contains('/')
}

fn invalid(message: &str) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_is_one_name_below_its_folder() {
        assert!(is_child("", "a"));
        assert!(is_child("a", "a/b"));
        assert!(!is_child("a", "ab/c"));
        assert!(!is_child("a", "a/b/c"));
        assert!(!is_child("", "a/b"));
        assert!(!is_child("a", "a/"));
    }
}
