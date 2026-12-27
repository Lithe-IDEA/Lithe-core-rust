//! `git.write` remote configuration: add, rename, remove a remote and change its URL.
//! Names follow Git's own rule that `refs/remotes/<name>/x` must be a valid ref, and
//! every value is passed after `--`, so neither a name nor a URL is read as an option.

use super::*;
use crate::references::is_invalid_ref_name;

/// Returns the `git remote` arguments for one of the four remote operations, or `None`
/// for any other operation.
pub(crate) fn remote_arguments(
    request: &GitWriteRequest,
) -> Result<Option<Vec<String>>, CoreError> {
    let arguments = match request.operation.as_str() {
        "addRemote" => {
            let name = remote_name(request.name.as_deref())?;
            let url = remote_url(request.url.as_deref())?;
            vec!["remote".into(), "add".into(), "--".into(), name, url]
        }
        "renameRemote" => {
            let old = remote_name(request.remote.as_deref())?;
            let new = remote_name(request.name.as_deref())?;
            vec!["remote".into(), "rename".into(), "--".into(), old, new]
        }
        "removeRemote" => {
            let name = remote_name(request.remote.as_deref())?;
            vec!["remote".into(), "remove".into(), "--".into(), name]
        }
        "setRemoteUrl" => {
            let name = remote_name(request.remote.as_deref())?;
            let url = remote_url(request.url.as_deref())?;
            vec!["remote".into(), "set-url".into(), "--".into(), name, url]
        }
        _ => return Ok(None),
    };
    Ok(Some(arguments))
}

/// Run preflight checks under the same repository lease as the mutation.
pub(super) fn execute_remote(
    root: &str,
    arguments: &[String],
) -> Result<GitCommandResponse, CoreError> {
    match arguments {
        [_, operation, _, old, _] if operation == "rename" => check_tracking_refs(root, old)?,
        [_, operation, _, name, url] if operation == "set-url" => {
            if let Some(update) = first_url_update(root, name, url)? {
                return execute_git(root, &update, None);
            }
        }
        _ => {}
    }
    execute_git(root, arguments, None)
}

// Git moves the whole prefix, including refs owned by a nested remote.
fn check_tracking_refs(root: &str, old: &str) -> Result<(), CoreError> {
    let root = Path::new(root);
    let names = run_git(root, &["remote"])?;
    if names.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not list Git remotes",
        ));
    }
    let names = std::str::from_utf8(&names.stdout)
        .map_err(|_| CoreError::new(ErrorCode::ParseFailed, "Invalid Git remote encoding"))?;
    let prefix = format!("{old}/");
    let nested: HashSet<_> = names
        .lines()
        .filter(|name| name.starts_with(&prefix))
        .collect();
    if nested.is_empty() {
        return Ok(());
    }
    let refs = run_git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "--",
            &format!("refs/remotes/{prefix}"),
        ],
    )?;
    if refs.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not inspect Git tracking references",
        ));
    }
    for reference in String::from_utf8_lossy(&refs.stdout).lines() {
        if let Some(name) = reference.strip_prefix("refs/remotes/") {
            if name
                .match_indices('/')
                .any(|(end, _)| nested.contains(&name[..end]))
            {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Renaming this Git remote would move another remote's tracking references",
                ));
            }
        }
    }
    Ok(())
}

// Read the raw values before insteadOf expansion. An included or inherited
// first URL cannot be replaced by writing a later repository-local entry.
fn first_url_update(root: &str, name: &str, url: &str) -> Result<Option<Vec<String>>, CoreError> {
    let key = format!("remote.{name}.url");
    let root = Path::new(root);
    let all = run_git(
        root,
        &[
            "config",
            "--null",
            "--show-origin",
            "--show-scope",
            "--get-all",
            "--",
            &key,
        ],
    )?;
    if all.exit_code == 1 {
        // Let git remote set-url handle a missing remote or missing URL.
        return Ok(None);
    }
    if all.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not inspect Git remote URLs",
        ));
    }
    let malformed = || {
        CoreError::new(
            ErrorCode::ParseFailed,
            "Invalid Git remote URL configuration",
        )
    };
    let values = std::str::from_utf8(&all.stdout).map_err(|_| malformed())?;
    let mut fields = values.split_terminator('\0');
    let scope = fields.next().ok_or_else(malformed)?;
    let origin = fields.next().ok_or_else(malformed)?;
    let first = fields.next().ok_or_else(malformed)?;
    let local = run_git(
        root,
        &[
            "config",
            "--local",
            "--no-includes",
            "--null",
            "--show-origin",
            "--get-all",
            "--",
            &key,
        ],
    )?;
    if local.exit_code > 1 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not inspect local Git remote URLs",
        ));
    }
    let local = std::str::from_utf8(&local.stdout).map_err(|_| malformed())?;
    if scope != "local" || !local.starts_with(&format!("{origin}\0{first}\0")) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The first Git remote URL is outside the repository configuration",
        ));
    }
    if fields.next().is_none() {
        return Ok(None);
    }
    // Git takes its config lock and refuses an ambiguous match. A literal
    // comparison preserves the position of every other URL and pushurl.
    Ok(Some(vec![
        "config".into(),
        "--local".into(),
        "--fixed-value".into(),
        "--".into(),
        key,
        url.into(),
        first.into(),
    ]))
}

/// Writes or clears where pushes go: `setPushRemote` sets
/// `branch.<name>.pushRemote` and `setPushDefault` sets `remote.pushDefault`,
/// each to `remote` or, without one, removes the repository-local value.
/// Returns `None` for any other operation.
pub(super) fn execute_push_remote(
    root: &str,
    request: &GitWriteRequest,
) -> Result<Option<GitCommandResponse>, CoreError> {
    let key = match request.operation.as_str() {
        "setPushRemote" => {
            let branch = request.name.as_deref().ok_or_else(|| {
                CoreError::new(ErrorCode::InvalidRequest, "A Git branch name is required")
            })?;
            if branch.is_empty()
                || branch.contains('\0')
                || branch.contains('\r')
                || branch.contains('\n')
            {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "The Git branch name is invalid",
                ));
            }
            let exists = run_git(
                Path::new(root),
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    "--",
                    &format!("refs/heads/{branch}"),
                ],
            )?;
            if exists.exit_code != 0 {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "The Git branch does not exist",
                ));
            }
            format!("branch.{branch}.pushRemote")
        }
        "setPushDefault" => "remote.pushDefault".to_string(),
        _ => return Ok(None),
    };
    let Some(remote) = request.remote.as_deref() else {
        let mut response = execute_git(
            root,
            &[
                "config".into(),
                "--local".into(),
                "--unset-all".into(),
                "--".into(),
                key,
            ],
            None,
        )?;
        // Status 5 means the key was not set, which is the requested state.
        if response.exit_code == 5 {
            response.exit_code = 0;
            response.outcome_authoritative = true;
        }
        return Ok(Some(response));
    };
    let remote = remote_name(Some(remote))?;
    let names = run_git(Path::new(root), &["remote"])?;
    if names.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not list Git remotes",
        ));
    }
    if !String::from_utf8_lossy(&names.stdout)
        .lines()
        .any(|name| name == remote)
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The Git remote is not configured",
        ));
    }
    execute_git(
        root,
        &[
            "config".into(),
            "--local".into(),
            "--replace-all".into(),
            "--".into(),
            key,
            remote,
        ],
        None,
    )
    .map(Some)
}

/// Keep the exact identity reported by Git, including Unicode whitespace.
pub(super) fn remote_name(value: Option<&str>) -> Result<String, CoreError> {
    let name = value.unwrap_or_default();
    if name.is_empty() || is_invalid_ref_name(name) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git remote name",
        ));
    }
    Ok(name.to_owned())
}

/// Validates a remote URL: one line that cannot be read as an option.
pub(super) fn remote_url(value: Option<&str>) -> Result<String, CoreError> {
    let url = required_text(value, "remote URL")?;
    if url.starts_with('-') || url.chars().any(char::is_control) {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git remote URL",
        ));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(
        operation: &str,
        name: Option<&str>,
        remote: Option<&str>,
        url: Option<&str>,
    ) -> GitWriteRequest {
        GitWriteRequest {
            operation: operation.into(),
            name: name.map(Into::into),
            remote: remote.map(Into::into),
            url: url.map(Into::into),
            ..GitWriteRequest::default()
        }
    }

    #[test]
    fn remote_operations_pass_values_after_double_dash() {
        let add = remote_arguments(&request(
            "addRemote",
            Some("upstream"),
            None,
            Some("https://example.com/r.git"),
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            add,
            [
                "remote",
                "add",
                "--",
                "upstream",
                "https://example.com/r.git"
            ]
        );
        let rename = remote_arguments(&request(
            "renameRemote",
            Some("mirror"),
            Some("upstream"),
            None,
        ))
        .unwrap()
        .unwrap();
        assert_eq!(rename, ["remote", "rename", "--", "upstream", "mirror"]);
        let remove = remote_arguments(&request("removeRemote", None, Some("mirror"), None))
            .unwrap()
            .unwrap();
        assert_eq!(remove, ["remote", "remove", "--", "mirror"]);
        let set = remote_arguments(&request(
            "setRemoteUrl",
            None,
            Some("origin"),
            Some("git@example.com:r.git"),
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            set,
            ["remote", "set-url", "--", "origin", "git@example.com:r.git"]
        );
        assert!(remote_arguments(&request("fetch", None, None, None))
            .unwrap()
            .is_none());
    }

    #[test]
    fn remote_names_never_alias_trimmed_neighbors() {
        let name = "\u{a0}origin\u{a0}";
        assert_eq!(remote_name(Some(name)).unwrap(), name);
        for invalid in [" origin", "origin ", "origin\n", ""] {
            assert!(remote_name(Some(invalid)).is_err());
        }
    }

    #[test]
    fn remote_operations_reject_names_and_urls_git_would_misread() {
        for name in ["-x", "a b", "a..b", "a.lock", ".hidden", "a/.b", "a:b", " "] {
            assert!(
                remote_arguments(&request("addRemote", Some(name), None, Some("u"))).is_err(),
                "{name:?} should be rejected"
            );
        }
        for url in ["--upload-pack=x", "a\nb", "", "a\0b"] {
            assert!(
                remote_arguments(&request("setRemoteUrl", None, Some("origin"), Some(url)))
                    .is_err(),
                "{url:?} should be rejected"
            );
        }
        assert!(remote_arguments(&request("removeRemote", None, None, None)).is_err());
    }
}
