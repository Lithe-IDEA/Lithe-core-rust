//! Serializable Git responses shared across every host boundary.

pub use crate::branch_protection::{
    BranchProtectionAction, BranchProtectionEvaluation, BranchProtectionMatch,
    BranchProtectionRule, BranchProtectionSource, BranchProtectionViolation,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One Git repository discovered for an opened workspace.
pub struct WorkspaceRepositoryResponse {
    /// Absolute native repository root path reported by the host filesystem.
    /// Windows paths are plain drive or UNC paths without the verbatim `\\?\`
    /// prefix that canonicalization adds.
    pub path: String,
    /// Portable identity relative to the opened folder with `/` separators: `.` for
    /// the folder itself, `a/b` below it, and `..` segments for an enclosing
    /// repository. Commands that key repositories by ID take this value.
    pub id: String,
    /// Label the views show: the root folder's name for the workspace repository,
    /// and the ID for a nested one, so two nested folders with the same name stay
    /// distinguishable. It is a file name, never translated.
    pub name: String,
    /// How the repository relates to the opened folder.
    pub role: WorkspaceRepositoryRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// How a discovered repository relates to the opened folder.
pub enum WorkspaceRepositoryRole {
    /// Contains the opened folder: the folder itself or an enclosing repository. At
    /// most one repository has this role and it is listed first; an opened folder
    /// outside every repository has none.
    Workspace,
    /// Lies below the opened folder.
    Nested,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Deterministically ordered Git repositories discovered below a workspace root.
pub struct WorkspaceRepositoriesResponse {
    pub(crate) repositories: Vec<WorkspaceRepositoryResponse>,
    /// True when traversal stopped at `maxDirectories` or `maxDepth` while
    /// eligible directories remained unexplored.
    pub(crate) truncated: bool,
    /// Effective directory-visit budget applied to this scan.
    pub(crate) max_directories: usize,
    /// Effective traversal depth limit applied to this scan.
    pub(crate) max_depth: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One normalized index or working-tree change.
pub struct GitChange {
    pub(crate) path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) original_path: Option<String>,
    /// Normalized porcelain status code for the path.
    pub status: String,
    pub(crate) staged: bool,
    pub(crate) worktree: bool,
    pub(crate) untracked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) submodule: Option<GitSubmoduleStatus>,
    /// False for parent gitlinks with only uncommitted child content.
    pub can_toggle_staging: bool,
    /// True for an unmerged path (`DD`, `AU`, `UD`, `UA`, `DU`, `AA`, `UU`).
    /// Such a path also reports `staged` and `worktree`; platforms show it as a
    /// conflict instead of reading `status`.
    pub(crate) conflicted: bool,
    /// Present only on a summarized untracked directory (`path` ends with `/`):
    /// the number of non-ignored files below it. The directory contains no
    /// nested repository, so staging or cleaning `path` acts on exactly these files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untracked_file_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Git porcelain v2 distinguishes a new gitlink target from child worktree dirt.
pub struct GitSubmoduleStatus {
    pub(crate) commit_changed: bool,
    pub(crate) tracked_changes: bool,
    pub(crate) untracked_changes: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Repository identity, branch divergence, and normalized file changes.
pub struct GitStatusResponse {
    pub(crate) repository_root: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) ahead: usize,
    pub(crate) behind: usize,
    pub(crate) changes: Vec<GitChange>,
    /// Repository-relative ignored paths requested with `includeIgnored`; directories keep
    /// Git's trailing `/`. Omitted when the request did not ask for ignored paths.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) ignored_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Immediate files and subdirectory summaries of one summarized untracked directory.
pub struct GitUntrackedDirectoryResponse {
    pub(crate) changes: Vec<GitChange>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Worktree-aware Git paths that a platform watcher should observe.
pub struct GitWatchContextResponse {
    pub(crate) repository_root: String,
    pub(crate) git_directory: String,
    pub(crate) git_common_directory: String,
    /// Effective Git case matching when the caller requests it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ignore_case: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One checkout registered in a repository's shared worktree metadata.
pub struct GitWorktreeResponse {
    /// Absolute checkout path reported by Git. Linked worktrees may live outside the opened workspace.
    pub path: String,
    /// Commit currently checked out by this worktree.
    pub head: String,
    /// Fully qualified local branch reference, absent for detached or bare worktrees.
    pub branch: Option<String>,
    /// Whether this is the worktree from which the request was made.
    pub is_current: bool,
    /// Whether this is the repository's primary worktree.
    pub is_primary: bool,
    pub(crate) is_bare: bool,
    pub(crate) is_detached: bool,
    pub(crate) is_locked: bool,
    /// Human-readable lock reason supplied to Git, when present.
    pub lock_reason: Option<String>,
    pub(crate) is_prunable: bool,
    /// Git's explanation for why the registration can be pruned.
    pub prune_reason: Option<String>,
    /// The one state the worktree's row shows (`crate::worktree_rules::status`).
    pub(crate) status: crate::worktree_rules::GitWorktreeStatus,
    /// Number of local changes of the checkout; `null` when they were not counted or could
    /// not be read.
    pub(crate) changes: Option<usize>,
    /// Which writes the worktree allows (`crate::worktree_rules::actions`).
    pub(crate) actions: crate::worktree_rules::GitWorktreeActions,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Deterministically ordered worktrees registered for one repository.
pub struct GitWorktreesResponse {
    pub(crate) worktrees: Vec<GitWorktreeResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Local or remote Git reference in display-ready form.
pub struct GitReferenceResponse {
    pub(crate) full_name: String,
    pub(crate) short_name: String,
    /// Reference category: local branch, remote branch, or tag.
    pub kind: String,
    /// Whether the reference resolves to a commit and therefore supports
    /// commit-only mutations such as restorable tag deletion.
    pub peels_to_commit: bool,
    pub(crate) is_current: bool,
    pub(crate) upstream_short_name: Option<String>,
    /// Commits present only on this local branch compared with its upstream.
    pub ahead: usize,
    /// Commits present only on this local branch's upstream.
    pub behind: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Commit metadata parsed from a machine-stable field format.
pub struct GitCommitResponse {
    pub(crate) hash: String,
    pub(crate) short_hash: String,
    pub(crate) parent_hashes: Vec<String>,
    pub(crate) author_name: String,
    pub(crate) author_email: String,
    /// Author date as `YYYY/MM/DD HH:MM` in the author's own time zone.
    pub date: String,
    /// Author's UTC offset in minutes (east positive) for `date`; `null` when
    /// Git did not report one. Hosts compare it with the local offset before
    /// presenting relative times.
    pub date_utc_offset_minutes: Option<i32>,
    /// Absolute author instant in Unix seconds when the date and offset are valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_unix_seconds: Option<i64>,
    pub(crate) subject: String,
    pub(crate) decorations: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// References and a bounded page of commit history.
pub struct GitHistoryResponse {
    pub(crate) references: Vec<GitReferenceResponse>,
    /// Up to five local branches ordered from most to least recently checked out.
    pub recent_references: Vec<GitReferenceResponse>,
    pub(crate) commits: Vec<GitCommitResponse>,
    pub(crate) has_more: bool,
    pub(crate) user_name: Option<String>,
    pub(crate) user_email: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Repository references and identity metadata loaded independently from commit pages.
pub struct GitReferencesResponse {
    pub(crate) references: Vec<GitReferenceResponse>,
    /// Up to five local branches ordered from most to least recently checked out.
    pub recent_references: Vec<GitReferenceResponse>,
    pub(crate) user_name: Option<String>,
    pub(crate) user_email: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One bounded page of commit history.
pub struct GitHistoryPageResponse {
    pub(crate) commits: Vec<GitCommitResponse>,
    /// Opaque cursor for the next page, or `None` when this page reaches the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// Opaque snapshot of the prefix served to an opted-in cursor, paired with `nextCursor`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_token: Option<String>,
    /// An expired cursor's replacement history no longer matches the loaded prefix.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub history_changed: bool,
    /// Deprecated offset emitted only for compatibility with offset-based requests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    pub(crate) has_more: bool,
    /// The stream stopped at its `maxCommits` while the history goes on; omitted when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) limit_reached: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Result of explicitly releasing an incremental Git history cursor.
pub struct GitHistoryCursorCloseResponse {
    /// Whether an active cursor was found and released.
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
/// How the resolved push destination relates to the local branch's upstream.
///
/// Callers use this to decide whether a push is a routine repeat of the same
/// branch name or a decision the user has to confirm explicitly.
pub enum GitPushTargetKind {
    /// The branch has no upstream; pushing publishes it to the same-named
    /// remote branch.
    #[serde(rename = "publish")]
    Publish,
    /// The upstream branch has the same name as the local branch.
    #[serde(rename = "tracking")]
    Tracking,
    /// The upstream branch name differs from the local branch name. Pushing
    /// here would update a different branch, so it must not happen implicitly.
    #[serde(rename = "divergent")]
    Divergent,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Resolved destination and bounded commits for one branch push.
pub struct GitPushPreviewResponse {
    /// Local branch that will be sent to the remote.
    pub local_branch: String,
    /// Commit at the local branch tip when this preview was resolved.
    pub local_head: String,
    /// Remote selected from the branch upstream or repository defaults.
    pub remote: String,
    /// Branch name created or updated on the remote.
    pub remote_branch: String,
    /// How the destination relates to the configured upstream.
    pub target_kind: GitPushTargetKind,
    /// Whether the destination branch does not exist on the remote yet.
    pub creates_remote_branch: bool,
    /// Locally observed destination OID, or `None` before first publication.
    pub remote_tracking_oid: Option<String>,
    /// Configured upstream short name, or `None` before first publication.
    pub upstream: Option<String>,
    /// Exact tag references and object IDs included in this reviewed push.
    pub tags: Vec<GitPushTagResponse>,
    /// Commits reachable from the local branch but not its resolved remote base.
    pub commits: Vec<GitCommitResponse>,
    /// Whether more commits exist beyond the bounded preview.
    pub has_more: bool,
    /// Branch protection evaluation for `remote_branch`, when any rule matches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_protection: Option<BranchProtectionEvaluation>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One immutable tag snapshot included in a reviewed push.
pub struct GitPushTagResponse {
    /// Fully qualified tag reference under `refs/tags/`.
    pub full_name: String,
    /// Tag object ID observed while the preview was created.
    pub object_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Exact lookup result for one commit.
pub struct GitCommitLookupResponse {
    pub(crate) commit: GitCommitResponse,
    /// Message text after the subject paragraph, as Git's `%b` placeholder,
    /// with line breaks preserved and trailing whitespace removed. Empty when
    /// the message has only a subject. History pages omit it to stay compact.
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Path and status changed by a commit or comparison.
pub struct GitFileResponse {
    /// Normalized name-status code such as `A`, `M`, `D`, or `R`.
    pub status: String,
    pub(crate) path: String,
    /// True only for a worktree comparison entry absent from the index.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_untracked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One changed path reported by Git for a commit.
pub struct GitCommitFileResponse {
    /// Git's name-status code, including similarity scores and combined statuses.
    pub status: String,
    /// The spelling Git uses in line-oriented output, including any C-style quoting.
    pub path: String,
    /// The exact repository-relative path when Git's bytes are valid UTF-8.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub literal_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Changed paths in Git's output order.
pub struct GitFilesResponse {
    pub(crate) files: Vec<GitCommitFileResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Paths differing between a reference and the current checkout.
pub struct GitComparisonResponse {
    pub(crate) files: Vec<GitFileResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One stash entry with its stable reference and parsed metadata.
pub struct GitStashResponse {
    pub(crate) reference: String,
    /// Immutable object identity; stash positions may change after another push.
    pub oid: String,
    pub(crate) message: String,
    pub(crate) branch: Option<String>,
    pub(crate) date: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Stash entries in Git's native newest-first order.
pub struct GitStashesResponse {
    pub(crate) stashes: Vec<GitStashResponse>,
}

/// Result of checking whether a checkout can proceed without losing local edits.
///
/// `blocking_paths` holds files that are dirty in the working tree *and* differ
/// between HEAD and the target ref. Computing the intersection ourselves avoids
/// parsing Git's stderr, which is localized and therefore unreliable to match.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCheckoutPreflightResponse {
    pub(crate) blocking_paths: Vec<String>,
}

/// Staged files still holding conflict markers, which must never be committed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitConflictMarkerResponse {
    pub(crate) paths: Vec<String>,
}

/// Whether a merge or rebase can start, and what stands in the way.
///
/// The two operations differ, verified against Git rather than assumed: a merge
/// only refuses when a dirty file overlaps what it would write, while a rebase
/// refuses on any uncommitted change at all, related or not. So `blocking_paths`
/// is an overlap set for a merge and the full dirty set for a rebase.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitIntegrationPreflightResponse {
    pub(crate) blocking_paths: Vec<String>,
    pub(crate) blocks_entirely: bool,
}

/// The full identities and exact commits compared by a branch Update.
/// Callers round-trip the entire value when confirming and writing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GitUpdateTarget {
    pub(crate) branch: String,
    pub(crate) head: String,
    pub(crate) upstream: String,
    pub(crate) upstream_head: String,
    // Legacy planner inputs can omit both. Such a snapshot can never
    // match a live target under the reviewed writer lease.
    #[serde(default)]
    pub(crate) upstream_remote: String,
    #[serde(default)]
    pub(crate) upstream_source_ref: String,
}

/// Whether a pull can fast-forward, and how far the two sides have drifted.
///
/// `diverged` is the case the UI has to ask about: both sides have commits the
/// other lacks, so `--ff-only` refuses and the user must pick merge or rebase.
/// `upstream` is absent when the branch tracks nothing, which is itself a reason
/// to stop before running anything.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPullPreflightResponse {
    /// Absent when the current checkout has no fetched upstream commit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) update_target: Option<GitUpdateTarget>,
    pub(crate) upstream: Option<String>,
    pub(crate) ahead: usize,
    pub(crate) behind: usize,
    pub(crate) diverged: bool,
    pub(crate) has_local_changes: bool,
    /// `rebase`, `merge`, or `ffOnly` when `pull.rebase` or `pull.ff` says so;
    /// absent when Git is not configured for a strategy.
    pub configured_strategy: Option<&'static str>,
}

/// A sequential operation Git left half-finished, usually because of a conflict.
///
/// `kind` is empty when nothing is in progress. `step`/`total` are only populated
/// for a rebase, which is the one operation that reports its own progress.
/// `conflicted_paths` comes from porcelain status codes rather than stderr, so it
/// stays correct under a localized Git.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitOperationStateResponse {
    /// Active operation name, or an empty string when no operation is in progress.
    pub kind: String,
    pub(crate) reference: Option<String>,
    pub(crate) step: Option<usize>,
    pub(crate) total: Option<usize>,
    pub(crate) conflicted_paths: Vec<String>,
}

/// Why the remote refused the ref a push sent, read from `git push --porcelain`.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum GitPushRejectionReason {
    /// The remote branch has commits that were never fetched (`fetch first`).
    FetchFirst,
    /// The fetched remote branch has commits the pushed commit does not contain
    /// (`non-fast-forward`).
    NonFastForward,
    /// A `--force-with-lease` push found the remote branch somewhere other than
    /// the commit it was reviewed against (`stale info`).
    StaleInfo,
    /// The remote's own checks refused the update, such as a hook or a branch
    /// protection rule (`[remote rejected]`).
    RemoteRejected,
    /// Any other refusal, such as a tag that already exists.
    Other,
}

/// The structured half of a `git_push_rejected` failure.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPushRejectionResponse {
    /// Why the remote refused the pushed branch, or the first refused ref.
    pub reason: GitPushRejectionReason,
    /// The branch can be updated with the remote commits and pushed again:
    /// `fetchFirst` and `nonFastForward` only.
    pub updatable: bool,
    /// The explanation Git printed in parentheses, such as
    /// `pre-receive hook declined`; absent when it printed none. It comes from
    /// Git or the remote, so hosts show it as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// How a `pushUpdate` ended when it did not fail.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum GitPushUpdateOutcome {
    /// The branch now contains the remote commits and was pushed.
    Pushed,
    /// The merge or rebase stopped on conflicts; nothing was pushed. After the
    /// user resolves them and the operation completes, the same `pushUpdate`
    /// pushes without integrating again.
    Conflicts,
    /// No merge or rebase is in progress, but paths are unmerged, so nothing was
    /// pushed. Git leaves them when it completes the integration and then
    /// cannot restore the autostash cleanly; `stashRestore` then names the stash
    /// entry it kept. The same `pushUpdate` pushes once they are resolved.
    UnresolvedConflicts,
}

/// Result of `git.write` `pushUpdate` beside the usual command fields.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPushUpdateResponse {
    /// Whether the branch was pushed or conflicts stopped it first.
    pub outcome: GitPushUpdateOutcome,
    /// The repository state with the conflicted paths; for `conflicts` and
    /// `unresolvedConflicts` (whose `kind` is empty).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<GitOperationStateResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Line-level blame attribution normalized for editor gutters.
pub struct GitBlameLineResponse {
    pub(crate) line: usize,
    pub(crate) commit_hash: String,
    pub(crate) author_name: String,
    pub(crate) author_time: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Blame attribution ordered by one-based source line.
pub struct GitBlameResponse {
    pub(crate) lines: Vec<GitBlameLineResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One queried snapshot line that could not be mapped onto the pinned revision.
pub struct GitLineHistoryUnmappedLine {
    /// One-based line number in the submitted snapshot.
    pub line: usize,
    /// `new` when the mapping proves the line was inserted; `unreliable` when a
    /// rewrite prevents a trustworthy correspondence to any committed line.
    pub kind: String,
    /// Why an `unreliable` line has no counterpart: `ambiguous` when several
    /// lines fit equally well, `dissimilar` when no replaced line resembles it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One queried snapshot line with an uncommitted edit whose history is that of
/// the committed line it replaced.
pub struct GitLineHistoryRewrittenLine {
    /// One-based line number in the submitted snapshot.
    pub line: usize,
    /// One-based line number of the replaced line in the pinned revision.
    pub revision_line: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
/// A bounded list of changed lines, without context rows.
pub struct GitLineHistoryChanges {
    /// `changed`, `addition` and `removal` rows in file order; within one
    /// replaced block of the local edits, removals come first.
    pub rows: Vec<GitDiffRowResponse>,
    /// True when rows beyond the fixed budget were left out.
    pub truncated: bool,
    /// Index of the row that holds the traced line, when a single line was
    /// traced: Git widens the range to a whole block that was rewritten at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_row: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One hunk of an entry's comparison that intersects the traced lines.
pub struct GitLineHistoryRange {
    /// First parent-side one-based line of the hunk, inclusive.
    pub old_start: usize,
    /// Last parent-side line, inclusive; equals `oldStart` for single-line hunks.
    pub old_end: usize,
    /// First entry-side one-based line, inclusive.
    pub new_start: usize,
    /// Last entry-side line, inclusive.
    pub new_end: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One history entry that touched the traced lines, with positioning metadata.
pub struct GitLineHistoryCommit {
    pub(crate) hash: String,
    /// `commit`, or `merge-first-parent` for merges reported against the first
    /// parent only; branch-internal commits of a merge are not listed separately.
    pub kind: String,
    pub(crate) author_name: String,
    /// Authoring time as Unix seconds, matching `git.blame` attribution.
    pub author_time: i64,
    pub(crate) subject: String,
    /// Workspace-relative path of the file at this entry.
    pub path_at_commit: String,
    /// Previous path when this entry renamed the file, otherwise absent.
    pub previous_path: Option<String>,
    /// Parent revision the metadata diff was taken against; empty for the root
    /// commit, whose comparison base is the empty tree on the client side.
    pub compare_base: String,
    /// Hunks of this entry's comparison that intersect the traced lines.
    pub relevant_ranges: Vec<GitLineHistoryRange>,
    /// The changed lines of those hunks.
    pub changes: GitLineHistoryChanges,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// History of a one-based snapshot line range anchored to one pinned revision.
pub struct GitLineHistoryResponse {
    /// Revision the snapshot mapping and history query were resolved against.
    pub base_commit: String,
    /// Queried lines absent from the pinned revision, in snapshot order.
    pub unmapped_lines: Vec<GitLineHistoryUnmappedLine>,
    /// Queried lines traced through the committed line they edit, in snapshot order.
    pub rewritten_lines: Vec<GitLineHistoryRewrittenLine>,
    /// Uncommitted changes of the queried lines: `oldLine` addresses the pinned
    /// revision and `newLine` the snapshot. Beside an `unreliable` line, the
    /// replaced lines without a counterpart are listed as removals.
    pub local_changes: GitLineHistoryChanges,
    /// Touching entries, newest first, deduplicated across traced intervals.
    pub commits: Vec<GitLineHistoryCommit>,
    /// True when more entries exist beyond the effective limit.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One aligned side-by-side diff row.
pub struct GitDiffRowResponse {
    pub(crate) old_line: Option<usize>,
    pub(crate) new_line: Option<usize>,
    pub(crate) left: Option<String>,
    /// Omitted for `context` and `information` rows, whose two sides always
    /// hold identical text; clients fall back to `left` in that case.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
    /// Rendering category such as context, changed, insertion, deletion, or information.
    pub kind: String,
    pub(crate) hunk_id: Option<String>,
    /// Both sides look equal only after removing a trailing carriage return.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_invisible_change: Option<bool>,
    /// For a `changed` row, the stretches of `left` that differ from `right`, as
    /// half-open UTF-16 column ranges (`diff::inline_changes`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_changes: Option<Vec<[usize; 2]>>,
    /// The stretches of `right` that differ from `left`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_changes: Option<Vec<[usize; 2]>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One original-order display line from a unified diff.
pub struct GitDiffUnifiedLineResponse {
    pub(crate) line_type: String,
    pub(crate) content: String,
    pub(crate) old_line: Option<usize>,
    pub(crate) new_line: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Independently applicable diff hunk and its original patch text.
pub struct GitDiffHunkResponse {
    pub(crate) id: String,
    pub(crate) header: String,
    pub(crate) patch: String,
    /// A rename's content-only patch preserves its file identity when applied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_patch: Option<String>,
    /// First unified line (index into the file's `lines`) this hunk covers.
    /// Present for complete-file diffs, which Core splits into Git-default hunks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_start: Option<usize>,
    /// End-exclusive unified line index; paired with `line_start`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_end: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// A saved file's exact patch and independently rendered document.
pub struct GitDiffFileResponse {
    pub(crate) path: String,
    /// Original Git path for a rename or copy.
    pub original_path: Option<String>,
    /// Git status used by the saved-changes list.
    pub status: String,
    pub(crate) patch: String,
    pub(crate) rows: Vec<GitDiffRowResponse>,
    pub(crate) hunks: Vec<GitDiffHunkResponse>,
    /// Unified lines in Git patch order, with display-only CR normalization.
    pub lines: Vec<GitDiffUnifiedLineResponse>,
    pub(crate) is_binary: bool,
    /// True if display lines omit CR, EOF markers or invalid UTF-8 bytes.
    pub has_lossy_line_endings: bool,
    pub(crate) additions: Option<u64>,
    pub(crate) deletions: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Complete patch plus rendering rows and independently applicable hunks.
pub struct GitDiffResponse {
    pub(crate) patch: String,
    pub(crate) rows: Vec<GitDiffRowResponse>,
    pub(crate) hunks: Vec<GitDiffHunkResponse>,
    /// True when stdout contained invalid UTF-8 replaced by U+FFFD; the
    /// patch bytes are not a faithful representation of the file content.
    #[serde(default)]
    pub has_decoding_loss: bool,
    /// Present only when per-file output was requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<GitDiffFileResponse>>,
}
