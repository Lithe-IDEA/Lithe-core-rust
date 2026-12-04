//! Files the runtime keeps for itself or edits for the user: reads bounded
//! in size, and writes that replace a file whole, so that a reader sees
//! either the old bytes or the new ones and never part of a write.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Why a bounded read failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadFailure {
    /// The file is larger than the bound.
    TooLarge,
    /// Something other than a file is there, or reading it failed.
    Io(io::ErrorKind),
}

impl ReadFailure {
    /// The failure's category, as log events name it.
    pub(crate) fn kind(self) -> io::ErrorKind {
        match self {
            ReadFailure::TooLarge => io::ErrorKind::FileTooLarge,
            ReadFailure::Io(kind) => kind,
        }
    }
}

/// The bytes of the file at `path`, following links; `None` when nothing is
/// there. A file larger than `max` is refused without reading more than
/// `max + 1` bytes of it.
pub(crate) fn read_bounded(path: &Path, max: u64) -> Result<Option<Vec<u8>>, ReadFailure> {
    let failed = |error: io::Error| ReadFailure::Io(error.kind());
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(error)),
    };
    let metadata = file.metadata().map_err(failed)?;
    if !metadata.is_file() {
        return Err(ReadFailure::Io(io::ErrorKind::InvalidInput));
    }
    if metadata.len() > max {
        return Err(ReadFailure::TooLarge);
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > max {
        return Err(ReadFailure::TooLarge);
    }
    Ok(Some(bytes))
}

/// A new name next to `target`, unique within the process, for a file
/// written for `purpose` and then renamed over `target` or removed.
pub(crate) fn sibling_temporary(target: &Path, purpose: &str) -> Option<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = target.parent()?;
    let name = target.file_name()?.to_string_lossy();
    Some(parent.join(format!(
        ".{name}.lithe-{purpose}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )))
}

/// Replaces the file at `target` with `bytes`: a new owner-only file next
/// to it, given the old file's permissions when there is one, written to
/// disk, then renamed over it. `target` is never a link; callers resolve
/// links first. When the write fails and the new file cannot be removed
/// either, `kept` hears why, since that file may hold a copy of `bytes`.
pub(crate) fn replace_file(
    target: &Path,
    bytes: &[u8],
    kept: impl FnOnce(&io::Error),
) -> io::Result<()> {
    write_over(target, bytes, fs::metadata(target).ok(), kept)
}

/// Replaces the file at `target` with `bytes` like [`replace_file`], but
/// owner-only whatever the old file allowed: the file holds secrets.
pub(crate) fn replace_file_owner_only(
    target: &Path,
    bytes: &[u8],
    kept: impl FnOnce(&io::Error),
) -> io::Result<()> {
    write_over(target, bytes, None, kept)
}

/// Writes `bytes` to a new file next to `target` with the permissions of
/// `existing`, owner-only without one, and renames it over `target`.
fn write_over(
    target: &Path,
    bytes: &[u8],
    existing: Option<fs::Metadata>,
    kept: impl FnOnce(&io::Error),
) -> io::Result<()> {
    let temporary = sibling_temporary(target, "write")
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    lithe_platform::fs::owner_only_file(&mut options);
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        if let Some(metadata) = &existing {
            fs::set_permissions(&temporary, metadata.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, target)
    })();
    if result.is_err() {
        if let Err(error) = fs::remove_file(&temporary) {
            if error.kind() != io::ErrorKind::NotFound {
                kept(&error);
            }
        }
    }
    result
}
