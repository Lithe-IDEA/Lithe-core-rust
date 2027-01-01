//! Serializable response models of the project services: workspace snapshots,
//! directory listings, search results, file reads and writes, and local history.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One file or directory in a deterministic workspace tree.
pub struct WorkspaceNode {
    /// Normalized workspace-relative path; empty for the root.
    pub path: String,
    /// Last path component, or the root folder's name.
    pub name: String,
    /// Whether this node is a directory.
    pub is_directory: bool,
    /// Omitted for unloaded directories/files; an empty array is a known directory leaf.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<WorkspaceNode>>,
    /// True when this entry is normally hidden from the project tree (metadata such as `.git`,
    /// `.lithe`, `.DS_Store`, or plugin VCS metadata) and was returned only because
    /// `includeHidden` was requested.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// True when this directory is automatically excluded from workspace indexing (a
    /// plugin-declared generated directory, `.worktree`/`.worktrees`, or a nested linked Git
    /// worktree).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_excluded: bool,
    /// True when this directory is a linked Git worktree checked out inside its own repository
    /// (such as `.claude/worktrees/<name>`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nested_worktree: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Complete visible workspace tree and its flattened file paths.
pub struct WorkspaceSnapshotResponse {
    /// Optional directories that could not be read; hosts must not infer deletions from this inventory.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub incomplete_directories: Vec<String>,
    /// Root of the visible tree; it has no children when the request skipped the tree.
    pub root: WorkspaceNode,
    /// Every visible workspace-relative file path.
    pub files: Vec<String>,
    /// Linked worktrees checked out inside their own repository. They are left
    /// out of `root` and `files`; hosts use them to ignore watcher events.
    pub nested_worktrees: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Visible children of the directories requested by `workspace.listDirectories`.
pub struct DirectoryListingResponse {
    /// One entry per requested directory that still exists and is visible,
    /// in request order.
    pub directories: Vec<DirectoryListing>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One directory's children, each without its own children.
pub struct DirectoryListing {
    /// This listing is reached through a workspace-internal alias and needs refresh on target events.
    pub linked: bool,
    /// Normalized workspace-relative path; empty for the root.
    pub path: String,
    /// Directories first, then case-insensitive names, as in snapshots.
    pub children: Vec<WorkspaceNode>,
    /// Nested linked worktrees directly inside this directory, which
    /// `children` leaves out.
    pub nested_worktrees: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// File, content, or symbol match with optional source location.
pub struct SearchMatch {
    /// Result category: file path, file content, or symbol.
    pub kind: String,
    /// Workspace-relative path of the matched file.
    pub path: String,
    /// One-based line of a content match; absent for file and symbol matches.
    pub line: Option<usize>,
    /// Text shown for the match: the trimmed line, the path, or the symbol name.
    /// With `sourceLine`, a content match's line as a result row shows it.
    pub preview: String,
    /// Symbol name of a symbol match.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol_name: Option<String>,
    /// Matching fragments in the displayed name, measured in UTF-16 code units.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub name_match_ranges: Vec<SearchNameRange>,
    /// Original content line, present only when requested by the host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_line: Option<String>,
    /// Content match ranges in UTF-16 units of `sourceLine`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub content_match_ranges: Vec<SearchNameRange>,
    /// Content match ranges in UTF-16 units of `preview`, present with
    /// `sourceLine`: the preview is then the line as a result row shows it
    /// ([`lithe_text::line_preview`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preview_ranges: Vec<SearchNameRange>,
    /// Name relevance computed before category truncation; absent for content search.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matching_degree: Option<i32>,
    /// Git ignore status for a returned name; absent when Git cannot answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_ignored: Option<bool>,
}

/// One half-open matched fragment in a displayed file or symbol name.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchNameRange {
    /// First matched UTF-16 code unit.
    pub start: usize,
    /// Matched length in UTF-16 code units.
    pub length: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Bounded, deterministically ordered search matches.
pub struct SearchResponse {
    /// Matches in result order, already capped per category.
    pub matches: Vec<SearchMatch>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Preview of replacements occurring on one source line.
pub struct ReplacementMatch {
    /// One-based line holding the replaced occurrences.
    pub line: usize,
    /// The line before replacement.
    pub before: String,
    /// The line after every occurrence on it is replaced.
    pub after: String,
    /// Number of occurrences replaced on this line.
    pub occurrence_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// All preview matches and resulting text for one file.
pub struct ReplacementFile {
    /// Workspace-relative path of the file.
    pub path: String,
    /// Changed lines in line order.
    pub matches: Vec<ReplacementMatch>,
    /// Whole file text after replacement.
    pub replacement_text: String,
    /// SHA-256 of previewed disk bytes; absent when an editor snapshot supplied the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_identity: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Non-mutating replacement preview grouped by workspace-relative path.
pub struct ReplacementPreviewResponse {
    /// Files with at least one replacement, sorted by path.
    pub files: Vec<ReplacementFile>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Decoded contents read from one workspace-relative path.
pub struct FileReadResponse {
    /// Normalized workspace-relative path that was read.
    pub path: String,
    /// Decoded text without the byte order mark.
    pub text: String,
    /// Stable id of the encoding used to decode `text`.
    pub encoding: String,
    /// A leading byte order mark was present and is not part of `text`.
    pub has_bom: bool,
    /// Invalid bytes were replaced with U+FFFD (explicit `encoding` only).
    pub lossy: bool,
    /// SHA-256 (lowercase hex) of the exact bytes read.
    pub identity: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Path and byte count produced by a successful file write.
pub struct FileWriteResponse {
    /// Normalized workspace-relative path that was written.
    pub path: String,
    /// Encoded length including any byte order mark.
    pub bytes_written: usize,
    /// Stable id of the encoding the text was written with.
    pub encoding: String,
    /// A byte order mark was written.
    pub has_bom: bool,
    /// SHA-256 (lowercase hex) of the exact bytes written.
    pub identity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
/// Who caused a local-history snapshot, as the host knows it. Hosts pass it with
/// `history.record` and `history.snapshotBatch`; Core keeps it with the snapshot and returns it
/// unchanged, so the history can say who saved or changed the file. Snapshots recorded before
/// the field existed, or without it, have none.
pub struct HistoryActor {
    /// `user` (the user's own action, such as Save, a Git operation or a delete),
    /// `autoSave` (the editor's auto-save), `plugin` (a plugin, named by `id`),
    /// `externalProgram` (a program outside Lithe changed the file on disk) or `lithe`
    /// (Lithe itself, such as the project baseline); see [`crate::is_valid_actor`].
    pub kind: String,
    /// The plugin's identifier when `kind` is `plugin`; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Metadata for one retained local-history snapshot.
pub struct HistoryEntryResponse {
    /// Snapshot identity, unique within the file's history.
    pub id: String,
    /// Capture time in seconds since the Unix epoch.
    pub timestamp: i64,
    /// Workspace-relative path of the file the snapshot belongs to.
    pub relative_path: String,
    /// Why the snapshot was taken, such as `projectBaseline`; see [`crate::is_valid_reason`].
    pub reason: String,
    /// Storage-relative path of the snapshot content, read with `history.content`.
    pub content_path: String,
    /// Size of the snapshot content in bytes.
    pub byte_count: usize,
    /// User label assigned through `history.rename`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Batch the snapshot was taken in, shared by every file `history.snapshotBatch` recorded
    /// for one operation such as a Git update.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    /// Who caused the snapshot, when the host said so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<HistoryActor>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Local-history entries in deterministic newest-first order.
pub struct HistoryEntriesResponse {
    /// Snapshot metadata, newest first.
    pub entries: Vec<HistoryEntryResponse>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Result of `history.snapshotBatch`: the snapshots one operation recorded before it ran.
pub struct HistorySnapshotBatchResponse {
    /// Identity shared by every snapshot of the batch.
    pub operation_id: String,
    /// Snapshots recorded, in path order. Files whose text already matches their latest
    /// snapshot, binary or oversized files, and ignored or hidden files are not recorded.
    pub entries: Vec<HistoryEntryResponse>,
    /// Whether more files were affected than one batch records.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One snapshot listed under a directory, with whether its file still exists.
pub struct HistoryDirectoryEntry {
    /// The snapshot.
    #[serde(flatten)]
    pub entry: HistoryEntryResponse,
    /// Whether the file is still present in the workspace.
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// One change in a directory's history: a batch's snapshots together, or a single snapshot.
pub struct HistoryDirectoryEvent {
    /// Stable identity: the batch's operation ID, or the snapshot ID for a single snapshot.
    pub id: String,
    /// Capture time of the newest snapshot in the event, in seconds since the Unix epoch.
    pub timestamp: i64,
    /// Reason shared by the event's snapshots.
    pub reason: String,
    /// Whether the event is a `history.snapshotBatch` batch.
    pub batch: bool,
    /// Snapshots in path order.
    pub entries: Vec<HistoryDirectoryEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
/// Result of `history.directoryEvents`, newest first.
pub struct HistoryDirectoryEventsResponse {
    /// Changes under the directory, newest first.
    pub events: Vec<HistoryDirectoryEvent>,
    /// Files under the directory that have snapshots but no longer exist, sorted.
    pub deleted_paths: Vec<String>,
    /// Whether older events were left out to keep the answer bounded.
    pub truncated: bool,
}
