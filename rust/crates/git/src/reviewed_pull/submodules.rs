//! Protect files below moving gitlinks. The parent's ignore rules and
//! --no-overwrite-ignore do not cover an independent submodule checkout.

use super::*;
use lithe_platform::{paths::invalid_entry_path, Platform};
use std::collections::BTreeMap;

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
            pending.stack.push((child, tip));
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Read Git's registered paths, preserving literal names. A gitlink without
/// a .gitmodules entry does not participate in a recursive update.
fn registered(root: &str, tree: &str) -> Result<BTreeMap<String, String>, CoreError> {
    let spec = format!("{tree}:.gitmodules");
    let mut paths = BTreeMap::new();
    if probe(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ],
        true,
    )?
    .is_none()
    {
        return Ok(paths);
    }
    let args = [
        "config".into(),
        format!("--blob={spec}"),
        "-z".into(),
        "--list".into(),
    ];
    let output = capture_git_with_options(root, &args, None, true)?;
    if output.exit_code != 0 {
        return Err(failed().with_details(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    let config = std::str::from_utf8(&output.stdout).map_err(|_| failed())?;
    for record in config.split_terminator('\0') {
        let Some((key, path)) = record.split_once('\n') else {
            continue;
        };
        if key.starts_with("submodule.") && key.ends_with(".path") {
            paths.insert(path.to_owned(), key.to_owned());
        }
    }
    Ok(paths)
}

/// Ask Git which mapped checkouts are active. Using one literal path at a
/// time avoids parsing Git's quoted names or failing on embedded repositories.
fn children(root: &Path, tip: Option<&str>, pending: &mut Checkouts) -> Result<(), CoreError> {
    let name = root.to_str().ok_or_else(failed)?;
    let current = registered(name, "HEAD")?;
    let target = if let Some(tree) = tip {
        registered(name, tree)?
    } else {
        current.clone()
    };
    if target.len() > MAX_SUBMODULES - pending.discovered {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many submodules to check before updating",
        ));
    }
    pending.discovered += target.len();
    for (path, key) in target {
        if invalid_entry_path(&path, Platform::HOST) {
            return Err(failed());
        }
        let child_tip = if let Some(tree) = tip {
            let entry = records(
                name,
                &["--literal-pathspecs", "ls-tree", "-z", tree, "--", &path],
            )?;
            let Some(rest) = entry.strip_prefix("160000 commit ") else {
                continue;
            };
            Some(rest.split_once('\t').ok_or_else(failed)?.0.to_owned())
        } else {
            None
        };
        if current.get(&path) == Some(&key) {
            let status = records(
                name,
                &["--literal-pathspecs", "submodule", "status", "--", &path],
            )?;
            match status.as_bytes().first() {
                Some(b'-') => continue,
                Some(b' ') => {}
                Some(b'+') => return Err(stale()),
                _ => return Err(failed()),
            }
        }
        enqueue(root, &path, child_tip, pending)?;
    }
    Ok(())
}

/// If Git must first fetch an unseen submodule commit, its destinations
/// cannot be checked. Permit that only without ignored files at risk in
/// this checkout or its populated descendants.
fn unfetched(root: &Path, pending: &mut Checkouts) -> Result<(), CoreError> {
    let name = root.to_str().ok_or_else(failed)?;
    let ignored = execute_git_readonly(name, &push::ignored_query(&[], true), None)?;
    if ignored.exit_code != 0 {
        return Err(failed().with_details(ignored.output));
    }
    if !ignored.stdout.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Fetch the submodule before checking updates over ignored files",
        ));
    }
    children(root, None, pending)
}

pub(super) fn check(root: &str, tree: &str, rebase: bool) -> Result<(), CoreError> {
    let mut pending = Checkouts::default();
    children(&repository_root(root)?, Some(tree), &mut pending)?;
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
        children(&child, Some(&tip), &mut pending)?;
        if probe(root, &["rev-parse", "--verify", "HEAD"], false)?.as_ref() == Some(&tip) {
            continue;
        }
        let mut added = push::paths_added_by(root, &tip)?.into_iter().collect();
        if rebase {
            push::replay_paths(
                root,
                push::Replay {
                    boundary: &tip,
                    head: "HEAD",
                    recursive: true,
                },
                &tip,
                &mut added,
            )?;
        }
        push::check_ignored_paths(root, added)?;
    }
    Ok(())
}
