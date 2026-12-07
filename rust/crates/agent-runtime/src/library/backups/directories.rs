//! Ownership receipts for empty parent directories created while writing a previously absent file.
//! Only ancestors of a currently resolved target are visited. Receipts contain no usable paths.
use super::*;
use std::collections::BTreeSet;
use std::time::UNIX_EPOCH;

pub(super) const RECEIPTS: &str = "created-directories.json";

fn load_receipts(directory: &Path) -> io::Result<BTreeSet<String>> {
    match read_bounded(&directory.join(RECEIPTS), MAX_LIBRARY_FILE_BYTES)
        .map_err(|e| io::Error::from(e.kind()))?
    {
        Some(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
        None => Ok(BTreeSet::new()),
    }
}

// The creation timestamp identifies a replacement even at the same path. On filesystems
// without birth times the directory stays with the user.
fn identity(path: &Path) -> io::Result<Option<String>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.is_symlink() {
        return Ok(None);
    }
    let created = match meta.created() {
        Ok(time) => time.duration_since(UNIX_EPOCH).map_err(io::Error::other)?,
        Err(error) if error.kind() == io::ErrorKind::Unsupported => return Ok(None),
        Err(error) => return Err(error),
    };
    let Some((volume, object)) = lithe_platform::entries::directory_id(path)? else {
        return Ok(None);
    };
    let resolved = path.canonicalize()?;
    let mut bytes = resolved.as_os_str().as_encoded_bytes().to_vec();
    bytes.extend_from_slice(&volume.to_le_bytes());
    bytes.extend_from_slice(&object.to_le_bytes());
    bytes.extend_from_slice(&created.as_nanos().to_le_bytes());
    Ok(Some(digest(&bytes)))
}

fn remove_empty(path: &Path) -> io::Result<()> {
    match fs::remove_dir(path) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        result => result,
    }
}

fn create(path: &Path, created: &mut Vec<(PathBuf, String)>) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create(parent, created)?;
    }
    match fs::create_dir(path) {
        Ok(()) => {
            if let Some(stamp) = identity(path)? {
                created.push((path.to_owned(), stamp));
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(error) => Err(error),
    }
}

/// Replaces a backed-up file, keeping receipts only for parents this call actually created.
pub(super) fn write(directory: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut created = Vec::new();
    let result = (|| {
        if let Some(parent) = target.parent() {
            create(parent, &mut created)?;
        }
        if !created.is_empty() {
            let mut receipts = load_receipts(directory)?;
            receipts.extend(created.iter().map(|(_, stamp)| stamp.clone()));
            let json = serde_json::to_vec(&receipts).map_err(io::Error::other)?;
            write_replacing(&directory.join(RECEIPTS), &json)?;
        }
        write_replacing(target, bytes)
    })();
    if result.is_err() {
        for (path, stamp) in created.iter().rev() {
            let rollback = identity(path).and_then(|actual| {
                if actual.as_ref() == Some(stamp) {
                    remove_empty(path)
                } else {
                    Ok(())
                }
            });
            if let Err(error) = rollback {
                leftover_kept(Leftover::Backup, &error);
            }
        }
    }
    result
}

pub(super) fn clean(directory: &Path, target: &Path) -> io::Result<()> {
    let receipts = load_receipts(directory)?;
    if receipts.is_empty() {
        return Ok(());
    }
    for path in target.ancestors().skip(1) {
        match identity(path) {
            Ok(Some(id)) if receipts.contains(&id) => remove_empty(path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
            _ => break,
        }
    }
    Ok(())
}
