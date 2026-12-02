//! Backups of the files `agentProviders.apply` replaces, and their restore.
//!
//! Before Core replaces an agent's configuration file for a providers
//! change, it keeps the file's bytes in the library directory, which the host
//! puts in the platform's application data and never in the app bundle, an
//! install directory, a temporary directory or next to the CLI's own files:
//!
//! ```text
//! <library>/backups/<agent>/record.json       what Core keeps per file
//! <library>/backups/<agent>/baseline/<file>   the bytes before Lithe's first change
//! <library>/backups/<agent>/history/<entry>   the bytes before each later change
//! ```
//!
//! `<agent>` and `<file>` are digests of the agent's record key and the
//! declared file's ID, so no name a plugin chose becomes a path.
//!
//! - The baseline is the file as it was before Lithe's first change since the
//!   last restore; later changes never replace it. A file that did not exist
//!   is kept as "absent", and restoring it removes the file Lithe created.
//! - The record holds the digest of what Lithe last wrote, so a read can tell
//!   whether something else changed the file since.
//! - History keeps the bytes before each change and before each restore, the
//!   newest [`MAX_HISTORY`] per agent.
//! - Every directory is owner-only and every file is created owner-only. The
//!   bytes may hold secrets: they are never logged, sent to a plugin or
//!   answered; answers carry only a time and booleans.
//!
//! A backup is written before the file is replaced and taken back when the
//! file cannot be written, so a change either has its backup or did not
//! happen.

use super::{
    digest, ensure_private_directory, read_bounded, real_file, refusal, write_replacing, Config,
    MAX_CONFIGURATION_FILE_BYTES, MAX_LIBRARY_FILE_BYTES,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const BACKUPS_DIRECTORY: &str = "backups";
const RECORD_FILE: &str = "record.json";
const BASELINE_DIRECTORY: &str = "baseline";
const HISTORY_DIRECTORY: &str = "history";
/// Suffix of a history entry that stands for a file that did not exist.
const ABSENT_SUFFIX: &str = ".absent";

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
    /// SHA-256 of the bytes Lithe last wrote, in lowercase hex.
    written: String,
}

/// One agent's backups, by declared file ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    files: BTreeMap<String, FileRecord>,
}

/// What `agentProviders.read` reports about an agent's backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Status {
    /// When the oldest baseline was kept.
    pub saved_at_ms: i64,
    /// Whether a backed-up file now differs from what Lithe last wrote.
    pub modified_since: bool,
}

/// A backup taken before a write, to take back if the write fails.
pub(super) struct Taken {
    directory: PathBuf,
    previous: Option<Record>,
    /// The baseline this backup created, if it was the first.
    baseline: Option<PathBuf>,
    history: PathBuf,
}

/// The refusal when a backup cannot be kept; the file is then not written.
pub(super) fn backup_failed() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agentProviders.backupFailed",
        "The configuration file could not be backed up, so it was not changed.",
    )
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
        let _ = fs::remove_file(path);
    }
    result
}

/// Creates the agent's backup directories owner-only.
fn prepare(config: &Config, directory: &Path) -> Result<(), CoreError> {
    let map = |_| backup_failed();
    ensure_private_directory(&config.directory).map_err(map)?;
    ensure_private_directory(&config.directory.join(BACKUPS_DIRECTORY)).map_err(map)?;
    ensure_private_directory(directory).map_err(map)?;
    ensure_private_directory(&directory.join(BASELINE_DIRECTORY)).map_err(map)?;
    ensure_private_directory(&directory.join(HISTORY_DIRECTORY)).map_err(map)
}

/// Keeps `bytes` (none for a file that did not exist) as a new history entry
/// and drops the oldest beyond [`MAX_HISTORY`]. Entry names sort by time.
fn keep_history(directory: &Path, file_id: &str, bytes: Option<&[u8]>) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let history = directory.join(HISTORY_DIRECTORY);
    let name = format!(
        "{:016}-{:010}-{:06}-{}{}",
        crate::now_ms().max(0),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed) % 1_000_000,
        file_key(file_id),
        if bytes.is_none() { ABSENT_SUFFIX } else { "" }
    );
    let path = history.join(name);
    write_private(&path, bytes.unwrap_or_default())?;
    prune_history(&history);
    Ok(path)
}

fn prune_history(history: &Path) {
    let Ok(entries) = fs::read_dir(history) else {
        return;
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
        let _ = fs::remove_file(history.join(name));
    }
}

/// Keeps a backup of `original` (none when the file does not exist) before
/// Lithe writes `edited` to the agent's file `file_id`: the baseline if this
/// is the first change since the last restore, a history entry always, and
/// the digest of `edited` in the record. Fails without changing anything
/// kept so far when any of it cannot be written.
pub(super) fn take(
    config: &Config,
    agent_key: &str,
    file_id: &str,
    original: Option<&[u8]>,
    edited: &[u8],
) -> Result<Taken, CoreError> {
    let directory = agent_directory(config, agent_key);
    prepare(config, &directory)?;
    let previous = load(&directory);
    let mut record = previous.clone().unwrap_or_default();
    let mut baseline = None;
    if !record.files.contains_key(file_id) {
        let path = directory.join(BASELINE_DIRECTORY).join(file_key(file_id));
        let _ = fs::remove_file(&path);
        if let Some(bytes) = original {
            write_private(&path, bytes).map_err(|_| backup_failed())?;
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
            let _ = fs::remove_file(path);
        }
    };
    let history = match keep_history(&directory, file_id, original) {
        Ok(path) => path,
        Err(_) => {
            undo_baseline(&baseline);
            return Err(backup_failed());
        }
    };
    if let Some(file) = record.files.get_mut(file_id) {
        file.written = digest(edited);
    }
    if store(&directory, &record).is_err() {
        undo_baseline(&baseline);
        let _ = fs::remove_file(&history);
        return Err(backup_failed());
    }
    Ok(Taken {
        directory,
        previous,
        baseline,
        history,
    })
}

/// Takes back a backup whose file could not be written.
pub(super) fn undo(taken: Taken) {
    let _ = store(&taken.directory, &taken.previous.unwrap_or_default());
    if let Some(path) = taken.baseline {
        let _ = fs::remove_file(path);
    }
    let _ = fs::remove_file(taken.history);
}

/// Whether the file at `path` differs from what Lithe last wrote.
fn modified(path: &Path, file: &FileRecord) -> bool {
    match real_file(path)
        .ok()
        .and_then(|real| read_bounded(&real, MAX_CONFIGURATION_FILE_BYTES).ok())
    {
        Some(Some(bytes)) => digest(&bytes) != file.written,
        _ => true,
    }
}

/// The agent's backup as `agentProviders.read` reports it, if it has one.
/// `files` are the agent's declared files by ID.
pub(super) fn status(
    config: &Config,
    agent_key: &str,
    files: &[(String, PathBuf)],
) -> Option<Status> {
    let record = load(&agent_directory(config, agent_key))?;
    let saved_at_ms = record.files.values().map(|file| file.saved_at_ms).min()?;
    let modified_since = record.files.iter().any(|(id, file)| {
        files
            .iter()
            .find(|(declared, _)| declared == id)
            .is_none_or(|(_, path)| modified(path, file))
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
    Failed,
}

/// Puts each backed-up file back as its baseline holds it, removing a file
/// that did not exist, then forgets the backup. A file something else
/// changed since Lithe's last write is put back only with `discard`. Each
/// file's current bytes are kept in history first. Answers how many files
/// were restored.
pub(super) fn restore(
    config: &Config,
    agent_key: &str,
    files: &[(String, PathBuf)],
    discard: bool,
) -> Result<usize, RestoreRefusal> {
    let directory = agent_directory(config, agent_key);
    let record = load(&directory).ok_or(RestoreRefusal::NoBackup)?;
    let mut targets = Vec::with_capacity(record.files.len());
    for (id, file) in &record.files {
        let (_, path) = files
            .iter()
            .find(|(declared, _)| declared == id)
            .ok_or(RestoreRefusal::Failed)?;
        let real = real_file(path).map_err(|_| RestoreRefusal::Failed)?;
        let current = read_bounded(&real, MAX_CONFIGURATION_FILE_BYTES)
            .map_err(|_| RestoreRefusal::Failed)?;
        if !discard
            && current
                .as_deref()
                .is_none_or(|bytes| digest(bytes) != file.written)
        {
            return Err(RestoreRefusal::ChangedSinceApply);
        }
        let baseline = if file.existed {
            let path = directory.join(BASELINE_DIRECTORY).join(file_key(id));
            Some(
                read_bounded(&path, MAX_CONFIGURATION_FILE_BYTES)
                    .ok()
                    .flatten()
                    .ok_or(RestoreRefusal::Failed)?,
            )
        } else {
            None
        };
        targets.push((id.clone(), real, current, baseline));
    }
    prepare(config, &directory).map_err(|_| RestoreRefusal::Failed)?;
    let mut remaining = record.clone();
    for (id, real, current, baseline) in &targets {
        keep_history(&directory, id, current.as_deref()).map_err(|_| RestoreRefusal::Failed)?;
        let put_back = match baseline {
            Some(bytes) => write_replacing(real, bytes),
            None => match fs::remove_file(real) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            },
        };
        if put_back.is_err() {
            // Files already put back are no longer backed up; the rest are.
            let _ = store(&directory, &remaining);
            return Err(RestoreRefusal::Failed);
        }
        remaining.files.remove(id);
        let _ = fs::remove_file(directory.join(BASELINE_DIRECTORY).join(file_key(id)));
    }
    store(&directory, &remaining).map_err(|_| RestoreRefusal::Failed)?;
    Ok(targets.len())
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
        RestoreRefusal::Failed => restore_failed(),
    }
}
