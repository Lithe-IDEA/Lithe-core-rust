//! Every raw URL of each remote, the `setRemoteUrls` write that replaces them,
//! and `git.testRemote`, which asks a URL for its branches.
//!
//! URLs are read from the configuration before `url.<base>.insteadOf` rewriting,
//! because those raw values are what a user edits. A remote is editable only when
//! every `url` and `pushurl` entry lives in the repository's own configuration
//! file: rewriting the list there could not remove an entry from an include, a
//! worktree configuration or the user's global file, so Core refuses instead of
//! leaving a list the user did not ask for.

use super::*;
use std::collections::BTreeMap;

/// The most URLs one list may hold, far above any real remote.
const MAX_URLS: usize = 32;
/// Matches each remote's fetch and push URL keys.
const URL_KEYS: &str = r"^remote\..*\.(url|pushurl)$";

/// The raw URLs of one remote, in configuration order.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct RemoteUrls {
    /// `remote.<name>.url` values; the first is where fetches go.
    pub(crate) urls: Vec<String>,
    /// `remote.<name>.pushurl` values; empty means pushes go to `urls`.
    pub(crate) push_urls: Vec<String>,
    /// Whether every entry is in the repository configuration file.
    pub(crate) editable: bool,
}

/// One configuration entry: where it is, which key and its value.
#[derive(Debug, PartialEq, Eq)]
struct Entry {
    origin: String,
    remote: String,
    push: bool,
    value: Option<String>,
}

/// Reads the raw URLs of every remote that has one.
pub(crate) fn remote_urls(root: &str) -> Result<BTreeMap<String, RemoteUrls>, CoreError> {
    let all = config_entries(
        root,
        &["--show-scope", "--show-origin"],
        "Could not read Git remote URLs",
    )?;
    let local = config_entries(
        root,
        &["--local", "--no-includes", "--show-origin"],
        "Could not read local Git remote URLs",
    )?;
    let mut remotes: BTreeMap<String, RemoteUrls> = BTreeMap::new();
    for (_, entry) in &all {
        let remote = remotes.entry(entry.remote.clone()).or_default();
        if let Some(value) = &entry.value {
            if entry.push {
                remote.push_urls.push(value.clone());
            } else {
                remote.urls.push(value.clone());
            }
        }
    }
    for (name, remote) in &mut remotes {
        let everywhere = all
            .iter()
            .filter(|(_, entry)| &entry.remote == name)
            .map(|(scope, entry)| (scope.as_deref() == Some("local"), entry));
        let mut here = local.iter().filter(|(_, entry)| &entry.remote == name);
        let mut same = true;
        for (in_local_scope, entry) in everywhere {
            same &= in_local_scope
                && entry.value.is_some()
                && here.next().is_some_and(|(_, local)| local == entry);
        }
        remote.editable = same && here.next().is_none() && !remote.urls.is_empty();
    }
    Ok(remotes)
}

/// Lists the URL entries, each with its scope when `--show-scope` was asked for.
fn config_entries(
    root: &str,
    options: &[&str],
    failure: &str,
) -> Result<Vec<(Option<String>, Entry)>, CoreError> {
    let scoped = options.contains(&"--show-scope");
    let mut arguments = vec!["config", "--null"];
    arguments.extend_from_slice(options);
    arguments.extend_from_slice(&["--get-regexp", "--", URL_KEYS]);
    let output = run_git(Path::new(root), &arguments)?;
    // Status 1 means no key matched.
    if output.exit_code == 1 {
        return Ok(Vec::new());
    }
    if output.exit_code != 0 {
        return Err(CoreError::new(ErrorCode::ProcessFailed, failure));
    }
    let malformed = || {
        CoreError::new(
            ErrorCode::ParseFailed,
            "Invalid Git remote URL configuration",
        )
    };
    let text = std::str::from_utf8(&output.stdout).map_err(|_| malformed())?;
    let mut fields = text.split_terminator('\0');
    let mut entries = Vec::new();
    while let Some(first) = fields.next() {
        let (scope, origin) = if scoped {
            (Some(first.to_owned()), fields.next().ok_or_else(malformed)?)
        } else {
            (None, first)
        };
        let item = fields.next().ok_or_else(malformed)?;
        // A key written without `=` has no value and no newline.
        let (key, value) = match item.split_once('\n') {
            Some((key, value)) => (key, Some(value.to_owned())),
            None => (item, None),
        };
        let (remote, variable) = key
            .strip_prefix("remote.")
            .and_then(|rest| rest.rsplit_once('.'))
            .ok_or_else(malformed)?;
        entries.push((
            scope,
            Entry {
                origin: origin.to_owned(),
                remote: remote.to_owned(),
                push: variable == "pushurl",
                value,
            },
        ));
    }
    Ok(entries)
}

/// `setRemoteUrls`: replaces every fetch and push URL of `remote` with `urls` and
/// `pushUrls`, in that order. Returns `None` for any other operation.
pub(super) fn execute_set_remote_urls(
    root: &str,
    request: &GitWriteRequest,
) -> Result<Option<GitCommandResponse>, CoreError> {
    if request.operation != "setRemoteUrls" {
        return Ok(None);
    }
    let remote = remotes::remote_name(request.remote.as_deref())?;
    let urls = url_list(request.urls.as_deref().unwrap_or_default())?;
    if urls.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "A Git remote needs at least one URL",
        ));
    }
    let push_urls = url_list(request.push_urls.as_deref().unwrap_or_default())?;
    let configured = run_git(Path::new(root), &["remote"])?;
    if configured.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not list Git remotes",
        ));
    }
    if !String::from_utf8_lossy(&configured.stdout)
        .lines()
        .any(|name| name == remote)
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The Git remote is not configured",
        ));
    }
    if !remote_urls(root)?
        .get(&remote)
        .is_some_and(|current| current.editable)
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "The Git remote URLs are outside the repository configuration",
        ));
    }
    let mut response = replace_values(root, &format!("remote.{remote}.url"), &urls)?;
    if response.exit_code == 0 {
        response = replace_values(root, &format!("remote.{remote}.pushurl"), &push_urls)?;
    }
    Ok(Some(response))
}

/// Validates one list: each URL as `addRemote` would take it, none repeated.
fn url_list(values: &[String]) -> Result<Vec<String>, CoreError> {
    if values.len() > MAX_URLS {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many Git remote URLs",
        ));
    }
    let mut urls: Vec<String> = Vec::with_capacity(values.len());
    for value in values {
        let url = remotes::remote_url(Some(value))?;
        if urls.contains(&url) {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "A Git remote URL is listed twice",
            ));
        }
        urls.push(url);
    }
    Ok(urls)
}

/// Writes `values` as the only values of `key` in the repository configuration,
/// removing the key when there are none. Stops at the first refusal.
fn replace_values(
    root: &str,
    key: &str,
    values: &[String],
) -> Result<GitCommandResponse, CoreError> {
    let command = |option: &str, value: Option<&String>| {
        let mut arguments = vec![
            "config".to_owned(),
            "--local".to_owned(),
            option.to_owned(),
            "--".to_owned(),
            key.to_owned(),
        ];
        arguments.extend(value.cloned());
        arguments
    };
    let Some((first, rest)) = values.split_first() else {
        let mut response = execute_git(root, &command("--unset-all", None), None)?;
        // Status 5 means the key was not set, which is the requested state.
        if response.exit_code == 5 {
            response.exit_code = 0;
            response.outcome_authoritative = true;
        }
        return Ok(response);
    };
    let mut response = execute_git(root, &command("--replace-all", Some(first)), None)?;
    for value in rest {
        if response.exit_code != 0 {
            break;
        }
        response = execute_git(root, &command("--add", Some(value)), None)?;
    }
    Ok(response)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestRequest {
    root: String,
    url: String,
}

/// `git.testRemote`: asks `url` for its branches the way a fetch would reach it,
/// so the host's authentication prompt applies. A Git refusal is an answer, not
/// an error: it returns `reachable: false` with Git's last line and whether it
/// was an authentication failure.
pub fn test_remote(payload: serde_json::Value) -> Result<serde_json::Value, CoreError> {
    let request: TestRequest = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid Git remote test request")
            .with_details(error.to_string())
    })?;
    let root = validate_root(&request.root)?;
    let url = remotes::remote_url(Some(&request.url))?;
    let response = execute_git(
        &root,
        &["ls-remote".into(), "--heads".into(), "--".into(), url],
        None,
    )?;
    let reachable = response.exit_code == 0;
    let message = (!reachable)
        .then(|| {
            response
                .stderr
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .find(|line| line.starts_with("fatal:") || line.starts_with("error:"))
                .or_else(|| {
                    response
                        .stderr
                        .lines()
                        .rev()
                        .find(|line| !line.trim().is_empty())
                })
                .map(|line| line.trim().to_owned())
        })
        .flatten();
    Ok(serde_json::json!({
        "reachable": reachable,
        "branches": reachable.then(|| response.stdout.lines().filter(|line| !line.is_empty()).count()),
        "authenticationFailed": !reachable
            && authentication_failure::is_authentication_failure(&response.stderr),
        "message": message,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_lists_refuse_repeats_options_and_overflow() {
        let list = |values: &[&str]| {
            url_list(
                &values
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            list(&["https://a", "ssh://b"]).expect("distinct URLs are accepted"),
            ["https://a", "ssh://b"]
        );
        assert!(list(&["https://a", "https://a"]).is_err());
        assert!(list(&["--upload-pack=touch"]).is_err());
        assert!(list(&["https://a\nhttps://b"]).is_err());
        let many: Vec<String> = (0..=MAX_URLS).map(|index| format!("u{index}")).collect();
        assert!(url_list(&many).is_err());
    }
}
