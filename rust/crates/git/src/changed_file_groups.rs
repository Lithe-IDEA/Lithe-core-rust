//! Groups the changed files of a commit, a stash or a shelf by folder, in the order the
//! changed-file lists show them.
//!
//! The grouping is a pure projection of repository-relative paths: a file belongs to the
//! folder its path names before the last `/`, the top of the repository being the folder
//! `""`. Folders sort by their path one segment at a time, and files by name, both in the
//! project tree's natural order (`lithe_core_rules::file_names`), so `v0.1.4` comes before
//! `v0.1.12` and a folder comes right before its subfolders. Which folders are open, the rows
//! they make and how they draw stay in the views.
//!
//! With `nest`, the folders form the tree a folder view shows: every folder above a changed
//! file is listed, those without files of their own too, each with its depth under the top of
//! the repository and the label its row shows. With `nest.compact`, a folder other than the
//! top that holds no file and one folder shares its row with that folder, as IntelliJ IDEA and
//! VS Code compact such chains: the row is the last folder of the chain and its label the names
//! of the chain joined by `/`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use lithe_core_rules::file_names::FileNameKey;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Upper bound for one grouping; Git lists for larger changes are paged by the host.
const MAX_PATHS: usize = 200_000;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    /// Repository-relative paths with `/` separators, in the order Git listed them.
    paths: Vec<String>,
    /// Lists the folders as a tree with depths and labels; absent keeps the flat grouping.
    #[serde(default)]
    nest: Option<Nest>,
}

/// How the folders of a nested grouping are laid out.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Nest {
    /// A folder that holds no file and one folder shares its row with that folder.
    #[serde(default)]
    compact: bool,
}

/// One folder and the files directly in it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Folder {
    /// Path of the folder from the top of the repository; `""` for the top itself.
    path: String,
    /// Indices into the request's `paths` of the files in the folder, in name order.
    files: Vec<usize>,
    /// With `nest`, how many rows of folders the folder's row is under: 0 for the top of the
    /// repository and for the folders right under it.
    #[serde(skip_serializing_if = "Option::is_none")]
    depth: Option<usize>,
    /// With `nest`, what the folder's row shows: its name, or the names of the compact chain
    /// it ends joined by `/`; `""` for the top of the repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    folders: Vec<Folder>,
}

/// Handles `git.changedFileGroups`.
///
/// Every path lands in exactly one folder. Folder paths compare segment by segment in natural
/// name order, a folder before the folders inside it; file names compare in the same order. A
/// tie of names that differ only where the natural order sees no difference falls back to the
/// raw text, and a repeated path keeps the order of the request.
pub fn command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git changed file groups request",
        )
        .with_details(error.to_string())
    })?;
    if request.paths.len() > MAX_PATHS {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many changed files for one grouping",
        ));
    }
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (index, path) in request.paths.iter().enumerate() {
        let folder = folder_of(path);
        let group = *at.entry(folder).or_insert_with(|| {
            groups.push((folder, Vec::new()));
            groups.len() - 1
        });
        groups[group].1.push(index);
    }
    let mut keyed = groups
        .into_iter()
        .map(|(folder, files)| {
            let mut named = files
                .into_iter()
                .map(|index| {
                    let name = name_of(&request.paths[index]);
                    (FileNameKey::new(name), name, index)
                })
                .collect::<Vec<_>>();
            named.sort();
            let files = named.into_iter().map(|(_, _, index)| index).collect();
            let segments = folder
                .split('/')
                .filter(|segment| !segment.is_empty())
                .map(FileNameKey::new)
                .collect::<Vec<_>>();
            (segments, folder, files)
        })
        .collect::<Vec<_>>();
    keyed.sort_by(|(left_key, left, _), (right_key, right, _)| {
        compare_segments(left_key, right_key).then_with(|| left.cmp(right))
    });
    let folders = match &request.nest {
        None => keyed
            .into_iter()
            .map(|(_, folder, files)| Folder {
                path: folder.to_string(),
                files,
                depth: None,
                label: None,
            })
            .collect(),
        Some(nest) => nested(keyed, nest.compact),
    };
    Ok(serde_json::to_value(Response { folders }).expect("changed file groups encode"))
}

/// The folders of `keyed`, in its order, as a tree: the folders above them without files of
/// their own are added, each folder gets its depth and label, and with `compact` a folder that
/// holds no file and one folder gives its row to that folder.
fn nested(keyed: Vec<(Vec<FileNameKey>, &str, Vec<usize>)>, compact: bool) -> Vec<Folder> {
    let mut files: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut all: Vec<(Vec<FileNameKey>, &str)> = Vec::new();
    for (key, folder, indices) in keyed {
        let mut above = folder;
        while !above.is_empty() {
            above = folder_of(above);
            if above.is_empty() || files.contains_key(above) {
                break;
            }
            files.insert(above, Vec::new());
            let segments = above.split('/').map(FileNameKey::new).collect();
            all.push((segments, above));
        }
        files.insert(folder, indices);
        all.push((key, folder));
    }
    all.sort_by(|(left_key, left), (right_key, right)| {
        compare_segments(left_key, right_key).then_with(|| left.cmp(right))
    });
    let mut inside: HashMap<&str, usize> = HashMap::new();
    for (_, folder) in &all {
        if !folder.is_empty() {
            *inside.entry(folder_of(folder)).or_default() += 1;
        }
    }
    let joined: HashSet<&str> = all
        .iter()
        .map(|(_, folder)| *folder)
        .filter(|folder| {
            compact
                && !folder.is_empty()
                && files[folder].is_empty()
                && inside.get(folder).copied() == Some(1)
        })
        .collect();
    let joins = |folder: &str| joined.contains(folder);
    // The depth and label of each folder's row; a folder that joins the one inside it hands its
    // label on to that folder.
    let mut rows: HashMap<&str, (usize, String)> = HashMap::new();
    let mut out = Vec::new();
    for (_, folder) in all {
        let (depth, label) = if folder.is_empty() {
            (0, String::new())
        } else {
            let above = folder_of(folder);
            let name = name_of(folder);
            match rows.get(above) {
                Some((depth, label)) if joins(above) => (*depth, format!("{label}/{name}")),
                Some((depth, _)) if !above.is_empty() => (depth + 1, name.to_string()),
                _ => (0, name.to_string()),
            }
        };
        rows.insert(folder, (depth, label.clone()));
        if joins(folder) {
            continue;
        }
        out.push(Folder {
            path: folder.to_string(),
            files: files.remove(folder).unwrap_or_default(),
            depth: Some(depth),
            label: Some(label),
        });
    }
    out
}

/// The folder `path` names before its last `/`, or `""` for a file at the top.
fn folder_of(path: &str) -> &str {
    path.rfind('/').map_or("", |end| &path[..end])
}

/// The name `path` ends with after its last `/`.
fn name_of(path: &str) -> &str {
    path.rfind('/').map_or(path, |end| &path[end + 1..])
}

/// Natural order of folder paths given as segments: the first differing segment decides, and a
/// folder comes before the folders inside it.
fn compare_segments(left: &[FileNameKey], right: &[FileNameKey]) -> Ordering {
    left.iter()
        .zip(right)
        .map(|(left, right)| left.cmp(right))
        .find(|order| order.is_ne())
        .unwrap_or_else(|| left.len().cmp(&right.len()))
}
