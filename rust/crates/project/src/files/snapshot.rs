//! Workspace snapshots and directory listings.

use super::*;
use std::ffi::{OsStr, OsString};

/// Scans visible workspace entries and invalidates any stale search index.
pub fn snapshot(request: WorkspaceSnapshotRequest) -> Result<WorkspaceSnapshotResponse, CoreError> {
    let root = existing_root(&request.root)?;
    search_index::invalidate_root(&root);
    let rules = VisibilityRules::new(request.hidden_directory_names, request.hidden_file_patterns)
        .with_workspace_roots(&root, &request.workspace_roots);
    scan_snapshot(root, rules, request.include_tree)
}

/// Reads the inventory without evicting the search index during provider reconciliation.
pub(crate) fn scan_snapshot(
    root: PathBuf,
    rules: VisibilityRules,
    include_tree: bool,
) -> Result<WorkspaceSnapshotResponse, CoreError> {
    let indexing_policy = crate::indexing::context(&root);
    if let Some(policy) = &indexing_policy {
        policy.prefetch_git_answers(&rules)?;
    }
    let mut files = Vec::new();
    let mut nested_worktrees = Vec::new();
    let mut incomplete_directories = Vec::new();
    let node = if include_tree {
        scan_node(
            &root,
            &root,
            &rules,
            &mut files,
            &mut nested_worktrees,
            &mut incomplete_directories,
        )?
    } else {
        collect_snapshot_files(
            &root,
            &root,
            &rules,
            &mut files,
            &mut nested_worktrees,
            &mut incomplete_directories,
        )?;
        WorkspaceNode {
            path: String::new(),
            name: node_name(&root),
            is_directory: true,
            children: None,
            hidden: false,
            auto_excluded: false,
            nested_worktree: false,
        }
    };
    if let Some(policy) = indexing_policy {
        policy.check()?;
    }
    Ok(WorkspaceSnapshotResponse {
        root: node,
        files,
        nested_worktrees,
        incomplete_directories,
    })
}

/// Lists the visible children of each requested directory, one level deep.
///
/// The project tree loads directories as they are expanded, so a workspace
/// with many files no longer builds a node for each of them up front. By
/// default only metadata-hidden paths (such as `.git`, `.lithe`, `.DS_Store`,
/// plugin VCS metadata, and caller-supplied hidden rules) are omitted;
/// excluded directories, plugin-declared generated directories, worktree
/// containers and nested linked worktrees remain browsable unless
/// `includeExcluded` is `false`. Missing paths or paths disallowed by the
/// active options are left out of the response instead of failing the whole
/// request, because a directory can disappear between the host's expand and
/// this call.
pub fn list_directories(
    request: DirectoryListingRequest,
) -> Result<DirectoryListingResponse, CoreError> {
    let root = existing_root(&request.root)?;
    let rules =
        VisibilityRules::for_tree(request.hidden_directory_names, request.hidden_file_patterns);
    let options = TreeListingOptions {
        include_hidden: request.include_hidden,
        include_excluded: request.include_excluded,
    };
    let mut directories = Vec::new();
    let mut folders = ListableFolders::new(&root, &rules, options);
    for relative in request.paths {
        lithe_protocol::cancellation::check()?;
        let Some(directory) = folders.find(&relative) else {
            continue;
        };
        let listing = match tree_visible_children(&directory, &root, &rules, options) {
            Ok(listing) => listing,
            Err(error)
                if matches!(
                    error.code,
                    ErrorCode::PermissionDenied | ErrorCode::WorkspaceNotFound
                ) =>
            {
                continue
            }
            Err(error) => return Err(error),
        };
        let linked =
            directory != fs::canonicalize(&directory).unwrap_or_else(|_| directory.clone());
        let children = listing
            .children
            .into_iter()
            .map(|child| WorkspaceNode {
                path: relative_path(&child.path, &root),
                name: node_name(&child.path),
                is_directory: child.is_directory,
                children: if !request.defer_empty_check
                    && child.is_directory
                    && !child.auto_excluded
                    && !crate::indexing::is_excluded(&root, &child.path, true).unwrap_or(true)
                    && tree_directory_is_visibly_empty(&child.path, &root, &rules, options)
                {
                    Some(Vec::new())
                } else {
                    None
                },
                hidden: child.hidden,
                auto_excluded: child.auto_excluded,
                nested_worktree: child.nested_worktree,
            })
            .collect();
        directories.push(DirectoryListing {
            path: relative_path(&directory, &root),
            children,
            linked,
            nested_worktrees: listing
                .nested_worktrees
                .iter()
                .map(|worktree| relative_path(worktree, &root))
                .collect(),
        });
    }
    Ok(DirectoryListingResponse { directories })
}

/// Finds the folders one request lists. Folders next to each other are found in the same parent,
/// so each parent is read once however many of its folders are listed.
struct ListableFolders<'a> {
    root: &'a Path,
    rules: &'a VisibilityRules,
    options: TreeListingOptions,
    /// What each folder passed on the way holds, by name; `None` when it cannot be read.
    entries: HashMap<PathBuf, Option<ParentFolder>>,
    /// The folders already looked up, by their workspace-relative path.
    found: HashMap<String, Option<PathBuf>>,
}

struct ParentFolder {
    entries: HashMap<OsString, fs::DirEntry>,
    /// The folder is reached through a link.
    linked: bool,
}

impl ParentFolder {
    fn read(path: &Path) -> Option<Self> {
        let entries = fs::read_dir(path)
            .ok()?
            .filter_map(Result::ok)
            .map(|entry| (entry.file_name(), entry))
            .collect();
        let linked = fs::canonicalize(path).ok()? != path;
        Some(Self { entries, linked })
    }
}

impl<'a> ListableFolders<'a> {
    fn new(root: &'a Path, rules: &'a VisibilityRules, options: TreeListingOptions) -> Self {
        Self {
            root,
            rules,
            options,
            entries: HashMap::new(),
            found: HashMap::new(),
        }
    }

    /// Resolves internal aliases without leaving the root, bypassing active tree filters or
    /// entering cycles.
    fn find(&mut self, relative: &str) -> Option<PathBuf> {
        if relative.is_empty() {
            return Some(self.root.to_path_buf());
        }
        let relative = slash_separated(relative, Platform::HOST);
        if invalid_relative_path(&relative, Platform::HOST) {
            return None;
        }
        let mut current = self.root.to_path_buf();
        let mut passed = String::new();
        for component in relative.split('/').filter(|part| !part.is_empty()) {
            if !passed.is_empty() {
                passed.push('/');
            }
            passed.push_str(component);
            current = match self.found.get(&passed) {
                Some(found) => found.clone()?,
                None => {
                    let found = self.child(&current, component);
                    self.found.insert(passed.clone(), found.clone());
                    found?
                }
            };
        }
        Some(current)
    }

    /// The folder `name` in `parent`, when the tree shows it.
    fn child(&mut self, parent: &Path, name: &str) -> Option<PathBuf> {
        let folder = self
            .entries
            .entry(parent.to_path_buf())
            .or_insert_with(|| ParentFolder::read(parent))
            .as_ref()?;
        let child = tree_visible_child(
            folder.entries.get(OsStr::new(name))?.clone(),
            self.root,
            self.rules,
            self.options,
            &mut Vec::new(),
            folder.linked,
        )?;
        let path = parent.join(name);
        (child.is_directory && fs::metadata(&path).ok()?.is_dir()).then_some(path)
    }
}

fn scan_node(
    path: &Path,
    root: &Path,
    rules: &VisibilityRules,
    files: &mut Vec<String>,
    nested_worktrees: &mut Vec<String>,
    incomplete_directories: &mut Vec<String>,
) -> Result<WorkspaceNode, CoreError> {
    lithe_protocol::cancellation::check()?;
    let metadata = fs::symlink_metadata(path)?;
    let relative = relative_path(path, root);
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("Workspace")
        .to_string();
    if rules.is_delegated(path) || crate::indexing::is_excluded(root, path, metadata.is_dir())? {
        return Ok(WorkspaceNode {
            path: relative,
            name,
            is_directory: metadata.is_dir(),
            children: None,
            hidden: false,
            auto_excluded: false,
            nested_worktree: false,
        });
    }
    if !metadata.is_dir() {
        files.push(relative.clone());
        return Ok(WorkspaceNode {
            path: relative,
            name,
            is_directory: false,
            children: None,
            hidden: false,
            auto_excluded: false,
            nested_worktree: false,
        });
    }

    let listing = visible_children(path, root, rules)?;
    nested_worktrees.extend(
        listing
            .nested_worktrees
            .iter()
            .map(|worktree| relative_path(worktree, root)),
    );
    let mut visible_children = Vec::new();
    for (child_path, _) in listing.children {
        lithe_protocol::cancellation::check()?;
        match scan_node(
            &child_path,
            root,
            rules,
            files,
            nested_worktrees,
            incomplete_directories,
        ) {
            Ok(child) => visible_children.push(child),
            Err(error)
                if matches!(
                    error.code,
                    ErrorCode::PermissionDenied | ErrorCode::WorkspaceNotFound
                ) =>
            {
                incomplete_directories.push(relative_path(&child_path, root));
                lithe_diagnostics::core_events::directory_skipped(
                    "app.workspace.directory_skipped",
                    &relative_path(&child_path, root),
                    &error.code,
                );
            }
            Err(error) => return Err(error),
        }
    }
    Ok(WorkspaceNode {
        path: relative,
        name,
        is_directory: true,
        children: Some(visible_children),
        hidden: false,
        auto_excluded: false,
        nested_worktree: false,
    })
}

/// Collects the snapshot file list without building tree nodes.
fn collect_snapshot_files(
    path: &Path,
    root: &Path,
    rules: &VisibilityRules,
    files: &mut Vec<String>,
    nested_worktrees: &mut Vec<String>,
    incomplete_directories: &mut Vec<String>,
) -> Result<(), CoreError> {
    lithe_protocol::cancellation::check()?;
    if rules.is_delegated(path) || crate::indexing::is_excluded(root, path, true)? {
        return Ok(());
    }
    let listing = visible_children(path, root, rules)?;
    nested_worktrees.extend(
        listing
            .nested_worktrees
            .iter()
            .map(|worktree| relative_path(worktree, root)),
    );
    for (child_path, is_directory) in listing.children {
        if is_directory {
            // A directory that vanished mid-scan is skipped, as in `scan_node`.
            if let Err(error) = collect_snapshot_files(
                &child_path,
                root,
                rules,
                files,
                nested_worktrees,
                incomplete_directories,
            ) {
                if !matches!(
                    error.code,
                    ErrorCode::PermissionDenied | ErrorCode::WorkspaceNotFound
                ) {
                    return Err(error);
                }
                incomplete_directories.push(relative_path(&child_path, root));
                lithe_diagnostics::core_events::directory_skipped(
                    "app.workspace.directory_skipped",
                    &relative_path(&child_path, root),
                    &error.code,
                );
            }
        } else {
            if crate::indexing::is_excluded(root, &child_path, false)? {
                continue;
            }
            files.push(relative_path(&child_path, root));
        }
    }
    Ok(())
}

fn node_name(path: &Path) -> String {
    path.file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("Workspace")
        .to_string()
}

#[cfg(test)]
mod listing_tests {
    use super::*;

    #[test]
    fn folders_listed_together_are_those_listed_one_by_one() {
        let root = crate::test_support::temporary_root("list-together");
        for folder in ["a/one/deep", "a/two", "b/one", ".git/refs"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("file.txt"), "text").unwrap();
        }
        let list = |paths: &[&str]| {
            let request = serde_json::json!({"root": root, "paths": paths});
            let listed = list_directories(serde_json::from_value(request).unwrap()).unwrap();
            listed.directories
        };
        let paths = [
            "a/one",
            "",
            "a/two",
            "a/one/deep",
            "a",
            "a/one",
            "missing",
            "missing/below",
            "a/two/file.txt",
            "a/two/file.txt/below",
            ".git/refs",
            "../a",
            "a/ONE2",
            "b/one",
        ];
        let together = serde_json::to_value(list(&paths)).unwrap();
        let single: Vec<_> = paths.iter().flat_map(|path| list(&[path])).collect();
        assert_eq!(together, serde_json::to_value(&single).unwrap());
        let listed: Vec<_> = single.iter().map(|folder| folder.path.as_str()).collect();
        assert_eq!(
            listed,
            ["a/one", "", "a/two", "a/one/deep", "a", "a/one", "b/one"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
