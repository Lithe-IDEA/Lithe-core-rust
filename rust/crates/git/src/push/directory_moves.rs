//! Merge-ort can move a replayed addition to a directory that changed
//! upstream. Its final name need not occur in either tip or in the patch.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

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

/// Directory moves can change the casing of any component independently
/// of core.ignorecase. Fold only to find candidates, then check the actual
/// destination spelling on the workspace filesystem.
fn key(path: &str) -> String {
    commits::canonical_comparison_key(path, lithe_platform::Platform::HOST, true, true)
        .to_uppercase()
}

fn starts(path: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(path.match_indices('/').map(|(at, _)| at + 1))
}

/// Compare the original replay base directly with the actual destination,
/// including histories with several renames or a rewritten upstream. Avoid
/// relying on similarity thresholds or pairing every old and new pathname:
/// a moved directory has a deleted descendant and an added descendant.
/// Only suffixes of replayed writes can collide with local untracked paths.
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
            "--no-relative".into(),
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
    let mut added = Vec::new();
    while let Some(status) = entries.next() {
        let path = entries.next().ok_or_else(failed)?;
        // -t reports the tree itself. A single file moving out of
        // a directory that still exists cannot relocate its siblings.
        if status.starts_with(":040000 000000 ") {
            removed.insert(key(path));
        } else if status.starts_with(":000000 ") {
            added.push(path);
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
    let mut suffixes = BTreeMap::<String, BTreeSet<&str>>::new();
    for path in paths {
        for (at, _) in path.match_indices('/') {
            spend(path.len())?;
            if removed.contains(&key(&path[..at])) {
                let rest = &path[at + 1..];
                suffixes.entry(key(rest)).or_default().insert(rest);
            }
        }
    }
    if suffixes.is_empty() {
        return Ok(());
    }

    let mut destinations = BTreeMap::<String, BTreeSet<&str>>::new();
    for path in added {
        for start in starts(path) {
            spend(path.len())?;
            let prefix = &path[..start];
            destinations.entry(key(prefix)).or_default().insert(prefix);
        }
    }

    let top = repository_root(root)?;
    // --directory can collapse a local child to its parent, losing
    // precisely the suffix needed here. Expand only when a replayed
    // write intersects a potentially moved source directory.
    let local = capture(
        top.to_str().ok_or_else(failed)?,
        &LocalFiles::Untracked.query(&[], false),
    )?;
    let mut candidates = BTreeSet::new();
    for path in local.split_terminator('\0') {
        let path = path.trim_end_matches('/');
        for start in starts(path) {
            spend(path.len())?;
            let Some(prefixes) = destinations.get(&key(&path[..start])) else {
                continue;
            };
            // A file can block a directory, and a directory can contain
            // a local file. Look up only the overlapping suffixes.
            let rest = key(&path[start..]);
            let ancestors = rest
                .match_indices('/')
                .map(|(at, _)| at)
                .chain([rest.len()])
                .filter_map(|at| suffixes.get(&rest[..at]));
            let prefix = format!("{rest}/");
            let children = suffixes
                .range(prefix.clone()..)
                .take_while(|(name, _)| name.starts_with(&prefix))
                .map(|(_, paths)| paths);
            for suffix in ancestors.chain(children).flatten() {
                for destination in prefixes {
                    spend(destination.len() + suffix.len())?;
                    candidates.insert(format!("{destination}{suffix}"));
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    LocalFiles::Untracked.check(root, candidates)
}
