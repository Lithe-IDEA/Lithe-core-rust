//! Repository discovery and path validation: workspace repository scans, root and
//! `.git` resolution, and the pathspec checks every command applies.

use super::*;
use lithe_platform::names::is_reserved_device_name;
use lithe_platform::paths::{
    invalid_native_relative_path, invalid_relative_path, is_absolute_path, join_native,
    relative_path_contains, simplify_verbatim_path, slash_separated, slash_separated_path,
};
use lithe_platform::Platform;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// Maximum `.gitignore` or `info/exclude` file size read for conservative
/// pre-pruning; larger files still use Git's `check-ignore --stdin -z`.
const MAX_IGNORE_PREPRUNE_BYTES: u64 = 1 << 20;

/// Persistent stack of ignore lists from an active repository's `info/exclude`
/// and `.gitignore` files, ordered from deepest directory outward.
struct IgnoreLayer {
    list: gix_ignore::glob::search::pattern::List<gix_ignore::search::Ignore>,
    parent: Option<Rc<IgnoreLayer>>,
}

impl IgnoreLayer {
    fn from_file(
        path: &Path,
        repo_root: Option<&Path>,
        parent: Option<Rc<IgnoreLayer>>,
    ) -> Result<Option<Rc<IgnoreLayer>>, CoreError> {
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if fs::is_transport_failure(&error) => return Err(CoreError::from(error)),
            Err(_) => return Ok(parent),
        };
        if !metadata.is_file() || metadata.len() > MAX_IGNORE_PREPRUNE_BYTES {
            return Ok(parent);
        }
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if fs::is_transport_failure(&error) => return Err(CoreError::from(error)),
            Err(_) => return Ok(parent),
        };
        let Ok(list) =
            gix_ignore::glob::search::pattern::List::<gix_ignore::search::Ignore>::from_bytes(
                &bytes,
                path.to_path_buf(),
                repo_root,
                gix_ignore::search::Ignore::default(),
            )
        else {
            return Ok(parent);
        };
        if list.patterns.is_empty() {
            return Ok(parent);
        }
        Ok(Some(Rc::new(Self { list, parent })))
    }
}

/// Directory queued for BFS traversal during repository discovery.
struct ScanDirectory {
    node_index: Option<usize>,
    path: PathBuf,
    relative_workspace: String,
    active_repo: Option<PathBuf>,
    repo_prefix: String,
    depth: usize,
    ignore_layer: Option<Rc<IgnoreLayer>>,
}

/// Candidate directory discovered below the workspace root awaiting batched
/// `git check-ignore --stdin -z` verification across all walked levels.
struct CandidateNode {
    path: PathBuf,
    relative_workspace: String,
    active_repo: Option<PathBuf>,
    repo_pathspec: String,
    in_worktree_container: bool,
    depth: usize,
    parent: Option<usize>,
    ignore_layer: Option<Rc<IgnoreLayer>>,
    tentatively_pruned: bool,
    manually_excluded: bool,
    included_or_ancestor: bool,
    is_worktree_container: bool,
    pruned: bool,
}

/// Discovered `.git` root bound to its tree node so ancestor pruning also drops it.
struct CandidateRepository {
    path: PathBuf,
    node_index: Option<usize>,
}

/// Directory stopped by `max_depth` or `max_directories` without being opened,
/// verified in the same ignore batch so `truncated` only fires for eligible trees.
struct StoppedCandidate {
    path: PathBuf,
    relative_workspace: String,
    active_repo: Option<PathBuf>,
    repo_pathspec: String,
    in_worktree_container: bool,
    parent_node: Option<usize>,
    manually_excluded: bool,
    included_or_ancestor: bool,
    is_worktree_container: bool,
}

/// Discovers Git repositories for an opened workspace using shared traversal rules.
pub fn workspace_repositories(
    request: WorkspaceRepositoriesRequest,
) -> Result<WorkspaceRepositoriesResponse, CoreError> {
    let workspace_root = PathBuf::from(validate_root(&request.root)?);
    let platform = Platform::HOST;
    let excluded_directories =
        normalize_relative_directories(&request.excluded_directories, platform)?;
    let included_directories =
        normalize_relative_directories(&request.included_directories, platform)?;
    let respect_git_ignore = request.respect_git_ignore.unwrap_or(true);
    let max_directories = request.max_directories;
    let max_depth = request.max_depth;
    let mut discovered_repositories = HashSet::new();
    let containing_repository = discover_containing_repository(&workspace_root)?;

    if let Some(repository) = &containing_repository {
        discovered_repositories.insert(repository.clone());
    }

    let initial_active_repo = containing_repository
        .clone()
        .filter(|repo| workspace_root.starts_with(repo));
    let initial_repo_prefix = initial_active_repo
        .as_ref()
        .and_then(|repo| workspace_root.strip_prefix(repo).ok())
        .map(|relative| {
            let prefix = slash_separated_path(relative, platform);
            if prefix.is_empty() {
                String::new()
            } else {
                format!("{prefix}/")
            }
        })
        .unwrap_or_default();
    let initial_ignore_layer = if respect_git_ignore {
        if let Some(repo) = &initial_active_repo {
            load_initial_ignore_layer(repo, &workspace_root)?
        } else {
            None
        }
    } else {
        None
    };

    let mut nodes: Vec<CandidateNode> = Vec::new();
    let mut candidate_repositories: Vec<CandidateRepository> = Vec::new();
    let mut visited_directories = HashSet::new();
    let mut tracked_submodules_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
    // Read once per scan: a plugin enabled during the scan applies from the next one.
    let hidden_directories = lithe_core_rules::visibility::default_hidden_directories();
    let mut truncated = false;
    let mut resume_frontier = VecDeque::from([ScanDirectory {
        node_index: None,
        path: workspace_root.clone(),
        relative_workspace: String::new(),
        active_repo: initial_active_repo,
        repo_prefix: initial_repo_prefix,
        depth: 0,
        ignore_layer: initial_ignore_layer,
    }]);
    let mut processed_node_count = 0usize;

    while !resume_frontier.is_empty() {
        let mut frontier = std::mem::take(&mut resume_frontier);
        let mut budget_stopped_nodes: Vec<usize> = Vec::new();
        let mut depth_stopped_candidates: Vec<StoppedCandidate> = Vec::new();

        while let Some(scan_dir) = frontier.pop_front() {
            lithe_protocol::cancellation::check()?;
            if visited_directories.len() >= max_directories {
                match scan_dir.node_index {
                    None => truncated = true,
                    Some(idx) => budget_stopped_nodes.push(idx),
                }
                for remaining in frontier.drain(..) {
                    match remaining.node_index {
                        None => truncated = true,
                        Some(idx) => budget_stopped_nodes.push(idx),
                    }
                }
                break;
            }

            let canonical_directory = match canonicalize_simplified(&scan_dir.path) {
                Ok(path) => path,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(repository_scan_error(error)),
            };
            if !canonical_directory.starts_with(&workspace_root) {
                continue;
            }
            if !visited_directories.insert(canonical_directory.clone()) {
                continue;
            }

            let entries = fs::read_dir(&canonical_directory).map_err(repository_scan_error)?;
            let mut child_directories = Vec::new();
            let mut opens_as_repository = false;
            let mut has_gitignore = false;
            for entry in entries {
                lithe_protocol::cancellation::check()?;
                let entry = entry.map_err(repository_scan_error)?;
                let name = entry.file_name().to_string_lossy().to_string();
                if name == ".git" {
                    // Only openable repositories join the workspace list; a dangling gitfile
                    // entry must not poison status and reference loads for sibling roots.
                    if git_entry_opens_as_repository(&entry.path())? {
                        candidate_repositories.push(CandidateRepository {
                            path: canonical_directory.clone(),
                            node_index: scan_dir.node_index,
                        });
                        opens_as_repository = true;
                    }
                    continue;
                }
                if name == ".gitignore" {
                    has_gitignore = true;
                    continue;
                }
                if !repository_scan_directory_is_visible(&name, &hidden_directories) {
                    continue;
                }
                let file_type = entry.file_type().map_err(repository_scan_error)?;
                if file_type.is_dir() {
                    child_directories.push((entry.path(), name));
                }
            }
            if child_directories.is_empty() {
                continue;
            }
            child_directories.sort_by(|(left, _), (right, _)| {
                path_sort_key(left)
                    .cmp(&path_sort_key(right))
                    .then_with(|| left.cmp(right))
            });

            // A discovered nested repository owns its own `.gitignore` and submodules.
            let (child_active_repo, child_repo_prefix, base_ignore_layer) = if opens_as_repository {
                let layer = if respect_git_ignore {
                    load_repo_exclude_layer(&canonical_directory)?
                } else {
                    None
                };
                (Some(canonical_directory.clone()), String::new(), layer)
            } else {
                (
                    scan_dir.active_repo,
                    scan_dir.repo_prefix,
                    scan_dir.ignore_layer,
                )
            };
            let child_ignore_layer =
                if respect_git_ignore && has_gitignore && child_active_repo.is_some() {
                    IgnoreLayer::from_file(
                        &canonical_directory.join(".gitignore"),
                        child_active_repo.as_deref(),
                        base_ignore_layer,
                    )?
                } else {
                    base_ignore_layer
                };
            let in_worktree_container = scan_dir
                .relative_workspace
                .rsplit('/')
                .next()
                .is_some_and(is_worktree_container_name);

            for (child_path, name) in child_directories {
                let relative_workspace = if scan_dir.relative_workspace.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{}", scan_dir.relative_workspace, name)
                };
                let repo_pathspec = format!("{child_repo_prefix}{name}");
                let manually_excluded =
                    is_directory_excluded(&relative_workspace, &excluded_directories, platform);
                let included_or_ancestor = is_directory_included_or_ancestor(
                    &relative_workspace,
                    &included_directories,
                    platform,
                );
                let is_worktree_container = is_worktree_container_name(&name);

                if scan_dir.depth >= max_depth {
                    if manually_excluded {
                        let keep_for_submodule = if let Some(active_repo) = &child_active_repo {
                            let submodules = load_tracked_submodules(
                                active_repo,
                                &workspace_root,
                                &mut tracked_submodules_cache,
                                platform,
                            )?;
                            is_or_leads_to_submodule(&relative_workspace, submodules, platform)
                        } else {
                            false
                        };
                        if !keep_for_submodule {
                            continue;
                        }
                    }
                    depth_stopped_candidates.push(StoppedCandidate {
                        path: child_path,
                        relative_workspace,
                        active_repo: child_active_repo.clone(),
                        repo_pathspec,
                        in_worktree_container,
                        parent_node: scan_dir.node_index,
                        manually_excluded,
                        included_or_ancestor,
                        is_worktree_container,
                    });
                    continue;
                }

                if manually_excluded {
                    let keep_for_submodule = if let Some(active_repo) = &child_active_repo {
                        let submodules = load_tracked_submodules(
                            active_repo,
                            &workspace_root,
                            &mut tracked_submodules_cache,
                            platform,
                        )?;
                        is_or_leads_to_submodule(&relative_workspace, submodules, platform)
                    } else {
                        false
                    };
                    if !keep_for_submodule {
                        continue;
                    }
                }

                let check_ignore = respect_git_ignore
                    && !manually_excluded
                    && child_active_repo.is_some()
                    && !is_worktree_container
                    && !included_or_ancestor;
                // Conservative pre-pruning skips walking huge `.gitignore`-d trees such as
                // `target/` or `node_modules/` while still verifying the boundary directory
                // in the single batched `git check-ignore --stdin -z` call below.
                let tentatively_pruned = check_ignore
                    && is_conservatively_ignored(child_ignore_layer.as_ref(), &repo_pathspec)
                    && !(in_worktree_container
                        && git_entry_opens_as_repository(&child_path.join(".git"))?);

                let node_index = nodes.len();
                nodes.push(CandidateNode {
                    path: child_path.clone(),
                    relative_workspace: relative_workspace.clone(),
                    active_repo: child_active_repo.clone(),
                    repo_pathspec: repo_pathspec.clone(),
                    in_worktree_container,
                    depth: scan_dir.depth + 1,
                    parent: scan_dir.node_index,
                    ignore_layer: child_ignore_layer.clone(),
                    tentatively_pruned,
                    manually_excluded,
                    included_or_ancestor,
                    is_worktree_container,
                    pruned: false,
                });

                if !tentatively_pruned {
                    frontier.push_back(ScanDirectory {
                        node_index: Some(node_index),
                        path: child_path,
                        relative_workspace,
                        active_repo: child_active_repo.clone(),
                        repo_prefix: format!("{repo_pathspec}/"),
                        depth: scan_dir.depth + 1,
                        ignore_layer: child_ignore_layer.clone(),
                    });
                }
            }
        }

        let ignored_by_repo = batch_check_ignored_directories(
            &nodes[processed_node_count..],
            &depth_stopped_candidates,
            respect_git_ignore,
        )?;

        for index in processed_node_count..nodes.len() {
            lithe_protocol::cancellation::check()?;
            if let Some(parent_idx) = nodes[index].parent {
                if nodes[parent_idx].pruned {
                    nodes[index].pruned = true;
                    continue;
                }
            }

            let node = &nodes[index];
            let git_ignored = !node.manually_excluded
                && respect_git_ignore
                && !node.is_worktree_container
                && !node.included_or_ancestor
                && node.active_repo.as_ref().is_some_and(|repo| {
                    ignored_by_repo
                        .get(repo)
                        .is_some_and(|ignored| ignored.contains(&node.repo_pathspec))
                });
            // Linked worktrees placed inside `.worktree`/`.worktrees` often match an
            // ignore pattern for that container; keep openable linked worktree checkouts.
            let keep_linked_worktree = git_ignored
                && node.in_worktree_container
                && git_entry_opens_as_repository(&node.path.join(".git"))?;

            if git_ignored && !keep_linked_worktree {
                let keep_for_submodule = if let Some(active_repo) = &node.active_repo {
                    let submodules = load_tracked_submodules(
                        active_repo,
                        &workspace_root,
                        &mut tracked_submodules_cache,
                        platform,
                    )?;
                    is_or_leads_to_submodule(&node.relative_workspace, submodules, platform)
                } else {
                    false
                };
                if !keep_for_submodule {
                    nodes[index].pruned = true;
                    continue;
                }
            }

            if nodes[index].tentatively_pruned {
                let node = &mut nodes[index];
                node.tentatively_pruned = false;
                resume_frontier.push_back(ScanDirectory {
                    node_index: Some(index),
                    path: node.path.clone(),
                    relative_workspace: node.relative_workspace.clone(),
                    active_repo: node.active_repo.clone(),
                    repo_prefix: format!("{}/", node.repo_pathspec),
                    depth: node.depth,
                    ignore_layer: node.ignore_layer.clone(),
                });
            }
        }
        processed_node_count = nodes.len();

        if !truncated {
            for idx in budget_stopped_nodes {
                if !nodes[idx].pruned {
                    truncated = true;
                    break;
                }
            }
        }
        if !truncated {
            for stopped in &depth_stopped_candidates {
                if stopped
                    .parent_node
                    .is_some_and(|parent_idx| nodes[parent_idx].pruned)
                {
                    continue;
                }
                if stopped_candidate_is_eligible(
                    stopped,
                    &workspace_root,
                    respect_git_ignore,
                    &ignored_by_repo,
                    &mut tracked_submodules_cache,
                    platform,
                )? {
                    truncated = true;
                    break;
                }
            }
        }
        if !resume_frontier.is_empty() && visited_directories.len() >= max_directories {
            truncated = true;
            break;
        }
    }

    for candidate in candidate_repositories {
        if candidate
            .node_index
            .is_none_or(|node_index| !nodes[node_index].pruned)
        {
            discovered_repositories.insert(candidate.path);
        }
    }

    let mut repositories = discovered_repositories
        .into_iter()
        .collect::<Vec<PathBuf>>();
    sort_workspace_repository_paths(&mut repositories, &workspace_root);
    if let Some(repository) = &containing_repository {
        repositories.retain(|path| path != repository);
        repositories.insert(0, repository.clone());
    }

    Ok(WorkspaceRepositoriesResponse {
        repositories: repositories
            .into_iter()
            .filter_map(|path| {
                workspace_repository_entry(&path, &workspace_root, containing_repository.as_ref())
            })
            .collect(),
        truncated,
        max_directories,
        max_depth,
    })
}

fn load_repo_exclude_layer(repo_root: &Path) -> Result<Option<Rc<IgnoreLayer>>, CoreError> {
    let git_entry = repo_root.join(".git");
    let platform = git_path_platform();
    let gitdir = if fs::is_dir(&git_entry).unwrap_or(false) {
        Some(git_entry)
    } else {
        match fs::read_to_string(&git_entry) {
            Ok(contents) => resolve_gitfile_gitdir(&git_entry, &contents, platform).map(|dir| {
                let commondir_path = dir.join("commondir");
                if let Ok(common) = fs::read_to_string(&commondir_path) {
                    if let Some(target) = common
                        .lines()
                        .next()
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                    {
                        return resolve_git_dir_target(&dir, target, platform);
                    }
                }
                dir
            }),
            Err(error) if fs::is_transport_failure(&error) => return Err(CoreError::from(error)),
            Err(_) => None,
        }
    };
    if let Some(gitdir) = gitdir {
        IgnoreLayer::from_file(&gitdir.join("info").join("exclude"), None, None)
    } else {
        Ok(None)
    }
}

fn load_initial_ignore_layer(
    repo_root: &Path,
    workspace_root: &Path,
) -> Result<Option<Rc<IgnoreLayer>>, CoreError> {
    let mut layer = load_repo_exclude_layer(repo_root)?;
    if let Ok(relative) = workspace_root.strip_prefix(repo_root) {
        let mut cursor = repo_root.to_path_buf();
        let mut ancestors = Vec::new();
        for component in relative.components() {
            ancestors.push(cursor.clone());
            cursor.push(component);
        }
        for ancestor in ancestors {
            layer = IgnoreLayer::from_file(&ancestor.join(".gitignore"), Some(repo_root), layer)?;
        }
    }
    Ok(layer)
}

fn is_conservatively_ignored(layer: Option<&Rc<IgnoreLayer>>, repo_pathspec: &str) -> bool {
    let Some(mut current) = layer else {
        return false;
    };
    let bytes = repo_pathspec.as_bytes();
    let basename_pos = bytes
        .iter()
        .rposition(|&byte| byte == b'/')
        .map(|pos| pos + 1);
    loop {
        if let Some(matched) = gix_ignore::search::pattern_matching_relative_path(
            &current.list,
            bytes.into(),
            basename_pos,
            Some(true),
            gix_ignore::glob::pattern::Case::Sensitive,
        ) {
            return !matched.pattern.is_negative();
        }
        let Some(parent) = current.parent.as_ref() else {
            return false;
        };
        current = parent;
    }
}

fn batch_check_ignored_directories(
    nodes: &[CandidateNode],
    stopped_candidates: &[StoppedCandidate],
    respect_git_ignore: bool,
) -> Result<HashMap<PathBuf, HashSet<String>>, CoreError> {
    let mut ignored_by_repo: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    if !respect_git_ignore {
        return Ok(ignored_by_repo);
    }

    let mut groups: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let mut seen_per_repo: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    let mut push_candidate = |repo: &PathBuf, pathspec: &str| {
        let seen = seen_per_repo.entry(repo.clone()).or_default();
        if seen.insert(pathspec.to_string()) {
            groups
                .entry(repo.clone())
                .or_default()
                .push(pathspec.to_string());
        }
    };

    for node in nodes {
        lithe_protocol::cancellation::check()?;
        if node.manually_excluded || node.is_worktree_container || node.included_or_ancestor {
            continue;
        }
        if let Some(active_repo) = &node.active_repo {
            push_candidate(active_repo, &node.repo_pathspec);
        }
    }
    for stopped in stopped_candidates {
        lithe_protocol::cancellation::check()?;
        if stopped.manually_excluded
            || stopped.is_worktree_container
            || stopped.included_or_ancestor
        {
            continue;
        }
        if let Some(active_repo) = &stopped.active_repo {
            push_candidate(active_repo, &stopped.repo_pathspec);
        }
    }

    let mut repos: Vec<PathBuf> = groups.keys().cloned().collect();
    repos.sort_by(|left, right| {
        left.components()
            .count()
            .cmp(&right.components().count())
            .then_with(|| left.cmp(right))
    });
    for repo in repos {
        lithe_protocol::cancellation::check()?;
        if let Some(pathspecs) = groups.get(&repo) {
            if let Some(ignored) = ignored_paths(&repo, pathspecs)? {
                ignored_by_repo.insert(repo, ignored);
            }
        }
    }
    Ok(ignored_by_repo)
}

fn stopped_candidate_is_eligible(
    stopped: &StoppedCandidate,
    workspace_root: &Path,
    respect_git_ignore: bool,
    ignored_by_repo: &HashMap<PathBuf, HashSet<String>>,
    tracked_submodules_cache: &mut HashMap<PathBuf, Vec<String>>,
    platform: Platform,
) -> Result<bool, CoreError> {
    let git_ignored = !stopped.manually_excluded
        && respect_git_ignore
        && !stopped.is_worktree_container
        && !stopped.included_or_ancestor
        && stopped.active_repo.as_ref().is_some_and(|repo| {
            ignored_by_repo
                .get(repo)
                .is_some_and(|ignored| ignored.contains(&stopped.repo_pathspec))
        });
    let keep_linked_worktree = git_ignored
        && stopped.in_worktree_container
        && git_entry_opens_as_repository(&stopped.path.join(".git"))?;

    if (stopped.manually_excluded || git_ignored) && !keep_linked_worktree {
        let Some(active_repo) = &stopped.active_repo else {
            return Ok(false);
        };
        let submodules = load_tracked_submodules(
            active_repo,
            workspace_root,
            tracked_submodules_cache,
            platform,
        )?;
        return Ok(is_or_leads_to_submodule(
            &stopped.relative_workspace,
            submodules,
            platform,
        ));
    }
    Ok(true)
}

fn normalize_relative_directories(
    paths: &[String],
    platform: Platform,
) -> Result<Vec<String>, CoreError> {
    let mut normalized = Vec::new();
    for raw in paths {
        let slashed = slash_separated(raw, platform);
        if slashed.is_empty() {
            continue;
        }
        if invalid_relative_path(&slashed, platform) {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Invalid directory path in workspace repository discovery",
            ));
        }
        let parts: Vec<&str> = slashed
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect();
        let path = if parts.is_empty() {
            ".".to_string()
        } else {
            parts.join("/")
        };
        if !normalized.contains(&path) {
            normalized.push(path);
        }
    }
    Ok(normalized)
}

fn is_directory_excluded(
    relative_workspace_path: &str,
    excluded_directories: &[String],
    platform: Platform,
) -> bool {
    excluded_directories
        .iter()
        .any(|excluded| relative_path_contains(excluded, relative_workspace_path, platform))
}

fn is_directory_included_or_ancestor(
    relative_workspace_path: &str,
    included_directories: &[String],
    platform: Platform,
) -> bool {
    included_directories.iter().any(|included| {
        relative_path_contains(included, relative_workspace_path, platform)
            || relative_path_contains(relative_workspace_path, included, platform)
    })
}

fn parse_tracked_gitlinks(ls_files_stage_stdout: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for record in ls_files_stage_stdout.split('\0').filter(|r| !r.is_empty()) {
        let Some((header, path)) = record.split_once('\t') else {
            continue;
        };
        if header.split_whitespace().next() == Some("160000") && !path.is_empty() {
            paths.push(path.to_string());
        }
    }
    paths
}

fn strip_relative_prefix<'a>(path: &'a str, prefix: &str, platform: Platform) -> Option<&'a str> {
    let mut offset = 0;
    for prefix_part in prefix.split('/').filter(|part| !part.is_empty()) {
        let rest = &path[offset..];
        let slash = rest.find('/')?;
        let (part, next_offset) = (&rest[..slash], offset + slash + 1);
        let matches = if platform.is_windows() {
            part.to_lowercase() == prefix_part.to_lowercase()
        } else {
            part == prefix_part
        };
        if !matches {
            return None;
        }
        offset = next_offset;
    }
    let remainder = &path[offset..];
    (!remainder.is_empty()).then_some(remainder)
}

fn repo_path_relative_to_workspace(
    repo_relative_path: &str,
    active_repo: &Path,
    workspace_root: &Path,
    platform: Platform,
) -> Option<String> {
    if active_repo == workspace_root {
        return Some(repo_relative_path.to_string());
    }
    if let Ok(repo_offset) = active_repo.strip_prefix(workspace_root) {
        let prefix = slash_separated_path(repo_offset, platform);
        if prefix.is_empty() {
            return Some(repo_relative_path.to_string());
        }
        return Some(format!("{prefix}/{repo_relative_path}"));
    }
    if let Ok(workspace_offset) = workspace_root.strip_prefix(active_repo) {
        let prefix = slash_separated_path(workspace_offset, platform);
        if prefix.is_empty() {
            return Some(repo_relative_path.to_string());
        }
        return strip_relative_prefix(repo_relative_path, &prefix, platform).map(str::to_string);
    }
    None
}

fn load_tracked_submodules<'a>(
    active_repo: &Path,
    workspace_root: &Path,
    cache: &'a mut HashMap<PathBuf, Vec<String>>,
    platform: Platform,
) -> Result<&'a [String], CoreError> {
    if !cache.contains_key(active_repo) {
        let output = execute_git_readonly(
            &active_repo.to_string_lossy(),
            &["ls-files".into(), "--stage".into(), "-z".into()],
            None,
        )?;
        lithe_protocol::cancellation::check()?;
        let submodules = if output.exit_code == 0 {
            parse_tracked_gitlinks(&output.stdout)
                .into_iter()
                .filter_map(|rel| {
                    repo_path_relative_to_workspace(&rel, active_repo, workspace_root, platform)
                })
                .collect()
        } else {
            Vec::new()
        };
        cache.insert(active_repo.to_path_buf(), submodules);
    }
    Ok(cache.get(active_repo).map(Vec::as_slice).unwrap_or(&[]))
}

fn is_or_leads_to_submodule(
    relative_workspace_path: &str,
    tracked_submodules: &[String],
    platform: Platform,
) -> bool {
    tracked_submodules
        .iter()
        .any(|submodule| relative_path_contains(relative_workspace_path, submodule, platform))
}

fn is_worktree_container_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(".worktree") || name.eq_ignore_ascii_case(".worktrees")
}

/// Projects one discovered root onto its portable identity, role and label.
///
/// The opened folder's own `.git` also makes it the workspace repository when
/// `rev-parse` could not report it, so the role does not hinge on that one process.
/// Both paths are canonical, so a repository is always the folder, below it, or an
/// ancestor of it; anything else has no portable identity to key by and is dropped.
fn workspace_repository_entry(
    path: &Path,
    workspace_root: &Path,
    containing_repository: Option<&PathBuf>,
) -> Option<WorkspaceRepositoryResponse> {
    let role = if containing_repository.is_some_and(|repository| repository == path)
        || path == workspace_root
    {
        WorkspaceRepositoryRole::Workspace
    } else {
        WorkspaceRepositoryRole::Nested
    };
    let id = workspace_repository_id(path, workspace_root)?;
    let name = match role {
        WorkspaceRepositoryRole::Workspace => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| slash_separated_path(path, Platform::HOST)),
        WorkspaceRepositoryRole::Nested => id.clone(),
    };
    Some(WorkspaceRepositoryResponse {
        path: slash_separated_path(path, Platform::HOST),
        id,
        name,
        role,
    })
}

/// Identity of `repository` relative to the opened folder: `.` for the folder itself,
/// its `/`-separated path below the folder, or one `..` per level for an enclosing
/// repository. `None` when the two paths share no ancestry.
///
/// A remote workspace reports an enclosing repository in the host-path namespace,
/// a sibling of the placeholder folder, so both paths are compared as host paths.
fn workspace_repository_id(repository: &Path, workspace_root: &Path) -> Option<String> {
    let repository = lithe_workspace::remote_path(repository);
    let workspace_root = lithe_workspace::remote_path(workspace_root);
    let (repository, workspace_root) = (repository.as_path(), workspace_root.as_path());
    if repository == workspace_root {
        return Some(".".to_string());
    }
    if let Ok(relative) = repository.strip_prefix(workspace_root) {
        return Some(slash_separated_path(relative, Platform::HOST));
    }
    let levels = workspace_root
        .strip_prefix(repository)
        .ok()?
        .components()
        .count();
    Some(vec![".."; levels].join("/"))
}

fn repository_scan_directory_is_visible(name: &str, hidden_directories: &[String]) -> bool {
    // These intentional checkout containers are hidden in the file tree but
    // remain discoverable in Git. Apply exclusions to their children as usual.
    if is_worktree_container_name(name) {
        return true;
    }
    // Filter descendants, never the explicitly opened root or its containing repository.
    !name.starts_with('.')
        && !hidden_directories
            .iter()
            .any(|hidden| hidden.eq_ignore_ascii_case(name))
}

/// Rejects Windows names that cannot round-trip through ordinary path identifiers.
/// POSIX names keep their native meaning; Windows validates relative paths too.
pub(crate) fn validate_windows_git_path(path: &Path) -> std::io::Result<()> {
    validate_git_path_on(path, Platform::HOST)
}

/// [`validate_windows_git_path`] for a repository that `platform` opens. A
/// drive or UNC path is checked on every platform.
fn validate_git_path_on(path: &Path, platform: Platform) -> std::io::Result<()> {
    // Read the text the way Windows would: a drive or UNC shape matters even
    // when this host is not Windows.
    let text = slash_separated(&path.to_string_lossy(), Platform::Windows).into_owned();
    let windows_path = platform.is_windows()
        || text.starts_with("//")
        || (text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic());
    if !windows_path {
        return Ok(());
    }
    let verbatim_error = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Git does not support Windows paths requiring verbatim semantics (trailing dots/spaces, reserved names or device namespaces)",
        )
    };
    if text.starts_with("//?/") {
        // Reuse the shared verbatim rule so Git rejects every verbatim path
        // that cannot safely simplify to an ordinary Windows path, including
        // malformed UNC forms such as `\\?\UNC\\server\share`.
        let ordinary = simplify_verbatim_path(path.to_path_buf(), Platform::Windows);
        if slash_separated_path(&ordinary, Platform::Windows).starts_with("//?/") {
            return Err(verbatim_error());
        }
        return Ok(());
    }
    let drive =
        text.as_bytes().get(1..3) == Some(b":/") && text.as_bytes()[0].is_ascii_alphabetic();
    let network = text.starts_with("//");
    // Server/share names identify the UNC route, not local file components.
    let components: Vec<_> = text.split('/').filter(|part| !part.is_empty()).collect();
    let skip = if network {
        2
    } else if drive {
        1
    } else {
        0
    };
    let invalid_component = components.iter().skip(skip).any(|part| {
        !matches!(*part, "." | "..")
            && (part.ends_with('.') || part.ends_with(' ') || is_reserved_device_name(part))
    });
    if text.starts_with("//./") || invalid_component {
        return Err(verbatim_error());
    }
    Ok(())
}

/// Removes a Windows verbatim prefix only for paths safe in ordinary native form.
/// Canonical roots cross the UI boundary and return as Git working directories;
/// unsupported names fail explicitly instead of silently accessing a sibling.
pub fn simplified_canonical_path(path: PathBuf) -> std::io::Result<PathBuf> {
    validate_windows_git_path(&path)?;
    // The validation above reads the path as Windows would on every host, so the
    // prefix is removed under Windows rules on every host too. A verbatim path that
    // passed has an ordinary form, which the shared rule produces.
    Ok(simplify_verbatim_path(path, Platform::Windows))
}

/// Validates before filesystem I/O and again after canonicalization (symlinks).
pub(crate) fn canonicalize_simplified(path: &Path) -> std::io::Result<PathBuf> {
    validate_windows_git_path(path)?;
    fs::canonicalize(path).and_then(simplified_canonical_path)
}

/// Missing worktrees may still be listed, but invalid path identities never fall back.
pub(crate) fn canonicalize_or_original(path: &Path) -> std::io::Result<PathBuf> {
    match canonicalize_simplified(path) {
        Err(error) if error.kind() != std::io::ErrorKind::InvalidInput => Ok(path.to_path_buf()),
        result => result,
    }
}

pub(crate) fn git_path_error(error: std::io::Error) -> CoreError {
    if error.kind() == std::io::ErrorKind::InvalidInput {
        CoreError::new(ErrorCode::InvalidRequest, error.to_string())
    } else {
        CoreError::new(ErrorCode::WorkspaceNotFound, "Workspace does not exist")
    }
}

pub(crate) fn validate_root(raw_root: &str) -> Result<String, CoreError> {
    let root = canonicalize_simplified(Path::new(raw_root)).map_err(git_path_error)?;
    if !fs::is_dir(&root)? {
        return Err(CoreError::new(
            ErrorCode::WorkspaceNotFound,
            "Workspace does not exist",
        ));
    }
    Ok(root.to_string_lossy().to_string())
}

fn repository_scan_error(error: std::io::Error) -> CoreError {
    if error.kind() == std::io::ErrorKind::InvalidInput {
        return git_path_error(error);
    }
    CoreError::new(
        ErrorCode::Unknown,
        "Could not complete workspace repository discovery",
    )
    .with_details(error.to_string())
}

/// Remote workspace servers use Unix paths even on a Windows client.
pub(super) fn git_path_platform() -> Platform {
    if lithe_workspace::is_remote() {
        Platform::Unix
    } else {
        Platform::HOST
    }
}

/// Git stores both gitdir and commondir targets in the workspace's path syntax.
pub(super) fn resolve_git_dir_target(base: &Path, target: &str, platform: Platform) -> PathBuf {
    if is_absolute_path(target, platform) {
        // Project before appending HEAD, commondir or index on the client.
        return lithe_workspace::local_path(Path::new(target));
    }
    if platform != Platform::HOST {
        // A relative Unix name such as C:/repo must not replace a Windows base.
        if let Some(directory) = base.to_str() {
            return PathBuf::from(join_native(directory, target, platform));
        }
    }
    base.join(target)
}

/// Resolves the gitdir a `.git` gitfile points at, mirroring Git's `read_gitfile`:
/// the target may be absolute or relative to the gitfile's own directory.
/// Returns `None` when the file is not a valid gitfile Git would open.
pub(crate) fn resolve_gitfile_gitdir(
    gitfile: &Path,
    contents: &str,
    platform: Platform,
) -> Option<PathBuf> {
    let line = contents.lines().next()?;
    let target = line.strip_prefix("gitdir:")?.trim().trim_matches('"');
    if target.is_empty() {
        return None;
    }
    Some(resolve_git_dir_target(gitfile.parent()?, target, platform))
}

/// A discovered `.git` entry only counts as a repository when Git can open it:
/// a directory needs `HEAD`, and a gitfile pointer must resolve to a gitdir that
/// holds `HEAD`. Stale submodule or worktree pointers (for example a leftover
/// submodule gitfile whose `.git/modules` directory was removed) would otherwise
/// be listed as a workspace repository and fail every status or reference load
/// for the healthy sibling repositories.
fn git_entry_opens_as_repository(git_path: &Path) -> Result<bool, CoreError> {
    let check = || {
        if fs::is_dir(git_path)? {
            return fs::is_file(git_path.join("HEAD"));
        }
        let contents = fs::read_to_string(git_path)?;
        let Some(dir) = resolve_gitfile_gitdir(git_path, &contents, git_path_platform()) else {
            return Ok(false);
        };
        fs::is_file(dir.join("HEAD"))
    };
    match check() {
        Err(error) if fs::is_transport_failure(&error) => Err(CoreError::from(error)),
        result => Ok(result.unwrap_or(false)),
    }
}

pub(crate) fn discover_containing_repository(root: &Path) -> Result<Option<PathBuf>, CoreError> {
    let output = execute_git_readonly(
        &root.to_string_lossy(),
        &["rev-parse".into(), "--show-toplevel".into()],
        None,
    )?;
    if output.exit_code != 0 {
        return Ok(None);
    }
    let repository_root = output.stdout.trim_end_matches(['\r', '\n']);
    if repository_root.is_empty() {
        return Ok(None);
    }
    // Discovery must not return an unprojected host path after an IO failure.
    let path = canonicalize_simplified(Path::new(repository_root)).map_err(git_path_error)?;
    Ok(Some(path))
}

fn sort_workspace_repository_paths(paths: &mut [PathBuf], workspace_root: &Path) {
    paths.sort_by(|left, right| {
        let left_is_workspace = left == workspace_root;
        let right_is_workspace = right == workspace_root;
        if left_is_workspace != right_is_workspace {
            return right_is_workspace.cmp(&left_is_workspace);
        }

        let left_inside_workspace = left.starts_with(workspace_root);
        let right_inside_workspace = right.starts_with(workspace_root);
        if left_inside_workspace != right_inside_workspace {
            return right_inside_workspace.cmp(&left_inside_workspace);
        }

        let left_depth = left.components().count();
        let right_depth = right.components().count();
        left_depth
            .cmp(&right_depth)
            .then_with(|| path_sort_key(left).cmp(&path_sort_key(right)))
            .then_with(|| left.cmp(right))
    });
}

fn path_sort_key(path: &Path) -> String {
    slash_separated_path(path, Platform::HOST).to_lowercase()
}

pub(crate) fn validate_paths(paths: &[String]) -> Result<Vec<String>, CoreError> {
    if paths.is_empty() || paths.iter().any(|path| !is_safe_pathspec(path)) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git operation contains an invalid path",
        ));
    }
    Ok(paths.to_vec())
}

pub(crate) fn repository_root(root: &str) -> Result<PathBuf, CoreError> {
    git_resolved_path(root, &["rev-parse", "--show-toplevel"], "repository root")
}

pub(crate) fn repository_is_bare(root: &str) -> Result<bool, CoreError> {
    let response = execute_git_readonly(
        root,
        &["rev-parse".into(), "--is-bare-repository".into()],
        None,
    )?;
    if response.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Could not inspect repository")
                .with_details(response.output),
        );
    }
    match response.stdout.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not inspect repository",
        )),
    }
}

pub(crate) fn git_path(root: &str, path: &str) -> Result<PathBuf, CoreError> {
    git_resolved_path(
        root,
        &["rev-parse", "--path-format=absolute", "--git-path", path],
        "Git metadata path",
    )
}

pub(crate) fn git_resolved_path(
    root: &str,
    arguments: &[&str],
    label: &str,
) -> Result<PathBuf, CoreError> {
    let arguments = arguments
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>();
    let response = execute_git_readonly(root, &arguments, None)?;
    if response.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            format!("Could not resolve {label}"),
        )
        .with_details(response.output));
    }
    let path = response.output.trim_end_matches(['\r', '\n']);
    if path.is_empty() {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            format!("Could not resolve {label}"),
        ));
    }
    validate_windows_git_path(Path::new(path)).map_err(git_path_error)?;
    Ok(lithe_workspace::local_path(Path::new(path)))
}

pub(crate) fn nul_pathspec_input(paths: &[String]) -> String {
    paths
        .iter()
        .flat_map(|path| [path.as_str(), "\0"])
        .collect()
}

pub(crate) fn empty_tree_oid(root: &str) -> Result<String, CoreError> {
    let hashed = execute_git_readonly(
        root,
        &[
            "hash-object".to_string(),
            "-t".to_string(),
            "tree".to_string(),
            "--stdin".to_string(),
        ],
        Some(String::new()),
    )?;
    if hashed.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not resolve Git's empty tree",
        )
        .with_details(hashed.output));
    }
    let oid = hashed.stdout.trim();
    validate_revision(oid)?;
    Ok(oid.to_string())
}

/// Workspace paths follow the host's filename rules, independently of Git refs.
/// Callers passing these paths as pathspecs must keep Git's matching literal.
pub(crate) fn is_safe_pathspec(path: &str) -> bool {
    is_safe_pathspec_for(path, Platform::HOST)
}

pub(crate) fn is_safe_pathspec_for(path: &str, platform: Platform) -> bool {
    !invalid_native_relative_path(path, platform)
}

pub(crate) fn null_device() -> &'static str {
    Platform::HOST.null_device()
}

pub(crate) fn relative_or_absolute(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .map(|relative| {
            let value = slash_separated_path(relative, Platform::HOST);
            if value.is_empty() {
                ".".to_string()
            } else {
                value
            }
        })
        .unwrap_or_else(|_| slash_separated_path(path, Platform::HOST))
}

#[cfg(test)]
mod tests {
    use super::{validate_git_path_on, workspace_repository_entry};
    use lithe_platform::Platform;
    use serde_json::Value;
    use std::path::{Path, PathBuf};

    #[test]
    fn gitfile_absolute_target_uses_the_workspace_platform() {
        let marker = Path::new("C:/placeholder/checkout/.git");
        for (platform, target) in [
            (Platform::Unix, "/srv/project/.git/worktrees/checkout"),
            (Platform::Windows, r"D:\project\.git\worktrees\checkout"),
            (Platform::Windows, r"\\server\share\repo.git"),
        ] {
            let contents = format!("gitdir: {target}\n");
            assert_eq!(
                super::resolve_gitfile_gitdir(marker, &contents, platform).as_deref(),
                Some(Path::new(target))
            );
        }
    }

    #[test]
    fn relative_gitfile_and_commondir_targets_keep_their_base() {
        let marker = Path::new("checkout/.git");
        for (platform, expected) in [
            (Platform::Unix, "checkout/../repo/trees/topic/../.."),
            (Platform::Windows, r"checkout\..\repo\trees\topic\..\.."),
        ] {
            let contents = "gitdir: \"../repo/trees/topic\"\r\n";
            let dir = super::resolve_gitfile_gitdir(marker, contents, platform).unwrap();
            assert_eq!(
                super::resolve_git_dir_target(&dir, "../..", platform),
                Path::new(expected)
            );
        }
        assert_eq!(
            super::resolve_git_dir_target(Path::new("checkout"), "C:/repo", Platform::Unix),
            Path::new("checkout/C:/repo")
        );
    }

    #[test]
    fn discovered_roots_project_onto_the_shared_identities() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../fixtures/workspace/repositories-v1.json"
        ))
        .unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let root = PathBuf::from(case["payload"]["root"].as_str().unwrap());
            let expected = &case["response"]["repositories"];
            // The fixture's workspace entry stands for what `rev-parse` reported.
            let containing = expected
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["role"] == "workspace")
                .map(|entry| PathBuf::from(entry["path"].as_str().unwrap()));
            let actual = expected
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| {
                    let path = PathBuf::from(entry["path"].as_str().unwrap());
                    workspace_repository_entry(&path, &root, containing.as_ref()).unwrap()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                &serde_json::to_value(actual).unwrap(),
                expected,
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn a_root_without_shared_ancestry_has_no_identity() {
        assert!(workspace_repository_entry(
            Path::new("/elsewhere/repo"),
            Path::new("/workspace"),
            None
        )
        .is_none());
    }

    #[test]
    fn windows_rejects_relative_names_it_would_store_differently() {
        for path in [
            "src/CON.txt",
            "src/conin$",
            "src/COM1",
            "src/name.",
            "src/name ",
            "C:/repo/AUX",
        ] {
            assert!(
                validate_git_path_on(Path::new(path), Platform::Windows).is_err(),
                "{path}"
            );
        }
        for path in [
            "src/App.java",
            "C:/repo/src/console.txt",
            "//server/share/repo",
        ] {
            assert!(
                validate_git_path_on(Path::new(path), Platform::Windows).is_ok(),
                "{path}"
            );
        }
    }

    #[test]
    fn unix_keeps_posix_names_but_still_checks_windows_paths() {
        for path in ["src/CON.txt", "src/name.", "/repo/AUX"] {
            assert!(
                validate_git_path_on(Path::new(path), Platform::Unix).is_ok(),
                "{path}"
            );
        }
        for path in ["C:/repo/AUX", "//./pipe/repo"] {
            assert!(
                validate_git_path_on(Path::new(path), Platform::Unix).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn excluded_directories_match_case_and_separators_per_platform() {
        use super::{
            is_directory_excluded, is_or_leads_to_submodule, normalize_relative_directories,
            parse_tracked_gitlinks, repo_path_relative_to_workspace,
        };

        let windows_excluded = normalize_relative_directories(
            &[
                "Test/".to_string(),
                r".\Vendor\Cache\".to_string(),
                "".to_string(),
            ],
            Platform::Windows,
        )
        .unwrap();
        assert_eq!(windows_excluded, vec!["Test", "Vendor/Cache"]);

        // Windows matches case-insensitively on component boundaries only.
        assert!(is_directory_excluded(
            "test",
            &windows_excluded,
            Platform::Windows
        ));
        assert!(is_directory_excluded(
            "TEST/sub",
            &windows_excluded,
            Platform::Windows
        ));
        assert!(is_directory_excluded(
            "vendor/cache/repo",
            &windows_excluded,
            Platform::Windows
        ));
        assert!(!is_directory_excluded(
            "testing",
            &windows_excluded,
            Platform::Windows
        ));
        assert!(!is_directory_excluded(
            "vendor",
            &windows_excluded,
            Platform::Windows
        ));
        assert!(!is_directory_excluded(
            "vendor/caching",
            &windows_excluded,
            Platform::Windows
        ));

        // Unix keeps exact case and treats backslashes as ordinary filename characters.
        let unix_excluded = normalize_relative_directories(
            &["Test/".to_string(), r"Vendor\Cache".to_string()],
            Platform::Unix,
        )
        .unwrap();
        assert_eq!(unix_excluded, vec!["Test", r"Vendor\Cache"]);
        assert!(is_directory_excluded(
            "Test",
            &unix_excluded,
            Platform::Unix
        ));
        assert!(is_directory_excluded(
            "Test/sub",
            &unix_excluded,
            Platform::Unix
        ));
        assert!(!is_directory_excluded(
            "test",
            &unix_excluded,
            Platform::Unix
        ));
        assert!(!is_directory_excluded(
            "test/sub",
            &unix_excluded,
            Platform::Unix
        ));
        assert!(!is_directory_excluded(
            "Vendor/Cache",
            &unix_excluded,
            Platform::Unix
        ));
        assert!(is_directory_excluded(
            r"Vendor\Cache/sub",
            &unix_excluded,
            Platform::Unix
        ));

        // Invalid relative directory paths are rejected on both platforms.
        for platform in Platform::ALL {
            for invalid in ["..", "../outside", "/abs", "a/../b"] {
                assert!(
                    normalize_relative_directories(&[invalid.to_string()], platform).is_err(),
                    "{platform:?}: {invalid}"
                );
            }
        }

        // Submodule projection & ancestor preservation follow platform case semantics.
        let stage_output = "100644 deadbeef 0\tREADME.md\x00160000 cafebabe 0\tpackages/app/Deps/Submod\x00160000 12345678 0\tother/sub\0";
        let gitlinks = parse_tracked_gitlinks(stage_output);
        assert_eq!(gitlinks, vec!["packages/app/Deps/Submod", "other/sub"]);

        let mapped_win = repo_path_relative_to_workspace(
            "packages/app/Deps/Submod",
            Path::new("/mono"),
            Path::new("/mono/Packages/App"),
            Platform::Windows,
        );
        assert_eq!(mapped_win.as_deref(), Some("Deps/Submod"));
        assert!(repo_path_relative_to_workspace(
            "packages/app/Deps/Submod",
            Path::new("/mono"),
            Path::new("/mono/Packages/App"),
            Platform::Unix,
        )
        .is_none());

        let submodules = vec!["Deps/Submod".to_string()];
        assert!(is_or_leads_to_submodule(
            "deps",
            &submodules,
            Platform::Windows
        ));
        assert!(!is_or_leads_to_submodule(
            "deps",
            &submodules,
            Platform::Unix
        ));
        assert!(is_or_leads_to_submodule(
            "Deps",
            &submodules,
            Platform::Unix
        ));
        assert!(!is_or_leads_to_submodule(
            "deps/other",
            &submodules,
            Platform::Windows
        ));
    }

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "lithe-git-{name}-{}-{}",
                std::process::id(),
                crate::TEMPORARY_INDEX_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&root).expect("temporary workspace should be created");
            Self(root)
        }

        fn init_repo(&self, relative: &str) -> PathBuf {
            let path = if relative.is_empty() || relative == "." {
                self.0.clone()
            } else {
                self.0.join(relative)
            };
            std::fs::create_dir_all(&path).expect("repo directory should be created");
            let output = crate::execute_git_readonly(
                &path.to_string_lossy(),
                &[
                    "init".into(),
                    "--template=".into(),
                    "-q".into(),
                    "-b".into(),
                    "main".into(),
                ],
                None,
            )
            .expect("git init should execute");
            assert_eq!(output.exit_code, 0, "git init failed: {}", output.stderr);
            path
        }

        fn git(&self, repo: &Path, arguments: &[&str]) {
            let args: Vec<String> = arguments.iter().map(|s| (*s).to_string()).collect();
            let output = crate::execute_git_readonly(&repo.to_string_lossy(), &args, None)
                .expect("git command should execute");
            assert_eq!(output.exit_code, 0, "{arguments:?}: {}", output.stderr);
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            if let Err(error) = std::fs::remove_dir_all(&self.0) {
                eprintln!("Could not remove temporary workspace: {error}");
            }
        }
    }

    #[test]
    fn default_repository_scan_bounds_truncate_deep_and_wide_trees() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        const {
            assert!(
                crate::DEFAULT_REPOSITORY_SCAN_MAX_DEPTH < usize::MAX,
                "default scan max depth must be bounded"
            );
            assert!(
                crate::DEFAULT_REPOSITORY_SCAN_MAX_DIRECTORIES < usize::MAX,
                "default scan max directories must be bounded"
            );
        }

        let workspace = TempWorkspace::new("scan-bounds");
        let root = workspace.init_repo(".");
        let _shallow = workspace.init_repo("shallow");
        let deep_rel = (0..=crate::DEFAULT_REPOSITORY_SCAN_MAX_DEPTH.min(32) + 1)
            .map(|i| format!("d{i}"))
            .collect::<Vec<_>>()
            .join("/");
        let _deep = workspace.init_repo(&deep_rel);

        let request: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({ "root": root })).unwrap();
        let response = super::workspace_repositories(request).unwrap();
        let encoded = serde_json::to_value(&response).unwrap();
        assert_eq!(encoded["truncated"], serde_json::json!(true), "{encoded}");
        assert_eq!(
            encoded["maxDepth"],
            serde_json::json!(crate::DEFAULT_REPOSITORY_SCAN_MAX_DEPTH),
            "{encoded}"
        );
        assert_eq!(
            encoded["maxDirectories"],
            serde_json::json!(crate::DEFAULT_REPOSITORY_SCAN_MAX_DIRECTORIES),
            "{encoded}"
        );
        let ids: Vec<&str> = response
            .repositories
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, vec![".", "shallow"]);

        // Explicit maxDepth reaching the deep repo clears truncation.
        let deep_request: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({
                "root": root,
                "maxDepth": crate::DEFAULT_REPOSITORY_SCAN_MAX_DEPTH.min(32).saturating_add(4)
            }))
            .unwrap();
        let full = super::workspace_repositories(deep_request).unwrap();
        let full_encoded = serde_json::to_value(&full).unwrap();
        assert_eq!(
            full_encoded["truncated"],
            serde_json::json!(false),
            "{full_encoded}"
        );
        assert!(full.repositories.iter().any(|entry| entry.id == deep_rel));

        // Explicit directory-count limit marks truncation when eligible siblings remain.
        for name in ["alpha", "beta", "gamma", "delta"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        let wide_request: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({ "root": root, "maxDirectories": 3 })).unwrap();
        let wide = super::workspace_repositories(wide_request).unwrap();
        let wide_encoded = serde_json::to_value(&wide).unwrap();
        assert_eq!(
            wide_encoded["truncated"],
            serde_json::json!(true),
            "{wide_encoded}"
        );
        assert_eq!(wide_encoded["maxDirectories"], serde_json::json!(3));

        // A zero directory budget stops before visiting the workspace root and reports truncation.
        let zero_dirs_request: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({ "root": root, "maxDirectories": 0 })).unwrap();
        let zero_dirs = super::workspace_repositories(zero_dirs_request).unwrap();
        assert!(zero_dirs.truncated);
        assert_eq!(zero_dirs.repositories.len(), 1);

        // `maxDepth: 0` reports truncated when eligible subdirectories exist, and non-truncated
        // when only ignored directories sit below the workspace root.
        let zero_depth_request: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({ "root": root, "maxDepth": 0 })).unwrap();
        assert!(
            super::workspace_repositories(zero_depth_request)
                .unwrap()
                .truncated
        );

        let ignored_only = TempWorkspace::new("ignored-only-depth-zero");
        let ignored_root = ignored_only.init_repo(".");
        std::fs::create_dir_all(ignored_root.join("ignored-sub/deep")).unwrap();
        std::fs::write(ignored_root.join(".gitignore"), "ignored-sub/\n").unwrap();
        let ignored_zero_depth: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({ "root": ignored_root, "maxDepth": 0 }))
                .unwrap();
        assert!(
            !super::workspace_repositories(ignored_zero_depth)
                .unwrap()
                .truncated
        );

        // Ignored subtrees with many subdirectories must not exhaust `maxDirectories`.
        let huge_ignored = TempWorkspace::new("ignored-budget");
        let huge_root = huge_ignored.init_repo(".");
        for idx in 0..25 {
            std::fs::create_dir_all(huge_root.join(format!("a_ignored/sub{idx}/nested"))).unwrap();
        }
        let visible = huge_ignored.init_repo("z_visible");
        std::fs::write(huge_root.join(".gitignore"), "a_ignored/\n").unwrap();
        let budget_request: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({ "root": huge_root, "maxDirectories": 10 }))
                .unwrap();
        let budget_resp = super::workspace_repositories(budget_request).unwrap();
        assert!(!budget_resp.truncated);
        assert_eq!(budget_resp.repositories.len(), 2);
        assert_eq!(
            budget_resp.repositories[1].path,
            super::slash_separated_path(
                &super::canonicalize_simplified(&visible).unwrap(),
                lithe_platform::Platform::HOST
            )
        );
    }

    #[test]
    fn batched_git_check_ignore_batches_across_levels_and_preserves_equivalence() {
        use crate::console::QueryCategory;
        use std::sync::{Arc, Mutex};

        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let workspace = TempWorkspace::new("batched-check-ignore");
        let root = workspace.init_repo(".");
        workspace.git(&root, &["config", "user.name", "Test"]);
        workspace.git(&root, &["config", "user.email", "test@example.invalid"]);
        workspace.git(&root, &["config", "commit.gpgsign", "false"]);

        // Deep non-ignored chain (6 levels below root) plus spaces and non-ASCII paths.
        workspace.init_repo("a/b/c/d/e/deep-repo");
        workspace.init_repo("dir with spaces/nested space repo");
        workspace.init_repo("中文目录/子仓库");

        // Ignored subtrees (by .gitignore and .git/info/exclude) containing nested repos.
        workspace.init_repo("ignored dir/hidden-repo");
        workspace.init_repo("ignored_parent/nested/deep-hidden-repo");
        workspace.init_repo("中文忽略/隐藏仓库");
        workspace.init_repo("local-excluded/excluded-repo");

        std::fs::write(
            root.join(".gitignore"),
            "ignored dir/\nignored_parent/\n中文忽略/\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join(".git/info")).unwrap();
        std::fs::write(root.join(".git/info/exclude"), "local-excluded/\n").unwrap();

        let git_commands = Arc::new(Mutex::new(Vec::<String>::new()));
        let recorded = git_commands.clone();
        let response = lithe_request_context::events::with_sink(
            Arc::new(move |event| {
                let event: serde_json::Value = serde_json::from_str(event).unwrap();
                if event["type"] == "started" {
                    for argument in event["arguments"].as_array().unwrap() {
                        if let Some(command @ ("check-ignore" | "ls-files" | "rev-parse")) =
                            argument.as_str()
                        {
                            recorded.lock().unwrap().push(command.to_owned());
                        }
                    }
                }
            }),
            || {
                let _policy = crate::execution_policy::Scope::begin(Some(
                    crate::execution_policy::GitExecutionOptions {
                        console_queries: vec![QueryCategory::Checks],
                        query_category: Some(QueryCategory::Checks),
                        ..Default::default()
                    },
                ))
                .unwrap();
                let request: crate::WorkspaceRepositoriesRequest =
                    crate::test_request(serde_json::json!({ "root": root })).unwrap();
                super::workspace_repositories(request).unwrap()
            },
        );

        let ids: Vec<&str> = response
            .repositories
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                ".",
                "dir with spaces/nested space repo",
                "中文目录/子仓库",
                "a/b/c/d/e/deep-repo",
            ]
        );
        let encoded = serde_json::to_value(&response).unwrap();
        assert_eq!(encoded["truncated"], serde_json::json!(false));

        let commands = git_commands.lock().unwrap();
        let check_ignore_count = commands
            .iter()
            .filter(|cmd| cmd.as_str() == "check-ignore")
            .count();
        assert_eq!(
            check_ignore_count, 1,
            "expected a single batched check-ignore across all directory levels, got {check_ignore_count}: {commands:?}"
        );

        // Tracked submodules inside an ignored directory are still preserved.
        let submod_workspace = TempWorkspace::new("batched-submod-source");
        let submod_source = submod_workspace.init_repo(".");
        workspace.git(&submod_source, &["config", "user.name", "Test"]);
        workspace.git(
            &submod_source,
            &["config", "user.email", "test@example.invalid"],
        );
        workspace.git(&submod_source, &["config", "commit.gpgsign", "false"]);
        std::fs::write(submod_source.join("lib.txt"), "submod\n").unwrap();
        workspace.git(&submod_source, &["add", "lib.txt"]);
        workspace.git(&submod_source, &["commit", "-qm", "submod initial"]);

        std::fs::write(root.join("README.md"), "root\n").unwrap();
        workspace.git(&root, &["add", "README.md"]);
        workspace.git(&root, &["commit", "-qm", "root initial"]);
        workspace.git(
            &root,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                &submod_source.to_string_lossy(),
                "deps/submod",
            ],
        );
        workspace.git(&root, &["commit", "-qm", "add submodule"]);
        workspace.init_repo("deps/independent");
        std::fs::write(
            root.join(".gitignore"),
            "ignored dir/\nignored_parent/\n中文忽略/\ndeps/\n",
        )
        .unwrap();

        let with_submod_request: crate::WorkspaceRepositoriesRequest =
            crate::test_request(serde_json::json!({ "root": root })).unwrap();
        let with_submod = super::workspace_repositories(with_submod_request).unwrap();
        let with_submod_ids: Vec<&str> = with_submod
            .repositories
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(
            with_submod_ids,
            vec![
                ".",
                "deps/submod",
                "dir with spaces/nested space repo",
                "中文目录/子仓库",
                "a/b/c/d/e/deep-repo",
            ]
        );
    }
}
