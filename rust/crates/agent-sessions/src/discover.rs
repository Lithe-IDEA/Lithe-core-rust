//! Lists the session files a plugin's declared source matches.
//!
//! A source is a root directory, already resolved from the plugin's
//! declaration, and glob patterns relative to it. Symbolic links are not
//! followed, so a listing never leaves the root the user agreed to.

use std::fs;
use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use lithe_protocol::{CoreError, ErrorCode};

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
    discover_outside_with(source, cache, |_| {})
}

pub(crate) fn discover_outside_with<F>(
    source: &SessionSource,
    cache: Option<&Path>,
    mut on_dir_open: F,
) -> Result<Discovery, CoreError>
where
    F: FnMut(&Path),
{
    let patterns = glob_set(&source.include)?;
    let mut discovery = Discovery::default();
    if source.include.is_empty()
        || cache.is_some_and(|cache| source.root.starts_with(cache))
        || !source.root.is_dir()
    {
        return Ok(discovery);
    }
    let pruner = DirPruner::new(&source.include);
    // Explicit depth-first traversal so pruned directories are skipped before
    // `read_dir` is ever called on them.
    let mut stack: Vec<(PathBuf, usize)> = vec![(source.root.clone(), 0)];
    'walk: while let Some((dir, depth)) = stack.pop() {
        on_dir_open(&dir);
        let read_dir = match fs::read_dir(&dir) {
            Ok(read_dir) => read_dir,
            Err(_) => {
                discovery.unreadable_entries += 1;
                continue;
            }
        };
        let mut entries = Vec::new();
        for entry in read_dir {
            match entry {
                Ok(entry) => entries.push(entry),
                Err(_) => discovery.unreadable_entries += 1,
            }
        }
        entries.sort_by_key(|entry| entry.file_name());
        let child_depth = depth + 1;
        let mut subdirs = Vec::new();
        for entry in entries {
            let path = entry.path();
            if cache.is_some_and(|cache| path.starts_with(cache)) {
                continue;
            }
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => {
                    discovery.unreadable_entries += 1;
                    continue;
                }
            };
            if file_type.is_dir() {
                if child_depth < MAX_DISCOVERY_DEPTH {
                    let should_enter = match relative_glob_path(&source.root, &path) {
                        Some(relative) => pruner.should_enter(child_depth, &relative),
                        None => true,
                    };
                    if should_enter {
                        subdirs.push((path, child_depth));
                    }
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Some(relative) = relative_glob_path(&source.root, &path) else {
                discovery.unreadable_entries += 1;
                continue;
            };
            // Only direct JSON Lines sources get transparent decompression. Raw
            // converter inputs must still match exactly what the plugin declared.
            let matches_plain = Compression::of(&path).is_some_and(|compression| {
                relative
                    .strip_suffix(compression.suffix())
                    .is_some_and(|plain| patterns.is_match(plain))
            });
            if !matches_plain && !patterns.is_match(&relative) {
                continue;
            }
            if discovery.files.len() == MAX_FILES_PER_SOURCE {
                discovery.truncated = true;
                break 'walk;
            }
            discovery.files.push(path);
        }
        for subdir in subdirs.into_iter().rev() {
            stack.push(subdir);
        }
    }
    discovery.files.sort();
    // During compression several names may coexist. Read one copy, the live file
    // first, and only one that was actually selected, never a sibling symlink.
    let selected = |path: PathBuf| discovery.files.binary_search(&path).is_ok();
    let files = discovery
        .files
        .iter()
        .filter(|path| match Compression::of(path) {
            None => true,
            Some(Compression::Zstd) => !selected(path.with_extension("")),
            Some(Compression::Gzip) => {
                !selected(path.with_extension("")) && !selected(path.with_extension("zst"))
            }
        })
        .cloned()
        .collect();
    discovery.files = files;
    Ok(discovery)
}

/// How an archived JSON Lines file is compressed, told by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compression {
    Zstd,
    Gzip,
}

impl Compression {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let name = path.to_str()?;
        [Self::Zstd, Self::Gzip].into_iter().find(|compression| {
            name.strip_suffix(compression.suffix())
                .is_some_and(|plain| plain.ends_with(".jsonl"))
        })
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Zstd => ".zst",
            Self::Gzip => ".gz",
        }
    }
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
    // The same include-driven pruning as direct discovery: a subtree that
    // cannot hold a matching file must not be entered, so an unrelated deep or
    // unreadable directory below the root can never fail the whole listing.
    let pruner = DirPruner::new(&source.include);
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
                let path = current.join(name);
                if path.starts_with(cache) {
                    return Ok(());
                }
                let relative =
                    relative_glob_path(&source.root, &path).ok_or(io::ErrorKind::InvalidData)?;
                // A directory no include pattern can match below is skipped
                // before it counts toward the visited budget or the depth
                // limit, so unrelated subtrees neither truncate nor fail.
                if meta.kind == Kind::Directory && !pruner.should_enter(depth + 1, &relative) {
                    return Ok(());
                }
                visited += 1;
                if visited > MAX_FILES_PER_SOURCE {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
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
        let glob = compile_glob(pattern)?;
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

fn compile_glob(pattern: &str) -> Result<globset::Glob, CoreError> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
        .map_err(|error| {
            CoreError::new(
                ErrorCode::InvalidRequest,
                "A session source has an invalid file pattern",
            )
            .with_details(error.to_string())
        })
}

/// Prunes directory subtrees that cannot possibly contain any file matching the
/// declared glob patterns. Any pattern with syntax that can cross `/` in a way
/// not represented by segment prefixes falls back conservatively so pruning
/// never skips a directory that could hold a matching file.
struct DirPruner {
    allow_all: bool,
    patterns: Vec<PrunePattern>,
}

struct PrunePattern {
    recursive_from: Option<usize>,
    max_dir_depth: usize,
    prefix_matchers: Vec<globset::GlobMatcher>,
}

impl DirPruner {
    fn new(patterns: &[String]) -> Self {
        let mut compiled = Vec::with_capacity(patterns.len());
        for pattern in patterns {
            match PrunePattern::compile(pattern) {
                Some(entry) => compiled.push(entry),
                None => {
                    return Self {
                        allow_all: true,
                        patterns: Vec::new(),
                    };
                }
            }
        }
        Self {
            allow_all: false,
            patterns: compiled,
        }
    }

    fn should_enter(&self, depth: usize, relative: &str) -> bool {
        if self.allow_all {
            return true;
        }
        self.patterns
            .iter()
            .any(|pattern| pattern.should_enter(depth, relative))
    }
}

impl PrunePattern {
    fn compile(pattern: &str) -> Option<Self> {
        if pattern.contains('{') || pattern.contains('}') || pattern.contains('\\') {
            return None;
        }
        let segments = split_pattern_segments(pattern)?;
        if segments.is_empty()
            || segments
                .iter()
                .any(|seg| seg.is_empty() || *seg == "." || *seg == "..")
        {
            return None;
        }
        let rec_idx = segments.iter().position(|seg| seg.contains("**"));
        let prefix_count = match rec_idx {
            Some(idx) => idx,
            None => segments.len().saturating_sub(1),
        };
        let mut prefix_matchers = Vec::with_capacity(prefix_count);
        for len in 1..=prefix_count {
            let prefix = segments[..len].join("/");
            let glob = compile_glob(&prefix).ok()?;
            prefix_matchers.push(glob.compile_matcher());
        }
        Some(Self {
            recursive_from: rec_idx.map(|idx| idx + 1),
            max_dir_depth: segments.len().saturating_sub(1),
            prefix_matchers,
        })
    }

    fn should_enter(&self, depth: usize, relative: &str) -> bool {
        if depth == 0 {
            return true;
        }
        if let Some(recursive_from) = self.recursive_from {
            if depth >= recursive_from {
                return true;
            }
        } else if depth > self.max_dir_depth {
            return false;
        }
        self.prefix_matchers
            .get(depth - 1)
            .is_none_or(|matcher| matcher.is_match(relative))
    }
}

/// Splits `pattern` on `/` unless a `/` appears inside a `[...]` character class.
fn split_pattern_segments(pattern: &str) -> Option<Vec<&str>> {
    let mut segments = Vec::new();
    let mut start = 0;
    let mut in_brackets = false;
    for (index, ch) in pattern.char_indices() {
        match ch {
            '[' if !in_brackets => in_brackets = true,
            ']' if in_brackets => in_brackets = false,
            '/' if in_brackets => return None,
            '/' => {
                segments.push(&pattern[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if in_brackets {
        return None;
    }
    segments.push(&pattern[start..]);
    Some(segments)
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
