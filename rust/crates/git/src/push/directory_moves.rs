//! Merge-ort can move a replayed addition to a directory that changed
//! upstream. Its final name need not occur in either tip or in the patch.

use super::*;
use std::collections::BTreeSet;

/// Limit work on deeply nested paths independently of Git's capture limit.
const MAX_PATH_WORK: usize = 32 * 1024 * 1024;

fn failed() -> CoreError {
    CoreError::new(
        ErrorCode::ProcessFailed,
        "Could not inspect directory moves before rebasing",
    )
}

fn capture(root: &str, args: &[String]) -> Result<String, CoreError> {
    let output = capture_git_with_options(root, args, None, true)?;
    if output.exit_code != 0 {
        return Err(failed().with_details(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    String::from_utf8(output.stdout).map_err(|_| failed())
}

fn contains_prefix(paths: &BTreeSet<String>, prefix: &str) -> bool {
    use std::ops::Bound::{Included, Unbounded};
    paths
        .range::<str, _>((Included(prefix), Unbounded))
        .next()
        .is_some_and(|path| path.starts_with(prefix))
}

/// A file can block a directory and a directory can contain a local file.
fn overlaps(paths: &BTreeSet<String>, path: &str) -> bool {
    path.is_empty()
        || paths.contains(path)
        || contains_prefix(paths, &format!("{path}/"))
        || path
            .match_indices('/')
            .any(|(at, _)| paths.contains(&path[..at]))
}

/// Compare the original replay base directly with the actual destination,
/// including histories with several renames or a rewritten upstream. Avoid
/// relying on similarity thresholds or pairing every old and new pathname:
/// a moved directory has a deleted descendant and an added descendant.
/// Only suffixes of replayed writes can collide with local ignored paths.
pub(super) fn check(
    root: &str,
    replay: Replay<'_>,
    onto: &str,
    paths: &BTreeSet<String>,
) -> Result<(), CoreError> {
    if !paths.iter().any(|path| path.contains('/'))
        || command_config_value(
            root,
            &["--type=bool-or-str", "--get", "merge.directoryRenames"],
        )?
        .as_deref()
            == Some("false")
    {
        return Ok(());
    }
    let bases = capture(
        root,
        &[
            "merge-base".into(),
            "--all".into(),
            replay.boundary.into(),
            replay.head.into(),
        ],
    )?;
    let [base] = bases.lines().collect::<Vec<_>>()[..] else {
        return Err(failed());
    };
    let raw = capture(
        root,
        &[
            "diff-tree".into(),
            "-r".into(),
            "-t".into(),
            "-z".into(),
            "--raw".into(),
            "--abbrev=1".into(),
            "--no-renames".into(),
            "--diff-filter=AD".into(),
            base.into(),
            onto.into(),
            "--".into(),
        ],
    )?;
    let mut entries = raw.split_terminator('\0');
    let mut removed = BTreeSet::new();
    let mut added = BTreeSet::new();
    let ignore_case = command_config_bool(root, "core.ignorecase")?.unwrap_or_default();
    let precompose = command_config_bool(root, "core.precomposeunicode")?.unwrap_or_default();
    let key = |path| {
        commits::canonical_comparison_key(
            path,
            lithe_platform::Platform::HOST,
            ignore_case,
            precompose,
        )
    };
    while let Some(status) = entries.next() {
        let path = key(entries.next().ok_or_else(failed)?);
        // -t reports the tree itself. A single file moving out of
        // a directory that still exists cannot relocate its siblings.
        if status.starts_with(":040000 000000 ") {
            removed.insert(path);
        } else if status.starts_with(":000000 ") {
            added.insert(path);
        } else if !status.ends_with(" D") {
            return Err(failed());
        }
    }
    if removed.is_empty() || added.is_empty() {
        return Ok(());
    }
    let mut budget = MAX_PATH_WORK;
    let mut spend = |amount| {
        budget = budget.checked_sub(amount).ok_or_else(failed)?;
        Ok::<_, CoreError>(())
    };
    let mut suffixes = BTreeSet::new();
    for path in paths {
        let path = key(path);
        for (at, _) in path.match_indices('/') {
            spend(path.len())?;
            if removed.contains(&path[..at]) {
                suffixes.insert(path[at + 1..].to_owned());
            }
        }
    }
    if suffixes.is_empty() {
        return Ok(());
    }

    let top = repository_root(root)?;
    // --directory can collapse an ignored child to its parent, losing
    // precisely the suffix needed here. Only expand names after proving a
    // replayed path intersects a potentially moved source directory.
    let ignored = capture(top.to_str().ok_or_else(failed)?, &ignored_query(&[], false))?;
    for path in ignored.split_terminator('\0') {
        let name = key(path.trim_end_matches('/'));
        for start in std::iter::once(0).chain(name.match_indices('/').map(|(at, _)| at + 1)) {
            spend(name.len())?;
            if contains_prefix(&added, &name[..start]) && overlaps(&suffixes, &name[start..]) {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "A directory move could overwrite an ignored file while rebasing",
                )
                .with_details(path.to_owned()));
            }
        }
    }
    Ok(())
}
