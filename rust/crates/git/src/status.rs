//! Repository status, watch context, pull request context and ignored paths.

use super::*;

/// Resolves the Git administrative paths and references a watcher must observe.
pub fn watch_context(
    request: GitWatchContextRequest,
) -> Result<Option<GitWatchContextResponse>, CoreError> {
    let root = canonicalize_simplified(Path::new(&request.root)).map_err(git_path_error)?;
    if !fs::is_dir(&root)? {
        return Err(CoreError::new(
            ErrorCode::WorkspaceNotFound,
            "Workspace does not exist",
        ));
    }

    let locations = run_git(
        &root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--absolute-git-dir",
            "--git-common-dir",
        ],
    )?;
    if locations.exit_code != 0 {
        return Ok(None);
    }
    let locations = String::from_utf8_lossy(&locations.stdout);
    let lines = locations.lines().collect::<Vec<_>>();
    let (repository_root, git_directory, git_common_directory) =
        if let [repository_root, git_directory, git_common_directory] = lines[..] {
            (
                canonical_git_path(repository_root, "repository root")?,
                canonical_git_path(git_directory, "Git directory")?,
                canonical_git_path(git_common_directory, "Git common directory")?,
            )
        } else {
            // A path that itself contains a line break needs an answer of its own.
            let location = |argument: &str, label: &str| {
                let output = run_git(&root, &["rev-parse", "--path-format=absolute", argument])?;
                canonical_git_output(output, label)
            };
            (
                location("--show-toplevel", "repository root")?,
                location("--absolute-git-dir", "Git directory")?,
                location("--git-common-dir", "Git common directory")?,
            )
        };
    let ignore_case = request
        .include_ignore_case
        .then(|| commits::git_bool_config(&repository_root, "core.ignorecase"))
        .transpose()?;
    Ok(Some(GitWatchContextResponse {
        repository_root,
        git_directory,
        git_common_directory,
        ignore_case,
    }))
}

fn canonical_git_output(output: GitProcessOutput, label: &str) -> Result<String, CoreError> {
    if output.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            format!("Could not resolve {label}"),
        )
        .with_details(String::from_utf8_lossy(&output.stderr)));
    }
    canonical_git_path(&String::from_utf8_lossy(&output.stdout), label)
}

fn canonical_git_path(output: &str, label: &str) -> Result<String, CoreError> {
    let path = PathBuf::from(output.trim_end_matches(['\r', '\n']));
    canonicalize_simplified(&path)
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidInput {
                return git_path_error(error);
            }
            CoreError::new(
                ErrorCode::ProcessFailed,
                format!("Could not resolve {label}"),
            )
            .with_details(error.to_string())
        })
}

/// Returns the checked-out branch and whether its HEAD must be pushed before a PR.
pub fn pull_request_context(
    request: GitPullRequestContextRequest,
) -> Result<GitPullRequestContextResponse, CoreError> {
    let root = validate_root(&request.root)?;
    let current_branch = optional_current_branch(&root)?;
    let detached = current_branch.is_none();
    let remote_default = command_value(
        &root,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .map(|value| value.trim_start_matches("origin/").to_string());

    let suggested_base_branch = if let Some(branch) = current_branch.as_deref() {
        created_from_branch(&root, branch).or(remote_default)
    } else {
        detached_start_branch(&root).or(remote_default)
    };
    let requires_publish = current_branch
        .as_deref()
        .is_none_or(|branch| branch_requires_publish(&root, branch));
    let suggested_publish_branch = if requires_publish {
        current_branch.clone().or_else(|| {
            command_value(&root, &["rev-parse", "--short=8", "HEAD"])
                .map(|short_hash| format!("codex/pr-{short_hash}"))
        })
    } else {
        None
    };
    let has_uncommitted_changes = command_value(
        &root,
        &["status", "--porcelain", "--untracked-files=normal"],
    )
    .is_some();

    Ok(GitPullRequestContextResponse {
        current_branch,
        suggested_base_branch,
        suggested_publish_branch,
        requires_publish,
        detached,
        has_uncommitted_changes,
    })
}

pub(crate) fn command_value(root: &str, arguments: &[&str]) -> Option<String> {
    let arguments = arguments
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>();
    let response = execute_git_readonly(root, &arguments, None).ok()?;
    let value = response.output.trim();
    (response.exit_code == 0 && !value.is_empty()).then(|| value.to_string())
}

fn created_from_branch(root: &str, branch: &str) -> Option<String> {
    let reference = format!("refs/heads/{branch}");
    let response = command_value(root, &["reflog", "show", "--format=%gs", &reference])?;
    let prefix = "branch: Created from ";
    response.lines().find_map(|line| {
        let source = line.strip_prefix(prefix)?;
        if matches!(source, "HEAD" | "FETCH_HEAD" | "ORIG_HEAD") {
            // Publishing a detached worktree creates its branch from HEAD.
            // Preserve the worktree's original branch as the PR base instead
            // of falling back to origin/HEAD after the branch is published.
            detached_start_branch(root)
        } else {
            Some(source.trim_start_matches("origin/").to_string())
        }
    })
}

fn detached_start_branch(root: &str) -> Option<String> {
    let reflog = command_value(root, &["reflog", "show", "--format=%H", "HEAD"])?;
    // Reflog output is newest-first; the final entry is the commit at which
    // this worktree's HEAD was initialized.
    let starting_commit = reflog.lines().last()?.trim();
    let references = command_value(
        root,
        &[
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname)",
            "--points-at",
            starting_commit,
            "refs/heads",
            "refs/remotes/origin",
        ],
    )?;
    references
        .lines()
        .find_map(|reference| reference.strip_prefix("refs/heads/").map(str::to_string))
        .or_else(|| {
            references.lines().find_map(|reference| {
                reference
                    .strip_prefix("refs/remotes/origin/")
                    .filter(|branch| *branch != "HEAD")
                    .map(str::to_string)
            })
        })
}

fn branch_requires_publish(root: &str, branch: &str) -> bool {
    let origin_branch = format!("refs/remotes/origin/{branch}");
    if command_value(root, &["rev-parse", "--verify", &origin_branch]).is_none() {
        return true;
    }
    let comparison = format!("{origin_branch}..HEAD");
    match command_value(root, &["rev-list", "--count", &comparison])
        .and_then(|count| count.parse::<usize>().ok())
    {
        Some(0) => false,
        Some(_) | None => true,
    }
}

/// Returns the normalized repository status and branch context.
pub fn status(request: GitStatusRequest) -> Result<GitStatusResponse, CoreError> {
    let root = canonicalize_simplified(Path::new(&request.root)).map_err(git_path_error)?;
    if !fs::is_dir(&root)? {
        return Err(CoreError::new(
            ErrorCode::WorkspaceNotFound,
            "Workspace does not exist",
        ));
    }
    // A root with a `.git` of its own is almost certainly a repository, so its status is read at
    // once. Anywhere else, ask first: a status outside a repository is a failed command.
    let discovered = if !lithe_workspace::is_remote() && root.join(".git").exists() {
        None
    } else {
        match show_toplevel(&root)? {
            Some(path) => Some(path),
            None => return Ok(outside_repository()),
        }
    };
    // `normal` lets Git stop at each wholly untracked directory instead of
    // enumerating every file below it; the projection below restores file
    // entries for directories that are small or contain nested repositories.
    let untracked_files = if request.summarize_untracked_directories {
        "--untracked-files=normal"
    } else {
        "--untracked-files=all"
    };
    let status_started = std::time::Instant::now();
    let mut arguments = vec![
        "-c",
        "core.quotepath=false",
        "status",
        "--porcelain=v2",
        // The branch and its tracking counts come from this process, as header records:
        // a separate `branch --show-current` and `rev-list` cost two more processes per read.
        "--branch",
        "--ahead-behind",
        "--ignore-submodules=none",
        "-z",
        untracked_files,
    ];
    if request.include_ignored {
        // `matching` keeps ignored directories as one collapsed entry with untracked-files=normal,
        // so a single ignored file outside an ignored directory is still reported individually.
        arguments.push("--ignored=matching");
    }
    let arguments = arguments.into_iter().map(String::from).collect::<Vec<_>>();
    // With `-z`, paths are relative to the repository root wherever the command runs, and its
    // setup records name that root.
    let (status_output, setup) = capture_git_with_repository_setup(&root, &arguments)?;
    let status_elapsed = status_started.elapsed();
    let named = discovered.or(setup.worktree.filter(|_| status_output.exit_code == 0));
    let Some(repository_root) =
        named.map_or_else(|| show_toplevel(&root), |path| Ok(Some(path)))?
    else {
        return Ok(outside_repository());
    };
    if status_output.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Git status failed")
                .with_details(String::from_utf8_lossy(&status_output.stderr)),
        );
    }
    let repository_root =
        canonicalize_or_original(Path::new(&repository_root)).map_err(git_path_error)?;
    let (head, ahead, behind) = branch_headers(&status_output.stdout);
    let (branch, ahead, behind) = match head {
        Some(head) if head != "(detached)" => (head, ahead, behind),
        // Git prints `(detached)` for a detached HEAD and for a branch of that name alike, and
        // for a HEAD detached at a tag it prints the counts of a branch the tag's name matches.
        // Only a checked-out branch keeps its counts.
        _ => match checked_out_branch(&repository_root)? {
            Some(branch) => (branch, ahead, behind),
            None => ("detached".to_string(), 0, 0),
        },
    };
    let mut changes = parse_status(&status_output.stdout, request.include_index_only_changes);
    let mut ignored_paths = Vec::new();
    if request.include_ignored {
        let mut tracked_changes = Vec::with_capacity(changes.len());
        for change in changes {
            if change.status == "!!" {
                ignored_paths.push(change.path);
            } else {
                tracked_changes.push(change);
            }
        }
        changes = tracked_changes;
    }
    if request.summarize_untracked_directories {
        changes = untracked_directories::expand_collapsed_directories(&repository_root, changes)?;
    }
    untracked_directories::retain_outside_known_roots(
        &mut changes,
        &repository_root,
        &request.repository_roots,
    )?;
    // Refresh stale index stat entries silently while keeping `git status`
    // read-only (`GIT_OPTIONAL_LOCKS=0`), bounded by cooldown and lock checks.
    index_refresh::maybe_refresh_index(&repository_root, status_elapsed)?;
    Ok(GitStatusResponse {
        repository_root: Some(relative_or_absolute(&repository_root, &root)),
        branch: Some(branch),
        ahead,
        behind,
        changes,
        ignored_paths,
    })
}

fn outside_repository() -> GitStatusResponse {
    GitStatusResponse {
        repository_root: None,
        branch: None,
        ahead: 0,
        behind: 0,
        changes: Vec::new(),
        ignored_paths: Vec::new(),
    }
}

/// The top level of the working tree that holds `root`, or `None` outside of one.
fn show_toplevel(root: &Path) -> Result<Option<String>, CoreError> {
    let output = run_git(root, &["rev-parse", "--show-toplevel"])?;
    Ok((output.exit_code == 0).then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string()
    }))
}

/// Reads the header records that open a `status --porcelain=v2 --branch -z`: the value of
/// `branch.head`, then the commits HEAD is ahead of and behind its upstream, both zero without
/// one. Reading stops at the first change record, as the original path of a rename is a record of
/// its own and can read like a header.
fn branch_headers(output: &[u8]) -> (Option<String>, usize, usize) {
    let mut head = None;
    let (mut ahead, mut behind) = (0, 0);
    for record in output.split(|byte| *byte == 0) {
        let Some(header) = record.strip_prefix(b"# ") else {
            break;
        };
        let header = String::from_utf8_lossy(header);
        if let Some(value) = header.strip_prefix("branch.head ") {
            head = Some(value.to_string());
        } else if let Some(counts) = header.strip_prefix("branch.ab ") {
            let mut counts = counts.split(' ');
            ahead = counts
                .next()
                .and_then(|value| value.strip_prefix('+')?.parse().ok())
                .unwrap_or(0);
            behind = counts
                .next()
                .and_then(|value| value.strip_prefix('-')?.parse().ok())
                .unwrap_or(0);
        }
    }
    (head, ahead, behind)
}

/// The branch HEAD names, or `None` when HEAD is detached or Git cannot tell.
fn checked_out_branch(repository_root: &Path) -> Result<Option<String>, CoreError> {
    match run_git(repository_root, &["branch", "--show-current"]) {
        Ok(output) if output.exit_code == 0 => Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        )
        .filter(|branch| !branch.is_empty())),
        Err(error) if matches!(error.code, ErrorCode::Cancelled | ErrorCode::TimedOut) => {
            Err(error)
        }
        _ => Ok(None),
    }
}

/// Resolves ignore rules through Git, including info/exclude, global rules, and negations.
///
/// Paths are workspace-relative candidates owned by the search index. NUL-delimited
/// stdin preserves whitespace and avoids command-line limits. Missing Git/repositories
/// leave status unknown rather than guessing from directory names.
pub fn ignored_paths(
    directory: &Path,
    paths: &[String],
) -> Result<Option<HashSet<String>>, CoreError> {
    if paths.is_empty() {
        return Ok(Some(HashSet::new()));
    }
    let response = execute_git_readonly(
        &directory.to_string_lossy(),
        &["check-ignore".into(), "--stdin".into(), "-z".into()],
        Some(nul_pathspec_input(paths)),
    );
    lithe_protocol::cancellation::check()?;
    let Ok(response) = response else {
        return Ok(None);
    };
    if ![0, 1].contains(&response.exit_code) {
        return Ok(None);
    }
    Ok(Some(
        response
            .stdout
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect(),
    ))
}

/// Reports which `directories` hold at least one tracked entry, with one
/// `git ls-files` per pathspec batch instead of one per directory.
///
/// `directories` are `/`-separated literal pathspecs relative to `directory`, the
/// same form `git ls-files` prints. `None` means Git could not answer, or printed a
/// path that no requested directory contains (for example a differently normalized
/// Unicode name); callers then fall back to asking about each directory.
pub fn tracked_directories(
    directory: &Path,
    directories: &[String],
) -> Result<Option<HashSet<String>>, CoreError> {
    let requested = directories
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let mut tracked = HashSet::new();
    for batch in pathspec_batches(directories, LS_FILES_PATHSPEC_BUDGET) {
        let mut arguments = vec![
            "--literal-pathspecs".to_string(),
            "ls-files".into(),
            "-z".into(),
            "--".into(),
        ];
        arguments.extend(batch.iter().cloned());
        let response = execute_git_readonly(&directory.to_string_lossy(), &arguments, None);
        lithe_protocol::cancellation::check()?;
        let Ok(response) = response else {
            return Ok(None);
        };
        if response.exit_code != 0 {
            return Ok(None);
        }
        for path in response.stdout.split('\0').filter(|path| !path.is_empty()) {
            // A gitlink prints the directory itself; files print a descendant.
            let owners = path
                .match_indices('/')
                .map(|(index, _)| &path[..index])
                .chain([path])
                .filter(|prefix| requested.contains(prefix))
                .collect::<Vec<_>>();
            if owners.is_empty() {
                return Ok(None);
            }
            tracked.extend(owners.into_iter().map(str::to_string));
        }
    }
    Ok(Some(tracked))
}

/// Upper bound on the pathspec bytes passed to one `git ls-files` call.
///
/// Windows limits a whole command line to 32,767 UTF-16 units; batching well
/// below it keeps large reactors from failing to start the query.
pub(crate) const LS_FILES_PATHSPEC_BUDGET: usize = 16 * 1024;

/// Splits `paths` into consecutive non-empty batches whose summed byte length
/// stays within `budget`; a single longer path forms its own batch.
pub(crate) fn pathspec_batches(paths: &[String], budget: usize) -> Vec<&[String]> {
    let mut batches = Vec::new();
    let mut start = 0;
    let mut used = 0;
    for (index, path) in paths.iter().enumerate() {
        if index > start && used + path.len() > budget {
            batches.push(&paths[start..index]);
            start = index;
            used = 0;
        }
        used += path.len();
    }
    if start < paths.len() {
        batches.push(&paths[start..]);
    }
    batches
}

/// Whether a two-character status is one of Git's unmerged pairs: both sides
/// deleted (`DD`), added (`AA`) or modified (`UU`), or one side added or
/// deleted what the other changed (`AU`, `UA`, `DU`, `UD`).
pub(crate) fn unmerged_status(status: &str) -> bool {
    matches!(status, "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU")
}

pub(crate) fn parse_status(output: &[u8], include_index_only_changes: bool) -> Vec<GitChange> {
    let mut changes = Vec::new();
    let mut records = output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty());
    while let Some(record) = records.next() {
        let record = String::from_utf8_lossy(record);
        let (status, submodule, path, original_path) = match record.as_bytes().first() {
            Some(b'?') if record.starts_with("? ") => {
                ("??".to_string(), None, record[2..].to_string(), None)
            }
            Some(b'!') if record.starts_with("! ") => {
                ("!!".to_string(), None, record[2..].to_string(), None)
            }
            Some(kind @ (b'1' | b'2' | b'u')) => {
                // v2 headers have fixed field counts; the remaining path may
                // contain whitespace. A rename's old path is the next NUL record.
                let count = match kind {
                    b'1' => 9,
                    b'2' => 10,
                    _ => 11,
                };
                let fields = record.splitn(count, ' ').collect::<Vec<_>>();
                if fields.len() != count {
                    continue;
                }
                let status = fields[1].replace('.', " ");
                let submodule = if fields[2].starts_with('S') {
                    Some(crate::contracts::GitSubmoduleStatus {
                        commit_changed: fields[2].as_bytes().get(1) == Some(&b'C'),
                        tracked_changes: fields[2].as_bytes().get(2) == Some(&b'M'),
                        untracked_changes: fields[2].as_bytes().get(3) == Some(&b'U'),
                    })
                } else {
                    None
                };
                let original = if *kind == b'2' {
                    records
                        .next()
                        .map(|path| String::from_utf8_lossy(path).to_string())
                } else {
                    None
                };
                (status, submodule, fields[count - 1].to_string(), original)
            }
            _ => continue,
        };
        let bytes = status.as_bytes();
        if bytes.len() != 2 {
            continue;
        }
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        // Preserve the existing final-worktree projection used by Windows.
        if !include_index_only_changes && x == 'A' && y == 'D' {
            continue;
        }
        let ignored = status == "!!";
        let can_toggle_staging = !ignored
            && ((x != ' ' && x != '?')
                || submodule.as_ref().is_none_or(|s| s.commit_changed)
                || x == 'U'
                || y == 'U'
                || y == 'D'
                || (x == 'A' && y == 'A'));
        changes.push(GitChange {
            can_toggle_staging,
            conflicted: unmerged_status(&status),
            path,
            original_path,
            status,
            staged: !ignored && x != ' ' && x != '?',
            worktree: !ignored && y != ' ' && y != '?',
            untracked: x == '?' && y == '?',
            submodule,
            untracked_file_count: None,
        });
    }
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    changes
}
