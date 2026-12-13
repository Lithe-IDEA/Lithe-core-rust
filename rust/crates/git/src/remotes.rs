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

/// Validates a remote name the way Git does: `refs/remotes/<name>/x` must be a valid ref.
fn remote_name(value: Option<&str>) -> Result<String, CoreError> {
    let name = required_text(value, "remote name")?;
    if is_invalid_ref_name(&name)
        || name.ends_with(".lock")
        || name.contains("/.")
        || name.starts_with('.')
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git remote name",
        ));
    }
    Ok(name)
}

/// Validates a remote URL: one line that cannot be read as an option.
fn remote_url(value: Option<&str>) -> Result<String, CoreError> {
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
