//! Protect files below moving gitlinks. The parent's ignore rules and
//! --no-overwrite-ignore do not cover an independent submodule checkout.

use super::*;
use std::collections::BTreeSet;

fn failed() -> CoreError {
    CoreError::new(
        ErrorCode::ProcessFailed,
        "Could not inspect submodule update paths",
    )
}

/// Read NUL-delimited names without losing bytes on the way to the workspace.
fn records(root: &str, args: &[&str]) -> Result<String, CoreError> {
    let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let result = capture_git_with_options(root, &args, None, true)?;
    if result.exit_code != 0 {
        return Err(failed().with_details(String::from_utf8_lossy(&result.stderr).into_owned()));
    }
    String::from_utf8(result.stdout).map_err(|_| failed())
}

// Match the workspace repository limit. Do not silently truncate a check.
const MAX_SUBMODULES: usize = 10_000;

#[derive(Default)]
struct Checkouts {
    stack: Vec<(PathBuf, Option<String>)>,
    discovered: usize,
}

/// A normal recursive update does not initialize absent checkouts. Never
/// follow an incoming path through a link into an unrelated repository.
fn enqueue(
    root: &Path,
    path: &str,
    tip: Option<String>,
    pending: &mut Checkouts,
) -> Result<(), CoreError> {
    let mut child = root.to_owned();
    for part in path.split('/') {
        if part.contains('\\')
            || !matches!(
                Path::new(part).components().next(),
                Some(std::path::Component::Normal(_))
            )
        {
            return Err(failed());
        }
        child.push(part);
        match fs::symlink_metadata(&child) {
            Ok(info) if info.file_type().is_symlink() => return Err(failed()),
            Ok(info) if info.is_dir() => {}
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
    match fs::symlink_metadata(child.join(".git")) {
        Ok(info) if info.file_type().is_symlink() => Err(failed()),
        Ok(_) => {
            if pending.discovered >= MAX_SUBMODULES {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Too many submodules to check before updating",
                ));
            }
            pending.discovered += 1;
            pending.stack.push((child, tip));
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Collect only the changed gitlinks and paths added by a direct checkout.
/// The top-level integration checks its own merge/replay paths separately.
fn changes(root: &Path, tip: &str, pending: &mut Checkouts) -> Result<BTreeSet<String>, CoreError> {
    let raw = records(
        root.to_str().ok_or_else(failed)?,
        &[
            "diff-tree",
            "-r",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--ignore-submodules=none",
            "-z",
            "HEAD",
            tip,
            "--",
        ],
    )?;
    let mut fields = raw.split_terminator('\0');
    let mut added = BTreeSet::new();
    while let Some(header) = fields.next() {
        let mut values = header
            .strip_prefix(':')
            .ok_or_else(failed)?
            .split_whitespace();
        let old = values.next().ok_or_else(failed)?;
        let new = values.next().ok_or_else(failed)?;
        let id = values.nth(1).ok_or_else(failed)?;
        let path = fields
            .next()
            .filter(|path| !path.is_empty())
            .ok_or_else(failed)?;
        if new == "160000" {
            enqueue(root, path, Some(id.to_owned()), pending)?;
        }
        if old == "000000" {
            added.insert(path.to_owned());
        }
    }
    Ok(added)
}

/// If Git must first fetch an unseen submodule commit, its destinations
/// cannot be checked. Permit that only without ignored files at risk in
/// this checkout or its populated descendants.
fn unfetched(root: &Path, pending: &mut Checkouts) -> Result<(), CoreError> {
    let name = root.to_str().ok_or_else(failed)?;
    let ignored = execute_git_readonly(name, &push::ignored_query(&[]), None)?;
    if ignored.exit_code != 0 {
        return Err(failed().with_details(ignored.output));
    }
    if !ignored.stdout.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Fetch the submodule before checking updates over ignored files",
        ));
    }
    let index = records(name, &["ls-files", "--stage", "-z"])?;
    for path in repository::parse_tracked_gitlinks(&index) {
        enqueue(root, &path, None, pending)?;
    }
    Ok(())
}

pub(super) fn check(root: &str, tip: &str, rebase: bool) -> Result<(), CoreError> {
    let top_level = repository_root(root)?;
    // Even an unchanged gitlink can move a checkout whose drift is hidden
    // by submodule.<name>.ignore=all. Match Git's recursive view first.
    let status = records(
        top_level.to_str().ok_or_else(failed)?,
        &["submodule", "status", "--recursive"],
    )?;
    if status.lines().any(|line| !line.starts_with([' ', '-'])) {
        return Err(stale());
    }
    let mut pending = Checkouts::default();
    changes(&top_level, tip, &mut pending)?;
    while let Some((child, target)) = pending.stack.pop() {
        lithe_protocol::cancellation::check()?;
        let root = child.to_str().ok_or_else(failed)?;
        let tip = match target {
            Some(id) => probe(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    "--end-of-options",
                    &format!("{id}^{{commit}}"),
                ],
                true,
            )?,
            None => None,
        };
        let Some(tip) = tip else {
            unfetched(&child, &mut pending)?;
            continue;
        };
        let mut added = changes(&child, &tip, &mut pending)?;
        if rebase {
            push::replay_paths(
                root,
                push::Replay {
                    boundary: &tip,
                    head: "HEAD",
                    recursive: true,
                },
                &mut added,
            )?;
        }
        push::check_ignored_paths(root, added)?;
    }
    Ok(())
}
