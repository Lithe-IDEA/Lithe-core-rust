//! Repository discovery and path validation: workspace repository scans, root and
//! `.git` resolution, and the pathspec checks every command applies.

use super::*;
use lithe_platform::names::is_reserved_device_name;
use lithe_platform::paths::{
    invalid_native_relative_path, invalid_relative_path, relative_path_contains, slash_separated,
    slash_separated_path,
};
use lithe_platform::Platform;
use std::collections::HashMap;

/// Directory queued for repository discovery at one BFS depth.
struct ScanDirectory {
    path: PathBuf,
    relative_workspace: String,
    active_repo: Option<PathBuf>,
    repo_prefix: String,
}

/// Visible child directory awaiting exclusion and `.gitignore` filtering.
struct CandidateDirectory {
    path: PathBuf,
    name: String,
    relative_workspace: String,
    active_repo: Option<PathBuf>,
    repo_pathspec: String,
    in_worktree_container: bool,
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

    let mut frontier = vec![ScanDirectory {
        path: workspace_root.clone(),
        relative_workspace: String::new(),
        active_repo: initial_active_repo,
        repo_prefix: initial_repo_prefix,
    }];
    let mut depth = 0usize;
    let mut visited_directories = HashSet::new();
    let mut tracked_submodules_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
    // Read once per scan: a plugin enabled during the scan applies from the next one.
    let hidden_directories = lithe_core_rules::visibility::default_hidden_directories();

    while !frontier.is_empty() {
        let mut candidates = Vec::new();
        for scan_dir in frontier {
            lithe_protocol::cancellation::check()?;
            if visited_directories.len() >= max_directories {
                candidates.clear();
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
            for entry in entries {
                lithe_protocol::cancellation::check()?;
                let entry = entry.map_err(repository_scan_error)?;
                let name = entry.file_name().to_string_lossy().to_string();
                if name == ".git" {
                    // Only openable repositories join the workspace list; a dangling gitfile
                    // entry must not poison status and reference loads for sibling roots.
                    if git_entry_opens_as_repository(&entry.path()) {
                        discovered_repositories.insert(canonical_directory.clone());
                        opens_as_repository = true;
                    }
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
            if depth >= max_depth {
                continue;
            }
            child_directories.sort_by(|(left, _), (right, _)| {
                path_sort_key(left)
                    .cmp(&path_sort_key(right))
                    .then_with(|| left.cmp(right))
            });

            // A discovered nested repository owns its own `.gitignore` and submodules.
            let (child_active_repo, child_repo_prefix) = if opens_as_repository {
                (Some(canonical_directory.clone()), String::new())
            } else {
                (scan_dir.active_repo, scan_dir.repo_prefix)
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
                candidates.push(CandidateDirectory {
                    path: child_path,
                    name,
                    relative_workspace,
                    active_repo: child_active_repo.clone(),
                    repo_pathspec,
                    in_worktree_container,
                });
            }
        }

        if candidates.is_empty()
            || depth >= max_depth
            || visited_directories.len() >= max_directories
        {
            break;
        }
        frontier = filter_candidate_directories(
            candidates,
            &workspace_root,
            &excluded_directories,
            &included_directories,
            respect_git_ignore,
            &mut tracked_submodules_cache,
            platform,
        )?;
        depth += 1;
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
    })
}

fn filter_candidate_directories(
    candidates: Vec<CandidateDirectory>,
    workspace_root: &Path,
    excluded_directories: &[String],
    included_directories: &[String],
    respect_git_ignore: bool,
    tracked_submodules_cache: &mut HashMap<PathBuf, Vec<String>>,
    platform: Platform,
) -> Result<Vec<ScanDirectory>, CoreError> {
    let mut git_ignore_groups: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for candidate in &candidates {
        lithe_protocol::cancellation::check()?;
        if !respect_git_ignore {
            continue;
        }
        let Some(active_repo) = &candidate.active_repo else {
            continue;
        };
        if is_worktree_container_name(&candidate.name)
            || is_directory_excluded(
                &candidate.relative_workspace,
                excluded_directories,
                platform,
            )
            || is_directory_included_or_ancestor(
                &candidate.relative_workspace,
                included_directories,
                platform,
            )
        {
            continue;
        }
        git_ignore_groups
            .entry(active_repo.clone())
            .or_default()
            .push(candidate.repo_pathspec.clone());
    }

    let mut ignored_by_repo: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    let mut repos: Vec<PathBuf> = git_ignore_groups.keys().cloned().collect();
    repos.sort();
    for repo in repos {
        lithe_protocol::cancellation::check()?;
        if let Some(pathspecs) = git_ignore_groups.get(&repo) {
            if let Some(ignored) = ignored_paths(&repo, pathspecs)? {
                ignored_by_repo.insert(repo, ignored);
            }
        }
    }

    let mut next_frontier = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        lithe_protocol::cancellation::check()?;
        let manually_excluded = is_directory_excluded(
            &candidate.relative_workspace,
            excluded_directories,
            platform,
        );
        let git_ignored = !manually_excluded
            && respect_git_ignore
            && !is_worktree_container_name(&candidate.name)
            && !is_directory_included_or_ancestor(
                &candidate.relative_workspace,
                included_directories,
                platform,
            )
            && candidate.active_repo.as_ref().is_some_and(|repo| {
                ignored_by_repo
                    .get(repo)
                    .is_some_and(|ignored| ignored.contains(&candidate.repo_pathspec))
            });
        // Linked worktrees placed inside `.worktree`/`.worktrees` often match an
        // ignore pattern for that container; keep openable linked worktree checkouts.
        let keep_linked_worktree = git_ignored
            && candidate.in_worktree_container
            && git_entry_opens_as_repository(&candidate.path.join(".git"));

        if (manually_excluded || git_ignored) && !keep_linked_worktree {
            let keep_for_submodule = if let Some(active_repo) = &candidate.active_repo {
                let submodules = load_tracked_submodules(
                    active_repo,
                    workspace_root,
                    tracked_submodules_cache,
                    platform,
                )?;
                is_or_leads_to_submodule(&candidate.relative_workspace, submodules, platform)
            } else {
                false
            };
            if !keep_for_submodule {
                continue;
            }
        }

        next_frontier.push(ScanDirectory {
            path: candidate.path,
            relative_workspace: candidate.relative_workspace,
            active_repo: candidate.active_repo,
            repo_prefix: format!("{}/", candidate.repo_pathspec),
        });
    }

    Ok(next_frontier)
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
    let verbatim = text.strip_prefix("//?/");
    let ordinary = match verbatim {
        Some(rest)
            if rest
                .get(..4)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC/")) =>
        {
            format!("//{}", &rest[4..])
        }
        Some(rest) => rest.to_string(),
        None => text.clone(),
    };
    let drive = ordinary.as_bytes().get(1..3) == Some(b":/")
        && ordinary.as_bytes()[0].is_ascii_alphabetic();
    let network = ordinary.starts_with("//");
    // Server/share names identify the UNC route, not local file components.
    let components: Vec<_> = ordinary
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let skip = if network {
        2
    } else if drive {
        1
    } else {
        0
    };
    let invalid_component = components.iter().skip(skip).any(|part| {
        if matches!(*part, "." | "..") {
            return verbatim.is_some();
        }
        part.ends_with('.') || part.ends_with(' ') || is_reserved_device_name(part)
    });
    if text.starts_with("//./")
        || (verbatim.is_some() && !drive && !(network && components.len() >= 2))
        || invalid_component
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Git does not support Windows paths requiring verbatim semantics (trailing dots/spaces, reserved names or device namespaces)",
        ));
    }
    Ok(())
}

/// Removes a Windows verbatim prefix only for paths safe in ordinary native form.
/// Canonical roots cross the UI boundary and return as Git working directories;
/// unsupported names fail explicitly instead of silently accessing a sibling.
pub fn simplified_canonical_path(path: PathBuf) -> std::io::Result<PathBuf> {
    validate_windows_git_path(&path)?;
    let text = path.to_string_lossy();
    let normalized = slash_separated(&text, Platform::Windows);
    if normalized
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("//?/UNC/"))
    {
        Ok(PathBuf::from(format!(r"\\{}", &text[8..])))
    } else if normalized.starts_with("//?/") {
        Ok(PathBuf::from(&text[4..]))
    } else {
        Ok(path)
    }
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

/// Resolves the gitdir a `.git` gitfile points at, mirroring Git's `read_gitfile`:
/// the target may be absolute or relative to the gitfile's own directory.
/// Returns `None` when the file is not a valid gitfile Git would open.
fn resolve_gitfile_gitdir(gitfile: &Path, contents: &str) -> Option<PathBuf> {
    let line = contents.lines().next()?;
    let target = line.strip_prefix("gitdir:")?.trim().trim_matches('"');
    if target.is_empty() {
        return None;
    }
    let target_path = Path::new(target);
    if target_path.is_absolute() {
        return Some(target_path.to_path_buf());
    }
    Some(gitfile.parent()?.join(target_path))
}

/// A discovered `.git` entry only counts as a repository when Git can open it:
/// a directory needs `HEAD`, and a gitfile pointer must resolve to a gitdir that
/// holds `HEAD`. Stale submodule or worktree pointers (for example a leftover
/// submodule gitfile whose `.git/modules` directory was removed) would otherwise
/// be listed as a workspace repository and fail every status or reference load
/// for the healthy sibling repositories.
fn git_entry_opens_as_repository(git_path: &Path) -> bool {
    if git_path.is_dir() {
        return git_path.join("HEAD").is_file();
    }
    let contents = match std::fs::read_to_string(git_path) {
        Ok(contents) => contents,
        Err(_) => return false,
    };
    resolve_gitfile_gitdir(git_path, &contents)
        .map(|gitdir| gitdir.join("HEAD").is_file())
        .unwrap_or(false)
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
}
