//! Lists the session files a plugin's declared source matches.
//!
//! A source is a root directory, already resolved from the plugin's
//! declaration, and glob patterns relative to it. Symbolic links are not
//! followed, so a listing never leaves the root the user agreed to.

use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use lithe_protocol::{CoreError, ErrorCode};
use walkdir::WalkDir;

/// Deepest directory level below a root that a listing enters.
pub const MAX_DISCOVERY_DEPTH: usize = 16;

/// Most files one source lists; a listing that reaches it stops and says so.
pub const MAX_FILES_PER_SOURCE: usize = 100_000;

/// A directory of session files and the files in it to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSource {
    /// The directory, with the plugin's templates already resolved.
    pub root: PathBuf,
    /// Glob patterns matched against paths relative to `root`, with `/`
    /// between components on every platform. `*` stays within one component;
    /// `**` crosses components.
    pub include: Vec<String>,
}

/// The files a source matches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    /// Matching regular files, sorted, so syncs read them in the same order.
    pub files: Vec<PathBuf>,
    /// Whether the listing stopped at [`MAX_FILES_PER_SOURCE`].
    pub truncated: bool,
    /// Entries that could not be listed, for example a directory without
    /// read permission, or names that are not valid Unicode, which the cache
    /// cannot record.
    pub unreadable_entries: u64,
}

/// Lists the files of `source`. A root that does not exist lists nothing: the
/// agent has not written a session yet.
pub fn discover(source: &SessionSource) -> Result<Discovery, CoreError> {
    discover_outside(source, None)
}

/// Lists direct sources without walking a private cache nested under a broad root.
pub fn discover_outside(
    source: &SessionSource,
    cache: Option<&Path>,
) -> Result<Discovery, CoreError> {
    let patterns = glob_set(&source.include)?;
    let mut discovery = Discovery::default();
    if cache.is_some_and(|cache| source.root.starts_with(cache)) || !source.root.is_dir() {
        return Ok(discovery);
    }
    let walker = WalkDir::new(&source.root)
        .follow_links(false)
        .max_depth(MAX_DISCOVERY_DEPTH)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| !cache.is_some_and(|cache| entry.path().starts_with(cache)));
    for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                discovery.unreadable_entries += 1;
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(relative) = relative_glob_path(&source.root, entry.path()) else {
            discovery.unreadable_entries += 1;
            continue;
        };
        // Only direct JSON Lines sources get transparent decompression. Raw
        // converter inputs must still match exactly what the plugin declared.
        let matches_plain = is_compressed(entry.path())
            && relative
                .strip_suffix(".zst")
                .is_some_and(|plain| patterns.is_match(plain));
        if !matches_plain && !patterns.is_match(&relative) {
            continue;
        }
        if discovery.files.len() == MAX_FILES_PER_SOURCE {
            discovery.truncated = true;
            break;
        }
        discovery.files.push(entry.into_path());
    }
    discovery.files.sort();
    // During compression both names may coexist. Prefer the live file only
    // if it was actually selected, never by following a sibling symlink.
    let mut files = Vec::with_capacity(discovery.files.len());
    for path in discovery.files {
        if !is_compressed(&path) || files.binary_search(&path.with_extension("")).is_err() {
            files.push(path);
        }
    }
    discovery.files = files;
    Ok(discovery)
}

pub(crate) fn is_compressed(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|name| name.ends_with(".jsonl.zst"))
}

impl SessionSource {
    /// Compiles a root-relative matcher for excluding raw files from other
    /// sources without walking the raw directory during preflight or reads.
    pub fn matcher(&self) -> Result<SourceMatcher, CoreError> {
        Ok(SourceMatcher {
            root: self.root.clone(),
            patterns: glob_set(&self.include)?,
        })
    }
}

/// A declared selection of files, independent of their current existence.
pub struct SourceMatcher {
    root: PathBuf,
    patterns: GlobSet,
}

impl SourceMatcher {
    /// Whether a path is selected by the source's root and include patterns.
    pub fn matches(&self, path: &Path) -> bool {
        relative_glob_path(&self.root, path)
            .is_some_and(|relative| self.patterns.is_match(relative))
    }
}

/// Private cache subtree reserved for converted files, never a raw source.
pub const SNAPSHOT_DIRECTORY: &str = "session-snapshots";

/// Lists a complete set of raw inputs. Unlike incremental discovery, a partial
/// listing must never look like a successful replacement of the previous set.
pub fn discover_inputs(
    source: &SessionSource,
    cache: &Path,
    max_files: usize,
) -> Result<Vec<PathBuf>, CoreError> {
    use lithe_platform::scoped_read::{Directory, Kind};
    use std::io;
    let failed = || {
        CoreError::new(
            ErrorCode::PermissionDenied,
            "Could not safely list session inputs.",
        )
        .with_details("agentSessions.discoveryFailed")
    };
    let limit = || {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many session inputs or directory levels.",
        )
        .with_details("agentSessions.conversionLimit")
    };
    let patterns = glob_set(&source.include).map_err(|_| failed())?;
    if !source.root.is_absolute()
        || source.root.starts_with(cache)
        || source
            .root
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(failed());
    }
    let root = match Directory::open_strict(&source.root) {
        Ok(root) => root,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err(failed()),
    };
    let mut files = vec![];
    let mut pending = vec![(source.root.clone(), 0)];
    let mut visited = 0;
    while let Some((current, depth)) = pending.pop() {
        lithe_protocol::cancellation::check()?;
        let mut child = None;
        for segment in current
            .strip_prefix(&source.root)
            .map_err(|_| failed())?
            .iter()
        {
            child = Some(
                child
                    .as_ref()
                    .unwrap_or(&root)
                    .directory(segment)
                    .map_err(|_| failed())?,
            );
        }
        let directory = child.as_ref().unwrap_or(&root);
        directory
            .visit(|name, meta| {
                visited += 1;
                if visited > MAX_FILES_PER_SOURCE {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
                let path = current.join(name);
                if path.starts_with(cache) {
                    return Ok(());
                }
                let relative =
                    relative_glob_path(&source.root, &path).ok_or(io::ErrorKind::InvalidData)?;
                match meta.kind {
                    Kind::Directory if depth + 1 >= MAX_DISCOVERY_DEPTH => {
                        return Err(io::ErrorKind::FileTooLarge.into())
                    }
                    Kind::Directory => pending.push((path, depth + 1)),
                    Kind::File if patterns.is_match(&relative) => {
                        if files.len() >= max_files {
                            return Err(io::ErrorKind::FileTooLarge.into());
                        }
                        if !lithe_platform::entries::same_named_entry(&path, &path)? {
                            return Err(io::ErrorKind::PermissionDenied.into());
                        }
                        files.push(path);
                    }
                    Kind::Symlink if patterns.is_match(&relative) => {
                        return Err(io::ErrorKind::PermissionDenied.into())
                    }
                    _ => {}
                }
                Ok(())
            })
            .map_err(|error| {
                if error.kind() == io::ErrorKind::FileTooLarge {
                    limit()
                } else {
                    failed()
                }
            })?;
    }
    files.sort();
    Ok(files)
}

fn glob_set(patterns: &[String]) -> Result<GlobSet, CoreError> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(pattern)
            .literal_separator(true)
            .backslash_escape(true)
            .build()
            .map_err(|error| {
                CoreError::new(
                    ErrorCode::InvalidRequest,
                    "A session source has an invalid file pattern",
                )
                .with_details(error.to_string())
            })?;
        builder.add(glob);
    }
    builder.build().map_err(|error| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "A session source has an invalid file pattern",
        )
        .with_details(error.to_string())
    })
}

/// The path of `path` below `root` with `/` separators, or `None` when a
/// component is not valid Unicode.
fn relative_glob_path(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut joined = String::new();
    for component in relative.components() {
        if !joined.is_empty() {
            joined.push('/');
        }
        joined.push_str(component.as_os_str().to_str()?);
    }
    path.to_str()?;
    Some(joined)
}
