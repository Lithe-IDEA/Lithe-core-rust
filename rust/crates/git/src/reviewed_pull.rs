//! Integrate only the fetched history the user reviewed. Both the ordinary
//! Pull dialog and background branch updates keep their original behavior.

mod submodules;

use super::*;
use contracts::GitUpdateTarget;

fn stale() -> CoreError {
    CoreError::new(
        ErrorCode::GitCheckoutChanged,
        "The checkout or its upstream changed after review",
    )
}

/// Only the explicitly optional probes use exit 1 for an absent value.
fn probe(root: &str, args: &[&str], optional: bool) -> Result<Option<String>, CoreError> {
    let mut arguments = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    preserve_metadata_spelling(&mut arguments);
    let arguments = execution_policy::arguments(&arguments);
    let output = capture_git_with_options(root, &arguments, None, true)?;
    // Display replacement characters cannot prove two refs are identical.
    let exact = std::str::from_utf8(&output.stdout).is_ok();
    let result = output.into_command_response(&arguments);
    record_git_invocation(&result);
    match result.exit_code {
        0 if !exact => Err(CoreError::new(
            ErrorCode::ParseFailed,
            "Could not decode the branch update identity",
        )),
        0 => Ok(Some(
            result.stdout.trim_end_matches(['\r', '\n']).to_owned(),
        )),
        1 if optional => Ok(None),
        _ => Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not inspect the branch update",
        )
        .with_details(result.output)),
    }
}

/// Read full reference names without guessing the remote or stripping an
/// ambiguous prefix. Only the display name is abbreviated.
pub(super) fn target(root: &str) -> Result<Option<(GitUpdateTarget, String)>, CoreError> {
    let Some(branch) = probe(root, &["symbolic-ref", "--quiet", "HEAD"], true)? else {
        return Ok(None);
    };
    if !branch.starts_with("refs/heads/") {
        return Ok(None);
    }
    // HEAD can be unborn. A ref filter also matches descendants, so require
    // the exact name and Git's current-branch marker in the same record.
    let refs = probe(
        root,
        &[
            "for-each-ref",
            "--format=%(HEAD)%00%(refname)%00%(objectname)%00%(upstream)%00%(upstream:short)%00%(upstream:remotename)%00%(upstream:remoteref)",
            "--count=1",
            "--",
            &branch,
        ],
        false,
    )?
    .unwrap_or_default();
    let record = refs.split('\0').collect::<Vec<_>>();
    let ["*", current, head, upstream, short, remote, source] = record.as_slice() else {
        return Ok(None);
    };
    // Different remotes or source branches can populate one tracking
    // ref. The cache name alone does not say what the user fetched.
    if *current != branch || upstream.is_empty() || remote.is_empty() || source.is_empty() {
        return Ok(None);
    }
    // Even a fully qualified name passed to rev-parse can resolve to
    // refs/tags/<name> after pruning. Compare the actual ref before
    // peeling any annotated object by its immutable ID.
    let record = probe(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(objecttype)",
            "--count=1",
            "--",
            upstream,
        ],
        false,
    )?
    .unwrap_or_default();
    let fields = record.split('\0').collect::<Vec<_>>();
    let [name, oid, kind] = fields.as_slice() else {
        return Ok(None);
    };
    if name != upstream {
        return Ok(None);
    }
    let upstream_head = if *kind == "commit" {
        (*oid).to_owned()
    } else if let Some(commit) = probe(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{oid}^{{commit}}"),
        ],
        true,
    )? {
        commit
    } else {
        return Ok(None);
    };
    Ok(Some((
        GitUpdateTarget {
            branch,
            head: (*head).to_owned(),
            upstream: (*upstream).to_owned(),
            upstream_head,
            upstream_remote: (*remote).to_owned(),
            upstream_source_ref: (*source).to_owned(),
        },
        (*short).to_owned(),
    )))
}

fn verify(root: &str, expected: &GitUpdateTarget) -> Result<(), CoreError> {
    if !matches!(target(root)?, Some((actual, _)) if actual == *expected) {
        return Err(stale());
    }
    Ok(())
}

/// Git pull drops an old upstream tip from the replay range only when
/// that fork is no longer an ancestor of the fetched commit. Passing the
/// new tip straight to rebase would restore patches removed upstream.
fn replay_boundary(root: &str, expected: &GitUpdateTarget) -> Result<String, CoreError> {
    let fork = probe(
        root,
        &[
            "merge-base",
            "--fork-point",
            // Ask Git for the upstream reflog, even when a tag makes
            // the full spelling of the actual upstream ambiguous.
            "@{upstream}",
            &expected.head,
        ],
        true,
    )?;
    if let Some(fork) = fork {
        if !ancestor(root, &fork, &expected.upstream_head)? {
            return Ok(fork);
        }
    }
    Ok(expected.upstream_head.clone())
}

fn ancestor(root: &str, before: &str, after: &str) -> Result<bool, CoreError> {
    Ok(probe(root, &["merge-base", "--is-ancestor", before, after], true)?.is_some())
}

/// Translate the explicit pull strategy into local Git arguments. A
/// fast-forward rebase uses merge, but still rebases populated submodules.
fn arguments(
    root: &str,
    tip: &str,
    mode: &str,
    boundary: Option<String>,
) -> Result<Vec<String>, CoreError> {
    if let Some(boundary) = boundary {
        return Ok(vec![
            "rebase".into(),
            "--no-autostash".into(),
            "--onto".into(),
            tip.to_owned(),
            boundary,
        ]);
    }
    let mut args = vec![
        "merge".into(),
        "--no-edit".into(),
        "--no-autostash".into(),
        "--no-overwrite-ignore".into(),
    ];
    if mode == "merge" {
        // An explicit --no-rebase overrides pull.ff=only. Omission leaves
        // merge.ff and the branch's own mergeOptions in effect.
        let ff = command_config_value(root, &["--type=bool-or-str", "--get", "pull.ff"])?;
        match ff.as_deref() {
            Some("false") => args.push("--no-ff".into()),
            Some("true" | "only") => args.push("--ff".into()),
            None => {}
            Some(_) => {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Invalid pull.ff setting",
                ))
            }
        }
    } else {
        args.push("--ff-only".into());
    }
    args.push(tip.to_owned());
    Ok(args)
}

/// Runs under the checkout, branch, tracking and configuration leases.
/// Only values already compared to Git's own snapshot reach a command.
pub(super) fn integrate(
    root: &str,
    request: &GitWriteRequest,
) -> Result<GitCommandResponse, CoreError> {
    let (Some(expected), Some(mode @ ("ffOnly" | "merge" | "rebase"))) =
        (request.expected_update.as_ref(), request.mode.as_deref())
    else {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "A reviewed update requires a target and strategy",
        ));
    };
    if request.auto_stash
        || request.git_reference.is_some()
        || request.reference.is_some()
        || request.remote.is_some()
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Reviewed updates use the fetched upstream without auto-stash",
        ));
    }
    verify(root, expected)?;
    let branch = local_branch_name(&expected.branch)?;
    let recursive = command_config_bool(root, "submodule.recurse")?.unwrap_or_default();
    let tip = &expected.upstream_head;
    let boundary = if mode == "rebase" && !ancestor(root, &expected.head, tip)? {
        Some(replay_boundary(root, expected)?)
    } else {
        None
    };
    let replay = boundary.as_deref().map(|boundary| push::Replay {
        boundary,
        head: &expected.head,
        recursive,
    });
    let checkout_trees = push::check_update_paths(root, &branch, tip, replay)?;
    if recursive {
        submodules::check(root, &checkout_trees, mode == "rebase")?;
    }
    let args = arguments(root, tip, mode, boundary)?;
    // External Git clients do not share the lease. Repeat the comparisons
    // after any costly history and file inspection, then use only frozen IDs.
    if has_tracked_changes(root)? || !push::current_operation(root)?.kind.is_empty() {
        return Err(stale());
    }
    verify(root, expected)?;
    if probe(root, &["symbolic-ref", "--quiet", "HEAD"], true)?.as_deref() != Some(&expected.branch)
    {
        return Err(stale());
    }
    // Only the reviewed local branch is covered by this write. A user's
    // rebase.updateRefs=true would also move branches on replayed commits.
    // Use a temporary setting that older Git versions understand as well.
    let run = |mut args: Vec<String>| {
        if mode == "rebase" {
            args.splice(0..0, ["-c".into(), "rebase.updateRefs=false".into()]);
        }
        execute_git(root, &args, None)
    };
    let result = run(args)?;
    if result.exit_code != 0 || !recursive {
        return Ok(result);
    }
    let action = if mode == "rebase" {
        "--rebase"
    } else {
        "--checkout"
    };
    run(vec![
        "submodule".into(),
        "update".into(),
        "--recursive".into(),
        action.into(),
    ])
}
