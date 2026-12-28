//! What the user's next commit contains, and the repository it goes into (plan
//! API-42).
//!
//! Contract: `contract/v1/README.md`, "Staged changes and commit actions" and
//! "Repositories and worktrees".

use crate::error::SdkError;
use crate::host::{Host, WorkspaceContext};
use crate::protocol::methods;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

/// The host's built-in Git, read-only, from [`Host::git`].
#[derive(Clone)]
pub struct Git {
    host: Host,
}

/// What the commit panel would commit now.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct StagedChanges {
    pub repositories: Vec<StagedRepository>,
    /// Stands for this state. Return it with a commit message, so the host
    /// does not put the message on other changes.
    pub token: String,
}

/// One repository of the commit.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct StagedRepository {
    /// Absolute path of the checkout.
    pub root: PathBuf,
    /// The checked-out branch, when there is one.
    #[serde(default)]
    pub branch: Option<String>,
    pub files: Vec<StagedFile>,
}

/// One file of the commit.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct StagedFile {
    /// Path relative to the repository.
    pub path: String,
    /// Source of a rename or copy.
    #[serde(default)]
    pub original_path: Option<String>,
    /// `added`, `modified`, `deleted`, `renamed` or `copied`.
    pub change_kind: String,
    /// Git's patch of the file, cut to its share of the characters; absent
    /// when `omitted` says why.
    #[serde(default)]
    pub diff: Option<String>,
    /// Characters of the whole patch.
    #[serde(default)]
    pub original_characters: usize,
    /// Whether `diff` is only the start of the patch.
    #[serde(default)]
    pub truncated: bool,
    /// `binary`, or `sensitive` for a file that may hold credentials.
    #[serde(default)]
    pub omitted: Option<String>,
}

/// One repository of a workspace.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GitRepository {
    /// Absolute path of the checkout the workspace is in, which may lie above
    /// the workspace.
    pub root: PathBuf,
    /// The checked-out branch; none while `HEAD` is detached.
    #[serde(default)]
    pub branch: Option<String>,
    /// All checkouts of the repository, the main one first and this one among
    /// them.
    pub worktrees: Vec<GitWorktree>,
}

/// One checkout registered with a repository. Its directory may be gone.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GitWorktree {
    /// Absolute path of the checkout.
    pub root: PathBuf,
    /// The checked-out branch; none while `HEAD` is detached.
    #[serde(default)]
    pub branch: Option<String>,
}

impl Git {
    pub(crate) fn new(host: Host) -> Self {
        Self { host }
    }

    /// What the next commit in the workspace of `context` contains.
    /// `maximum_characters` bounds the diffs together, 1000 to 120000; without
    /// one the host picks it. Permission `git.staged.read`.
    pub fn staged_changes(
        &self,
        context: &WorkspaceContext,
        maximum_characters: Option<usize>,
    ) -> Result<StagedChanges, SdkError> {
        let mut params = json!({});
        if let Some(characters) = maximum_characters {
            params["maximumCharacters"] = json!(characters);
        }
        let result = self
            .host
            .scoped(methods::GIT_STAGED_CHANGES, context, params)?;
        serde_json::from_value(result).map_err(|_| {
            SdkError::new(
                "sdk.host.invalidResult",
                "The host answered git/stagedChanges without the staged changes.",
            )
        })
    }

    /// The repositories the workspace of `context` is in, with their branch and
    /// worktrees as Git has them now; none outside a repository. Permission
    /// `git.repositories.read`.
    pub fn repositories(&self, context: &WorkspaceContext) -> Result<Vec<GitRepository>, SdkError> {
        #[derive(Deserialize)]
        struct Answer {
            repositories: Vec<GitRepository>,
        }
        let result = self
            .host
            .scoped(methods::GIT_REPOSITORIES, context, json!({}))?;
        serde_json::from_value(result)
            .map(|answer: Answer| answer.repositories)
            .map_err(|_| {
                SdkError::new(
                    "sdk.host.invalidResult",
                    "The host answered git/repositories without the repositories.",
                )
            })
    }
}
