//! Push previews, push target resolution and expectation checks, and publishing a branch.

mod directory_moves;
mod local_files;

pub(super) use local_files::LocalFiles;

use super::*;
use crate::contracts::{GitOperationStateResponse, GitPushUpdateOutcome, GitPushUpdateResponse};

#[derive(Clone)]
struct PushTarget {
    local_branch: String,
    remote: String,
    /// Remote branch the push updates. For a divergent upstream this follows the
    /// confirmed choice, so previews, expectation checks, leases and refspecs all
    /// describe the same branch.
    remote_branch: String,
    /// Relationship between the local branch and its upstream; independent of the
    /// confirmed choice.
    target_kind: PushTargetKind,
    /// Whether the destination branch does not exist on the remote yet.
    creates_remote_branch: bool,
    upstream: Option<String>,
    /// Branch name of a divergent upstream on `remote`; `None` for every other kind.
    divergent_upstream_branch: Option<String>,
    comparison_reference: Option<String>,
}

/// Resolves the remote destination and commits that a subsequent push will use.
pub fn push_preview(request: GitPushPreviewRequest) -> Result<GitPushPreviewResponse, CoreError> {
    let root = validate_root(&request.root)?;
    branch_protection::validate_rules(&request.branch_protection_rules)?;
    let reference = if let Some(reference) = request.git_reference.as_ref() {
        let reference = validated_git_reference(&root, reference)?;
        if reference.kind != "local" {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Only local branches can be pushed",
            ));
        }
        Some(reference.full_name)
    } else {
        request
            .reference
            .as_deref()
            .map(|reference| validated_reference(Some(reference)))
            .transpose()?
    };
    let target = resolve_push_target(&root, reference.as_deref(), request.push_target)?;
    let limit = request.limit.clamp(1, 5_000);
    let local_reference = format!("refs/heads/{}", target.local_branch);
    let local_head = resolve_commit_revision(&root, &local_reference)?;
    let tags = resolve_push_tags(
        &root,
        request.push_tags.as_deref().unwrap_or("none"),
        &local_head,
    )?;
    let remote_tracking_oid = target
        .comparison_reference
        .as_deref()
        .map(|reference| resolve_commit_revision(&root, reference))
        .transpose()?;
    let selectors = if let Some(comparison_reference) = target.comparison_reference.as_ref() {
        vec![format!("{comparison_reference}..{local_reference}")]
    } else {
        // A branch without an upstream may still be based on another remote branch.
        // Excluding every commit reachable from the selected remote keeps the preview
        // focused on commits that publication would introduce.
        vec![
            local_reference,
            "--not".to_string(),
            format!("--remotes={}", target.remote),
        ]
    };
    let (commits, has_more) = read_commit_log(&root, selectors, limit, "Git push preview failed")?;
    let branch_protection = branch_protection::evaluate_branch(
        &target.remote_branch,
        &request.branch_protection_rules,
    )?;

    Ok(GitPushPreviewResponse {
        local_branch: target.local_branch,
        local_head,
        remote: target.remote,
        remote_branch: target.remote_branch,
        target_kind: target.target_kind.as_contract(),
        creates_remote_branch: target.creates_remote_branch,
        remote_tracking_oid,
        upstream: target.upstream,
        tags,
        commits,
        has_more,
        branch_protection,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
/// Destination the user explicitly confirmed for a push.
///
/// Only a divergent upstream requires this: the usual same-named destination stays
/// implicit so routine pushes keep their current interaction cost.
pub enum PushTargetChoiceRequest {
    /// Publish the local branch to the same-named remote branch.
    Publish,
    /// Keep using the existing upstream branch, even though its name differs.
    Upstream,
}

/// Rejection for a divergent upstream that no caller confirmed. The message names
/// the command that unblocks a client without a destination picker, because the
/// native macOS push does not offer one yet.
pub(crate) fn push_destination_needs_confirmation(
    local_branch: &str,
    remote: &str,
    upstream: &str,
) -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        format!(
            "Push destination needs confirmation: '{local_branch}' tracks '{upstream}', which has a different name. \
             Run `git push -u {remote} {local_branch}` to publish it under its own name, \
             or confirm the destination in a client that offers the choice."
        ),
    )
}

pub(crate) struct PushOptions<'a> {
    pub(crate) reference: Option<&'a str>,
    pub(crate) force: bool,
    pub(crate) push_tags: Option<&'a str>,
    pub(crate) expected_push: Option<&'a GitPushExpectationRequest>,
    pub(crate) check_submodules: bool,
    pub(crate) push_target: Option<PushTargetChoiceRequest>,
    pub(crate) no_verify: bool,
    pub(crate) branch_protection_rules: &'a [BranchProtectionRule],
}

pub(crate) fn push(root: &str, options: PushOptions<'_>) -> Result<GitCommandResponse, CoreError> {
    let PushOptions {
        reference,
        force,
        push_tags,
        expected_push,
        check_submodules,
        push_target,
        no_verify,
        branch_protection_rules,
    } = options;
    let tag_scope = push_tags.unwrap_or("none");
    let tag_argument = match tag_scope {
        "none" => None,
        "all" => Some("--tags"),
        "reachable" => Some("--follow-tags"),
        _ => {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Unsupported Git push tag scope",
            ))
        }
    };
    // Issue #1272: the effective destination is resolved once, with the caller's
    // confirmed choice, by the same function the preview uses. A reviewed push is
    // therefore compared against exactly the branch the user was shown.
    let target = resolve_push_target(root, reference, push_target)?;
    if target.target_kind == PushTargetKind::Divergent && push_target.is_none() {
        return Err(push_destination_needs_confirmation(
            &target.local_branch,
            &target.remote,
            target.upstream.as_deref().unwrap_or_default(),
        ));
    }
    if let Some(blocked) = branch_protection::check_write(
        &target.remote_branch,
        if force {
            BranchProtectionAction::ForcePush
        } else {
            BranchProtectionAction::DirectPush
        },
        branch_protection_rules,
    )? {
        return Ok(blocked);
    }
    // The destination remote is only known now; its tracking refs join the lease.
    let _remote_lease = operation_lease::OperationLease::acquire(
        root,
        "push",
        &[operation_lease::Claim::Remote(target.remote.clone())],
    )?;
    if let Some(expected_push) = expected_push {
        validate_push_expectation(root, &target, tag_scope, expected_push)?;
    }
    // Only an upstream that was missing or deliberately replaced is repointed after
    // a successful push. Confirming "upstream" keeps the foreign branch name and
    // leaves the user's tracking configuration untouched.
    let should_set_upstream = match target.target_kind {
        PushTargetKind::Tracking => false,
        PushTargetKind::Publish => target.upstream.is_none(),
        PushTargetKind::Divergent => push_target == Some(PushTargetChoiceRequest::Publish),
    };
    // `--porcelain` adds a machine-readable status line per ref, which is how a
    // refused branch is told apart from every other failure (push_rejection.rs).
    let mut arguments = vec!["push".to_string(), "--porcelain".to_string()];
    if no_verify {
        arguments.push("--no-verify".into());
    }
    if check_submodules {
        arguments.push("--recurse-submodules=check".into());
    }
    if force {
        // Bind reviewed pushes to the observed remote OID so an unseen remote update is rejected.
        arguments.push(match expected_push {
            Some(expected) => format!(
                "--force-with-lease=refs/heads/{}:{}",
                target.remote_branch,
                expected.remote_tracking_oid.as_deref().unwrap_or_default()
            ),
            None => "--force-with-lease".into(),
        });
    }
    if expected_push.is_none() {
        if let Some(tag_argument) = tag_argument {
            arguments.push(tag_argument.into());
        }
    }
    let source = expected_push
        .map(|expected| expected.local_head.clone())
        .unwrap_or_else(|| format!("refs/heads/{}", target.local_branch));
    let remote = target.remote;
    let remote_branch = target.remote_branch;
    let local_branch = target.local_branch;
    arguments.extend([
        remote.clone(),
        format!("{source}:refs/heads/{remote_branch}"),
    ]);
    if let Some(expected) = expected_push {
        arguments.extend(
            expected
                .tags
                .iter()
                .map(|tag| format!("{}:{}", tag.object_id, tag.full_name)),
        );
    }
    let mut pushed = execute_git(root, &arguments, None)?;
    push_rejection::classify(&mut pushed, &remote_branch);
    if pushed.exit_code != 0 || !should_set_upstream {
        return Ok(pushed);
    }

    // Configuration is claimed only for the final upstream write, so pushes
    // run alongside unrelated configuration writers until then. The remote
    // branch is already updated, so a lease timeout or cancellation downgrades
    // to the same upstream warning instead of reporting that nothing changed.
    let _config_lease = match operation_lease::OperationLease::acquire(
        root,
        "push",
        &[operation_lease::Claim::Config],
    ) {
        Ok(lease) => lease,
        Err(error) => {
            let details = match error.details {
                Some(details) if !details.is_empty() => format!("{}: {details}", error.message),
                _ => error.message,
            };
            return Ok(push_with_upstream_warning_details(pushed, Some(details)));
        }
    };
    if let Some(configuration) =
        configure_branch_upstream(root, &local_branch, &remote, &remote_branch)?
    {
        return Ok(push_with_upstream_warning(pushed, configuration));
    }
    Ok(pushed)
}

/// Updates the checked-out branch with the remote branch that refused its push,
/// then pushes it again (`git.write` `pushUpdate`).
///
/// It runs under the caller's checkout lease plus the destination remote: Fetch of the push
/// destination alone, a merge or rebase of exactly the fetched commit, then the
/// push. The integration is skipped when the branch already contains that
/// commit, which is how the same request resumes once the user resolved the
/// conflicts of an earlier attempt and the operation completed.
///
/// The lease only orders Lithe's own writers, so Git in a terminal can still
/// switch branches meanwhile; the checkout is checked again right before the
/// integration. Nothing is pushed while paths are unmerged, which also covers
/// an autostash Git could not restore cleanly after a successful integration.
pub(crate) fn push_update(
    root: &str,
    request: &GitWriteRequest,
) -> Result<GitCommandResponse, CoreError> {
    let strategy = match request.mode.as_deref() {
        Some("merge") => "merge",
        // Rebasing would replace commits another repository's unpushed commit
        // records, and that repository's push would then be refused.
        Some("rebase") if request.keep_local_commits => {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Local commits recorded by another repository cannot be rebased",
            ))
        }
        Some("rebase") => "rebase",
        _ => {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Updating before a push requires the merge or rebase strategy",
            ))
        }
    };
    let reference = optional_write_request_reference(root, request)?.ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Updating before a push requires the local branch",
        )
    })?;
    // Read silently: these guards are not commands the user asked for, so they
    // stay out of the console and a refusal comes back as a plain error.
    let branch = local_branch_name(&reference)?;
    if optional_current_branch(root)?.as_deref() != Some(branch.as_str()) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Only the checked-out branch can be updated before a push",
        ));
    }
    if !current_operation(root)?.kind.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Finish or abort the Git operation in progress before pushing",
        ));
    }
    let target = resolve_push_target(root, Some(&reference), request.push_target)?;
    if target.target_kind == PushTargetKind::Divergent && request.push_target.is_none() {
        return Err(push_destination_needs_confirmation(
            &target.local_branch,
            &target.remote,
            target.upstream.as_deref().unwrap_or_default(),
        ));
    }
    if let Some(blocked) = branch_protection::check_write(
        &target.remote_branch,
        BranchProtectionAction::DirectPush,
        &request.branch_protection_rules,
    )? {
        return Ok(blocked);
    }

    // Only the branch the push targets is fetched, into the remote-tracking ref
    // the preview compares against; the forced refspec follows a remote that
    // was rewound, as the default refspec does. No other ref may change: the
    // flags stop tag following and any pruning `fetch.prune` or
    // `fetch.pruneTags` would ask for, so local-only tags stay.
    let _remote_lease = operation_lease::OperationLease::acquire(
        root,
        "pushUpdate",
        &[operation_lease::Claim::Remote(target.remote.clone())],
    )?;
    let tracking = format!("refs/remotes/{}/{}", target.remote, target.remote_branch);
    let fetched = execute_git(
        root,
        &[
            "fetch".into(),
            "--no-tags".into(),
            "--no-prune".into(),
            "--no-prune-tags".into(),
            "--no-write-fetch-head".into(),
            target.remote.clone(),
            format!("+refs/heads/{}:{tracking}", target.remote_branch),
        ],
        None,
    )?;
    if fetched.exit_code != 0 {
        return Ok(fetched);
    }
    let source = resolve_commit_revision(root, &tracking)?;
    let contained = execute_git_readonly(
        root,
        &[
            "merge-base".into(),
            "--is-ancestor".into(),
            source.clone(),
            "HEAD".into(),
        ],
        None,
    )?;
    if contained.exit_code > 1 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not compare the branch with the fetched remote branch",
        )
        .with_details(contained.output));
    }
    // An autostash Git leaves behind as a new entry is the one it failed to
    // restore; the stash tip before integrating tells it apart.
    let mut stash_before = None;
    let mut integrated = None;
    if contained.exit_code == 1 {
        if !request.auto_stash && has_tracked_changes(root)? {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Commit or stash the local changes before updating",
            ));
        }
        let replay = (strategy == "rebase").then_some(Replay {
            boundary: &tracking,
            head: "HEAD",
            recursive: false,
        });
        check_update_paths(root, &branch, &tracking, replay)?;
        if request.auto_stash {
            stash_before = Some(stash_tip(root)?);
        }
        ensure_checkout_unchanged(root, &branch)?;
        // Git's own autostash keeps the stash through a conflict and restores it
        // when the operation is continued or aborted, so no Lithe state has to
        // survive the conflict.
        let mut arguments = vec![strategy.to_string()];
        if strategy == "merge" {
            // Git would title the merge after the full ref; name the remote
            // branch the way `git merge <remote>/<branch>` does, since this
            // commit is pushed for everyone to read. Git honours
            // `--no-overwrite-ignore` only when the merge fast-forwards, so
            // the check above is what keeps a merge commit off ignored files.
            arguments.extend([
                "--no-edit".into(),
                "--no-overwrite-ignore".into(),
                "-m".into(),
                format!(
                    "Merge remote-tracking branch '{}/{}'",
                    target.remote, target.remote_branch
                ),
            ]);
        }
        if request.auto_stash {
            arguments.push("--autostash".into());
        }
        // The tracking ref, not its commit, is what Git names in the conflict
        // markers, so the user resolves against the remote branch rather than a
        // hash. Only a fetch can move it in between, and that brings commits
        // the update should take anyway.
        arguments.push(tracking.clone());
        let mut result = execute_git(root, &arguments, None)?;
        if result.exit_code != 0 {
            let operation = current_operation(root)?;
            if !operation.kind.is_empty() && !operation.conflicted_paths.is_empty() {
                result.push_update = Some(GitPushUpdateResponse {
                    outcome: GitPushUpdateOutcome::Conflicts,
                    operation: Some(operation),
                });
            }
            // The merge or rebase is the result, also when Git refused it
            // before any conflict (to protect an untracked file, say); the
            // state probe above must not replace it.
            result.outcome_authoritative = true;
            return Ok(result);
        }
        integrated = Some(result);
    } else {
        ensure_checkout_unchanged(root, &branch)?;
    }

    let operation = current_operation(root)?;
    if !operation.conflicted_paths.is_empty() {
        let mut stopped = integrated.unwrap_or_else(successful_git_result);
        if let Some(before) = stash_before {
            let after = stash_tip(root)?;
            if let Some(oid) = after.filter(|after| Some(after) != before.as_ref()) {
                stopped.stash_restore = Some(GitStashRestoreResponse {
                    stash_reference: stash_reference_for_oid(root, &oid)?.unwrap_or(oid),
                    conflicted_paths: operation.conflicted_paths.clone(),
                });
            }
        }
        stopped.exit_code = 1;
        stopped.push_update = Some(GitPushUpdateResponse {
            outcome: GitPushUpdateOutcome::UnresolvedConflicts,
            operation: Some(operation),
        });
        stopped.outcome_authoritative = true;
        return Ok(stopped);
    }

    let mut pushed = push(
        root,
        PushOptions {
            reference: Some(&reference),
            force: false,
            push_tags: request.push_tags.as_deref(),
            expected_push: None,
            check_submodules: request.check_submodules,
            push_target: request.push_target,
            no_verify: request.no_verify,
            branch_protection_rules: &request.branch_protection_rules,
        },
    )?;
    if pushed.exit_code == 0 {
        pushed.push_update = Some(GitPushUpdateResponse {
            outcome: GitPushUpdateOutcome::Pushed,
            operation: None,
        });
    }
    Ok(pushed)
}

pub(super) fn current_operation(root: &str) -> Result<GitOperationStateResponse, CoreError> {
    operation_state(GitOperationStateRequest {
        root: root.to_string(),
    })
}

/// Refuses when Git in a terminal switched branches or started an operation
/// after the request was checked, for example during the Fetch, so the remote
/// commits never land on a branch other than the one being pushed.
fn ensure_checkout_unchanged(root: &str, branch: &str) -> Result<(), CoreError> {
    if optional_current_branch(root)?.as_deref() != Some(branch)
        || !current_operation(root)?.kind.is_empty()
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The checked-out branch changed during the update; review and retry",
        ));
    }
    Ok(())
}

/// The stash entry on top, `None` without any.
fn stash_tip(root: &str) -> Result<Option<String>, CoreError> {
    let tip = execute_git_readonly(
        root,
        &[
            "rev-parse".into(),
            "--verify".into(),
            "--quiet".into(),
            "refs/stash".into(),
        ],
        None,
    )?;
    Ok((tip.exit_code == 0).then(|| tip.stdout.trim().to_string()))
}

/// With rename detection off, every raw diff record starts with the
/// old and new modes and names exactly one path.
fn raw_modes(header: &str) -> Result<(&str, &str), CoreError> {
    let failed = || CoreError::new(ErrorCode::ParseFailed, "Invalid Git update diff");
    let mut fields = header
        .strip_prefix(':')
        .ok_or_else(failed)?
        .split_whitespace();
    fields.next().zip(fields.next()).ok_or_else(failed)
}

/// The local commits an integration may replay after checking out the target.
pub(super) struct Replay<'a> {
    pub(super) boundary: &'a str,
    pub(super) head: &'a str,
    pub(super) recursive: bool,
}

/// A commit can write a path a later commit removes. Check every replayed
/// destination, even if neither endpoint tracks it. The capture limit bounds
/// the byte count. One extra commit detects overflow without truncating a
/// safety check, including a range of empty commits.
fn check_replay_paths(
    root: &str,
    replay: Replay<'_>,
    onto: &str,
    checkout: &local_files::Destinations<'_>,
) -> Result<bool, CoreError> {
    let failure = || CoreError::new(ErrorCode::ProcessFailed, "Could not inspect rebase paths");
    // Every merge parent can predate the common fork. Read each edge
    // even if Git will drop the merge rather than recreate it.
    let recreate_merges = !matches!(
        command_config_value(
            root,
            &["--type=bool-or-str", "--get", "rebase.rebaseMerges"]
        )?
        .as_deref(),
        None | Some("false")
    );
    let log = capture_git_with_options(
        root,
        &[
            "log".into(),
            "--format=tformat:commit %H %P".into(),
            "--topo-order".into(),
            "--root".into(),
            "--no-relative".into(),
            "--no-notes".into(),
            "--raw".into(),
            "-r".into(),
            "-t".into(),
            "-z".into(),
            "--no-renames".into(),
            "--no-color".into(),
            "--no-show-signature".into(),
            "--ignore-submodules=none".into(),
            "--diff-merges=separate".into(),
            format!("--max-count={}", history::MAX_LOG_COMMITS + 1),
            format!("{}..{}", replay.boundary, replay.head),
            "--".into(),
        ],
        None,
        true,
    )?;
    if log.exit_code != 0 {
        return Err(failure().with_details(String::from_utf8_lossy(&log.stderr).into_owned()));
    }
    let raw = std::str::from_utf8(&log.stdout).map_err(|_| failure())?;
    let mut entries = raw.split_terminator('\0');
    let mut paths = checkout.for_replay();
    let mut changes = directory_moves::Patches::default();
    let mut patch = directory_moves::Changes::default();
    let mut skipped = directory_moves::Changes::default();
    let mut has_merges = false;
    let mut merge = false;
    let mut last = None;
    let mut count = 0;
    while let Some(header) = entries.next() {
        let header = header.trim_start_matches(['\r', '\n']);
        if header.is_empty() {
            continue;
        }
        if let Some(ids) = header.strip_prefix("commit ") {
            changes.append(std::mem::take(&mut patch));
            let mut ids = ids.split_ascii_whitespace();
            let id = ids.next().ok_or_else(failure)?;
            merge = ids.nth(1).is_some();
            has_merges |= merge;
            // --diff-merges=separate can emit one header per parent.
            if last.replace(id) != Some(id) {
                count += 1;
            }
            if count > history::MAX_LOG_COMMITS {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Too many commits to check before rebasing",
                ));
            }
            continue;
        }
        // Never trim the path or interpret it as a commit marker.
        let (before, mode) = raw_modes(header)?;
        let path = entries
            .next()
            .filter(|path| !path.is_empty())
            .ok_or_else(failure)?;
        // Git can skip a patch already applied and then reverted upstream.
        // Relative to the next patch's original parent this looks like the
        // inverse of the skipped change, even when the tip trees agree.
        // In newest-first order the tip needs no inverse unless its
        // parent edges connect otherwise independent histories.
        if count > 1 || merge {
            skipped.record(mode, before, path, count);
        }
        if merge && !recreate_merges {
            // This edge relates the merge parents but does not itself
            // write files or gitlinks during a flattened replay.
            skipped.record(before, mode, path, count);
            continue;
        }
        if replay.recursive && mode == "160000" {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Cannot rebase with locally recorded submodule modifications",
            ));
        }
        // Keep per-commit tree deletions even when a later patch restores
        // the old directory. Tree records are not file writes themselves.
        patch.record(before, mode, path, count);
        paths.record(before, mode, path);
    }
    changes.append(patch);
    directory_moves::check(
        root,
        replay,
        onto,
        changes,
        skipped,
        has_merges,
        &paths.removed_links,
    )?;
    let paths = paths.checked(root)?;
    let registrations = paths.contains(".gitmodules");
    LocalFiles::Untracked.check(root, paths)?;
    Ok(registrations)
}

/// The same destinations must protect both the parent and its checkouts.
pub(super) struct UpdateTrees {
    pub(super) candidates: Vec<String>,
    pub(super) replays_registrations: bool,
}

/// Protect ignored files wherever the integration may write a path.
/// A merge commit ignores `--no-overwrite-ignore`, a rebase has no such
/// option, and autostash never saves ignored files.
///
/// A rebase first checks out the remote branch, so every path that branch
/// tracks counts, including one a local commit stopped tracking. A merge only
/// writes what its result adds, which leaves such a path alone unless the
/// remote changed it too.
///
/// A merge preview must also account for strategy options: a directory
/// rename can place a new file at a path in neither input tree.
pub(super) fn check_update_paths(
    root: &str,
    branch: &str,
    tracking: &str,
    replay: Option<Replay<'_>>,
) -> Result<UpdateTrees, CoreError> {
    let mut candidates = Vec::new();
    let mut replays_registrations = false;
    if let Some(replay) = replay {
        replays_registrations = check_tree_paths(root, tracking, Some(replay))?;
        candidates.push(tracking.to_string());
    } else {
        let options =
            command_config_value(root, &["--get", &format!("branch.{branch}.mergeOptions")])?
                .unwrap_or_default();
        let preview = merge_result_tree(root, tracking, &options)?;
        if preview.is_none() {
            // Older Git and custom strategies may offer no faithful tree.
            // The incoming tree alone cannot predict relocated additions.
            let top = repository_root(root)?;
            let local = LocalFiles::Ignored.list(&top.to_string_lossy())?;
            if !local.is_empty()
                || command_config_bool(root, "submodule.recurse")?.unwrap_or_default()
            {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Cannot preview this merge over ignored files or recursive submodules",
                )
                .with_details(local.replace('\0', "\n")));
            }
        }
        if preview.is_none() || !options.trim().is_empty() {
            candidates.push(tracking.to_string());
        }
        candidates.extend(preview);
        for tree in &candidates {
            check_tree_paths(root, tree, None)?;
        }
    }
    Ok(UpdateTrees {
        candidates,
        replays_registrations,
    })
}

/// Check the initial tree and any patches applied on top of it. Report
/// whether replay can change the submodule registrations.
pub(super) fn check_tree_paths(
    root: &str,
    tree: &str,
    replay: Option<Replay<'_>>,
) -> Result<bool, CoreError> {
    let added = capture_git_with_options(
        root,
        &[
            "diff-tree".into(),
            "--no-relative".into(),
            "-r".into(),
            "-z".into(),
            "--raw".into(),
            "--abbrev=1".into(),
            "--ignore-submodules=none".into(),
            "--no-renames".into(),
            "--diff-filter=ADT".into(),
            "HEAD".into(),
            tree.to_owned(),
        ],
        None,
        true,
    )?;
    if added.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not list the files the remote branch adds",
        )
        .with_details(String::from_utf8_lossy(&added.stderr).into_owned()));
    }
    let decode_error = |_| {
        CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not decode paths in the update",
        )
    };
    let mut entries = added.stdout.split_inclusive(|&byte| byte == 0);
    let mut destinations = local_files::Destinations::default();
    while let Some(header) = entries.next() {
        let (before, after) = raw_modes(std::str::from_utf8(header).map_err(decode_error)?)?;
        let path = entries
            .next()
            .and_then(|entry| entry.strip_suffix(b"\0"))
            .filter(|path| !path.is_empty())
            .ok_or_else(|| CoreError::new(ErrorCode::ParseFailed, "Missing path in Git update"))?;
        // Ordinary deletions add no destination. Only a deleted gitlink
        // requires the old name to protect a populated checkout.
        if after == "000000" && before != "160000" {
            continue;
        }
        destinations.record(
            before,
            after,
            std::str::from_utf8(path).map_err(decode_error)?,
        );
    }
    let registrations = match replay {
        Some(replay) => check_replay_paths(root, replay, tree, &destinations)?,
        None => false,
    };
    LocalFiles::Ignored.check(root, destinations.checked(root)?)?;
    Ok(registrations)
}

/// Pass simple strategy options to merge-tree as individual arguments.
/// If the selected strategy is different or the value requires Git's
/// shell-style quoting, the default preview is not trustworthy.
fn merge_result_tree(
    root: &str,
    tracking: &str,
    options: &str,
) -> Result<Option<String>, CoreError> {
    let strategy = command_config_value(root, &["--get", "pull.twohead"])?;
    if !matches!(strategy.as_deref(), None | Some("ort")) || options.contains(['\\', '\'', '"']) {
        return Ok(None);
    }
    let mut arguments = vec!["merge-tree".into(), "--write-tree".into()];
    for option in options.split_ascii_whitespace() {
        match option {
            "--ff" | "--no-ff" | "--ff-only" | "--edit" | "--no-edit" | "--stat" | "--no-stat"
            | "-q" | "--quiet" | "-v" | "--verbose" | "--log" | "--no-log" | "--signoff"
            | "--no-signoff" => {}
            value
                if (value.starts_with("-X") && value.len() > 2)
                    || value.starts_with("--strategy-option=") =>
            {
                arguments.push(value.to_owned());
            }
            _ => return Ok(None),
        }
    }
    arguments.extend(["HEAD".into(), tracking.to_owned()]);
    let merged = execute_git_readonly(root, &arguments, None)?;
    // Exit 1 is a merge with conflicts, whose tree comes first all the same;
    // errors exit with other codes or print no tree.
    if merged.exit_code > 1 {
        return Ok(None);
    }
    Ok(merged
        .stdout
        .lines()
        .next()
        .map(str::trim)
        .filter(|tree| !tree.is_empty() && tree.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(String::from))
}

fn push_with_upstream_warning(
    pushed: GitCommandResponse,
    configuration: GitCommandResponse,
) -> GitCommandResponse {
    push_with_upstream_warning_details(pushed, Some(configuration.output))
}

fn push_with_upstream_warning_details(
    mut pushed: GitCommandResponse,
    details: Option<String>,
) -> GitCommandResponse {
    pushed.warnings.push(GitOperationWarning::new(
        "git_upstream_configuration_failed",
        "The push succeeded, but the branch upstream could not be configured",
        details,
    ));
    pushed
}

fn validate_push_expectation(
    root: &str,
    target: &PushTarget,
    tag_scope: &str,
    expected: &GitPushExpectationRequest,
) -> Result<(), CoreError> {
    let local_reference = format!("refs/heads/{}", target.local_branch);
    let local_head = resolve_commit_revision(root, &local_reference)?;
    let remote_tracking_oid = target
        .comparison_reference
        .as_deref()
        .map(|reference| resolve_commit_revision(root, reference))
        .transpose()?;
    let tags = resolve_push_tags(root, tag_scope, &local_head)?;
    let expected_tags = expected
        .tags
        .iter()
        .map(|tag| (&tag.full_name, &tag.object_id))
        .collect::<Vec<_>>();
    let actual_tags = tags
        .iter()
        .map(|tag| (&tag.full_name, &tag.object_id))
        .collect::<Vec<_>>();
    // A reviewed push records the destination relationship too, so a branch that
    // started tracking `main` after the preview cannot slip through the check.
    // `targetKind` is compared only when the caller supplied it: a caller that
    // predates target kinds keeps its previous behaviour instead of being rejected
    // as stale.
    let target_kind_changed = expected
        .target_kind
        .as_ref()
        .is_some_and(|kind| *kind != target.target_kind.as_contract());
    if expected.local_branch != target.local_branch
        || expected.local_head != local_head
        || expected.remote != target.remote
        || expected.remote_branch != target.remote_branch
        || expected.remote_tracking_oid != remote_tracking_oid
        || target_kind_changed
        || expected_tags != actual_tags
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Git push preview is stale; refresh and try again.",
        ));
    }
    Ok(())
}

fn resolve_push_tags(
    root: &str,
    scope: &str,
    local_head: &str,
) -> Result<Vec<GitPushTagResponse>, CoreError> {
    if scope == "none" {
        return Ok(Vec::new());
    }
    if !matches!(scope, "all" | "reachable") {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Unsupported Git push tag scope",
        ));
    }
    let listed = execute_git_readonly(
        root,
        &[
            "for-each-ref".into(),
            "--sort=refname".into(),
            "--format=%(refname)%09%(objectname)%09%(objecttype)%09%(*objectname)".into(),
            "refs/tags".into(),
        ],
        None,
    )?;
    if listed.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Could not inspect Git tags")
                .with_details(listed.output),
        );
    }

    let mut tags = Vec::new();
    for line in listed.stdout.lines() {
        let columns = line.split('\t').collect::<Vec<_>>();
        if columns.len() != 4 || !columns[0].starts_with("refs/tags/") || columns[1].is_empty() {
            return Err(CoreError::new(
                ErrorCode::ParseFailed,
                "Could not decode Git tag metadata",
            ));
        }
        if scope == "reachable" {
            if columns[2] != "tag" || columns[3].is_empty() {
                continue;
            }
            let reachable = execute_git_readonly(
                root,
                &[
                    "merge-base".into(),
                    "--is-ancestor".into(),
                    columns[3].into(),
                    local_head.into(),
                ],
                None,
            )?;
            if reachable.exit_code == 1 {
                continue;
            }
            if reachable.exit_code != 0 {
                return Err(CoreError::new(
                    ErrorCode::ProcessFailed,
                    "Could not inspect Git tag reachability",
                )
                .with_details(reachable.output));
            }
        }
        tags.push(GitPushTagResponse {
            full_name: columns[0].to_string(),
            object_id: columns[1].to_string(),
        });
    }
    Ok(tags)
}

/// Resolves the single destination used by both `pushPreview` and `push`.
///
/// `choice` only matters for a divergent upstream. Keeping the preview and the push
/// on this one function is what lets a reviewed push compare the exact remote
/// branch, tracking OID and lease the user was shown.
fn resolve_push_target(
    root: &str,
    reference: Option<&str>,
    choice: Option<PushTargetChoiceRequest>,
) -> Result<PushTarget, CoreError> {
    let local_branch = match reference {
        Some(reference) => local_branch_name(&validated_reference(Some(reference))?)?,
        None => current_branch(root)?,
    };
    let upstream_lookup = execute_git_readonly(
        root,
        &[
            "rev-parse".into(),
            "--abbrev-ref".into(),
            format!("{local_branch}@{{upstream}}"),
        ],
        None,
    )?;
    let (upstream, upstream_components) = if upstream_lookup.exit_code == 0 {
        let upstream = upstream_lookup.output.trim().to_string();
        let components =
            mutations::remote_branch_components(root, &format!("refs/remotes/{upstream}"))?;
        (Some(upstream), Some(components))
    } else {
        (None, None)
    };

    let branch_push_remote =
        read_git_config_value(root, &format!("branch.{local_branch}.pushRemote"))?;
    let default_push_remote = read_git_config_value(root, "remote.pushDefault")?;
    let branch_remote = read_git_config_value(root, &format!("branch.{local_branch}.remote"))?
        .filter(|remote| remote != ".");
    let remote = branch_push_remote
        .or(default_push_remote)
        .or_else(|| {
            upstream_components
                .as_ref()
                .map(|(remote, _)| remote.clone())
        })
        .or(branch_remote)
        .map(Ok)
        .unwrap_or_else(|| default_push_remote_name(root))?;
    validate_push_component(&remote)?;

    // The upstream only identifies a destination when it lives on the remote this
    // push actually targets. A `pushRemote`/`remote.pushDefault` override therefore
    // falls back to the same-named branch on the selected remote.
    let upstream_branch = upstream_components
        .as_ref()
        .filter(|(upstream_remote, _)| upstream_remote == &remote)
        .map(|(_, branch)| branch.clone());
    let (target_kind, remote_branch, divergent_upstream_branch) = match upstream_branch {
        // Issue #1272: a divergent upstream means pushing would update a different
        // branch, so it is never the implicit destination. The same-named branch is
        // reported while the choice is pending only so a client can describe it;
        // `push` refuses to use it until a choice is confirmed.
        Some(branch) if branch != local_branch => {
            let remote_branch = match choice {
                Some(PushTargetChoiceRequest::Upstream) => branch.clone(),
                Some(PushTargetChoiceRequest::Publish) | None => local_branch.clone(),
            };
            (PushTargetKind::Divergent, remote_branch, Some(branch))
        }
        Some(branch) => (PushTargetKind::Tracking, branch, None),
        None => (PushTargetKind::Publish, local_branch.clone(), None),
    };
    let target_reference = format!("refs/remotes/{remote}/{remote_branch}");
    let comparison_reference = if reference_exists(root, &target_reference)? {
        Some(target_reference)
    } else {
        None
    };

    Ok(PushTarget {
        local_branch,
        remote,
        remote_branch,
        target_kind,
        creates_remote_branch: comparison_reference.is_none(),
        upstream,
        divergent_upstream_branch,
        comparison_reference,
    })
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
/// A branch whose upstream has a different name and therefore needs the user's
/// choice before anything is pushed.
pub struct DivergentPushDestination {
    /// Short name of the local branch being pushed.
    pub local_branch: String,
    /// Remote that both choices target; the upstream lives on it.
    pub remote: String,
    /// Upstream short name such as `origin/release`.
    pub upstream: String,
    /// Branch name of the upstream on `remote`, which may itself contain slashes.
    pub upstream_branch: String,
}

impl DivergentPushDestination {
    /// Remote branch that a confirmed `choice` updates.
    pub(crate) fn remote_branch_for(&self, choice: PushTargetChoiceRequest) -> &str {
        match choice {
            PushTargetChoiceRequest::Publish => &self.local_branch,
            PushTargetChoiceRequest::Upstream => &self.upstream_branch,
        }
    }
}

/// Reports whether pushing `reference` needs a destination choice, using the same
/// resolution as `push` so a plan can ask before it commits anything.
pub(crate) fn divergent_push_destination(
    root: &str,
    reference: &str,
) -> Result<Option<DivergentPushDestination>, CoreError> {
    let target = resolve_push_target(root, Some(reference), None)?;
    Ok(
        match (
            target.target_kind,
            target.upstream,
            target.divergent_upstream_branch,
        ) {
            (PushTargetKind::Divergent, Some(upstream), Some(upstream_branch)) => {
                Some(DivergentPushDestination {
                    local_branch: target.local_branch,
                    remote: target.remote,
                    upstream,
                    upstream_branch,
                })
            }
            _ => None,
        },
    )
}

/// Push destination relationship, mirroring [`GitPushTargetKind`] inside Core.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PushTargetKind {
    /// No upstream on the selected remote; publish to the same-named branch.
    Publish,
    /// Upstream and local branch share a name.
    Tracking,
    /// Upstream branch name differs from the local branch name.
    Divergent,
}

impl PushTargetKind {
    /// Contract representation returned to callers.
    fn as_contract(self) -> GitPushTargetKind {
        match self {
            Self::Publish => GitPushTargetKind::Publish,
            Self::Tracking => GitPushTargetKind::Tracking,
            Self::Divergent => GitPushTargetKind::Divergent,
        }
    }
}

fn reference_exists(root: &str, reference: &str) -> Result<bool, CoreError> {
    let result = execute_git_readonly(
        root,
        &[
            "show-ref".into(),
            "--verify".into(),
            "--quiet".into(),
            reference.to_string(),
        ],
        None,
    )?;
    if result.exit_code > 1 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not inspect Git push destination",
        )
        .with_details(result.output));
    }
    Ok(result.exit_code == 0)
}

fn default_push_remote_name(root: &str) -> Result<String, CoreError> {
    let remotes = execute_git_readonly(root, &["remote".into()], None)?;
    if remotes.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Could not list Git remotes")
                .with_details(remotes.output),
        );
    }
    let remote = remotes
        .output
        .lines()
        .map(str::trim)
        .find(|remote| *remote == "origin")
        .or_else(|| {
            remotes
                .output
                .lines()
                .map(str::trim)
                .find(|remote| !remote.is_empty())
        })
        .ok_or_else(|| CoreError::new(ErrorCode::InvalidRequest, "No Git remote is configured"))?;
    validate_push_component(remote)?;
    Ok(remote.to_string())
}

pub(crate) fn validate_push_component(value: &str) -> Result<(), CoreError> {
    if value.is_empty()
        || value.starts_with('-')
        || value.contains(['\0', '\n', '\r'])
        || value.chars().any(char::is_whitespace)
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git push destination",
        ));
    }
    Ok(())
}

pub(crate) fn publish_branch(
    root: &str,
    name: Option<&str>,
    branch_protection_rules: &[BranchProtectionRule],
) -> Result<GitCommandResponse, CoreError> {
    let name = validated_branch_name(root, name)?;
    if let Some(blocked) = branch_protection::check_write(
        &name,
        BranchProtectionAction::DirectPush,
        branch_protection_rules,
    )? {
        return Ok(blocked);
    }
    match optional_current_branch(root)? {
        Some(current) if current != name => {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Publish the currently checked out branch",
            ));
        }
        Some(_) => {}
        None => {
            let created = execute_git(
                root,
                &["switch".into(), "-c".into(), name.clone(), "HEAD".into()],
                None,
            )?;
            if created.exit_code != 0 {
                return Ok(created);
            }
        }
    }
    execute_git(
        root,
        &[
            "push".into(),
            "--set-upstream".into(),
            "origin".into(),
            name,
        ],
        None,
    )
}
