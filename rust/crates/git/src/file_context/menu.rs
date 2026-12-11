//! Single-file Git context menu status projection and optimistic staging.

use super::PendingStaging;
use crate::contracts::GitChange;
use lithe_platform::paths::slash_separated;
use lithe_platform::Platform;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Serialize;
use std::path::Path;

// Bounded frame limits keep streaming status/rename scans well under the 32 MiB
// capture cap while rejecting malformed or oversized matching records.
const MAX_RENAME_STATUS_BYTES: usize = 16;
const MAX_RENAME_SOURCE_BYTES: usize = 64 * 1024;
const MAX_STATUS_HEADER_BYTES: usize = 512;
const MAX_MATCHED_STATUS_RECORDS: usize = 8;

/// Single-file Git context menu state and action availability.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FileMenu {
    /// Whether the file is tracked in `HEAD` or has a non-addition change.
    pub(super) tracked: bool,
    /// Whether Git ignores the file.
    pub(super) ignored: bool,
    /// Active index or working-tree change for the file, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) change: Option<GitChange>,
    /// Enabled standard Git context menu actions.
    pub(super) actions: FileMenuActions,
}

/// Enabled standard Git context menu actions for one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FileMenuActions {
    /// Whether the file can be staged and committed.
    pub(super) stage_and_commit: bool,
    /// Whether the file can be staged.
    pub(super) stage: bool,
    /// Whether the file can be unstaged.
    pub(super) unstage: bool,
    /// Whether a diff can be opened for the file.
    pub(super) show_diff: bool,
    /// Whether Git blame annotation is available for the file.
    pub(super) annotate: bool,
    /// Whether the file can be rolled back.
    pub(super) rollback: bool,
}

impl FileMenuActions {
    const fn none() -> Self {
        Self {
            stage_and_commit: false,
            stage: false,
            unstage: false,
            show_diff: false,
            annotate: false,
            rollback: false,
        }
    }
}

#[derive(Debug)]
enum ObservedFile {
    Ignored,
    Changed(GitChange),
    CleanTracked,
    AbsentOrDirectory,
}

impl ObservedFile {
    fn into_menu(self) -> FileMenu {
        match self {
            Self::Ignored => FileMenu {
                tracked: false,
                ignored: true,
                change: None,
                actions: FileMenuActions::none(),
            },
            Self::AbsentOrDirectory => FileMenu {
                tracked: false,
                ignored: false,
                change: None,
                actions: FileMenuActions::none(),
            },
            Self::CleanTracked => FileMenu {
                tracked: true,
                ignored: false,
                change: None,
                actions: FileMenuActions {
                    annotate: true,
                    ..FileMenuActions::none()
                },
            },
            Self::Changed(change) => {
                // Intent-to-add (`" A"`) and staged additions (`"A*"`) have no `HEAD`
                // history yet, so blame annotation stays disabled alongside untracked files.
                let tracked = !change.untracked
                    && change.status != "??"
                    && !change.status.starts_with('A')
                    && change.status != " A";
                let needs_stage = !change.staged || change.worktree;
                let actions = FileMenuActions {
                    stage_and_commit: change.can_toggle_staging && needs_stage,
                    stage: change.can_toggle_staging && needs_stage,
                    unstage: change.can_toggle_staging && !needs_stage,
                    show_diff: true,
                    annotate: tracked,
                    rollback: true,
                };
                FileMenu {
                    tracked,
                    ignored: false,
                    change: Some(change),
                    actions,
                }
            }
        }
    }
}

pub(super) fn resolve_menu(
    resolved_root: &Path,
    resolved_root_slash: &str,
    relative: &str,
    pending_staging: &[PendingStaging],
) -> Result<FileMenu, CoreError> {
    let mut observed = observe_file(resolved_root_slash, relative)?;
    if let ObservedFile::Changed(ref mut change) = observed {
        apply_pending_staging(resolved_root, resolved_root_slash, pending_staging, change)?;
    }
    Ok(observed.into_menu())
}

fn observe_file(root: &str, relative: &str) -> Result<ObservedFile, CoreError> {
    if let Some(observed) = observe_status(root, relative)? {
        return Ok(observed);
    }
    match super::resolve_indexed_path(root, relative)? {
        super::IndexedPath::Exact => Ok(ObservedFile::CleanTracked),
        super::IndexedPath::Alias(alias) => {
            Ok(observe_status(root, &alias)?.unwrap_or(ObservedFile::CleanTracked))
        }
        super::IndexedPath::MissingOrAmbiguous => Ok(ObservedFile::AbsentOrDirectory),
    }
}

fn observe_status(root: &str, path: &str) -> Result<Option<ObservedFile>, CoreError> {
    let entries = query_status(root, &[path], path)?;
    match select_matching_change(entries, path) {
        Some(change) if change.status == "!!" => Ok(Some(ObservedFile::Ignored)),
        Some(change) => Ok(Some(ObservedFile::Changed(recover_staged_rename(
            root, path, change,
        )?))),
        None => Ok(None),
    }
}

fn query_status(root: &str, paths: &[&str], relative: &str) -> Result<Vec<GitChange>, CoreError> {
    let mut arguments = vec![
        "--literal-pathspecs".to_string(),
        "-c".to_string(),
        "core.quotepath=false".to_string(),
        "status".to_string(),
        "--porcelain=v2".to_string(),
        "--ignore-submodules=none".to_string(),
        "--untracked-files=all".to_string(),
        "--ignored=traditional".to_string(),
        "-z".to_string(),
        "--".to_string(),
    ];
    arguments.extend(paths.iter().map(|path| (*path).to_string()));
    let mut records = StatusRecords::new(relative.as_bytes());
    crate::observe_git_nul_stdout(root, &arguments, "Git status failed", &mut |chunk| {
        records.read(chunk);
    })?;
    let matched = records.into_bytes()?;
    Ok(crate::parse_status(&matched, true))
}

// `git rm --cached` emits both a staged deletion (`D `) and an untracked copy (`??`)
// for the same path; prefer the tracked/staged record over untracked or ignored fallbacks.
fn select_matching_change(changes: Vec<GitChange>, relative: &str) -> Option<GitChange> {
    let mut untracked = None;
    let mut ignored = None;
    for entry in changes {
        if entry.path != relative {
            continue;
        }
        if entry.status != "!!" && !entry.untracked {
            return Some(entry);
        }
        if entry.status != "!!" {
            untracked.get_or_insert(entry);
        } else {
            ignored.get_or_insert(entry);
        }
    }
    untracked.or(ignored)
}

fn is_staged_add(status: &str) -> bool {
    matches!(status, "A " | "AM" | "AD" | "AT")
}

// `git status` lets `status.renameLimit` override `diff.renameLimit`, while the
// cached diff probe reads only `diff.renameLimit`. Forward an explicit status
// limit so inexact staged rename detection stays aligned with repository status.
fn status_rename_limit(root: &str) -> Result<Option<i64>, CoreError> {
    let arguments = [
        "config".to_string(),
        "--type=int".to_string(),
        "--get".to_string(),
        "status.renameLimit".to_string(),
    ];
    let configured = crate::capture_git_with_options(root, &arguments, None, true)?
        .into_command_response(&arguments);
    if configured.exit_code == 1 {
        return Ok(None);
    }
    if configured.exit_code != 0 {
        return Err(
            CoreError::new(ErrorCode::ProcessFailed, "Could not read Git configuration")
                .with_details(configured.output),
        );
    }
    let limit = configured.stdout.trim().parse::<i64>().map_err(|_| {
        CoreError::new(ErrorCode::ParseFailed, "Could not parse Git configuration")
            .with_details(configured.stdout)
    })?;
    Ok(Some(limit))
}

// Single-path `git status` reports a staged rename destination as an addition (`A*`).
// Probe `HEAD` first (unborn `HEAD` cannot contain renames), stream staged renames in
// bounded memory, then re-query `git status` with both paths so repository-local
// `status.renames = false` configuration is still honored.
fn recover_staged_rename(
    root: &str,
    relative: &str,
    change: GitChange,
) -> Result<GitChange, CoreError> {
    if !is_staged_add(&change.status) {
        return Ok(change);
    }
    let head_check = crate::capture_git_with_options(
        root,
        &[
            "rev-parse".to_string(),
            "--verify".to_string(),
            "--quiet".to_string(),
            "HEAD".to_string(),
        ],
        None,
        true,
    )?;
    if head_check.exit_code != 0 {
        return Ok(change);
    }

    let mut arguments = vec!["-c".to_string(), "core.quotepath=false".to_string()];
    if let Some(limit) = status_rename_limit(root)? {
        arguments.push("-c".to_string());
        arguments.push(format!("diff.renameLimit={limit}"));
    }
    arguments.extend([
        "diff".to_string(),
        "--cached".to_string(),
        "--name-status".to_string(),
        "-M".to_string(),
        "--diff-filter=R".to_string(),
        "-z".to_string(),
        "HEAD".to_string(),
    ]);
    let mut records = RenameRecords::new(relative.as_bytes());
    crate::observe_git_nul_stdout(
        root,
        &arguments,
        "Could not read staged Git renames",
        &mut |chunk| {
            records.read(chunk);
        },
    )?;
    let Some(source_bytes) = records.into_source()? else {
        return Ok(change);
    };
    let source = std::str::from_utf8(&source_bytes).map_err(|_| {
        CoreError::new(
            ErrorCode::ParseFailed,
            "Git rename source path is not UTF-8",
        )
    })?;
    let confirmed = query_status(root, &[relative, source], relative)?;
    Ok(select_matching_change(confirmed, relative)
        .filter(|entry| entry.status != "!!")
        .unwrap_or(change))
}

fn apply_pending_staging(
    resolved_root: &Path,
    resolved_root_slash: &str,
    pending_staging: &[PendingStaging],
    change: &mut GitChange,
) -> Result<(), CoreError> {
    for op in pending_staging {
        lithe_protocol::cancellation::check()?;
        if !op_matches_root(resolved_root, resolved_root_slash, &op.root) {
            continue;
        }
        if !op_matches_change(op, change) {
            continue;
        }
        if change.can_toggle_staging {
            change.staged = op.stage;
            change.worktree = !op.stage;
        }
    }
    Ok(())
}

fn op_matches_root(resolved_root: &Path, resolved_root_slash: &str, op_root: &str) -> bool {
    if slash_separated(op_root, Platform::HOST) == resolved_root_slash {
        return true;
    }
    crate::canonicalize_simplified(Path::new(op_root))
        .ok()
        .is_some_and(|canonical| canonical == resolved_root)
}

fn op_matches_change(op: &PendingStaging, change: &GitChange) -> bool {
    if op.all {
        return true;
    }
    op.paths.iter().any(|path| {
        path == &change.path
            || change.original_path.as_deref() == Some(path.as_str())
            || (path.len() > 1
                && path.ends_with('/')
                && (change.path.starts_with(path.as_str())
                    || change
                        .original_path
                        .as_deref()
                        .is_some_and(|orig| orig.starts_with(path.as_str()))))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusField {
    Entry,
    SkipRenameOrigin { non_empty: bool },
    KeepRenameOrigin,
    Ended,
}

/// Streaming NUL-framed `git status --porcelain=v2 -z` filter that retains only
/// matching records for `target` and requires a trailing empty NUL field to confirm
/// complete stdout without truncation.
struct StatusRecords<'a> {
    target: &'a [u8],
    max_entry_bytes: usize,
    field: StatusField,
    entry_first_byte: Option<u8>,
    partial: Vec<u8>,
    skipping: bool,
    pending_rename_entry: Vec<u8>,
    matched_output: Vec<u8>,
    matched_count: usize,
    malformed: bool,
}

impl<'a> StatusRecords<'a> {
    fn new(target: &'a [u8]) -> Self {
        Self {
            target,
            max_entry_bytes: target.len().saturating_add(MAX_STATUS_HEADER_BYTES),
            field: StatusField::Entry,
            entry_first_byte: None,
            partial: Vec::new(),
            skipping: false,
            pending_rename_entry: Vec::new(),
            matched_output: Vec::new(),
            matched_count: 0,
            malformed: false,
        }
    }

    fn read(&mut self, bytes: &[u8]) {
        for piece in bytes.split_inclusive(|&byte| byte == 0) {
            if self.malformed {
                return;
            }
            if self.field == StatusField::Ended {
                self.malformed = true;
                return;
            }
            let Some(tail) = piece.strip_suffix(b"\0") else {
                self.append_fragment(piece);
                return;
            };
            self.finish_field(tail);
        }
    }

    fn append_fragment(&mut self, fragment: &[u8]) {
        if fragment.is_empty() {
            return;
        }
        match &mut self.field {
            StatusField::Entry => {
                if self.entry_first_byte.is_none() {
                    self.entry_first_byte = Some(fragment[0]);
                }
                if !self.skipping {
                    if fragment.len() > self.max_entry_bytes - self.partial.len() {
                        self.partial.clear();
                        self.skipping = true;
                    } else {
                        self.partial.extend_from_slice(fragment);
                    }
                }
            }
            StatusField::SkipRenameOrigin { non_empty } => {
                *non_empty = true;
            }
            StatusField::KeepRenameOrigin => {
                if !self.skipping {
                    if fragment.len() > MAX_RENAME_SOURCE_BYTES - self.partial.len() {
                        self.partial.clear();
                        self.skipping = true;
                    } else {
                        self.partial.extend_from_slice(fragment);
                    }
                }
            }
            StatusField::Ended => {
                self.malformed = true;
            }
        }
    }

    fn finish_field(&mut self, tail: &[u8]) {
        match &mut self.field {
            StatusField::Entry => {
                if self.entry_first_byte.is_none() && !tail.is_empty() {
                    self.entry_first_byte = Some(tail[0]);
                }
                let first_byte = self.entry_first_byte.take();
                if first_byte.is_none() && !self.skipping && self.partial.is_empty() {
                    self.field = StatusField::Ended;
                    return;
                }
                if self.skipping || tail.len() > self.max_entry_bytes - self.partial.len() {
                    self.partial.clear();
                    self.skipping = false;
                    if first_byte == Some(b'2') {
                        self.field = StatusField::SkipRenameOrigin { non_empty: false };
                    }
                    return;
                }
                let record = if self.partial.is_empty() {
                    tail
                } else {
                    self.partial.extend_from_slice(tail);
                    &self.partial
                };
                let matches = status_record_path(record) == Some(self.target);
                if first_byte == Some(b'2') {
                    if matches && self.matched_count < MAX_MATCHED_STATUS_RECORDS {
                        self.pending_rename_entry.clear();
                        self.pending_rename_entry.extend_from_slice(record);
                        self.field = StatusField::KeepRenameOrigin;
                    } else {
                        self.field = StatusField::SkipRenameOrigin { non_empty: false };
                    }
                } else if matches && self.matched_count < MAX_MATCHED_STATUS_RECORDS {
                    self.matched_output.extend_from_slice(record);
                    self.matched_output.push(0);
                    self.matched_count += 1;
                }
                self.partial.clear();
                self.skipping = false;
            }
            StatusField::SkipRenameOrigin { non_empty } => {
                if !*non_empty && tail.is_empty() {
                    self.malformed = true;
                    return;
                }
                self.partial.clear();
                self.skipping = false;
                self.field = StatusField::Entry;
            }
            StatusField::KeepRenameOrigin => {
                if self.skipping || tail.len() > MAX_RENAME_SOURCE_BYTES - self.partial.len() {
                    self.malformed = true;
                    return;
                }
                let origin = if self.partial.is_empty() {
                    tail
                } else {
                    self.partial.extend_from_slice(tail);
                    &self.partial
                };
                if origin.is_empty() {
                    self.malformed = true;
                    return;
                }
                self.matched_output
                    .extend_from_slice(&self.pending_rename_entry);
                self.matched_output.push(0);
                self.matched_output.extend_from_slice(origin);
                self.matched_output.push(0);
                self.matched_count += 1;
                self.pending_rename_entry.clear();
                self.partial.clear();
                self.skipping = false;
                self.field = StatusField::Entry;
            }
            StatusField::Ended => {
                self.malformed = true;
            }
        }
    }

    fn into_bytes(self) -> Result<Vec<u8>, CoreError> {
        if self.field == StatusField::Ended && !self.malformed {
            Ok(self.matched_output)
        } else {
            Err(CoreError::new(
                ErrorCode::ParseFailed,
                "Git did not return a complete status list",
            ))
        }
    }
}

fn status_record_path(record: &[u8]) -> Option<&[u8]> {
    match record.first()? {
        b'?' if record.starts_with(b"? ") => Some(&record[2..]),
        b'!' if record.starts_with(b"! ") => Some(&record[2..]),
        kind @ (b'1' | b'2' | b'u') => {
            let spaces = match kind {
                b'1' => 8,
                b'2' => 9,
                _ => 10,
            };
            let mut offset = 0;
            for _ in 0..spaces {
                let next = record[offset..].iter().position(|&byte| byte == b' ')?;
                offset += next + 1;
            }
            Some(&record[offset..])
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenameField {
    Status,
    Source,
    Dest,
    Ended,
}

/// Streaming NUL-framed `git diff --cached --name-status -M --diff-filter=R -z`
/// scanner that extracts the staged rename source for `target` in bounded memory and
/// requires a trailing empty NUL field to confirm completion.
struct RenameRecords<'a> {
    target: &'a [u8],
    field: RenameField,
    partial: Vec<u8>,
    current_source: Vec<u8>,
    source_oversized: bool,
    skipping_dest: bool,
    found_source: Option<Vec<u8>>,
    malformed: bool,
}

impl<'a> RenameRecords<'a> {
    fn new(target: &'a [u8]) -> Self {
        Self {
            target,
            field: RenameField::Status,
            partial: Vec::new(),
            current_source: Vec::new(),
            source_oversized: false,
            skipping_dest: false,
            found_source: None,
            malformed: false,
        }
    }

    fn read(&mut self, bytes: &[u8]) {
        for piece in bytes.split_inclusive(|&byte| byte == 0) {
            if self.malformed {
                return;
            }
            if self.field == RenameField::Ended {
                self.malformed = true;
                return;
            }
            let Some(tail) = piece.strip_suffix(b"\0") else {
                self.append_fragment(piece);
                return;
            };
            self.finish_field(tail);
        }
    }

    fn append_fragment(&mut self, fragment: &[u8]) {
        match self.field {
            RenameField::Status => {
                if fragment.len() > MAX_RENAME_STATUS_BYTES - self.partial.len() {
                    self.malformed = true;
                } else {
                    self.partial.extend_from_slice(fragment);
                }
            }
            RenameField::Source => {
                if !self.source_oversized {
                    if fragment.len() > MAX_RENAME_SOURCE_BYTES - self.partial.len() {
                        self.partial.clear();
                        self.source_oversized = true;
                    } else {
                        self.partial.extend_from_slice(fragment);
                    }
                }
            }
            RenameField::Dest => {
                if !self.skipping_dest {
                    if fragment.len() > self.target.len() - self.partial.len() {
                        self.partial.clear();
                        self.skipping_dest = true;
                    } else {
                        self.partial.extend_from_slice(fragment);
                    }
                }
            }
            RenameField::Ended => {
                self.malformed = true;
            }
        }
    }

    fn finish_field(&mut self, tail: &[u8]) {
        match self.field {
            RenameField::Status => {
                if tail.len() > MAX_RENAME_STATUS_BYTES - self.partial.len() {
                    self.malformed = true;
                    return;
                }
                let status = if self.partial.is_empty() {
                    tail
                } else {
                    self.partial.extend_from_slice(tail);
                    &self.partial
                };
                if status.is_empty() {
                    self.field = RenameField::Ended;
                } else if is_rename_status(status) {
                    self.partial.clear();
                    self.field = RenameField::Source;
                } else {
                    self.malformed = true;
                }
            }
            RenameField::Source => {
                if !self.source_oversized {
                    if tail.len() > MAX_RENAME_SOURCE_BYTES - self.partial.len() {
                        self.partial.clear();
                        self.source_oversized = true;
                    } else {
                        self.partial.extend_from_slice(tail);
                        if self.partial.is_empty() {
                            self.malformed = true;
                            return;
                        }
                        std::mem::swap(&mut self.current_source, &mut self.partial);
                        self.partial.clear();
                    }
                }
                self.field = RenameField::Dest;
            }
            RenameField::Dest => {
                if !self.skipping_dest && tail.len() <= self.target.len() - self.partial.len() {
                    let dest = if self.partial.is_empty() {
                        tail
                    } else {
                        self.partial.extend_from_slice(tail);
                        &self.partial
                    };
                    if dest.is_empty() {
                        self.malformed = true;
                        return;
                    }
                    if dest == self.target {
                        if self.source_oversized {
                            self.malformed = true;
                            return;
                        }
                        if self.found_source.is_none() {
                            self.found_source = Some(std::mem::take(&mut self.current_source));
                        }
                    }
                }
                self.skipping_dest = false;
                self.partial.clear();
                self.current_source.clear();
                self.source_oversized = false;
                self.field = RenameField::Status;
            }
            RenameField::Ended => {
                self.malformed = true;
            }
        }
    }

    fn into_source(self) -> Result<Option<Vec<u8>>, CoreError> {
        if self.field == RenameField::Ended && !self.malformed {
            Ok(self.found_source)
        } else {
            Err(CoreError::new(
                ErrorCode::ParseFailed,
                "Git did not return a complete staged rename list",
            ))
        }
    }
}

fn is_rename_status(status: &[u8]) -> bool {
    status.starts_with(b"R") && status[1..].iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_records_match_across_arbitrary_chunk_splits() {
        let input = b"R085\0unrelated-very-long-source.txt\0unrelated-very-long-dest.txt\0R100\0old/\xC3\xA9cole.go\0new/\xC3\xA9cole.go\0R100\0another-src.txt\0another-dst.txt\0\0";
        let target = "new/école.go".as_bytes();
        for split in 0..=input.len() {
            let mut records = RenameRecords::new(target);
            records.read(&input[..split]);
            records.read(&input[split..]);
            assert_eq!(
                records.into_source().unwrap().as_deref(),
                Some("old/école.go".as_bytes()),
                "split at {split}"
            );
        }

        let mut single_bytes = RenameRecords::new(target);
        for chunk in input.chunks(1) {
            single_bytes.read(chunk);
        }
        assert_eq!(
            single_bytes.into_source().unwrap().as_deref(),
            Some("old/école.go".as_bytes())
        );

        let mut empty = RenameRecords::new(target);
        empty.read(b"\0");
        assert_eq!(empty.into_source().unwrap(), None);
    }

    #[test]
    fn rename_records_reject_malformed_and_truncated_streams() {
        let cases: &[&[u8]] = &[
            b"",
            b"R100",
            b"R100\0",
            b"R100\0old.txt",
            b"R100\0old.txt\0",
            b"R100\0old.txt\0new.txt",
            b"R100\0old.txt\0new.txt\0",
            b"R100\0\0new.txt\0\0",
            b"R100\0old.txt\0\0",
            b"M\0old.txt\0new.txt\0\0",
            b"C100\0old.txt\0new.txt\0\0",
            b"R100\0old.txt\0new.txt\0\0extra",
            b"R100\0old.txt\0new.txt\0\0\0",
            b"\0\0",
        ];
        for input in cases {
            let mut records = RenameRecords::new(b"new.txt");
            for chunk in input.chunks(1) {
                records.read(chunk);
            }
            assert!(
                matches!(
                    records.into_source().unwrap_err().code,
                    ErrorCode::ParseFailed
                ),
                "expected ParseFailed for {input:?}"
            );
        }
    }

    #[test]
    fn rename_records_stream_past_32_mib_with_bounded_memory() {
        let mut records = RenameRecords::new(b"target-new.txt");
        let padding = "x".repeat(220);
        let record = format!("R100\0old/{padding}\0new/{padding}\0");
        let repeats = (33 * 1024 * 1024) / record.len() + 1;
        for _ in 0..repeats {
            records.read(record.as_bytes());
        }
        records.read(b"R100\0target-old.txt\0target-new.txt\0\0");
        assert_eq!(
            records.into_source().unwrap().as_deref(),
            Some(b"target-old.txt".as_slice())
        );
    }

    #[test]
    fn status_records_filter_target_and_consume_skipped_rename_origins() {
        let oversized = "x".repeat(600);
        let input = format!(
            "2 R. N... 100644 100644 100644 1111111111111111111111111111111111111111 1111111111111111111111111111111111111111 R100 {oversized}\0? target.txt\0\
             2 R. N... 100644 100644 100644 2222222222222222222222222222222222222222 2222222222222222222222222222222222222222 R100 target.txt\0orig.txt\0\
             ? other.txt\0\0"
        );
        for split in 0..=input.len() {
            let mut records = StatusRecords::new(b"target.txt");
            records.read(&input.as_bytes()[..split]);
            records.read(&input.as_bytes()[split..]);
            let bytes = records.into_bytes().unwrap();
            let parsed = crate::parse_status(&bytes, true);
            assert_eq!(parsed.len(), 1, "split at {split}: {parsed:?}");
            assert_eq!(parsed[0].path, "target.txt");
            assert_eq!(parsed[0].original_path.as_deref(), Some("orig.txt"));
            assert_eq!(parsed[0].status, "R ");
        }
    }

    #[test]
    fn status_records_reject_truncated_and_trailing_streams() {
        let cases: &[&[u8]] = &[
            b"",
            b"? target.txt",
            b"? target.txt\0",
            b"? target.txt\0\0extra",
            b"2 R. N... 100644 100644 100644 1 1 R100 target.txt\0\0",
            b"2 R. N... 100644 100644 100644 1 1 R100 other.txt\0\0",
        ];
        for input in cases {
            let mut records = StatusRecords::new(b"target.txt");
            for chunk in input.chunks(1) {
                records.read(chunk);
            }
            assert!(
                matches!(
                    records.into_bytes().unwrap_err().code,
                    ErrorCode::ParseFailed
                ),
                "expected ParseFailed for {input:?}"
            );
        }
    }
}
