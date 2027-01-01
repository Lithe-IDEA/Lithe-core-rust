//! Which files and directories a snapshot shows.

use super::*;

/// Effective hidden-path rules plus the nested roots this request delegates.
///
/// Matching is `lithe-core-rules`' [`shared_visibility::VisibilityRules`], the same code the
/// hosts reach through `workspace.classifyVisibility`; only the delegated roots, which depend on
/// the file system, are added here.
pub struct VisibilityRules {
    pub(crate) hidden_directories: Vec<String>,
    pub(crate) hidden_file_patterns: Vec<String>,
    /// Canonical nested roots delegated by this request, never by the global policy registry.
    pub(crate) delegated_roots: Vec<PathBuf>,
    /// Request-local text budget; changing it invalidates the content index.
    pub(crate) max_file_bytes: u64,
    /// Git visibility can be widened for a search without changing project policy.
    pub(crate) include_ignored: bool,
    /// Search traversal follows workspace-internal links only when explicitly requested.
    pub(crate) follow_symlinks: bool,
}

impl VisibilityRules {
    /// Adds the built-in rules except those turned off by a `!` entry.
    pub fn new(hidden_directories: Vec<String>, hidden_files: Vec<String>) -> Self {
        let rules = shared_visibility::VisibilityRules::new(hidden_directories, hidden_files);
        Self {
            hidden_directories: rules.hidden_directories,
            hidden_file_patterns: rules.hidden_file_patterns,
            delegated_roots: Vec::new(),
            max_file_bytes: MAX_SEARCH_FILE_SIZE,
            include_ignored: false,
            follow_symlinks: false,
        }
    }

    /// Builds project-tree browsing rules: only metadata folders (`.git`, `.lithe/**`,
    /// `.DS_Store`, plugin VCS metadata) and caller-supplied hidden rules are treated as hidden;
    /// plugin-declared generated directories and worktree containers stay browsable as
    /// automatically excluded directories.
    pub fn for_tree(hidden_directories: Vec<String>, hidden_files: Vec<String>) -> Self {
        let rules = shared_visibility::VisibilityRules::for_tree(hidden_directories, hidden_files);
        Self {
            hidden_directories: rules.hidden_directories,
            hidden_file_patterns: rules.hidden_file_patterns,
            delegated_roots: Vec::new(),
            max_file_bytes: MAX_SEARCH_FILE_SIZE,
            include_ignored: false,
            follow_symlinks: true,
        }
    }

    /// Adds search-only budgets without changing project-tree visibility.
    pub(crate) fn with_search_options(
        mut self,
        bytes: Option<u64>,
        include_ignored: bool,
    ) -> Result<Self, CoreError> {
        self.max_file_bytes = bytes.unwrap_or(MAX_SEARCH_FILE_SIZE);
        if self.max_file_bytes == 0 || self.max_file_bytes > MAX_OPEN_FILE_SIZE {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Search file budget is outside the supported range",
            ));
        }
        self.include_ignored = include_ignored;
        Ok(self)
    }

    /// Widens only query-local generated-folder and internal-link visibility.
    pub(crate) fn with_search_visibility(
        mut self,
        generated: bool,
        links: bool,
        explicit: &[String],
    ) -> Self {
        if generated {
            let names = plugin_generated_directories();
            self.hidden_directories.retain(|name| {
                explicit
                    .iter()
                    .any(|value| value.eq_ignore_ascii_case(name))
                    || !names
                        .iter()
                        .any(|generated| generated.eq_ignore_ascii_case(name))
            });
        }
        self.follow_symlinks = links;
        self
    }

    /// Binds scan ownership to the caller's workspace without changing directory browsing.
    pub(crate) fn with_workspace_roots(mut self, root: &Path, roots: &[String]) -> Self {
        for value in roots {
            // Disconnected siblings must not fail an otherwise valid scoped request.
            // Missing descendants still retain their boundary until the host removes the root.
            let candidate = search_index::canonicalize_with_missing_components(Path::new(value))
                .unwrap_or_else(|| PathBuf::from(value));
            if candidate != root && candidate.starts_with(root) {
                self.delegated_roots.push(candidate);
            }
        }
        self.delegated_roots.sort();
        self.delegated_roots.dedup();
        self
    }

    pub(crate) fn is_delegated(&self, path: &Path) -> bool {
        self.delegated_roots
            .iter()
            .any(|root| path.starts_with(root))
    }

    /// Whether the workspace-relative `path` is hidden by these rules.
    pub fn is_hidden(&self, path: &str, is_directory: bool) -> bool {
        shared_visibility::is_path_hidden(
            &self.hidden_directories,
            &self.hidden_file_patterns,
            path,
            Some(is_directory),
        )
    }
}

/// Visible children of one directory in traversal order, plus the nested linked
/// worktrees that were left out of it.
pub(crate) struct VisibleDirectory {
    /// Child paths and whether each is a directory, directories first then lowercased byte order.
    pub(crate) children: Vec<(PathBuf, bool)>,
    pub(crate) nested_worktrees: Vec<PathBuf>,
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// Scoped enumeration trace for pruning regressions; absent in production builds.
    pub static DIRECTORY_VISITS: std::cell::RefCell<Option<Vec<PathBuf>>> = const { std::cell::RefCell::new(None) };
}

/// Lists the children that workspace scans descend into. Snapshot and search
/// share this so the file list and search index always agree, using lowercased
/// byte order (consumers that keep only the first N entries rely on it).
pub(crate) fn visible_children(
    path: &Path,
    root: &Path,
    rules: &VisibilityRules,
) -> Result<VisibleDirectory, CoreError> {
    #[cfg(any(test, feature = "test-support"))]
    DIRECTORY_VISITS.with_borrow_mut(|visits| {
        if let Some(visits) = visits {
            visits.push(path.to_path_buf());
        }
    });
    let mut nested_worktrees = Vec::new();
    let linked_parent =
        rules.follow_symlinks && fs::canonicalize(path).is_ok_and(|canonical| canonical != path);
    let mut children = fs::read_dir(path)
        .map_err(CoreError::from)?
        .filter_map(Result::ok)
        .filter_map(|entry| visible_child(entry, root, rules, &mut nested_worktrees, linked_parent))
        .collect::<Vec<_>>();
    children.sort_by(|left, right| {
        right.1.cmp(&left.1).then_with(|| {
            left.0
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_lowercase()
                .cmp(
                    &right
                        .0
                        .file_name()
                        .and_then(|value| value.to_str())
                        .unwrap_or_default()
                        .to_lowercase(),
                )
        })
    });
    nested_worktrees.sort();
    Ok(VisibleDirectory {
        children,
        nested_worktrees,
    })
}

/// Options that control which entries `workspace.listDirectories` includes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TreeListingOptions {
    /// Include metadata-hidden files and directories (such as `.git`, `.lithe`, `.DS_Store`,
    /// plugin VCS metadata, and caller-supplied hidden rules).
    pub(crate) include_hidden: bool,
    /// Include excluded directories (manual/custom-type/Git exclusions, plugin-declared
    /// generated directories, `.worktree`/`.worktrees`, and nested linked Git worktrees).
    pub(crate) include_excluded: bool,
}

/// One child entry returned by project-tree directory listing.
#[derive(Debug, Clone)]
pub(crate) struct TreeChild {
    /// Full path on disk (or remote virtual root).
    pub(crate) path: PathBuf,
    /// Whether this entry is a directory.
    pub(crate) is_directory: bool,
    /// Whether this entry is metadata-hidden and shown only because `include_hidden` is true.
    pub(crate) hidden: bool,
    /// Whether this directory is automatically excluded from workspace indexing.
    pub(crate) auto_excluded: bool,
    /// Whether this directory is a linked Git worktree checked out inside its own repository.
    pub(crate) nested_worktree: bool,
}

/// Children of one directory for `workspace.listDirectories`, plus the nested linked worktrees
/// directly inside it.
pub(crate) struct TreeDirectory {
    /// Child entries sorted in natural project-tree order (directories first, then FileNameKey).
    pub(crate) children: Vec<TreeChild>,
    /// Nested linked Git worktrees directly inside this directory.
    pub(crate) nested_worktrees: Vec<PathBuf>,
}

/// Lists the children of `path` for the project tree according to `tree_rules` and `options`.
pub(crate) fn tree_visible_children(
    path: &Path,
    root: &Path,
    tree_rules: &VisibilityRules,
    options: TreeListingOptions,
) -> Result<TreeDirectory, CoreError> {
    #[cfg(any(test, feature = "test-support"))]
    DIRECTORY_VISITS.with_borrow_mut(|visits| {
        if let Some(visits) = visits {
            visits.push(path.to_path_buf());
        }
    });
    let mut nested_worktrees = Vec::new();
    let linked_parent = tree_rules.follow_symlinks
        && fs::canonicalize(path).is_ok_and(|canonical| canonical != path);
    let mut children = fs::read_dir(path)
        .map_err(CoreError::from)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            tree_visible_child(
                entry,
                root,
                tree_rules,
                options,
                &mut nested_worktrees,
                linked_parent,
            )
        })
        .collect::<Vec<_>>();
    children.sort_by_cached_key(|child| {
        (
            std::cmp::Reverse(child.is_directory),
            FileNameKey::new(
                child
                    .path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or_default(),
            ),
        )
    });
    nested_worktrees.sort();
    Ok(TreeDirectory {
        children,
        nested_worktrees,
    })
}

/// Checks only until the first visible tree entry; unreadable directories remain expandable.
pub(crate) fn tree_directory_is_visibly_empty(
    path: &Path,
    root: &Path,
    tree_rules: &VisibilityRules,
    options: TreeListingOptions,
) -> bool {
    let linked_parent = tree_rules.follow_symlinks
        && fs::canonicalize(path).is_ok_and(|canonical| canonical != path);
    let Ok(mut entries) = fs::read_dir(path) else {
        return false;
    };
    !entries.any(|entry| match entry {
        Ok(entry) => tree_visible_child(
            entry,
            root,
            tree_rules,
            options,
            &mut Vec::new(),
            linked_parent,
        )
        .is_some(),
        Err(_) => true,
    })
}

/// Applies project-tree visibility and exclusion filters to one directory entry.
pub(super) fn tree_visible_child(
    entry: fs::DirEntry,
    root: &Path,
    tree_rules: &VisibilityRules,
    options: TreeListingOptions,
    nested_worktrees: &mut Vec<PathBuf>,
    linked_parent: bool,
) -> Option<TreeChild> {
    let child_path = entry.path();
    let file_type = entry.file_type().ok()?;
    let mut target_hidden = false;
    let mut target_excluded = false;
    let (is_directory, worktree_target) = if file_type.is_symlink() || linked_parent {
        if !tree_rules.follow_symlinks {
            return None;
        }
        let target = fs::canonicalize(&child_path).ok()?;
        let metadata = fs::metadata(&target).ok()?;
        if !target.starts_with(root) || tree_rules.is_delegated(&target) {
            return None;
        }
        let target_rel = relative_path(&target, root);
        target_hidden = tree_rules.is_hidden(&target_rel, metadata.is_dir());
        if target_hidden && !options.include_hidden {
            return None;
        }
        // Internal symlink aliases never bypass canonical indexing exclusions.
        let target_policy_excluded = crate::indexing::context(root)
            .map(|policy| {
                policy.search_reason(&target_rel, metadata.is_dir(), tree_rules.include_ignored)
            })
            .transpose()
            .ok()?
            .flatten()
            .is_some();
        if target_policy_excluded {
            return None;
        }
        target_excluded =
            metadata.is_dir() && target_rel.split('/').any(is_tree_auto_excluded_name);
        if !options.include_excluded && target_excluded {
            return None;
        }
        if metadata.is_dir() {
            // Keep aliases in results, but never descend back into a canonical ancestor.
            let mut ancestor = child_path.parent();
            while let Some(parent) = ancestor.filter(|parent| parent.starts_with(root)) {
                if fs::canonicalize(parent).ok()? == target {
                    return None;
                }
                ancestor = parent.parent();
            }
        }
        (metadata.is_dir(), Some(target))
    } else {
        (file_type.is_dir(), None)
    };

    let rel = relative_path(&child_path, root);
    let hidden = target_hidden || tree_rules.is_hidden(&rel, is_directory);
    if hidden && !options.include_hidden {
        return None;
    }

    let check_path = worktree_target.as_deref().unwrap_or(&child_path);
    let nested_worktree = is_directory && is_nested_linked_worktree(check_path);
    if nested_worktree {
        nested_worktrees.push(child_path.clone());
    }
    let name = child_path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let auto_excluded =
        is_directory && (nested_worktree || is_tree_auto_excluded_name(name) || target_excluded);

    if !options.include_excluded && is_directory {
        let policy_excluded =
            crate::indexing::is_excluded(root, &child_path, true).unwrap_or(false);
        if auto_excluded || policy_excluded {
            return None;
        }
    }

    Some(TreeChild {
        path: child_path,
        is_directory,
        hidden,
        auto_excluded,
        nested_worktree,
    })
}

/// Applies the scan visibility boundary to snapshot and search entries.
pub(super) fn visible_child(
    entry: fs::DirEntry,
    root: &Path,
    rules: &VisibilityRules,
    nested_worktrees: &mut Vec<PathBuf>,
    linked_parent: bool,
) -> Option<(PathBuf, bool)> {
    let child_path = entry.path();
    // Both native and remote readDir already supplied the non-following type;
    // re-statting every file would cost one network round trip per entry.
    let file_type = entry.file_type().ok()?;
    let is_directory = if file_type.is_symlink() || linked_parent {
        if !rules.follow_symlinks {
            return None;
        }
        let target = fs::canonicalize(&child_path).ok()?;
        let metadata = fs::metadata(&target).ok()?;
        if !target.starts_with(root)
            || rules.is_hidden(&relative_path(&target, root), metadata.is_dir())
            || rules.is_delegated(&target)
            || crate::indexing::context(root)
                .map(|policy| {
                    policy.search_reason(
                        &relative_path(&target, root),
                        metadata.is_dir(),
                        rules.include_ignored,
                    )
                })
                .transpose()
                .ok()?
                .flatten()
                .is_some()
        {
            return None;
        }
        if metadata.is_dir() {
            // Keep aliases in results, but never descend back into a canonical ancestor.
            let mut ancestor = child_path.parent();
            while let Some(parent) = ancestor.filter(|parent| parent.starts_with(root)) {
                if fs::canonicalize(parent).ok()? == target {
                    return None;
                }
                ancestor = parent.parent();
            }
        }
        metadata.is_dir()
    } else {
        file_type.is_dir()
    };
    if rules.is_hidden(&relative_path(&child_path, root), is_directory) {
        return None;
    }
    if is_directory && is_nested_linked_worktree(&child_path) {
        nested_worktrees.push(child_path);
        return None;
    }
    Some((child_path, is_directory))
}

/// A `.git` pointer file is a single `gitdir:` line; anything larger is not one.
const MAX_GIT_POINTER_FILE_SIZE: u64 = 4 * 1024;

/// Returns whether `directory` is a linked worktree checked out inside the main
/// worktree of the repository that owns it, such as `.claude/worktrees/<name>`.
///
/// Such a checkout repeats the project's own files, and agent tools can create
/// several of them, so scanning them multiplies the tree, index, and watcher
/// load. Git records a linked worktree as `<common>/.git/worktrees/<id>`;
/// submodules (`.git/modules/...`), bare repositories, and worktrees placed
/// outside their main checkout do not match and stay visible.
pub(crate) fn is_nested_linked_worktree(directory: &Path) -> bool {
    let marker = directory.join(".git");
    let Ok(metadata) = fs::symlink_metadata(&marker) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() > MAX_GIT_POINTER_FILE_SIZE {
        return false;
    }
    let Ok(text) = fs::read_to_string(&marker) else {
        return false;
    };
    let Some(git_directory) = text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return false;
    };
    let git_directory = directory.join(git_directory);
    let Some(worktrees) = git_directory.parent() else {
        return false;
    };
    if worktrees.file_name().and_then(|name| name.to_str()) != Some("worktrees") {
        return false;
    }
    let Some(common_directory) = worktrees.parent() else {
        return false;
    };
    if common_directory.file_name().and_then(|name| name.to_str()) != Some(".git") {
        return false;
    }
    let Some(main_worktree) = common_directory.parent() else {
        return false;
    };
    let (Ok(main_worktree), Ok(directory)) =
        (fs::canonicalize(main_worktree), fs::canonicalize(directory))
    else {
        return false;
    };
    directory != main_worktree && directory.starts_with(&main_worktree)
}

/// Returns whether a workspace-relative path lies below a nested linked
/// worktree. Used for watcher-reported paths that never went through a scan.
pub(crate) fn is_inside_nested_linked_worktree(root: &Path, relative: &str) -> bool {
    let components = relative
        .split('/')
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    let mut directory = root.to_path_buf();
    for component in components.iter().take(components.len().saturating_sub(1)) {
        directory.push(component);
        if is_nested_linked_worktree(&directory) {
            return true;
        }
    }
    false
}
