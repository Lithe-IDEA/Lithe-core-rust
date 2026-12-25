//! Protect files below moving gitlinks. The parent's ignore rules and
//! --no-overwrite-ignore do not cover an independent submodule checkout.

use super::*;
use lithe_platform::{paths::invalid_entry_path, Platform};
use std::collections::{BTreeMap, BTreeSet};

fn failed() -> CoreError {
    CoreError::new(
        ErrorCode::ProcessFailed,
        "Could not inspect submodule update paths",
    )
}

/// Read NUL-delimited names without losing bytes on the way to the workspace.
fn records(root: &str, args: &[&str]) -> Result<String, CoreError> {
    let mut args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    preserve_metadata_spelling(&mut args);
    let result = capture_git_with_options(root, &args, None, true)?;
    if result.exit_code != 0 {
        return Err(failed().with_details(String::from_utf8_lossy(&result.stderr).into_owned()));
    }
    String::from_utf8(result.stdout).map_err(|_| failed())
}

// Match the workspace repository limit. Do not silently truncate a check.
const MAX_SUBMODULES: usize = 10_000;

struct Checkout {
    path: PathBuf,
    head: String,
    tip: Option<String>,
}

#[derive(Default)]
struct Checkouts {
    stack: Vec<Checkout>,
    discovered: usize,
}

/// A normal recursive update does not initialize absent checkouts. Never
/// follow an incoming path through a link into an unrelated repository.
fn checkout(root: &Path, path: &str) -> Result<Option<PathBuf>, CoreError> {
    let mut child = root.to_owned();
    for part in path.split('/') {
        child.push(part);
        match fs::symlink_metadata(&child) {
            Ok(info) if info.file_type().is_symlink() => return Err(failed()),
            Ok(info) if info.is_dir() => {}
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
    }
    match fs::symlink_metadata(child.join(".git")) {
        Ok(info) if info.file_type().is_symlink() => Err(failed()),
        Ok(_) => Ok(Some(child)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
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
    let output = capture_explicit_config(root, &args)?;
    if output.exit_code != 0 {
        return Err(failed().with_details(String::from_utf8_lossy(&output.stderr).into_owned()));
    }
    let config = std::str::from_utf8(&output.stdout).map_err(|_| failed())?;
    for record in config.split_terminator('\0') {
        let Some((key, path)) = record.split_once('\n') else {
            continue;
        };
        if let Some(section) = key
            .strip_suffix(".path")
            .filter(|s| s.starts_with("submodule."))
        {
            paths.insert(path.to_owned(), section.to_owned());
        }
    }
    Ok(paths)
}

/// Registration alone is not an index entry. Look up the recorded commit
/// independently of the module name, which can change at the same path.
fn recorded(root: &str, path: &str) -> Result<Option<String>, CoreError> {
    let entries = records(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            path,
        ],
    )?;
    for entry in entries.split_terminator('\0') {
        let (metadata, name) = entry.split_once('\t').ok_or_else(failed)?;
        if name == path {
            let Some(rest) = metadata.strip_prefix("160000 ") else {
                return Ok(None);
            };
            return Ok(Some(rest.strip_suffix(" 0").ok_or_else(stale)?.to_owned()));
        }
    }
    Ok(None)
}

/// Let Git on the execution host match the complete list. Splitting it
/// across commands would change the meaning of exclusion pathspecs.
fn selected_paths<'a>(
    root: &str,
    target: &'a BTreeMap<String, String>,
) -> Result<Option<BTreeSet<&'a str>>, CoreError> {
    let Some(patterns) = command_config_value(root, &["--get-all", "submodule.active"])? else {
        return Ok(None);
    };
    if patterns.len() >= LS_FILES_PATHSPEC_BUDGET {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Submodule activity patterns exceed the pathspec limit",
        ));
    }
    let mut args = vec![
        "ls-files".into(),
        "--no-recurse-submodules".into(),
        "--cached".into(),
        "-z".into(),
        "--".into(),
    ];
    args.extend(patterns.split('\0').map(str::to_owned));
    preserve_metadata_spelling(&mut args);
    let max_path = target.keys().map(String::len).max().unwrap_or_default();
    let mut matches = BTreeSet::new();
    file_context::visit_index_paths(root, &args, max_path, |bytes| {
        if let Ok(name) = std::str::from_utf8(bytes) {
            if let Some((path, _)) = target.get_key_value(name) {
                matches.insert(path.as_str());
            }
        }
    })?;
    // A checkout can change .gitattributes before the submodule command
    // runs. A negative attribute match in today's index cannot exclude it.
    if patterns
        .split('\0')
        .any(|pattern| pattern.starts_with(":(") && pattern.contains("attr:"))
    {
        matches.extend(target.keys().map(String::as_str));
    }
    Ok(Some(matches))
}

/// A new mapping cannot inherit a disabled state from the previous name.
fn children(
    root: &Path,
    tip: Option<&str>,
    replays_registrations: bool,
    pending: &mut Checkouts,
) -> Result<(), CoreError> {
    let name = root.to_str().ok_or_else(failed)?;
    let (current, mut target) = if let Some(tree) = tip {
        (registered(name, "HEAD")?, registered(name, tree)?)
    } else {
        // An unseen tree can register a previously inactive or unnamed
        // gitlink. The parent's ls-files --others never enters one.
        let mut links = BTreeMap::new();
        let entries = records(name, &["ls-files", "--stage", "-z"])?;
        for entry in entries.split_terminator('\0') {
            if entry.starts_with("160000 ") {
                let (_, path) = entry.split_once('\t').ok_or_else(failed)?;
                links.insert(path.to_owned(), String::new());
            }
        }
        (BTreeMap::new(), links)
    };
    if replays_registrations {
        // A local commit can restore a registration without changing the
        // gitlink. Its destination is still the link in the incoming tree.
        for (path, key) in &current {
            target.entry(path.clone()).or_insert_with(|| key.clone());
        }
    }
    if target.len() > MAX_SUBMODULES - pending.discovered {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many submodules to check before updating",
        ));
    }
    pending.discovered += target.len();
    let selected = std::cell::LazyCell::new(|| selected_paths(name, &target));
    let active = |key: &str, path: &str, indexed: bool| -> Result<bool, CoreError> {
        if let Some(value) = command_config_bool(name, &format!("{key}.active"))? {
            return Ok(value);
        }
        if let Some(paths) = selected.as_ref().map_err(Clone::clone)? {
            // The old index cannot rule out a match for a first gitlink.
            return Ok(!indexed || paths.contains(path));
        }
        Ok(command_config_value(name, &["--get", &format!("{key}.url")])?.is_some())
    };
    for (path, key) in &target {
        if invalid_entry_path(path, Platform::HOST) {
            return Err(failed());
        }
        let child_tip = if let Some(tree) = tip {
            let entry = records(
                name,
                &["--literal-pathspecs", "ls-tree", "-z", tree, "--", path],
            )?;
            let Some(rest) = entry.strip_prefix("160000 commit ") else {
                continue;
            };
            Some(rest.split_once('\t').ok_or_else(failed)?.0.to_owned())
        } else {
            None
        };
        let Some(child) = checkout(root, path)? else {
            continue;
        };
        let indexed = recorded(name, path)?;
        let unchanged = indexed.is_some() && current.get(path) == Some(key);
        if tip.is_some()
            && (unchanged || !replays_registrations)
            && !active(key, path, indexed.is_some())?
        {
            continue;
        }
        let head = probe(
            child.to_str().ok_or_else(failed)?,
            &["rev-parse", "--verify", "HEAD"],
            false,
        )?
        .ok_or_else(failed)?;
        // A first gitlink must not repoint an existing repository either.
        if indexed.as_ref().or(child_tip.as_ref()) != Some(&head) {
            return Err(stale());
        }
        pending.stack.push(Checkout {
            path: child,
            head,
            tip: child_tip,
        });
    }
    Ok(())
}

/// If Git must first fetch an unseen submodule commit, its destinations
/// cannot be checked. Permit that only without ignored files at risk in
/// this checkout or its populated descendants.
fn unfetched(root: &Path, rebase: bool, pending: &mut Checkouts) -> Result<(), CoreError> {
    let name = root.to_str().ok_or_else(failed)?;
    let files = if rebase {
        push::LocalFiles::Untracked
    } else {
        push::LocalFiles::Ignored
    };
    if !files.list(name)?.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Fetch the submodule before checking updates over untracked or ignored files",
        ));
    }
    children(root, None, false, pending)
}

pub(super) fn check(root: &str, trees: &push::UpdateTrees, rebase: bool) -> Result<(), CoreError> {
    let mut pending = Checkouts::default();
    let top = repository_root(root)?;
    for tree in &trees.candidates {
        children(&top, Some(tree), trees.replays_registrations, &mut pending)?;
    }
    while let Some(Checkout {
        path: child,
        tip: target,
        head,
    }) = pending.stack.pop()
    {
        lithe_protocol::cancellation::check()?;
        let root = child.to_str().ok_or_else(failed)?;
        // The parent's status may conceal both staged and unstaged edits
        // under submodule.<name>.ignore. Check each active checkout itself.
        if has_tracked_changes(root)? {
            return Err(stale());
        }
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
            unfetched(&child, rebase, &mut pending)?;
            continue;
        };
        if head == tip {
            children(&child, Some(&tip), false, &mut pending)?;
            continue;
        }
        let registrations = rebase
            && push::check_replay_paths(
                root,
                push::Replay {
                    boundary: &tip,
                    head: "HEAD",
                    recursive: true,
                },
                &tip,
            )?;
        children(&child, Some(&tip), registrations, &mut pending)?;
        let added = push::paths_added_by(root, &tip)?;
        push::LocalFiles::Ignored.check(root, added)?;
    }
    Ok(())
}
