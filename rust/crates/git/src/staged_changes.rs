//! Reads what the next commits contain (`git.stagedChanges`) and tells whether
//! that is still so.
//!
//! The snapshot is for readers outside Core: the diff text is bounded, a file
//! that may hold credentials is listed without its contents, and a token stands
//! for the complete state so a reader can act on it only while it is current.
//! Nothing here changes the index.

use super::patch_exchange::{self, PatchExportRequest, PatchFile, PatchSource};
use super::{capture_git_with_options, commit_state, GitStatusRequest};
use lithe_core_rules::credential_files::may_hold_credentials;
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Most files one snapshot lists across its repositories.
const MAX_FILES: usize = 1_000;
/// Diff characters of one snapshot when the caller names no bound.
const DEFAULT_CHARACTERS: usize = 32_000;
/// Diff characters a caller may ask for.
const CHARACTERS: std::ops::RangeInclusive<usize> = 1_000..=120_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Action {
    Capture,
    Check,
}

/// One repository of the snapshot.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Repository {
    root: String,
    /// Repository-relative paths to look at, both names of a rename; every
    /// staged change when absent.
    #[serde(default)]
    paths: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    action: Action,
    repositories: Vec<Repository>,
    maximum_characters: Option<usize>,
    token: Option<String>,
}

/// Why a listed file carries no diff.
#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Omitted {
    Binary,
    Sensitive,
}

struct Change {
    file: PatchFile,
    kind: &'static str,
    content: Result<String, Omitted>,
}

struct Snapshot {
    /// Branch and changes of each requested repository, in request order.
    repositories: Vec<(Option<String>, Vec<Change>)>,
    token: String,
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, message)
}

/// Adds one length-prefixed field, so adjacent fields never run together.
pub(super) fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

/// The branch a commit would move, and a digest of HEAD and the whole index.
pub(super) fn index_state(root: &str) -> Result<(Option<String>, [u8; 32]), CoreError> {
    let state = commit_state(GitStatusRequest {
        root: root.into(),
        include_index_only_changes: true,
        repository_roots: Vec::new(),
        summarize_untracked_directories: false,
        include_ignored: false,
    })?;
    // Hash semantic entries and flags, not raw index stat fields: Git may
    // refresh those fields during a harmless status scan without changing any
    // committed content. Preserve raw bytes so non-UTF-8 unrelated names do
    // not collide through lossy decoding.
    let flags = capture_git_with_options(
        root,
        &[
            "ls-files".into(),
            "-v".into(),
            "--stage".into(),
            "-z".into(),
        ],
        None,
        true,
    )?;
    if flags.exit_code != 0 {
        return Err(CoreError::new(
            ErrorCode::ProcessFailed,
            "Could not inspect the Git index",
        ));
    }
    let mut hash = Sha256::new();
    hash_field(
        &mut hash,
        &serde_json::to_vec(&state).map_err(|_| invalid("Could not encode the commit state."))?,
    );
    hash_field(&mut hash, &flags.stdout);
    Ok((state.branch, hash.finalize().into()))
}

/// Pairs each file of a patch with its part of the text, in patch order.
/// `None` when the text and Git's own file list disagree.
pub(super) fn sections(
    root: &str,
    patch: &str,
) -> Result<Option<Vec<(PatchFile, String)>>, CoreError> {
    let identities = patch_exchange::ordered_patch_files(root, patch)?;
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    if starts.first() != Some(&0) || starts.len() != identities.len() {
        return Ok(None);
    }
    starts.push(patch.len());
    Ok(Some(
        identities
            .into_iter()
            .zip(starts.windows(2))
            .map(|(file, span)| (file, patch[span[0]..span[1]].to_string()))
            .collect(),
    ))
}

/// What the patch of one file does to it, read from the patch's own headers.
pub(super) fn change_kind(file: &PatchFile, patch: &str) -> &'static str {
    let has = |header: &str| patch.lines().any(|line| line.starts_with(header));
    if file.original_path.is_some() {
        if has("copy from ") {
            "copied"
        } else {
            "renamed"
        }
    } else if has("new file mode ") {
        "added"
    } else if has("deleted file mode ") {
        "deleted"
    } else {
        "modified"
    }
}

/// Whether Git has no line counts for the file, as for a binary one.
pub(super) fn is_binary(file: &PatchFile) -> bool {
    file.additions.is_none() && file.deletions.is_none()
}

fn checked(repositories: &[Repository]) -> Result<(), CoreError> {
    if repositories.is_empty() || repositories.len() > MAX_FILES {
        return Err(invalid("Name 1 to 1000 repositories."));
    }
    let mut roots = BTreeSet::new();
    for repository in repositories {
        if repository.root.is_empty() || !roots.insert(repository.root.as_str()) {
            return Err(invalid("Each repository has its own root."));
        }
        let paths = repository.paths.as_deref().unwrap_or_default();
        if paths.len() > 2 * MAX_FILES
            || !paths
                .iter()
                .all(|path| super::changelists::safe_path(path) && !path.ends_with('/'))
        {
            return Err(invalid(
                "A staged path is relative to its repository, and there are at most 2000.",
            ));
        }
    }
    Ok(())
}

fn export(repository: &Repository) -> Result<String, CoreError> {
    let paths = match &repository.paths {
        // The exporter reads an empty list as the whole repository.
        Some(paths) if paths.is_empty() => return Ok(String::new()),
        Some(paths) => paths.clone(),
        None => Vec::new(),
    };
    Ok(patch_exchange::export(PatchExportRequest {
        root: repository.root.clone(),
        source: PatchSource::Staged,
        paths,
        base_revision: None,
        target_revision: None,
        metadata_only: false,
        include_untracked: false,
    })?
    .patch)
}

fn change(file: PatchFile, patch: String) -> Change {
    let sensitive = std::iter::once(&file.path)
        .chain(&file.original_path)
        .any(|path| may_hold_credentials(path));
    Change {
        kind: change_kind(&file, &patch),
        content: if sensitive {
            Err(Omitted::Sensitive)
        } else if is_binary(&file) {
            Err(Omitted::Binary)
        } else {
            Ok(patch)
        },
        file,
    }
}

fn collect(repositories: &[Repository]) -> Result<Snapshot, CoreError> {
    let mut hash = Sha256::new();
    hash_field(&mut hash, b"lithe.staged-changes.v1");
    let (mut files, mut bytes) = (0usize, 0usize);
    let mut snapshot = Vec::new();
    for repository in repositories {
        let (branch, before) = index_state(&repository.root)?;
        let patch = export(repository)?;
        bytes = bytes.saturating_add(patch.len());
        if bytes > patch_exchange::MAX_PATCH_BYTES {
            return Err(invalid("The staged changes are larger than 32 MiB."));
        }
        if index_state(&repository.root)?.1 != before {
            return Err(CoreError::new(
                ErrorCode::ProcessFailed,
                "The staged changes changed while they were read.",
            ));
        }
        hash_field(
            &mut hash,
            &serde_json::to_vec(repository)
                .map_err(|_| invalid("Could not encode the repository."))?,
        );
        hash_field(&mut hash, &before);
        hash_field(&mut hash, patch.as_bytes());
        let sections = if patch.is_empty() {
            Vec::new()
        } else {
            sections(&repository.root, &patch)?.ok_or_else(|| {
                CoreError::new(
                    ErrorCode::ProcessFailed,
                    "Could not split the staged changes into files",
                )
            })?
        };
        files += sections.len();
        if files > MAX_FILES {
            return Err(invalid("More than 1000 files are staged."));
        }
        let mut changes: Vec<_> = sections
            .into_iter()
            .map(|(file, patch)| change(file, patch))
            .collect();
        changes.sort_by(|left, right| left.file.path.cmp(&right.file.path));
        snapshot.push((branch, changes));
    }
    Ok(Snapshot {
        repositories: snapshot,
        token: format!("{:x}", hash.finalize()),
    })
}

/// Splits a character budget over files in order: each gets at most an equal
/// share of what is left, and what a short file leaves goes to the later ones.
struct Budget {
    characters: usize,
    files: usize,
}

impl Budget {
    fn take(&mut self, length: usize) -> usize {
        let taken = length.min(self.characters / self.files.max(1));
        self.characters -= taken;
        self.files = self.files.saturating_sub(1);
        taken
    }
}

fn described(change: Change, budget: &mut Budget) -> Value {
    let mut entry = json!({"path": change.file.path});
    if let Some(original) = change.file.original_path {
        entry["originalPath"] = json!(original);
    }
    entry["changeKind"] = json!(change.kind);
    match change.content {
        Err(omitted) => entry["omitted"] = json!(omitted),
        Ok(diff) => {
            let length = diff.chars().count();
            let taken = budget.take(length);
            entry["diff"] = json!(diff.chars().take(taken).collect::<String>());
            entry["originalCharacters"] = json!(length);
            entry["truncated"] = json!(taken < length);
        }
    }
    entry
}

/// `git.stagedChanges`: `capture` lists the staged changes of each repository
/// with bounded diffs and a token; `check` tells whether a token still stands
/// for the same repositories, branch, index and changes.
pub fn staged_changes_command(value: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(value)
        .map_err(|error| invalid(format!("Invalid staged changes request: {error}")))?;
    checked(&request.repositories)?;
    if matches!(request.action, Action::Check) {
        let token = request
            .token
            .filter(|token| is_token(token))
            .ok_or_else(|| invalid("A check names the token of a snapshot."))?;
        // A repository that can no longer be read is not the one captured.
        let current = collect(&request.repositories).is_ok_and(|snapshot| snapshot.token == token);
        return Ok(json!({"isCurrent": current}));
    }
    let characters = request.maximum_characters.unwrap_or(DEFAULT_CHARACTERS);
    if !CHARACTERS.contains(&characters) {
        return Err(invalid(
            "A snapshot carries between 1000 and 120000 characters.",
        ));
    }
    let snapshot = collect(&request.repositories)?;
    let mut budget = Budget {
        characters,
        files: snapshot
            .repositories
            .iter()
            .flat_map(|(_, changes)| changes)
            .filter(|change| change.content.is_ok())
            .count(),
    };
    let repositories: Vec<_> = request
        .repositories
        .into_iter()
        .zip(snapshot.repositories)
        .map(|(repository, (branch, changes))| {
            let mut entry = json!({"root": repository.root});
            if let Some(branch) = branch {
                let name = branch.strip_prefix("refs/heads/").unwrap_or(&branch);
                entry["branch"] = json!(name);
            }
            entry["files"] = changes
                .into_iter()
                .map(|change| described(change, &mut budget))
                .collect();
            entry
        })
        .collect();
    Ok(json!({"repositories": repositories, "token": snapshot.token}))
}

/// Whether `value` has the form of a snapshot token.
fn is_token(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::Budget;

    #[test]
    fn a_short_file_leaves_its_share_to_the_later_ones() {
        let mut budget = Budget {
            characters: 100,
            files: 3,
        };
        assert_eq!(budget.take(10), 10);
        assert_eq!(budget.take(500), 45);
        assert_eq!(budget.take(500), 45);
        assert_eq!(budget.characters, 0);
    }
}
