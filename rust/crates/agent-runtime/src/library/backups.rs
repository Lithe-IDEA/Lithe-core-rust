//! Backups of the files Core replaces in an agent's configuration, and
//! `agentProviders.restore`, which puts them back; and the same backups of
//! the library's own skills, which no restore command reads.
//!
//! Before Core replaces one of an agent's files, it keeps the file's bytes in
//! the library directory, which the host puts in the platform's application
//! data and never in the app bundle, an install directory, a temporary
//! directory or next to the CLI's own files. Every replacement goes through
//! here: a declared file that a library change (MCP servers, hooks,
//! environment variables) or a providers change edits, the instruction file
//! a library change writes, and a document file a library change writes or
//! removes. Linking a skill replaces no file and keeps nothing.
//!
//! ```text
//! <library>/backups/<agent>/record.json       what Core keeps per file
//! <library>/backups/<agent>/baseline/<file>   the bytes before Lithe's first change
//! <library>/backups/<agent>/history/<entry>   the bytes before each later change
//! <library>/backups/<skill>/...               the same for a library skill's SKILL.md
//! <library>/backups/<skill>/replaced/         the skill directory the last reinstall replaced
//! ```
//!
//! `<agent>` and `<file>` are digests of the agent's record key and the
//! file's backup ID (`AgentPaths::backup_id`), so no name a plugin chose
//! becomes a path. A document file's own backup ID is
//! `<category>:<file name>`, which `AgentPaths::backup_path` turns back
//! into its path in the category's directory. `<skill>` is the digest of [`skill_key`], which holds a
//! `:` that no agent key holds, so a skill and an agent never share one.
//! A skill's backups go with the skill when it is removed.
//!
//! - One file has one backup ID, whichever kind of change reaches it, so it
//!   has one baseline: the file as it was before Lithe's first change since
//!   the last restore; later changes never replace it. A file that did not
//!   exist is kept as "absent", and restoring it removes the file Lithe
//!   created.
//! - The record holds the digest of what Lithe last wrote, or that Lithe
//!   removed the file, so a read can tell whether something else changed
//!   the file since.
//! - History keeps the bytes before each change and before each restore, the
//!   newest [`MAX_HISTORY`] per agent.
//! - Every directory is owner-only and every file is created owner-only. The
//!   bytes may hold secrets: they are never logged, sent to a plugin or
//!   answered; restore answers identify unresolved entries only by backup ID.
//!
//! A backup is written before the file is replaced and taken back when the
//! file cannot be written, so a change either has its backup or did not
//! happen.

use super::{
    agent_paths, configurable_agent, digest, ensure_private_directory, leftover_kept, read_bounded,
    real_file, refusal, remove_leftover, require_user, user_action_required, write_failed,
    write_replacing, Config, Leftover, Library, INSTRUCTIONS_BACKUP_ID,
    MAX_CONFIGURATION_FILE_BYTES, MAX_LIBRARY_FILE_BYTES,
};
use crate::{log, Runtime};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

mod directories;

const BACKUPS_DIRECTORY: &str = "backups";
/// The skill directory a reinstall replaced, in the skill's backups.
const REPLACED_DIRECTORY: &str = "replaced";
const RECORD_FILE: &str = "record.json";
const RESTORE_CURSOR: &str = "restore-cursor.json";
const BASELINE_DIRECTORY: &str = "baseline";
const HISTORY_DIRECTORY: &str = "history";
/// Suffix of a history entry that stands for a file that did not exist.
const ABSENT_SUFFIX: &str = ".absent";
/// What a record keeps as written for a file Lithe removed: no digest is
/// this word.
const REMOVED: &str = "removed";

/// History entries kept per agent; the oldest go first.
pub(super) const MAX_HISTORY: usize = 20;

/// What Core keeps about one backed-up file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FileRecord {
    /// Whether the file existed before Lithe's first change.
    existed: bool,
    /// When the baseline was kept, in milliseconds since the epoch.
    saved_at_ms: i64,
    /// SHA-256 of the bytes Lithe last wrote, in lowercase hex, or
    /// [`REMOVED`] when Lithe last removed the file.
    written: String,
}

impl FileRecord {
    /// Whether `current`, what the file holds now (`None`: nothing), is
    /// what Lithe last left there.
    fn left(&self, current: Option<&[u8]>) -> bool {
        match current {
            Some(bytes) => digest(bytes) == self.written,
            None => self.written == REMOVED,
        }
    }
}

/// One agent's backups, by backup ID (`AgentPaths::backup_id`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    files: BTreeMap<String, FileRecord>,
}

/// What `agentLibrary.read` and `agentProviders.read` report about an
/// agent's backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Status {
    /// When the oldest baseline was kept.
    pub saved_at_ms: i64,
    /// Whether a backed-up file now differs from what Lithe last wrote.
    pub modified_since: bool,
}

impl Status {
    /// Both reads expose the backup time, conflict status and restore capability.
    pub(super) fn answer(self) -> Value {
        json!({
            "savedAtMs": self.saved_at_ms,
            "modifiedSince": self.modified_since,
            "canSkipUnresolved": true,
        })
    }
}

/// A backup taken before a write, to take back if the write fails.
pub(super) struct Taken {
    directory: PathBuf,
    previous: Option<Record>,
    /// The baseline this backup created, if it was the first.
    baseline: Option<PathBuf>,
    history: PathBuf,
}

/// A backup that could not be kept; the file is then not written. The
/// command that wanted it refuses in its own domain.
#[derive(Debug)]
pub(super) struct BackupFailed;

impl BackupFailed {
    /// The refusal of an `agentLibrary.*` command:
    /// `agentLibrary.backupFailed`.
    pub(super) fn library(self) -> CoreError {
        refusal(
            ErrorCode::PermissionDenied,
            "agentLibrary.backupFailed",
            "The file could not be backed up, so it was not changed.",
        )
    }

    /// The refusal of an `agentProviders.*` command:
    /// `agentProviders.backupFailed`.
    pub(super) fn providers(self) -> CoreError {
        refusal(
            ErrorCode::PermissionDenied,
            "agentProviders.backupFailed",
            "The configuration file could not be backed up, so it was not changed.",
        )
    }
}

fn restore_failed() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agentProviders.restoreFailed",
        "The configuration file could not be restored from its backup.",
    )
}

fn agent_directory(config: &Config, agent_key: &str) -> PathBuf {
    config
        .directory
        .join(BACKUPS_DIRECTORY)
        .join(&digest(agent_key.as_bytes())[..32])
}

fn file_key(file_id: &str) -> String {
    digest(file_id.as_bytes())[..32].to_string()
}

/// The agent's record; none when it has no backup or the record cannot be
/// read, which reads as no backup.
fn load(directory: &Path) -> Option<Record> {
    let bytes = read_bounded(&directory.join(RECORD_FILE), MAX_LIBRARY_FILE_BYTES)
        .ok()
        .flatten()?;
    serde_json::from_slice::<Record>(&bytes)
        .ok()
        .filter(|record| record.version == 0 && !record.files.is_empty())
}

fn store(directory: &Path, record: &Record) -> io::Result<()> {
    #[cfg(test)]
    crate::tests::check_backup_fault("record")?;
    if record.files.is_empty() {
        return match fs::remove_file(directory.join(RECORD_FILE)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let bytes = serde_json::to_vec_pretty(record).map_err(io::Error::other)?;
    write_replacing(&directory.join(RECORD_FILE), &bytes)
}

/// Writes `bytes` to a new owner-only file at `path`.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    lithe_platform::fs::owner_only_file(&mut options);
    let result = options.open(path).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if result.is_err() {
        remove_leftover(path, Leftover::Backup);
    }
    result
}

/// Creates the agent's backup directories owner-only.
fn prepare(config: &Config, directory: &Path) -> Result<(), BackupFailed> {
    let map = |_| BackupFailed;
    ensure_private_directory(&config.directory).map_err(map)?;
    ensure_private_directory(&config.directory.join(BACKUPS_DIRECTORY)).map_err(map)?;
    ensure_private_directory(directory).map_err(map)?;
    ensure_private_directory(&directory.join(BASELINE_DIRECTORY)).map_err(map)?;
    ensure_private_directory(&directory.join(HISTORY_DIRECTORY)).map_err(map)
}

/// Keeps `bytes` (none for a file that did not exist) as a new history entry
/// and drops the oldest beyond [`MAX_HISTORY`]. Entry names sort by time.
fn keep_history(directory: &Path, file_id: &str, bytes: Option<&[u8]>) -> io::Result<PathBuf> {
    append_history(directory, &file_key(file_id), bytes)
}

fn append_history(directory: &Path, key: &str, bytes: Option<&[u8]>) -> io::Result<PathBuf> {
    #[cfg(test)]
    crate::tests::check_backup_fault("history")?;
    let history = directory.join(HISTORY_DIRECTORY);
    let path = HistoryStamp::next(&history)?.path(&history, key, bytes.is_none());
    write_private(&path, bytes.unwrap_or_default())?;
    prune_history(&history);
    Ok(path)
}

/// Numeric parts of one history filename, in chronological order. Persisting these
/// in the restore cursor reserves a slot without trusting a path read from disk.
#[derive(Clone, Copy, Deserialize, Serialize)]
struct HistoryStamp {
    millis: i64,
    pid: u32,
    sequence: u64,
}

impl HistoryStamp {
    /// Keep a new entry after the retained files, even across restarts or a clock correction.
    fn next(history: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut millis = crate::now_ms().max(0);
        for entry in fs::read_dir(history)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(previous) = name
                .to_str()
                .and_then(|name| name.split_once('-'))
                .filter(|(prefix, _)| prefix.len() == 16)
                .and_then(|(prefix, _)| prefix.parse::<i64>().ok())
            else {
                continue;
            };
            if previous >= millis && entry.file_type()?.is_file() {
                millis = previous + 1;
            }
        }
        Ok(Self {
            millis,
            pid: std::process::id(),
            sequence: NEXT.fetch_add(1, Ordering::Relaxed) % 1_000_000,
        })
    }

    fn path(&self, history: &Path, key: &str, absent: bool) -> PathBuf {
        let suffix = if absent { ABSENT_SUFFIX } else { "" };
        history.join(format!(
            "{:016}-{:010}-{:06}-{key}{suffix}",
            self.millis, self.pid, self.sequence
        ))
    }
}

fn prune_history(history: &Path) {
    let entries = match fs::read_dir(history) {
        Ok(entries) => entries,
        Err(error) => {
            // The oldest entries stay until a later change prunes them.
            if error.kind() != io::ErrorKind::NotFound {
                leftover_kept(Leftover::Backup, &error);
            }
            return;
        }
    };
    let mut names: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.file_name())
        .collect();
    if names.len() <= MAX_HISTORY {
        return;
    }
    names.sort();
    for name in &names[..names.len() - MAX_HISTORY] {
        remove_leftover(&history.join(name), Leftover::Backup);
    }
}

/// Keeps a backup of `original` (none when the file does not exist) before
/// Lithe writes `edited` to the agent's file of backup ID `file_id`, or
/// removes the file when `edited` is `None`: the baseline if this is the
/// first change since the last restore, a history entry always, and the
/// digest of `edited` in the record. Fails without changing anything kept
/// so far when any of it cannot be written.
pub(super) fn take(
    config: &Config,
    agent_key: &str,
    file_id: &str,
    original: Option<&[u8]>,
    edited: Option<&[u8]>,
) -> Result<Taken, BackupFailed> {
    let directory = agent_directory(config, agent_key);
    prepare(config, &directory)?;
    let previous = load(&directory);
    if previous.is_none() {
        // A previous process can exit after retiring its last record and before clearing these.
        for metadata in [directories::RECEIPTS, RESTORE_CURSOR] {
            match fs::remove_file(directory.join(metadata)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(BackupFailed),
                _ => (),
            }
        }
    }
    let mut record = previous.clone().unwrap_or_default();
    let mut baseline = None;
    if !record.files.contains_key(file_id) {
        let path = directory.join(BASELINE_DIRECTORY).join(file_key(file_id));
        // A baseline an earlier undo could not remove goes first; should it
        // stay, writing the new one fails, and the backup with it.
        remove_leftover(&path, Leftover::Backup);
        if let Some(bytes) = original {
            write_private(&path, bytes).map_err(|_| BackupFailed)?;
            baseline = Some(path);
        }
        record.files.insert(
            file_id.to_string(),
            FileRecord {
                existed: original.is_some(),
                saved_at_ms: crate::now_ms(),
                written: String::new(),
            },
        );
    }
    let undo_baseline = |baseline: &Option<PathBuf>| {
        if let Some(path) = baseline {
            remove_leftover(path, Leftover::Backup);
        }
    };
    let history = match keep_history(&directory, file_id, original) {
        Ok(path) => path,
        Err(_) => {
            undo_baseline(&baseline);
            return Err(BackupFailed);
        }
    };
    if let Some(file) = record.files.get_mut(file_id) {
        file.written = edited.map_or_else(|| REMOVED.to_string(), digest);
    }
    if store(&directory, &record).is_err() {
        undo_baseline(&baseline);
        remove_leftover(&history, Leftover::Backup);
        return Err(BackupFailed);
    }
    Ok(Taken {
        directory,
        previous,
        baseline,
        history,
    })
}

impl Taken {
    /// Writes the backed-up target and tracks any parent directories this write creates.
    pub(super) fn write(&self, target: &Path, bytes: &[u8]) -> Result<(), CoreError> {
        directories::write(&self.directory, target, bytes).map_err(|_| write_failed())
    }

    /// Restore only this edit's record; other files may have changed during a plugin call.
    pub(super) fn revert(
        self,
        id: String,
        path: PathBuf,
        original: Option<Vec<u8>>,
        written: String,
    ) -> Result<(), CoreError> {
        let mut record = load(&self.directory).ok_or_else(super::file_changed)?;
        let now = read_bounded(&path, MAX_CONFIGURATION_FILE_BYTES).map_err(super::read_failure)?;
        if !record
            .files
            .get(&id)
            .is_some_and(|entry| entry.written == written && entry.left(now.as_deref()))
        {
            return Err(super::file_changed());
        }
        match original {
            Some(bytes) => write_replacing(&path, &bytes).map_err(|_| write_failed())?,
            None => {
                fs::remove_file(&path).map_err(|_| write_failed())?;
                if let Err(error) = directories::clean(&self.directory, &path) {
                    leftover_kept(Leftover::Backup, &error);
                }
            }
        }
        if let Some(old) = self
            .previous
            .as_ref()
            .and_then(|previous| previous.files.get(&id))
        {
            record.files.insert(id, old.clone());
        } else {
            record.files.remove(&id);
        }
        store(&self.directory, &record).map_err(|_| write_failed())?;
        if let Some(path) = self.baseline {
            remove_leftover(&path, Leftover::Backup);
        }
        remove_leftover(&self.history, Leftover::Backup);
        Ok(())
    }
}

/// Takes back a backup whose file could not be written.
pub(super) fn undo(taken: Taken) {
    if let Err(error) = store(&taken.directory, &taken.previous.unwrap_or_default()) {
        leftover_kept(Leftover::BackupRecord, &error);
    }
    if let Some(path) = taken.baseline {
        remove_leftover(&path, Leftover::Backup);
    }
    remove_leftover(&taken.history, Leftover::Backup);
}

/// Whether the file at `path` differs from what Lithe last left there. A
/// file that cannot be read counts as changed.
fn modified(
    directory: &Path,
    id: &str,
    path: &Path,
    file: &FileRecord,
    cursor: Option<&Cursor>,
) -> bool {
    let Ok(real) = real_file(path) else {
        return true;
    };
    let Ok(current) = read_bounded(&real, MAX_CONFIGURATION_FILE_BYTES) else {
        return true;
    };
    if file.left(current.as_deref()) {
        return false;
    }
    // A target already put back by an interrupted restore needs no overwrite permission.
    !cursor.is_some_and(|c| {
        c.target == cursor_key(id, file, &real)
            && baseline(directory, id, file).is_ok_and(|original| original == current)
    })
}

/// The agent's backup as both reads report it, if it has one. `path_of`
/// turns a backup ID into the file's path (`AgentPaths::backup_path`).
pub(super) fn status(
    config: &Config,
    agent_key: &str,
    path_of: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<Status> {
    let directory = agent_directory(config, agent_key);
    let record = load(&directory)?;
    // Without a usable progress cursor, reads keep treating external differences as conflicts.
    let cursor = read_cursor(&directory).unwrap_or_default();
    let saved_at_ms = record.files.values().map(|file| file.saved_at_ms).min()?;
    let modified_since = record.files.iter().any(|(id, file)| {
        path_of(id).is_some_and(|path| modified(&directory, id, &path, file, cursor.as_ref()))
    });
    Some(Status {
        saved_at_ms,
        modified_since,
    })
}

/// Why a restore was refused or failed.
pub(super) enum RestoreRefusal {
    NoBackup,
    ChangedSinceApply,
    Failed(&'static str),
}

/// A cursor binds the saved history to this exact backup and resolved target. If committing
/// record.json fails after the target was restored, a fresh process can finish without writing
/// the target or taking history a second time.
#[derive(Deserialize, Serialize)]
struct Cursor {
    target: String,
    /// Digest of the bytes already saved to history, or the absent-file sentinel.
    previous: String,
    /// Older cursors were written only after history was saved.
    history: Option<HistoryStamp>,
}

fn read_cursor(directory: &Path) -> Result<Option<Cursor>, RestoreRefusal> {
    read_bounded(&directory.join(RESTORE_CURSOR), MAX_LIBRARY_FILE_BYTES)
        .map_err(|_| RestoreRefusal::Failed("cursor"))?
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()
        .map_err(|_| RestoreRefusal::Failed("cursor"))
}

fn content_key(bytes: Option<&[u8]>) -> String {
    bytes.map_or_else(|| REMOVED.to_string(), digest)
}

fn cursor_key(id: &str, file: &FileRecord, real: &Path) -> String {
    let mut bytes = serde_json::to_vec(&(id, file)).expect("file records serialize");
    bytes.extend_from_slice(real.as_os_str().as_encoded_bytes());
    digest(&bytes)
}

fn baseline(
    directory: &Path,
    id: &str,
    file: &FileRecord,
) -> Result<Option<Vec<u8>>, RestoreRefusal> {
    if !file.existed {
        return Ok(None);
    }
    read_bounded(
        &directory.join(BASELINE_DIRECTORY).join(file_key(id)),
        MAX_CONFIGURATION_FILE_BYTES,
    )
    .map_err(|_| RestoreRefusal::Failed("baseline"))?
    .map(Some)
    .ok_or(RestoreRefusal::Failed("baseline"))
}

// A failed final record commit leaves all skipped baselines active. Recognize a previously
// archived copy by this baseline's identity so retrying does not evict unrelated history.
fn archive(directory: &Path, id: &str, file: &FileRecord) -> Result<(), RestoreRefusal> {
    let contents = baseline(directory, id, file)?;
    let identity = serde_json::to_vec(&(id, file, content_key(contents.as_deref())))
        .expect("record serializes");
    let key = format!("skipped-{}", digest(&identity));
    let suffix = format!(
        "-{key}{}",
        if contents.is_none() {
            ABSENT_SUFFIX
        } else {
            ""
        }
    );
    let failed = |_| RestoreRefusal::Failed("archive");
    for entry in fs::read_dir(directory.join(HISTORY_DIRECTORY)).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        if entry.file_name().to_string_lossy().ends_with(&suffix) {
            let bytes = contents.as_deref().unwrap_or_default();
            if read_bounded(&entry.path(), MAX_CONFIGURATION_FILE_BYTES)
                .map_err(|_| RestoreRefusal::Failed("archive"))?
                .as_deref()
                != Some(bytes)
            {
                write_replacing(&entry.path(), bytes).map_err(failed)?;
            }
            return Ok(());
        }
    }
    append_history(directory, &key, contents.as_deref()).map_err(failed)?;
    Ok(())
}

struct Restored {
    count: usize,
    skipped: Vec<String>,
}

struct Target {
    id: String,
    path: PathBuf,
    current: String,
    cursor_key: String,
    already_restored: bool,
}

/// Reserve the exact history slot before publishing or pruning. A retry can finish
/// publishing the same bytes, even when the previous process stopped between these writes.
fn save_restore_history(
    directory: &Path,
    cursor: Option<&Cursor>,
    target: &Target,
    current: Option<&[u8]>,
) -> Result<(), RestoreRefusal> {
    let history = directory.join(HISTORY_DIRECTORY);
    let key = file_key(&target.id);
    let history_path = |stamp: HistoryStamp| stamp.path(&history, &key, current.is_none());
    let expected = current.unwrap_or_default();
    let retained =
        match cursor.filter(|c| c.target == target.cursor_key && c.previous == target.current) {
            Some(cursor) => {
                let Some(stamp) = cursor.history else {
                    return Ok(());
                };
                let path = history_path(stamp);
                read_bounded(&path, MAX_CONFIGURATION_FILE_BYTES)
                    .map_err(|_| RestoreRefusal::Failed("history"))?
                    .map(|saved| (path, saved != expected))
            }
            // The target already contains the baseline and its previous contents were saved
            // before it was replaced. Saving the baseline here would destroy that history.
            None if target.already_restored => return Ok(()),
            None => None,
        };
    let (path, needs_write) = if let Some(entry) = retained {
        entry
    } else {
        // A missing entry may never have been published, or other files' edits may have
        // evicted it. Give this overwrite a new slot in the agent's shared history.
        let stamp = HistoryStamp::next(&history).map_err(|_| RestoreRefusal::Failed("history"))?;
        let cursor = Cursor {
            target: target.cursor_key.clone(),
            previous: target.current.clone(),
            history: Some(stamp),
        };
        #[cfg(test)]
        crate::tests::check_backup_fault("cursor").map_err(|_| RestoreRefusal::Failed("cursor"))?;
        write_replacing(
            &directory.join(RESTORE_CURSOR),
            &serde_json::to_vec(&cursor).expect("cursor serializes"),
        )
        .map_err(|_| RestoreRefusal::Failed("cursor"))?;
        (history_path(stamp), true)
    };
    if needs_write {
        #[cfg(test)]
        crate::tests::check_backup_fault("history")
            .map_err(|_| RestoreRefusal::Failed("history"))?;
        super::write_owner_only(&path, expected).map_err(|_| RestoreRefusal::Failed("history"))?;
    }
    prune_history(&history);
    // Even if the clock moved backwards, never overwrite a target whose snapshot was pruned.
    if !path.is_file() {
        return Err(RestoreRefusal::Failed("history"));
    }
    #[cfg(test)]
    crate::tests::check_backup_fault("afterHistory")
        .map_err(|_| RestoreRefusal::Failed("history"))?;
    Ok(())
}

/// Preflights the entire batch, then commits each completed file before unlinking its baseline.
fn restore(
    config: &Config,
    agent_key: &str,
    path_of: &dyn Fn(&str) -> Option<PathBuf>,
    discard: bool,
    skip_unresolved: bool,
    mut before_write: impl FnMut(&str) -> Result<(), CoreError>,
) -> Result<Restored, RestoreRefusal> {
    let directory = agent_directory(config, agent_key);
    let mut record = load(&directory).ok_or(RestoreRefusal::NoBackup)?;
    let cursor_file = directory.join(RESTORE_CURSOR);
    let cursor = read_cursor(&directory)?;
    let mut targets = Vec::new();
    let mut skipped = Vec::new();
    for (id, file) in &record.files {
        let Some(path) = path_of(id) else {
            if !skip_unresolved {
                return Err(RestoreRefusal::Failed("resolve"));
            }
            skipped.push(id.clone());
            continue;
        };
        let real = real_file(&path).map_err(|_| RestoreRefusal::Failed("resolve"))?;
        let current = read_bounded(&real, MAX_CONFIGURATION_FILE_BYTES)
            .map_err(|_| RestoreRefusal::Failed("read"))?;
        let original = baseline(&directory, id, file)?;
        let key = cursor_key(id, file, &real);
        let resuming = cursor.as_ref().filter(|c| c.target == key);
        let already_restored = resuming.is_some() && current == original;
        if !discard && !already_restored && !file.left(current.as_deref()) {
            return Err(RestoreRefusal::ChangedSinceApply);
        }
        let current_key = content_key(current.as_deref());
        targets.push(Target {
            id: id.clone(),
            path: real,
            current: current_key,
            cursor_key: key,
            already_restored,
        });
    }
    prepare(config, &directory).map_err(|_| RestoreRefusal::Failed("prepare"))?;
    for (completed, target) in targets.iter().enumerate() {
        let id = &target.id;
        let real = &target.path;
        let current = read_bounded(real, MAX_CONFIGURATION_FILE_BYTES)
            .map_err(|_| RestoreRefusal::Failed("read"))?;
        if content_key(current.as_deref()) != target.current {
            return Err(if completed == 0 {
                RestoreRefusal::ChangedSinceApply
            } else {
                RestoreRefusal::Failed("targetChanged")
            });
        }
        let original = baseline(&directory, id, &record.files[id])?;
        save_restore_history(&directory, cursor.as_ref(), target, current.as_deref())?;
        // A retry may find the original bytes even if the previous instruction-state write
        // failed. Finish that idempotent step before retiring its record.
        before_write(id).map_err(|_| RestoreRefusal::Failed("instructions"))?;
        if !target.already_restored {
            match original {
                Some(bytes) => {
                    if let Some(parent) = real.parent() {
                        fs::create_dir_all(parent).map_err(|_| RestoreRefusal::Failed("write"))?;
                    }
                    write_replacing(real, &bytes).map_err(|_| RestoreRefusal::Failed("write"))?;
                }
                None => match fs::remove_file(real) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        return Err(RestoreRefusal::Failed("write"))
                    }
                    _ => (),
                },
            }
        }
        if !record.files[id].existed {
            directories::clean(&directory, real)
                .map_err(|_| RestoreRefusal::Failed("directory"))?;
        }
        record.files.remove(id);
        store(&directory, &record).map_err(|_| RestoreRefusal::Failed("record"))?;
        remove_leftover(
            &directory.join(BASELINE_DIRECTORY).join(file_key(id)),
            Leftover::Backup,
        );
        remove_leftover(&cursor_file, Leftover::Backup);
    }
    // Commit skipped IDs together, so a failed archive can be retried with the whole report.
    if !skipped.is_empty() {
        for id in &skipped {
            archive(&directory, id, &record.files[id])?;
        }
        record.files.clear();
        store(&directory, &record).map_err(|_| RestoreRefusal::Failed("record"))?;
        for id in &skipped {
            remove_leftover(
                &directory.join(BASELINE_DIRECTORY).join(file_key(id)),
                Leftover::Backup,
            );
        }
    }
    remove_leftover(&directory.join(directories::RECEIPTS), Leftover::Backup);
    Ok(Restored {
        count: targets.len(),
        skipped,
    })
}

/// The refusal a [`RestoreRefusal`] answers with.
pub(super) fn restore_error(refusal_kind: &RestoreRefusal) -> CoreError {
    match refusal_kind {
        RestoreRefusal::NoBackup => refusal(
            ErrorCode::EntryNotFound,
            "agentProviders.noBackup",
            "Lithe has no backup of this agent's configuration to restore.",
        ),
        RestoreRefusal::ChangedSinceApply => refusal(
            ErrorCode::InvalidRequest,
            "agentProviders.changedSinceApply",
            "The configuration file changed after Lithe's last change; restoring would discard that.",
        ),
        RestoreRefusal::Failed(_) => restore_failed(),
    }
}

// ---------------------------------------------------------------------------
// Library skills.

/// The key a library skill's backups are kept under, as an agent's are
/// under its record key.
pub(super) fn skill_key(name: &str) -> String {
    format!("lithe:skill:{name}")
}

/// Puts the new version `fresh` of the library skill `name` in place of the
/// directory `current`, which goes into the skill's backups as the version
/// replaced, over the one an earlier reinstall left there. When `current`
/// cannot go there nothing changes (`agentLibrary.backupFailed`); when
/// `fresh` cannot then take its place, `current` is put back
/// (`agentLibrary.writeFailed`).
pub(super) fn replace_skill(
    config: &Config,
    name: &str,
    current: &Path,
    fresh: &Path,
) -> Result<(), CoreError> {
    let directory = agent_directory(config, &skill_key(name));
    let map = |_| BackupFailed.library();
    ensure_private_directory(&config.directory).map_err(map)?;
    ensure_private_directory(&config.directory.join(BACKUPS_DIRECTORY)).map_err(map)?;
    ensure_private_directory(&directory).map_err(map)?;
    let replaced = directory.join(REPLACED_DIRECTORY);
    // Should the older version stay, the rename below fails, and the
    // reinstall with it.
    remove_leftover(&replaced, Leftover::SkillBackup);
    fs::rename(current, &replaced).map_err(|_| BackupFailed.library())?;
    if lithe_platform::entries::rename_no_replace(fresh, current).is_err() {
        if let Err(error) = fs::rename(&replaced, current) {
            leftover_kept(Leftover::SkillReplaced, &error);
        }
        return Err(write_failed());
    }
    Ok(())
}

/// Undoes a [`replace_skill`] whose record could not be written: the new
/// version goes back to `fresh` and the replaced one back to `current`.
pub(super) fn put_back_skill(config: &Config, name: &str, current: &Path, fresh: &Path) {
    let replaced = agent_directory(config, &skill_key(name)).join(REPLACED_DIRECTORY);
    if let Err(error) = fs::rename(current, fresh) {
        leftover_kept(Leftover::SkillImport, &error);
        return;
    }
    if let Err(error) = fs::rename(&replaced, current) {
        leftover_kept(Leftover::SkillReplaced, &error);
    }
}

/// Removes every backup of the library skill `name`, once the skill is
/// gone.
pub(super) fn forget_skill(config: &Config, name: &str) {
    remove_leftover(
        &agent_directory(config, &skill_key(name)),
        Leftover::SkillBackup,
    );
}

// ---------------------------------------------------------------------------
// Command.

/// `agentProviders.restore`'s payload.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RestoreRequest {
    agent: String,
    #[serde(default)]
    discard_later_changes: bool,
    #[serde(default)]
    skip_unresolved: bool,
}

impl Library {
    /// `agentProviders.restore` puts back the resolvable files of the agent's
    /// configuration Core backed up, as it was before Lithe's first change
    /// since the last restore, whichever command changed it. Any agent that
    /// declares configuration takes it, with or without providers. Refuses
    /// when a file changed after Lithe's last write, unless
    /// `discardLaterChanges`. Putting the instruction file back stops the
    /// agent following the library, answered as `unfollowed`.
    pub fn restore_backup(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        require_user(user_action_required)?;
        let request: RestoreRequest = crate::decode(payload)?;
        let started = Instant::now();
        let agent = configurable_agent(runtime, &request.agent)?;
        let key = agent.record_key();
        let mut unfollowed = false;
        let mut stage = "preflight";
        let outcome = (|| {
            let config = self.config()?;
            let configuration = agent
                .agent
                .configuration
                .as_ref()
                .expect("configurable agents declare configuration");
            let paths = agent_paths(&config, configuration);
            let instructions = paths
                .instructions
                .as_deref()
                .map(|path| paths.backup_id(path, INSTRUCTIONS_BACKUP_ID));
            let _writing = self.lock_writing();
            restore(
                &config,
                &key,
                &|id| paths.backup_path(id),
                request.discard_later_changes,
                request.skip_unresolved,
                |restoring| {
                    // Lithe's text leaves the instruction file, so Core stops
                    // claiming what the file holds before it is put back,
                    // and the agent stops following the library: the next
                    // save would otherwise write the block into the restored
                    // file again and undo the restore.
                    match &instructions {
                        Some(id) if restoring == id => {
                            Self::forget_written_instructions(&config, &key)?;
                            unfollowed = self.stop_following(&config, &key)?;
                            Ok(())
                        }
                        _ => Ok(()),
                    }
                },
            )
            .map_err(|refused| {
                if let RestoreRefusal::Failed(at) = refused {
                    stage = at;
                }
                restore_error(&refused)
            })
        })();
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match &outcome {
            Ok(files) => log(
                "agent.providers.restore_applied",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    ("files", json!(files.count)),
                    ("skipped", json!(files.skipped.len())),
                    ("discarded", json!(request.discard_later_changes)),
                    ("unfollowed", json!(unfollowed)),
                    ("duration_ms", json!(duration_ms)),
                ],
            ),
            Err(error) => log(
                "agent.providers.restore_failed",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    (
                        "reason",
                        json!(error
                            .details
                            .as_deref()
                            .unwrap_or("agentProviders.restoreFailed")),
                    ),
                    ("stage", json!(stage)),
                    ("duration_ms", json!(duration_ms)),
                ],
            ),
        }
        outcome.map(|result| {
            let mut answer = json!({ "restored": result.count > 0, "unfollowed": unfollowed });
            if request.skip_unresolved {
                answer["restoredCount"] = json!(result.count);
                answer["skippedBackupIds"] = json!(result.skipped);
            }
            answer
        })
    }
}
