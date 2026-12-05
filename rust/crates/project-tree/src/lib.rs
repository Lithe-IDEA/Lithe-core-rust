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
//!
//! With `within`, the nodes are one folder that shows and what is loaded below it, rather than
//! the whole tree, and the answer is the rows of that folder and below: when a folder opens,
//! closes or is listed, no row outside it changes, so the host sends what is below it and puts
//! the rows it gets back in the place of the ones it had there. A request then costs what the
//! folder holds, not what the tree holds. The folder is the first node, with the depth it has
//! in the tree, and `within.level` says how deep its row is indented. It must be a folder the
//! one above does not share its row with, the head of its chain: what is below a folder never
//! changes whether the folder above shares its row. The selected path, the marks and the anchor
//! outside the folder are kept as they are, since nothing here says whether they are loaded.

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
    /// The loaded nodes in preorder; the first is the root, or with `within` the folder the
    /// others are below.
    nodes: Vec<Node>,
    #[serde(default)]
    selection: Selection,
    /// The path of the row at the top of the view, which should stay there.
    #[serde(default)]
    top: Option<String>,
    /// Folders that hold nothing but one folder share a row with it.
    #[serde(default)]
    compact: bool,
    /// The nodes are one folder that shows and what is loaded below it, not the whole tree.
    #[serde(default)]
    within: Option<Within>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Within {
    /// How deep the row of the first node is indented.
    level: usize,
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
    let base = match (nodes.first(), &request.within) {
        (Some(root), None) if root.path.is_empty() && root.depth == 0 => 0,
        (Some(folder), Some(_)) if folder.path.is_empty() == (folder.depth == 0) => folder.depth,
        (Some(_), Some(_)) => {
            return Err(invalid(
                "The first project tree node has a depth its path does not",
            ))
        }
        _ => return Err(invalid("The first project tree node must be the root")),
    };
    let mut position = HashMap::with_capacity(nodes.len());
    // `parent[i]` is the folder node `i` is in; the root has none.
    let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
    // `folders[d]` is the node at depth `d` above the current one.
    let mut folders: Vec<usize> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        if index > 0 {
            // How far below the first node this one is.
            let below = node.depth.saturating_sub(base);
            if below == 0 || below > folders.len() {
                return Err(invalid("A project tree node skips a depth"));
            }
            folders.truncate(below);
            let above = folders[below - 1];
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
    if let Some(within) = &request.within {
        level[0] = within.level;
    }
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

    // With `within`, a path that is not the first node or below it: nothing says whether it
    // is loaded or shows, so it stays as the host sent it.
    let scope = request
        .within
        .as_ref()
        .map(|_| nodes[0].path.as_str())
        .filter(|folder| !folder.is_empty());
    let outside = |path: &str| {
        scope.is_some_and(|folder| {
            path != folder
                && !path
                    .strip_prefix(folder)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    let loaded = |path: &str| outside(path) || position.contains_key(path);
    // The path of the row the node at `path` shows on, when it shows.
    let row_path = |path: &str| {
        position
            .get(path)
            .and_then(|&index| row_of[index])
            .map(|row| nodes[row].path.as_str())
    };
    let mut selection = request.selection;
    let before = selection.selected.clone();
    if let Some(path) = selection.selected.as_ref().filter(|path| !outside(path)) {
        // The first node always shows, so there is always one.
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
            joins[above] = !folder.path.is_empty()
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

    /// A small generator of the same numbers on every run, so a failure names its tree.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, bound: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % bound
        }
    }

    /// Adds what is in the folder at `path` to `nodes`, in preorder.
    fn fill(numbers: &mut Numbers, nodes: &mut Vec<Value>, path: &str, depth: usize) {
        // One folder and nothing else comes up often, so chains do.
        let count = match numbers.below(6) {
            0 => 0,
            1 | 2 => 1,
            other => other,
        };
        for name in 0..count {
            let child = if path.is_empty() {
                format!("n{name}")
            } else {
                format!("{path}/n{name}")
            };
            let folder = depth < 5 && (count == 1 || numbers.below(2) == 0);
            let listed = folder && numbers.below(5) != 0;
            nodes.push(serde_json::json!({
                "path": child,
                "depth": depth + 1,
                "open": folder && numbers.below(3) != 0,
                "folder": folder,
                "listed": listed,
                "alone": folder && numbers.below(8) == 0,
            }));
            if listed {
                fill(numbers, nodes, &child, depth + 1);
            }
        }
    }

    fn positions(value: &Value) -> Vec<usize> {
        value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|item| item.as_u64().unwrap() as usize)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The rows of a folder asked for by itself are the rows the whole tree gives it: for many
    /// trees, with and without compact rows, every folder that heads a row is asked for with
    /// `within` and answers with its part of the whole tree's rows, heads and depths, repairs
    /// the selection inside it the same way and leaves what is outside it alone.
    #[test]
    fn a_folder_asked_for_within_answers_with_its_part_of_the_whole_tree() {
        let mut asked = 0;
        for seed in 0..400u64 {
            let mut numbers = Numbers(seed);
            let compact = seed % 2 == 0;
            let mut nodes = vec![
                serde_json::json!({"path": "", "depth": 0, "open": true, "folder": true, "listed": true}),
            ];
            fill(&mut numbers, &mut nodes, "", 0);
            let path = |index: usize| nodes[index]["path"].as_str().unwrap().to_string();
            let depth = |index: usize| nodes[index]["depth"].as_u64().unwrap() as usize;
            // A path of the tree, one below a node that is not loaded, or one that went away.
            // The root can be selected and at the top, and can be neither marked nor the anchor.
            let pick = |numbers: &mut Numbers, root: bool| {
                let first = usize::from(!root && nodes.len() > 1);
                let node = first + numbers.below(nodes.len() - first);
                match numbers.below(6) {
                    0 => "gone/away".to_string(),
                    1 if node > 0 => format!("{}/unloaded", path(node)),
                    _ if node == 0 && !root => "gone".to_string(),
                    _ => path(node),
                }
            };
            let selected = pick(&mut numbers, true);
            let marked: std::collections::BTreeSet<String> =
                [pick(&mut numbers, false), pick(&mut numbers, false)].into();
            let anchor = pick(&mut numbers, false);
            let top = pick(&mut numbers, true);
            let selection =
                serde_json::json!({"selected": selected, "marked": marked, "anchor": anchor});
            let whole = command(serde_json::json!({"nodes": nodes, "compact": compact, "selection": selection, "top": top}))
                .unwrap();
            let rows = positions(&whole["rows"]);
            let heads = positions(&whole["heads"]);
            let depths = positions(&whole["depths"]);
            for (line, &row) in rows.iter().enumerate() {
                let head = if compact { heads[line] } else { row };
                if head == 0 || nodes[head]["folder"] != true {
                    continue;
                }
                let end = (head + 1..nodes.len())
                    .find(|&index| depth(index) <= depth(head))
                    .unwrap_or(nodes.len());
                let level = if compact { depths[line] } else { depth(head) };
                let part = command(serde_json::json!({
                    "nodes": nodes[head..end],
                    "compact": compact,
                    "selection": selection,
                    "top": top,
                    "within": {"level": level},
                }))
                .unwrap();
                asked += 1;
                let inside: Vec<usize> = (0..rows.len())
                    .filter(|&at| rows[at] >= head && rows[at] < end)
                    .collect();
                let name = format!("tree {seed}, folder {}", path(head));
                assert_eq!(
                    inside,
                    (line..line + inside.len()).collect::<Vec<_>>(),
                    "{name}: its rows are together"
                );
                let moved =
                    |all: &[usize]| inside.iter().map(|&at| all[at] - head).collect::<Vec<_>>();
                assert_eq!(positions(&part["rows"]), moved(&rows), "{name}: rows");
                if compact {
                    assert_eq!(positions(&part["heads"]), moved(&heads), "{name}: heads");
                    let levels: Vec<usize> = inside.iter().map(|&at| depths[at]).collect();
                    assert_eq!(positions(&part["depths"]), levels, "{name}: depths");
                }
                let folder = path(head);
                let below = |candidate: &str| {
                    candidate == folder || candidate.starts_with(&format!("{folder}/"))
                };
                if below(&selected) {
                    assert_eq!(
                        part["selection"]["selected"], whole["selection"]["selected"],
                        "{name}: selected inside"
                    );
                } else {
                    assert_eq!(
                        part["selection"]["selected"],
                        selected.as_str(),
                        "{name}: selected outside"
                    );
                    assert_eq!(part["selectionMoved"], false, "{name}");
                }
                let kept = |candidate: &String| {
                    !below(candidate)
                        || nodes[head..end]
                            .iter()
                            .any(|node| node["path"] == candidate.as_str())
                };
                let marks: Vec<&String> = marked.iter().filter(|mark| kept(mark)).collect();
                assert_eq!(
                    part["selection"]["marked"],
                    serde_json::json!(marks),
                    "{name}: marks"
                );
                let anchored = if kept(&anchor) {
                    serde_json::json!(anchor)
                } else {
                    Value::Null
                };
                assert_eq!(
                    part["selection"]
                        .get("anchor")
                        .cloned()
                        .unwrap_or(Value::Null),
                    anchored,
                    "{name}: anchor"
                );
                let top_row = if below(&top) {
                    whole["topRow"].as_u64().map(|at| at as usize - line)
                } else {
                    None
                };
                assert_eq!(
                    part["topRow"].as_u64().map(|at| at as usize),
                    top_row,
                    "{name}: top row"
                );
            }
        }
        assert!(asked > 1000, "only {asked} folders were asked for");
    }

    #[test]
    fn within_refuses_a_first_node_whose_depth_is_not_its_paths() {
        let request = |path: &str, depth: usize| {
            command(
                serde_json::json!({"nodes": [{"path": path, "depth": depth, "open": true}], "within": {"level": 0}}),
            )
        };
        assert!(request("a", 1).is_ok());
        assert!(request("", 0).is_ok());
        assert!(request("a", 0).is_err());
        assert!(request("", 1).is_err());
    }
}
