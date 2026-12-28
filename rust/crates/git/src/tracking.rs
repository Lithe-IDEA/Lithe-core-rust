//! `git.trackingOverview`: where every local branch pulls from and pushes to.
//!
//! One `for-each-ref` reads branches, upstream refs and ahead/behind counts; one
//! `config --get-regexp` reads the raw `branch.*` keys and `remote.pushDefault`,
//! so a branch whose remote was removed still reports what it is configured
//! to track. The push remote is resolved in Git's order, the same order
//! `git.pushPreview` uses.

use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    root: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// How a branch's upstream stands.
pub(crate) enum TrackingState {
    /// The upstream's remote-tracking branch exists.
    Tracking,
    /// The remote is configured but its tracking branch is gone, usually
    /// because the branch was deleted on the remote and pruned.
    Gone,
    /// The configured remote no longer exists.
    RemoteMissing,
    /// The branch tracks another local branch (`branch.<name>.remote` is `.`).
    Local,
    /// No upstream is configured.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
/// Which setting chose the push remote.
pub(crate) enum PushSource {
    /// `branch.<name>.pushRemote`.
    Branch,
    /// `remote.pushDefault`.
    Default,
    /// The upstream's remote.
    Upstream,
    /// `origin`, else the first remote, when nothing is configured.
    Fallback,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrackedBranch {
    name: String,
    current: bool,
    state: TrackingState,
    /// Configured `branch.<name>.remote`.
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_remote: Option<String>,
    /// Configured `branch.<name>.merge` without `refs/heads/`.
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_branch: Option<String>,
    /// Exact source reported by Git, preserving its namespace for Update.
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_source_ref: Option<String>,
    /// Git's full local destination, even before the first fetch or after pruning.
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream_ref: Option<String>,
    /// Display name such as `origin/main`.
    #[serde(skip_serializing_if = "Option::is_none")]
    upstream: Option<String>,
    ahead: u64,
    behind: u64,
    /// Configured `branch.<name>.pushRemote`.
    #[serde(skip_serializing_if = "Option::is_none")]
    push_remote: Option<String>,
    /// Remote a plain `git push` of this branch uses; absent without remotes.
    #[serde(skip_serializing_if = "Option::is_none")]
    effective_push_remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    push_source: Option<PushSource>,
    /// Remotes with a tracking branch of the upstream's name (or the branch's
    /// own name without an upstream), as targets for repairing or setting it.
    candidates: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrackingOverview {
    remotes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    push_default: Option<String>,
    branches: Vec<TrackedBranch>,
}

#[derive(Default)]
struct BranchConfig {
    remote: Option<String>,
    merge: Option<String>,
    push_remote: Option<String>,
}

/// Returns every local branch's upstream, push remote and divergence.
pub fn command(payload: serde_json::Value) -> Result<serde_json::Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid Git tracking request")
            .with_details(error.to_string())
    })?;
    let root = super::validate_root(&request.root)?;
    let overview = overview(&root)?;
    Ok(serde_json::to_value(overview).expect("tracking overview should encode"))
}

/// A display abbreviation cannot distinguish a tag from a branch
/// whose short name is the full tag ref.
fn upstream_branch_name(source: &str) -> String {
    source
        .strip_prefix("refs/heads/")
        .unwrap_or(source)
        .to_owned()
}

fn overview(root: &str) -> Result<TrackingOverview, CoreError> {
    let remotes: Vec<String> = output(root, &["remote"], &[0])?
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    let (configs, push_default) = branch_configs(root)?;
    let tracking: BTreeSet<String> = output(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:lstrip=2)",
            "refs/remotes",
        ],
        &[0],
    )?
    .lines()
    .map(str::to_owned)
    .collect();
    let refs = output(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:lstrip=2)%00%(HEAD)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)%00",
            "refs/heads",
        ],
        &[0],
    )?;
    let fallback = remotes
        .iter()
        .find(|remote| *remote == "origin")
        .or(remotes.first())
        .cloned();
    let mut branches = Vec::new();
    let mut fields = refs.split('\0');
    while let Some(name) = fields.next() {
        let name = name.trim_start_matches(['\r', '\n']);
        if name.is_empty() {
            break;
        }
        let (Some(head), Some(upstream), Some(track), Some(remote), Some(merge), Some(destination)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(invalid_output());
        };
        let config = configs.get(name);
        // Fetch follows Git's actual upstream, even when GIT_CONFIG selects
        // a different file for config queries. Keep the raw fallback for a
        // missing remote or an unresolved fetch refspec.
        let upstream_source_ref =
            (!remote.is_empty() && !merge.is_empty()).then(|| merge.to_owned());
        let (upstream_remote, merge) = if upstream_source_ref.is_some() {
            (Some(remote.to_owned()), Some(merge))
        } else {
            (
                config.and_then(|c| c.remote.clone()),
                config.and_then(|c| c.merge.as_deref()),
            )
        };
        let upstream_branch = merge.map(upstream_branch_name);
        let mut resolved_upstream = upstream.to_owned();
        let mut ahead_behind = counts(track);
        let state = match (&upstream_remote, &upstream_branch) {
            (Some(remote), Some(_)) if remote == "." => TrackingState::Local,
            (Some(remote), Some(_)) if !remotes.contains(remote) => TrackingState::RemoteMissing,
            (Some(remote), Some(branch)) if upstream.is_empty() => {
                let fallback_ref = format!("{remote}/{branch}");
                if tracking.contains(&fallback_ref) {
                    resolved_upstream = fallback_ref.clone();
                    ahead_behind = rev_list_counts(
                        root,
                        &format!("refs/heads/{name}"),
                        &format!("refs/remotes/{fallback_ref}"),
                    )
                    .unwrap_or((0, 0));
                    TrackingState::Tracking
                } else {
                    TrackingState::Gone
                }
            }
            (Some(_), Some(_)) if track == "gone" => TrackingState::Gone,
            (Some(_), Some(_)) => TrackingState::Tracking,
            _ => TrackingState::None,
        };
        let upstream = match state {
            TrackingState::None => None,
            TrackingState::Local => {
                if !resolved_upstream.is_empty() {
                    Some(resolved_upstream)
                } else {
                    upstream_branch.clone()
                }
            }
            TrackingState::Tracking | TrackingState::Gone if !resolved_upstream.is_empty() => {
                Some(resolved_upstream)
            }
            _ => Some(format!(
                "{}/{}",
                upstream_remote.as_deref().unwrap_or_default(),
                upstream_branch.as_deref().unwrap_or_default()
            )),
        };
        let (ahead, behind) = ahead_behind;
        let push_remote = config.and_then(|config| config.push_remote.clone());
        let upstream_push = upstream_remote.clone().filter(|remote| remote != ".");
        let (effective_push_remote, push_source) = if let Some(remote) = &push_remote {
            (Some(remote.clone()), Some(PushSource::Branch))
        } else if let Some(remote) = &push_default {
            (Some(remote.clone()), Some(PushSource::Default))
        } else if let Some(remote) = upstream_push {
            (Some(remote), Some(PushSource::Upstream))
        } else if let Some(remote) = &fallback {
            (Some(remote.clone()), Some(PushSource::Fallback))
        } else {
            (None, None)
        };
        let wanted = upstream_branch.as_deref().unwrap_or(name);
        let candidates = remotes
            .iter()
            .filter(|remote| tracking.contains(&format!("{remote}/{wanted}")))
            .cloned()
            .collect();
        branches.push(TrackedBranch {
            name: name.to_owned(),
            current: head == "*",
            state,
            upstream_remote,
            upstream_branch,
            upstream_source_ref,
            upstream_ref: destination
                .starts_with("refs/")
                .then(|| destination.to_owned()),
            upstream,
            ahead,
            behind,
            push_remote,
            effective_push_remote,
            push_source,
            candidates,
        });
    }
    Ok(TrackingOverview {
        remotes,
        push_default,
        branches,
    })
}

/// Reads `branch.<name>.{remote,merge,pushRemote}` and `remote.pushDefault`;
/// the last value of a key wins, as it does for Git.
fn branch_configs(
    root: &str,
) -> Result<(BTreeMap<String, BranchConfig>, Option<String>), CoreError> {
    let text = output(
        root,
        &[
            "config",
            "--null",
            "--get-regexp",
            r"^(branch\..*\.(remote|merge|pushremote)|remote\.pushdefault)$",
        ],
        // Status 1: no key matches.
        &[0, 1],
    )?;
    let mut configs: BTreeMap<String, BranchConfig> = BTreeMap::new();
    let mut push_default = None;
    for entry in text.split_terminator('\0') {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        if key == "remote.pushdefault" {
            push_default = Some(value.to_owned()).filter(|value| !value.is_empty());
            continue;
        }
        let Some(rest) = key.strip_prefix("branch.") else {
            continue;
        };
        let Some((branch, field)) = rest.rsplit_once('.') else {
            continue;
        };
        let config = configs.entry(branch.to_owned()).or_default();
        let value = Some(value.to_owned()).filter(|value| !value.is_empty());
        match field {
            "remote" => config.remote = value,
            // Git's `%(upstream)` uses the first configured `branch.<name>.merge` value.
            "merge" => {
                if config.merge.is_none() {
                    config.merge = value;
                }
            }
            "pushremote" => config.push_remote = value,
            _ => {}
        }
    }
    Ok((configs, push_default))
}

/// Parses `ahead 2, behind 1`, `ahead 2`, `behind 1`, `gone` or nothing.
fn counts(track: &str) -> (u64, u64) {
    let mut ahead = 0;
    let mut behind = 0;
    for part in track.split(", ") {
        if let Some(count) = part.strip_prefix("ahead ") {
            ahead = count.parse().unwrap_or(0);
        } else if let Some(count) = part.strip_prefix("behind ") {
            behind = count.parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

/// Counts commits ahead/behind between two refs when narrowed fetch refspecs prevent
/// `%(upstream:track)` from resolving an existing remote-tracking ref.
fn rev_list_counts(root: &str, local_ref: &str, remote_ref: &str) -> Option<(u64, u64)> {
    let text = output(
        root,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{local_ref}...{remote_ref}"),
        ],
        &[0],
    )
    .ok()?;
    let mut parts = text.split_whitespace();
    let ahead = parts.next()?.parse().ok()?;
    let behind = parts.next()?.parse().ok()?;
    Some((ahead, behind))
}

fn output(root: &str, arguments: &[&str], accepted: &[i32]) -> Result<String, CoreError> {
    let arguments: Vec<String> = arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect();
    let output = super::capture_git_with_options(root, &arguments, None, true)?;
    if !accepted.contains(&output.exit_code) {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not read Git tracking state",
        )
        .with_details(String::from_utf8_lossy(&output.stderr).to_string()));
    }
    String::from_utf8(output.stdout).map_err(|_| invalid_output())
}

fn invalid_output() -> CoreError {
    CoreError::new(ErrorCode::ParseFailed, "Invalid Git tracking output")
}

#[cfg(test)]
mod tests {
    use super::{counts, overview, TrackingState};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempRepo(PathBuf);

    impl Drop for TempRepo {
        fn drop(&mut self) {
            // log-exempt: Test cleanup of a temporary repository; a leftover directory is harmless.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl TempRepo {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "lithe-tracking-repro-{label}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            let repo = Self(path);
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["config", "user.name", "Lithe Test"]);
            repo.git(&["config", "user.email", "test@example.com"]);
            repo.git(&["commit", "-q", "--allow-empty", "-m", "initial"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            let output = std::process::Command::new("git")
                .args(args)
                .current_dir(&self.0)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}: {output:?}");
        }
    }

    #[test]
    fn parses_track_counts() {
        assert_eq!(counts("ahead 2, behind 1"), (2, 1));
        assert_eq!(counts("behind 7"), (0, 7));
        assert_eq!(counts("gone"), (0, 0));
        assert_eq!(counts(""), (0, 0));
    }

    #[test]
    fn local_branch_upstream_display_name_omits_dot_prefix() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(10_000));
        let repo = TempRepo::new("local-upstream");
        repo.git(&["branch", "feat"]);
        repo.git(&["branch", "--set-upstream-to=main", "feat"]);
        let result = overview(&repo.0.to_string_lossy()).unwrap();
        let feat = result
            .branches
            .iter()
            .find(|branch| branch.name == "feat")
            .expect("feat branch present");
        assert_eq!(feat.state, TrackingState::Local);
        assert_eq!(feat.upstream.as_deref(), Some("main"));
        assert_eq!(feat.upstream_ref.as_deref(), Some("refs/heads/main"));
    }
}
