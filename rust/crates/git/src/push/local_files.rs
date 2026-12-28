//! Protect only destinations an integration can write, including both
//! directions of a file/directory replacement.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// The parent's untracked-file list never enters an indexed gitlink.
/// Replacing that checkout with a file or tree can delete its contents.
/// Check the boundary itself, without descending into the child.
#[derive(Default)]
pub(super) struct Destinations<'a> {
    files: BTreeSet<String>,
    links_only: BTreeSet<&'a str>,
    pub(super) removed_links: BTreeSet<&'a str>,
}

impl<'a> Destinations<'a> {
    // Switching from HEAD to the target can drop a gitlink before the
    // first patch. The remaining checkout still needs protection even
    // if the replay only ever adds that pointer back.
    pub(super) fn for_replay(&self) -> Self {
        Self {
            removed_links: self.removed_links.clone(),
            ..Self::default()
        }
    }

    pub(super) fn record(&mut self, before: &str, after: &str, path: &'a str) {
        if before == "160000" && after != "160000" {
            self.removed_links.insert(path);
        }
        if !matches!(after, "000000" | "040000") {
            // Replay records arrive newest first. A pointer restoration
            // must never hide an ordinary write in an earlier commit.
            let first = self.files.insert(path.to_owned());
            if after != "160000" {
                self.links_only.remove(path);
            } else if first {
                self.links_only.insert(path);
            }
        }
    }

    pub(super) fn checked(self, root: &str) -> Result<BTreeSet<String>, CoreError> {
        if self.removed_links.is_empty() {
            return Ok(self.files);
        }
        let top = repository_root(root)?;
        for name in self.removed_links {
            let prefix = format!("{name}/");
            // A pointer at the same path leaves the checkout in place.
            // A different pointer above or below it can still replace it.
            let replaced = (self.files.contains(name) && !self.links_only.contains(name))
                || name
                    .match_indices('/')
                    .any(|(at, _)| self.files.contains(&name[..at]))
                || self
                    .files
                    .range(prefix.clone()..)
                    .next()
                    .is_some_and(|file| file.starts_with(&prefix));
            if replaced {
                require_empty_checkout(&top, name)?;
            }
        }
        Ok(self.files)
    }
}

/// The current index hides these directories from the parent's
/// untracked paths. Check their boundaries without following links.
pub(super) fn require_empty_checkout(top: &Path, name: &str) -> Result<(), CoreError> {
    if lithe_platform::paths::invalid_entry_path(name, lithe_platform::Platform::HOST) {
        return Err(blocked([name.to_owned()]));
    }
    let mut path = top.to_path_buf();
    for part in name.split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(entry) if entry.is_dir() => {}
            Ok(_) => return Err(blocked([name.to_owned()])),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
    if fs::read_dir(path)?.next().is_some() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Move the existing submodule checkout aside before replacing it",
        )
        .with_details(name.to_owned()));
    }
    Ok(())
}

/// Git protects ordinary untracked files at the initial checkout. Once
/// rebase starts, the new base or any replayed commit can change the
/// ignore rules before a subsequent commit writes the same path.
#[derive(Clone, Copy)]
pub(crate) enum LocalFiles {
    Ignored,
    Untracked,
}

impl LocalFiles {
    /// An empty path list covers the entire checkout.
    pub(crate) fn query(self, paths: &[String], collapse: bool) -> Vec<String> {
        let mut args = vec![
            "--no-literal-pathspecs".into(),
            "ls-files".into(),
            "--others".into(),
            "-z".into(),
        ];
        if matches!(self, Self::Ignored) {
            args.extend(["--ignored".into(), "--exclude-standard".into()]);
        }
        if collapse {
            args.extend(["--directory".into(), "--no-empty-directory".into()]);
        }
        args.push("--".into());
        args.extend_from_slice(paths);
        args
    }

    /// List a checkout only when the exact destinations are unknowable.
    pub(crate) fn list(self, root: &str) -> Result<String, CoreError> {
        let result = execute_git_readonly(root, &self.query(&[], true), None)?;
        if result.exit_code != 0 {
            return Err(
                CoreError::new(ErrorCode::ProcessFailed, "Could not check local files")
                    .with_details(result.output),
            );
        }
        Ok(result.stdout)
    }

    /// Prove each existing leaf is safe. A negative ignored-file lookup is
    /// insufficient: an insensitive filesystem can resolve aliases that
    /// even Git's icase pathspec cannot match.
    pub(crate) fn check(
        self,
        root: &str,
        added: impl IntoIterator<Item = String>,
    ) -> Result<(), CoreError> {
        let top = repository_root(root)?;
        let mut leaves = BTreeSet::new();
        let mut directories = BTreeSet::new();
        for path in added {
            // Stop at the first non-directory, including a symbolic link.
            for end in path.match_indices('/').map(|(i, _)| i).chain([path.len()]) {
                let part = &path[..end];
                match fs::symlink_metadata(top.join(part)) {
                    Ok(info) if info.is_dir() && end < path.len() => continue,
                    Ok(info) if info.is_dir() => {
                        directories.insert(part.to_owned());
                    }
                    Ok(_) => {
                        leaves.insert(part.to_owned());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
                break;
            }
        }
        let root = top.to_string_lossy();
        let paths: Vec<_> = leaves.iter().cloned().collect();
        let max_path = paths.iter().map(String::len).max().unwrap_or_default();
        for batch in pathspec_batches(&paths, LS_FILES_PATHSPEC_BUDGET) {
            // A tracked path is safe. On initial checkout Git also handles
            // visible untracked files itself, returning its usual refusal.
            let mut args = vec![
                "--literal-pathspecs".into(),
                "ls-files".into(),
                "--cached".into(),
                "-z".into(),
            ];
            if matches!(self, Self::Ignored) {
                args.extend(["--others".into(), "--exclude-standard".into()]);
            }
            args.push("--".into());
            args.extend_from_slice(batch);
            preserve_metadata_spelling(&mut args);
            file_context::visit_index_paths(&root, &args, max_path, |name| {
                if let Ok(path) = std::str::from_utf8(name) {
                    leaves.remove(path);
                }
            })?;
        }
        // A case-only rename may refer to the already tracked file.
        // Accept an alias only after verifying the actual named entry,
        // including link identity. Stop on the first unproved collision.
        for path in &leaves {
            if let file_context::IndexedPath::Alias(tracked) =
                file_context::resolve_indexed_path_with(&root, path, || {
                    Ok(command_config_bool(&root, "core.ignorecase")?.unwrap_or_default())
                })?
            {
                if fs::same_named_entry(&top.join(path), &top.join(tracked))? {
                    continue;
                }
            }
            return Err(blocked(leaves));
        }
        // A directory can hide many local descendants. Avoid broad scans:
        // verify its spelling in the parent before using a pathspec for it.
        check_directory_names(&top, &directories)?;
        let paths: Vec<_> = directories
            .into_iter()
            .map(|path| commits::format_literal_pathspec(&path, false))
            .collect();
        for batch in pathspec_batches(&paths, LS_FILES_PATHSPEC_BUDGET) {
            let result = execute_git_readonly(&root, &self.query(batch, true), None)?;
            if result.exit_code != 0 {
                return Err(CoreError::new(
                    ErrorCode::ProcessFailed,
                    "Could not check local files",
                )
                .with_details(result.output));
            }
            if !result.stdout.is_empty() {
                return Err(blocked(
                    result.stdout.split_terminator('\0').map(String::from),
                ));
            }
        }
        Ok(())
    }
}

fn blocked(paths: impl IntoIterator<Item = String>) -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "The update could replace untracked or ignored files; move them aside before updating",
    )
    .with_details(paths.into_iter().collect::<Vec<_>>().join("\n"))
}

/// No symlinks are followed. Read each implicated parent at most once
/// and keep only the components whose exact spelling must be confirmed.
fn check_directory_names(top: &Path, directories: &BTreeSet<String>) -> Result<(), CoreError> {
    let mut parents: BTreeMap<&Path, BTreeSet<&std::ffi::OsStr>> = BTreeMap::new();
    for dir in directories {
        for path in Path::new(dir).ancestors() {
            if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                if !parents.entry(parent).or_default().insert(name) {
                    break;
                }
            }
        }
    }
    for (parent, mut names) in parents {
        for entry in fs::read_dir(top.join(parent))? {
            names.remove(entry?.file_name().as_os_str());
            if names.is_empty() {
                break;
            }
        }
        if let Some(name) = names.first() {
            return Err(blocked([parent.join(name).to_string_lossy().into_owned()]));
        }
    }
    Ok(())
}
