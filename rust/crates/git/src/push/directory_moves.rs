//! Merge-ort can move an addition on either side into a directory
//! renamed on the other. The new name can be absent from both trees.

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

/// With rename detection disabled, a possible directory move has a
/// deleted tree and an added file. A lone file leaving a directory
/// that still exists cannot move its siblings.
#[derive(Default)]
pub(super) struct Changes<'a> {
    // The log is newest first. Keep the oldest removal of a tree and
    // the newest addition of a file, so we can tell whether any of
    // those additions could follow a skipped patch on a linear branch.
    removed: BTreeMap<String, usize>,
    added: BTreeMap<&'a str, usize>,
}

impl<'a> Changes<'a> {
    pub(super) fn record(&mut self, before: &str, after: &str, path: &'a str, position: usize) {
        match (before, after) {
            ("040000", "000000") => {
                self.removed.insert(key(path), position);
            }
            ("000000", mode) if mode != "040000" => {
                self.added.entry(path).or_insert(position);
            }
            _ => {}
        }
    }
}

/// Each replayed commit has its own diff. A patch that only restores
/// a pointer cannot supply a destination for another patch's deletion.
/// Keep its additions on the other side of a potential upstream move.
#[derive(Default)]
pub(super) struct Patches<'a> {
    all: Changes<'a>,
    moves: Changes<'a>,
}

impl<'a> Patches<'a> {
    pub(super) fn append(&mut self, patch: Changes<'a>) {
        if !patch.removed.is_empty() && !patch.added.is_empty() {
            self.moves.added.extend(&patch.added);
            self.moves
                .removed
                .extend(patch.removed.iter().map(|(dir, &pos)| (dir.clone(), pos)));
        }
        for (path, position) in patch.added {
            self.all.added.entry(path).or_insert(position);
        }
        self.all.removed.extend(patch.removed);
    }
}

/// Compare the original replay base directly with the actual destination,
/// including histories with several renames or a rewritten upstream.
/// The replay side includes additions and tree removals from every patch.
pub(super) fn check(
    root: &str,
    replay: Replay<'_>,
    onto: &str,
    patches: Patches<'_>,
    skipped: Changes<'_>,
    has_merges: bool,
    removed_links: &BTreeSet<&str>,
) -> Result<(), CoreError> {
    let Patches {
        all: patches,
        moves,
    } = patches;
    if patches.added.is_empty()
        || (patches.removed.is_empty() && !patches.added.keys().any(|path| path.contains('/')))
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
            "--ignore-submodules=none".into(),
            "--diff-filter=AD".into(),
            base.into(),
            onto.into(),
            "--".into(),
        ],
    )?;
    let mut entries = raw.split_terminator('\0');
    let mut upstream = skipped;
    // When two local histories meet, a patch can replay on top of a
    // sibling patch or a parent that forked before the shared base.
    // Include both directions of those edges in the possible baseline.
    if has_merges {
        upstream.added.extend(&patches.added);
        upstream
            .removed
            .extend(patches.removed.iter().map(|(dir, &pos)| (dir.clone(), pos)));
    }
    while let Some(status) = entries.next() {
        let path = entries.next().ok_or_else(failed)?;
        if !status.ends_with(" D") && !status.ends_with(" A") {
            return Err(failed());
        }
        let (before, after) = raw_modes(status)?;
        // The new base precedes every replayed patch.
        upstream.record(before, after, path, usize::MAX);
    }
    let mut budget = MAX_PATH_WORK;
    let mut spend = |amount| {
        budget = budget.checked_sub(amount).ok_or_else(|| {
            CoreError::new(
                ErrorCode::InvalidRequest,
                "Too many possible directory moves to check safely before rebasing",
            )
        })?;
        Ok::<_, CoreError>(())
    };
    let mut checks = Vec::new();
    // Recreating or flattening a merge can combine changes across
    // parent edges. Only a linear replay has fixed patch boundaries.
    let local_moves = if has_merges { &patches } else { &moves };
    for (moved, other, ordered) in [
        (&upstream, &patches, !has_merges),
        (local_moves, &upstream, false),
    ] {
        if moved.removed.is_empty() || moved.added.is_empty() {
            continue;
        }
        let mut suffixes = BTreeMap::<String, BTreeSet<(&str, &str)>>::new();
        for (&path, &added_at) in &other.added {
            for (at, _) in path.match_indices('/') {
                spend(path.len())?;
                if let Some(&removed_at) = moved.removed.get(&key(&path[..at])) {
                    // A skipped patch cannot relocate its own additions
                    // or the additions of an earlier patch.
                    if ordered && removed_at <= added_at {
                        continue;
                    }
                    let rest = &path[at + 1..];
                    suffixes
                        .entry(key(rest))
                        .or_default()
                        .insert((&path[..=at], rest));
                }
            }
        }
        if suffixes.is_empty() {
            continue;
        }
        // Git strips matching trailing directories when inferring a
        // rename. Both src/file -> file and src/nest/file -> nest/file
        // can move src/note to the root, but src/file -> dest/file cannot.
        let mut lifted = BTreeSet::new();
        for dir in moved.removed.keys() {
            for (at, _) in dir.match_indices('/') {
                spend(dir.len())?;
                lifted.insert(&dir[at + 1..]);
            }
        }
        let mut destinations = BTreeMap::<String, BTreeSet<&str>>::new();
        for &path in moved.added.keys() {
            let to_root = path
                .rsplit_once('/')
                .is_none_or(|(parent, _)| lifted.contains(key(parent).as_str()));
            for start in starts(path).filter(|&at| at != 0 || to_root) {
                spend(path.len())?;
                let prefix = &path[..start];
                destinations.entry(key(prefix)).or_default().insert(prefix);
            }
        }
        checks.push((suffixes, destinations));
    }
    if checks.is_empty() {
        return Ok(());
    }

    let top = repository_root(root)?;
    // --directory can collapse a local child to its parent, losing
    // precisely the suffix needed here. Expand once for both directions
    // and only when a write intersects a potentially moved directory.
    let local = capture(
        top.to_str().ok_or_else(failed)?,
        &LocalFiles::Untracked.query(&[], false),
    )?;
    let mut candidates = BTreeSet::new();
    for (suffixes, destinations) in checks {
        // The index still hides the contents of a gitlink even when
        // checkout or an earlier patch will remove the pointer.
        let untracked = local.split_terminator('\0').map(|path| (path, false));
        let links = removed_links.iter().map(|&path| (path, true));
        for (path, checkout) in untracked.chain(links) {
            let directory = checkout || path.ends_with('/');
            let path = path.trim_end_matches('/');
            spend(path.len().saturating_mul(starts(path).count()))?;
            let mut checked = false;
            let mut consider = |destination: &str, &(source, suffix): &(&str, &str)| {
                spend(destination.len() + suffix.len())?;
                if checkout {
                    // A tree removed and recreated around the very same
                    // pointer does not relocate it. Direct writes are
                    // checked independently by Destinations.
                    if !checked && destination != source {
                        local_files::require_empty_checkout(&top, path)?;
                        checked = true;
                    }
                } else {
                    candidates.insert(format!("{destination}{suffix}"));
                }
                Ok::<_, CoreError>(())
            };
            // Git reports only the root of an untracked nested repository.
            // Include destinations at or inside either kind of directory,
            // without confusing a sibling such as dep2 with dep.
            if directory {
                let root = key(path);
                let prefix = format!("{root}/");
                let nested = destinations
                    .range(prefix.clone()..)
                    .take_while(|(name, _)| name.starts_with(&prefix))
                    .map(|(_, prefixes)| prefixes);
                for destination in destinations.get(&root).into_iter().chain(nested).flatten() {
                    for suffix in suffixes.values().flatten() {
                        consider(destination, suffix)?;
                    }
                }
            }
            for start in starts(path) {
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
                        consider(destination, suffix)?;
                    }
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    LocalFiles::Untracked.check(root, candidates)
}
