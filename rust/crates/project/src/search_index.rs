//! Incremental workspace search indexing with exact final-content matching.

use crate::file_scan::{background_workers, scan_batch, scan_workers, MAX_SCAN_BATCH};
use crate::files::{
    is_inside_nested_linked_worktree, relative_path, visible_children, VisibilityRules,
};
use lithe_protocol::{CoreError, ErrorCode};
use lithe_workspace::{self as workspace, fs};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

mod postings;
use postings::{unique_trigrams, FileTrigrams, Postings};

/// A workspace-local search index shared by file search, Search Everywhere and
/// Replace in Files. The postings are file-level on purpose: the final matcher
/// still reads the current file, so regex, whole-word and unsaved-buffer
/// semantics remain exact.
pub(crate) struct WorkspaceSearchIndex {
    files: Vec<Option<IndexedFile>>,
    free_ids: Vec<u32>,
    path_to_id: HashMap<String, u32>,
    postings: Postings,
    names_only: bool,
    max_file_bytes: u64,
}

/// Searchable file contents stored under a stable numeric ID.
pub(crate) struct IndexedFile {
    pub(crate) path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Result of attempting to apply watcher paths to an existing index.
pub(crate) enum UpdateOutcome {
    /// No compatible cached index existed, so there was nothing to update.
    NotIndexed,
    /// Every changed file was applied to the existing index in place.
    Updated,
    /// A directory or visibility change invalidated the index's global file set.
    RequiresRebuild,
}

#[derive(Debug, Clone, Copy)]
/// Counts surfaced after building or updating a workspace index.
pub(crate) struct SearchIndexStats {
    pub(crate) file_count: usize,
    pub(crate) posting_count: usize,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct IndexKey {
    root: PathBuf,
    host: PathBuf,
    /// The remote session the index reads through; `None` for this machine.
    session: Option<String>,
    hidden_directories: Vec<String>,
    hidden_file_patterns: Vec<String>,
    names_only: bool,
    delegated_roots: Vec<PathBuf>,
    policy_revision: u64,
    max_file_bytes: u64,
    include_ignored: bool,
    follow_symlinks: bool,
}

type SharedIndex = Arc<RwLock<WorkspaceSearchIndex>>;

// A slot serializes builders of the same index without blocking other sources.
// Removing a slot invalidates an in-flight build: it cannot publish into the cache again.
type IndexSlot = Arc<std::sync::Mutex<Option<SharedIndex>>>;

static INDEX_CACHE: OnceLock<std::sync::Mutex<HashMap<IndexKey, IndexSlot>>> = OnceLock::new();

fn cache() -> &'static std::sync::Mutex<HashMap<IndexKey, IndexSlot>> {
    INDEX_CACHE.get_or_init(|| {
        // Every session ends with a new id, so without this a process that
        // reconnects or reopens remote workspaces keeps one content index and
        // one name index per session until it exits (1lck/Lithe-IDEA#2277).
        workspace::sessions::on_session_end(release_session);
        std::sync::Mutex::new(HashMap::new())
    })
}

/// Drops every index built through `session`, including in-flight builds,
/// which can then no longer publish into the cache.
fn release_session(session: &str) {
    let Ok(mut indexes) = cache().lock() else {
        return;
    };
    indexes.retain(|key, _| key.session.as_deref() != Some(session));
}

fn key(root: &Path, rules: &VisibilityRules) -> IndexKey {
    IndexKey {
        root: root.to_path_buf(),
        host: workspace::identity_key(root),
        session: workspace::current().map(|host| host.session_id().to_owned()),
        hidden_directories: rules.hidden_directories.clone(),
        hidden_file_patterns: rules.hidden_file_patterns.clone(),
        names_only: false,
        delegated_roots: rules.delegated_roots.clone(),
        policy_revision: super::indexing::context(root).map_or(0, |policy| policy.revision),
        max_file_bytes: rules.max_file_bytes,
        include_ignored: rules.include_ignored,
        follow_symlinks: rules.follow_symlinks,
    }
}

pub(crate) fn get_or_build(root: &Path, rules: &VisibilityRules) -> Result<SharedIndex, CoreError> {
    get_index(root, rules, false)
}

/// Caches names without reading generated files, binaries, or dependency source contents.
pub(crate) fn get_names(root: &Path, rules: &VisibilityRules) -> Result<SharedIndex, CoreError> {
    get_index(root, rules, true)
}

/// Text queries use a ready content index, or scan names directly while it warms.
/// The final matcher still reads current text and enforces the page's result budget.
pub(crate) fn get_for_text(root: &Path, rules: &VisibilityRules) -> Result<SharedIndex, CoreError> {
    let slot = cache()
        .lock()
        .map_err(|_| index_lock_error())?
        .get(&key(root, rules))
        .cloned();
    if let Some(slot) = slot {
        if let Ok(index) = slot.try_lock() {
            if let Some(index) = index.as_ref() {
                return Ok(Arc::clone(index));
            }
        }
    }
    get_names(root, rules)
}

fn get_index(
    root: &Path,
    rules: &VisibilityRules,
    names_only: bool,
) -> Result<SharedIndex, CoreError> {
    let mut cache_key = key(root, rules);
    cache_key.names_only = names_only;
    let session = cache_key.session.clone();
    let slot = {
        let mut indexes = cache().lock().map_err(|_| index_lock_error())?;
        // Keep one visibility variant per workspace/source, including in-flight builds.
        indexes.retain(|existing, _| {
            existing.host != cache_key.host
                || existing.names_only != names_only
                || *existing == cache_key
        });
        Arc::clone(
            indexes
                .entry(cache_key)
                .or_insert_with(|| Arc::new(std::sync::Mutex::new(None))),
        )
    };
    // The session may have ended while this request still held its host.
    // Checking after the insert closes the gap: either the check sees the
    // session gone, or its end hook runs after the insert and removes it.
    if let Some(session) = session.filter(|session| !workspace::sessions::is_registered(session)) {
        release_session(&session);
    }
    let mut index = slot.lock().map_err(|_| index_lock_error())?;
    if let Some(index) = index.as_ref() {
        return Ok(Arc::clone(index));
    }
    let built = Arc::new(RwLock::new(WorkspaceSearchIndex::build(
        root, rules, names_only,
    )?));
    *index = Some(Arc::clone(&built));
    Ok(built)
}

fn index_lock_error() -> CoreError {
    CoreError::new(ErrorCode::Unknown, "Search index lock was poisoned")
}

/// Counts cached indexes, built or still building, that read through
/// `session`, so lithe-core's tests can prove that ending a session releases them.
#[cfg(feature = "test-support")]
pub fn cached_indexes_for_session(session: &str) -> usize {
    cache().lock().map_or(0, |indexes| {
        indexes
            .keys()
            .filter(|key| key.session.as_deref() == Some(session))
            .count()
    })
}

pub(crate) fn invalidate_root(root: &Path) {
    let Ok(mut indexes) = cache().lock() else {
        return;
    };
    indexes.retain(|key, _| key.host != workspace::identity_key(root));
}

pub(crate) fn update_cached_file(root: &Path, path: &Path) {
    let entries = {
        let Ok(mut indexes) = cache().lock() else {
            return;
        };
        indexes.retain(|key, _| key.host != workspace::identity_key(root) || !key.follow_symlinks);
        indexes
            .iter()
            .filter(|(key, _)| key.host == workspace::identity_key(root))
            .map(|(key, index)| (key.clone(), Arc::clone(index)))
            .collect::<Vec<_>>()
    };
    if entries.is_empty() {
        return;
    }
    let Some(absolute) = normalized_update_path(root, &path.to_string_lossy()) else {
        return;
    };
    let relative = relative_path(&absolute, root);
    if is_inside_nested_linked_worktree(root, &relative) {
        return;
    }
    let metadata = fs::symlink_metadata(&absolute).ok();
    let revision = super::indexing::context(root).map_or(0, |policy| policy.revision);
    for (cache_key, slot) in entries {
        if cache_key.policy_revision != revision {
            continue;
        }
        let Ok(slot) = slot.lock() else { continue };
        let Some(index) = slot.as_ref() else { continue };
        let rules = VisibilityRules {
            hidden_directories: cache_key.hidden_directories,
            hidden_file_patterns: cache_key.hidden_file_patterns,
            delegated_roots: cache_key.delegated_roots,
            max_file_bytes: cache_key.max_file_bytes,
            include_ignored: cache_key.include_ignored,
            follow_symlinks: cache_key.follow_symlinks,
        };
        let excluded = match super::indexing::context(root) {
            Some(policy) => policy
                .search_reason(
                    &relative,
                    metadata.as_ref().is_some_and(|value| value.is_dir()),
                    rules.include_ignored,
                )
                .map(|reason| reason.is_some()),
            None => Ok(false),
        };
        if excluded.unwrap_or(true) {
            continue;
        }
        if rules.is_delegated(&absolute) {
            continue;
        }
        if let Ok(mut index) = index.write() {
            index.update_file(&absolute, &relative, metadata.as_ref(), &rules);
        };
    }
}

/// Updates existing files in-place when a watcher reports file-only changes.
/// Directory events deliberately request a full rebuild because they can add or
/// remove an arbitrary number of descendants.
pub(crate) fn update_paths(
    root: &Path,
    _rules: &VisibilityRules,
    paths: &[String],
) -> UpdateOutcome {
    let entries = {
        let Ok(indexes) = cache().lock() else {
            return UpdateOutcome::NotIndexed;
        };
        indexes
            .iter()
            // Search-only exclusions create rule variants; keep all warm variants current.
            .filter(|(cache_key, _)| cache_key.host == workspace::identity_key(root))
            .map(|(key, index)| (key.clone(), Arc::clone(index)))
            .collect::<Vec<_>>()
    };
    if entries.is_empty() {
        return UpdateOutcome::NotIndexed;
    }
    let revision = super::indexing::context(root).map_or(0, |policy| policy.revision);
    for (cache_key, slot) in entries {
        if cache_key.policy_revision != revision {
            return UpdateOutcome::RequiresRebuild;
        }
        // One physical change can affect several lexical aliases. Re-enumerate
        // link-aware inventories rather than leaving an alias's children stale.
        if cache_key.follow_symlinks {
            return UpdateOutcome::RequiresRebuild;
        }
        let Ok(slot) = slot.lock() else {
            return UpdateOutcome::RequiresRebuild;
        };
        let Some(shared) = slot.as_ref() else {
            return UpdateOutcome::RequiresRebuild;
        };
        let Ok(mut index) = shared.write() else {
            return UpdateOutcome::RequiresRebuild;
        };
        let effective_rules = VisibilityRules {
            hidden_directories: cache_key.hidden_directories,
            hidden_file_patterns: cache_key.hidden_file_patterns,
            delegated_roots: cache_key.delegated_roots,
            max_file_bytes: cache_key.max_file_bytes,
            include_ignored: cache_key.include_ignored,
            follow_symlinks: cache_key.follow_symlinks,
        };
        for value in paths {
            let Some(absolute) = normalized_update_path(root, value) else {
                continue;
            };
            if effective_rules.is_delegated(&absolute) {
                continue;
            }
            let relative = relative_path(&absolute, root);
            // Both name and content indexes exclude nested linked worktrees.
            if is_inside_nested_linked_worktree(root, &relative) {
                continue;
            }
            let metadata = fs::symlink_metadata(&absolute).ok();
            let excluded = match super::indexing::context(root) {
                Some(policy) => policy
                    .search_reason(
                        &relative,
                        metadata.as_ref().is_some_and(|m| m.is_dir()),
                        effective_rules.include_ignored,
                    )
                    .map(|reason| reason.is_some()),
                None => Ok(false),
            };
            if excluded.unwrap_or(true) {
                continue;
            }
            if metadata
                .as_ref()
                .is_some_and(|value| value.is_dir() || value.file_type().is_symlink())
                || (metadata.is_none() && index.has_descendant(&relative))
            {
                return UpdateOutcome::RequiresRebuild;
            }
            index.update_file(&absolute, &relative, metadata.as_ref(), &effective_rules);
        }
    }
    UpdateOutcome::Updated
}

impl WorkspaceSearchIndex {
    fn build(root: &Path, rules: &VisibilityRules, names_only: bool) -> Result<Self, CoreError> {
        let mut paths = Vec::new();
        let policy = super::indexing::context(root);
        if let Some(policy) = &policy {
            policy.prefetch_git_answers(rules)?;
        }
        // Somebody may wait for the names, while the contents are read ahead.
        let workers = if names_only {
            scan_workers()
        } else {
            background_workers()
        };
        collect_files(root, root, rules, &mut paths, policy.as_deref(), workers)?;
        let mut files = Vec::with_capacity(paths.len());
        let mut path_to_id = HashMap::with_capacity(paths.len());
        let postings = Postings::default();
        for batch in paths.chunks(MAX_SCAN_BATCH) {
            lithe_protocol::cancellation::check()?;
            if let Some(policy) = &policy {
                policy.check()?;
            }
            let first = u32::try_from(files.len()).expect("search index is too large");
            if !names_only {
                let trigrams = scan_batch(batch, workers, |path| {
                    Ok(FileTrigrams::of(&read_text(path, rules.max_file_bytes)))
                })?;
                postings.append(first, &trigrams, workers)?;
            }
            for (id, path) in (first..).zip(batch) {
                let path = relative_path(path, root);
                // A folder lists each of its files once, so no path comes twice.
                path_to_id.insert(path.clone(), id);
                files.push(Some(IndexedFile { path }));
            }
        }
        postings.finish(workers)?;
        let index = Self {
            files,
            free_ids: Vec::new(),
            path_to_id,
            postings,
            names_only,
            max_file_bytes: rules.max_file_bytes,
        };
        if let Some(policy) = &policy {
            policy.check()?;
        }
        Ok(index)
    }

    fn add_file(&mut self, path: &Path, relative: String) {
        if let Some(existing) = self.path_to_id.get(&relative).copied() {
            self.remove_id(existing);
        }
        let id = self
            .free_ids
            .pop()
            .unwrap_or_else(|| u32::try_from(self.files.len()).expect("search index is too large"));
        if !self.names_only {
            let text = read_text(path, self.max_file_bytes);
            self.postings.replace(id, unique_trigrams(&text));
        }
        let file = Some(IndexedFile {
            path: relative.clone(),
        });
        let id_index = id as usize;
        if id_index == self.files.len() {
            self.files.push(file);
        } else {
            self.files[id_index] = file;
        }
        self.path_to_id.insert(relative, id);
    }

    fn update_file(
        &mut self,
        absolute: &Path,
        relative: &str,
        metadata: Option<&fs::Metadata>,
        rules: &VisibilityRules,
    ) {
        self.remove_file(relative);
        if metadata.is_some_and(|metadata| {
            metadata.is_file()
                && !metadata.file_type().is_symlink()
                && !rules.is_hidden(relative, false)
        }) {
            self.add_file(absolute, relative.to_string());
        }
    }

    fn remove_file(&mut self, relative: &str) {
        if let Some(id) = self.path_to_id.remove(relative) {
            self.remove_id(id);
        }
    }

    fn remove_id(&mut self, id: u32) {
        let removed = self.files.get_mut(id as usize).and_then(Option::take);
        if removed.is_some() {
            if !self.names_only {
                self.postings.replace(id, Vec::new());
            }
            self.free_ids.push(id);
        }
    }

    fn has_descendant(&self, relative: &str) -> bool {
        let prefix = if relative.is_empty() {
            String::new()
        } else {
            format!("{relative}/")
        };
        self.path_to_id.keys().any(|path| path.starts_with(&prefix))
    }

    pub(crate) fn all_file_ids(&self) -> Vec<u32> {
        self.files
            .iter()
            .enumerate()
            .filter_map(|(id, file)| file.as_ref().map(|_| id as u32))
            .collect()
    }

    pub(crate) fn file(&self, id: u32) -> Option<&IndexedFile> {
        self.files.get(id as usize).and_then(Option::as_ref)
    }

    pub(crate) fn id_for_path(&self, path: &str) -> Option<u32> {
        self.path_to_id.get(path).copied()
    }

    pub(crate) fn candidate_ids(&self, query: &str, regular_expression: bool) -> Vec<u32> {
        if self.names_only {
            return self.all_file_ids();
        }
        let Some(anchor) = search_anchor(query, regular_expression) else {
            return self.all_file_ids();
        };
        let trigrams = unique_trigrams(&anchor);
        if trigrams.is_empty() {
            return self.all_file_ids();
        }
        self.postings.files_with_all(&trigrams)
    }

    pub(crate) fn stats(&self) -> SearchIndexStats {
        SearchIndexStats {
            file_count: self.files.iter().filter(|file| file.is_some()).count(),
            posting_count: self.postings.len(),
        }
    }
}

fn normalized_update_path(root: &Path, value: &str) -> Option<PathBuf> {
    let path = PathBuf::from(value);
    let absolute = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    let normalized = canonicalize_with_missing_components(&absolute)?;
    normalized.starts_with(root).then_some(normalized)
}

pub(crate) fn canonicalize_with_missing_components(path: &Path) -> Option<PathBuf> {
    if let Ok(canonical) = fs::canonicalize(path) {
        return Some(canonical);
    }
    // Deleted paths cannot be canonicalized directly. Canonicalize their
    // nearest surviving ancestor, then append the missing path components.
    let mut ancestor = path;
    let mut suffix = Vec::<OsString>::new();
    while !fs::try_exists(ancestor).ok()? {
        suffix.push(ancestor.file_name()?.to_os_string());
        ancestor = ancestor.parent()?;
    }
    let mut normalized = fs::canonicalize(ancestor).ok()?;
    for component in suffix.iter().rev() {
        normalized.push(component);
    }
    Some(normalized)
}

/// One folder of the walk of [`collect_files`].
#[derive(Default)]
struct WalkedFolder {
    /// Positions in the walk of the folders directly inside, in listing order.
    folders: Vec<usize>,
    files: Vec<PathBuf>,
}

/// Adds the searchable files under `path` to `files`: those of each folder after those of the
/// folders inside it, in listing order.
///
/// The folders of one depth are read on `workers` threads. What to leave out is decided on this
/// thread, which holds the cancellation scope and may have to ask Git.
fn collect_files(
    root: &Path,
    path: &Path,
    rules: &VisibilityRules,
    files: &mut Vec<PathBuf>,
    policy: Option<&super::indexing::IndexingContext>,
    workers: usize,
) -> Result<(), CoreError> {
    let included = |path: &Path, is_directory: bool| -> Result<bool, CoreError> {
        if is_directory && rules.is_delegated(path) {
            return Ok(false);
        }
        let Some(policy) = policy else {
            return Ok(true);
        };
        let relative = relative_path(path, root);
        let reason = policy.search_reason(&relative, is_directory, rules.include_ignored)?;
        Ok(reason.is_none())
    };
    // A linked folder is checked against the policy while it is listed.
    let workers = if rules.follow_symlinks { 1 } else { workers };
    lithe_protocol::cancellation::check()?;
    if !included(path, true)? {
        return Ok(());
    }
    let mut walked = vec![WalkedFolder::default()];
    let mut depth = vec![(0, path.to_path_buf())];
    while !depth.is_empty() {
        let mut next = Vec::new();
        for batch in depth.chunks(MAX_SCAN_BATCH) {
            let listings = scan_batch(batch, workers, |(_, folder)| {
                Ok(visible_children(folder, root, rules).map(|listing| listing.children))
            })?;
            for ((at, folder), listing) in batch.iter().zip(listings) {
                let children = match listing {
                    Ok(children) => children,
                    Err(error)
                        if folder != root
                            && matches!(
                                error.code,
                                ErrorCode::PermissionDenied | ErrorCode::WorkspaceNotFound
                            ) =>
                    {
                        // A transient/inaccessible descendant must not hide unrelated workspace
                        // results. Log only a workspace-relative path; root errors and
                        // cancellation still propagate.
                        lithe_diagnostics::core_events::directory_skipped(
                            "app.search.directory_skipped",
                            &relative_path(folder, root),
                            &error.code,
                        );
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                for (child, is_directory) in children {
                    if !included(&child, is_directory)? {
                        continue;
                    }
                    if is_directory {
                        let folder = walked.len();
                        walked[*at].folders.push(folder);
                        next.push((folder, child));
                        walked.push(WalkedFolder::default());
                    } else {
                        walked[*at].files.push(child);
                    }
                }
            }
        }
        depth = next;
    }
    // Each folder comes up twice: first its folders go on top of it, then its files are taken.
    let mut pending = vec![(0, false)];
    while let Some((at, folders_done)) = pending.pop() {
        if folders_done {
            files.append(&mut walked[at].files);
        } else {
            pending.push((at, true));
            pending.extend(
                walked[at]
                    .folders
                    .iter()
                    .rev()
                    .map(|&folder| (folder, false)),
            );
        }
    }
    Ok(())
}

/// The text the index knows the file at `path` by; empty when it is no searchable text.
fn read_text(path: &Path, limit: u64) -> String {
    crate::files::read_searchable_text_limit(path, limit).unwrap_or_default()
}

fn search_anchor(query: &str, regular_expression: bool) -> Option<String> {
    if regular_expression {
        return None;
    }
    let anchor = query.to_string();
    if anchor.is_ascii() && anchor.len() >= 3 {
        Some(anchor)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn project_pages_search_cold_files_without_building_content_postings() {
        let root = crate::test_support::temporary_root("project-page-cold-index");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                invalidate_root(&self.0);
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(
            root.join("a.txt"),
            "needle first\nneedle second\nneedle third\n",
        )
        .unwrap();
        let result = crate::project_search_page(
            serde_json::from_value(serde_json::json!({
                "root": root, "query": "needle", "projectPage": true, "pageSize": 2
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(result["matches"].as_array().unwrap().len(), 2);
        assert!(result["nextCursor"].is_string());
        let indexes = cache().lock().unwrap();
        let entries: Vec<_> = indexes.iter().filter(|(key, _)| key.root == root).collect();
        assert!(!entries.is_empty());
        assert!(entries.iter().all(|(key, _)| key.names_only));
        for (_, slot) in entries {
            let slot = slot.lock().unwrap();
            assert_eq!(
                slot.as_ref().unwrap().read().unwrap().stats().posting_count,
                0
            );
        }
    }

    /// A query whose matches are rare reads many files for one page, on several threads after
    /// the first few files. Whatever the page size, the pages one after the other hold every
    /// match once, in the order of the files and of the lines in each file, as reading one file
    /// after the other gives.
    #[test]
    fn project_pages_read_on_several_threads_keep_the_order_of_files_and_lines() {
        let root = crate::test_support::temporary_root("project-page-threads");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                invalidate_root(&self.0);
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Cleanup(root.clone());
        let mut expected = Vec::new();
        for file in 0..700usize {
            let folder = format!("dir{:02}", file / 40);
            fs::create_dir_all(root.join(&folder)).unwrap();
            let path = format!("{folder}/file{file:04}.txt");
            let mut text = String::new();
            for line in 1..=8usize {
                // Most files have no match; some have one, some three, one of them many.
                let matches = match file {
                    333 => true,
                    _ if file % 9 == 0 => line == 4,
                    _ if file % 50 == 1 => line % 3 == 0,
                    _ => false,
                };
                if matches {
                    text.push_str("  the rareNeedle is here\n");
                    expected.push((path.clone(), line as u64));
                } else {
                    text.push_str("  nothing to see\n");
                }
            }
            fs::write(root.join(&path), text).unwrap();
        }
        assert!(expected.len() > 100);
        for page_size in [1usize, 7, 50, 200] {
            let mut found = Vec::new();
            let mut cursor: Option<String> = None;
            loop {
                let result = crate::project_search_page(
                    serde_json::from_value(serde_json::json!({
                        "root": root, "query": "rareNeedle", "projectPage": true,
                        "pageSize": page_size, "cursor": cursor,
                    }))
                    .unwrap(),
                )
                .unwrap();
                let matches = result["matches"].as_array().unwrap();
                assert!(matches.len() <= page_size, "page size {page_size}");
                for item in matches {
                    assert_eq!(item["kind"], "content");
                    found.push((
                        item["path"].as_str().unwrap().to_string(),
                        item["line"].as_u64().unwrap(),
                    ));
                }
                cursor = result["nextCursor"].as_str().map(str::to_string);
                if cursor.is_none() {
                    break;
                }
                assert!(
                    found.len() <= expected.len(),
                    "page size {page_size} never ends"
                );
            }
            assert_eq!(found, expected, "page size {page_size}");
        }
    }

    #[test]
    fn names_and_cold_text_do_not_wait_for_content_build_and_invalidation_discards_its_slot() {
        let root = crate::test_support::temporary_root("independent-search-sources");
        fs::create_dir_all(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                invalidate_root(&self.0);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("Needle.txt"), "needle in current contents").unwrap();
        let rules = VisibilityRules {
            hidden_directories: vec![],
            hidden_file_patterns: vec![],
            delegated_roots: Vec::new(),
            max_file_bytes: crate::files::MAX_SEARCH_FILE_SIZE,
            include_ignored: false,
            follow_symlinks: false,
        };
        let slot = Arc::new(std::sync::Mutex::new(None));
        cache()
            .lock()
            .unwrap()
            .insert(key(&root, &rules), Arc::clone(&slot));
        let building = slot.lock().unwrap();
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let worker_root = root.clone();
        let worker_rules = VisibilityRules {
            hidden_directories: vec![],
            hidden_file_patterns: vec![],
            delegated_roots: Vec::new(),
            max_file_bytes: crate::files::MAX_SEARCH_FILE_SIZE,
            include_ignored: false,
            follow_symlinks: false,
        };
        let worker = std::thread::spawn(move || {
            let names = get_names(&worker_root, &worker_rules).unwrap();
            let text = get_for_text(&worker_root, &worker_rules).unwrap();
            sender
                .send((
                    names.read().unwrap().stats().file_count,
                    text.read().unwrap().candidate_ids("needle", false).len(),
                ))
                .unwrap();
        });
        let result = receiver.recv_timeout(std::time::Duration::from_secs(2));
        drop(building);
        worker.join().unwrap();
        assert_eq!(result.unwrap(), (1, 1));
        invalidate_root(&root);
        // An obsolete builder only owns its detached slot, never the cache entry.
        *slot.lock().unwrap() = Some(Arc::new(RwLock::new(
            WorkspaceSearchIndex::build(&root, &rules, false).unwrap(),
        )));
        assert!(!cache().lock().unwrap().contains_key(&key(&root, &rules)));
        let fresh = get_or_build(&root, &rules).unwrap();
        assert!(!Arc::ptr_eq(&fresh, slot.lock().unwrap().as_ref().unwrap()));
    }

    #[test]
    fn source_caps_build_only_required_cold_indexes_and_never_enumerate_hidden_folders() {
        let root = crate::test_support::temporary_root("search-source-caps");
        fs::create_dir_all(root.join("src")).unwrap();
        let root = root.canonicalize().unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                invalidate_root(&self.0);
                super::super::files::DIRECTORY_VISITS.with_borrow_mut(|visits| *visits = None);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("src/Name.txt"), "Name\n").unwrap();
        // This guards enumeration decisions, not filesystem throughput. Core's own folders
        // stay hidden even where generated file names are listed, and only need enough
        // entries to exceed the result cap on every platform. Plugin-declared generated
        // folders are covered by `lithe-core`'s configure_visibility test, which owns the
        // process-wide registry.
        let hidden_files_per_directory = 16;
        for directory in [".worktree", ".worktrees"] {
            fs::create_dir(root.join(directory)).unwrap();
            for number in 0..hidden_files_per_directory {
                fs::write(root.join(directory).join(format!("Name{number}.bin")), "").unwrap();
            }
        }
        for (files, content, symbols, expected_indexes) in [
            (0, 0, 0, vec![]),
            (0, 1, 0, vec![true]),
            (1, 0, 0, vec![true]),
            // Core has no symbol source, so a symbol cap alone builds nothing.
            (0, 0, 1, vec![]),
            (1, 0, 1, vec![true]),
        ] {
            invalidate_root(&root);
            super::super::files::DIRECTORY_VISITS
                .with_borrow_mut(|visits| *visits = Some(Vec::new()));
            let started = std::time::Instant::now();
            let response = super::super::files::search_everywhere(
                serde_json::from_value(serde_json::json!({
                    "root": root, "query": "Name", "includeGeneratedFileNames": true,
                    "maxResults": 10, "maxFileResults": files,
                    "maxContentResults": content, "maxSymbolResults": symbols
                }))
                .unwrap(),
            )
            .unwrap();
            let indexes = cache().lock().unwrap();
            let mut built: Vec<_> = indexes
                .keys()
                .filter(|key| key.root == root)
                .map(|key| key.names_only)
                .collect();
            built.sort();
            assert_eq!(built, expected_indexes);
            let resident_files: usize = indexes
                .iter()
                .filter(|(key, _)| key.root == root)
                .map(|(_, index)| {
                    index
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .read()
                        .unwrap()
                        .stats()
                        .file_count
                })
                .sum();
            assert_eq!(
                resident_files,
                usize::from(files > 0) + usize::from(content > 0)
            );
            eprintln!("Cold source caps files={files} content={content} symbols={symbols}: {:?}, indexes={}, resident files={resident_files}, results={}",
                started.elapsed(), built.len(), response.matches.len());
            super::super::files::DIRECTORY_VISITS.with_borrow(|visits| {
                let visits = visits.as_ref().unwrap();
                if expected_indexes.is_empty() {
                    assert!(visits.is_empty());
                }
                assert!(!visits
                    .iter()
                    .any(|path| path.starts_with(root.join(".worktree"))
                        || path.starts_with(root.join(".worktrees"))));
            });
        }
    }

    #[test]
    fn a_walk_on_several_threads_keeps_the_order_of_a_walk_folder_by_folder() {
        let workspace = crate::test_support::temporary_root("parallel-walk");
        for folder in 0..40 {
            let inside = workspace.join(format!("f{folder:02}/inner{}", folder % 3));
            fs::create_dir_all(&inside).unwrap();
            fs::write(inside.join("B.txt"), "").unwrap();
            fs::write(inside.join("a.txt"), "").unwrap();
            fs::write(workspace.join(format!("f{folder:02}/own.txt")), "").unwrap();
        }
        fs::write(workspace.join("top.txt"), "").unwrap();
        fn expected(folder: &Path, root: &Path, rules: &VisibilityRules, files: &mut Vec<PathBuf>) {
            for (child, is_directory) in visible_children(folder, root, rules).unwrap().children {
                if is_directory {
                    expected(&child, root, rules, files);
                } else {
                    files.push(child);
                }
            }
        }
        let root = workspace.canonicalize().unwrap();
        let rules = VisibilityRules::new(Vec::new(), Vec::new());
        let mut one_by_one = Vec::new();
        expected(&root, &root, &rules, &mut one_by_one);
        assert_eq!(one_by_one.len(), 121);
        for workers in [1, 4] {
            let mut walked = Vec::new();
            collect_files(&root, &root, &rules, &mut walked, None, workers).unwrap();
            assert_eq!(walked, one_by_one);
        }
        fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn missing_descendants_are_skipped_but_root_and_cancellation_errors_propagate() {
        let root = crate::test_support::temporary_root("search-missing-descendant");
        let rules = VisibilityRules {
            hidden_directories: vec![],
            delegated_roots: Vec::new(),
            max_file_bytes: crate::files::MAX_SEARCH_FILE_SIZE,
            include_ignored: false,
            follow_symlinks: false,
            hidden_file_patterns: vec![],
        };
        let mut paths = Vec::new();
        assert!(collect_files(&root, &root.join("vanished"), &rules, &mut paths, None, 4).is_ok());
        assert!(paths.is_empty());
        assert!(matches!(
            collect_files(&root, &root, &rules, &mut paths, None, 4)
                .unwrap_err()
                .code,
            ErrorCode::WorkspaceNotFound
        ));
        let operation_id = root.to_string_lossy().into_owned();
        let _scope = lithe_protocol::cancellation::Scope::begin(Some(operation_id.clone()), None);
        assert!(lithe_protocol::cancellation::cancel(&operation_id));
        assert!(matches!(
            collect_files(&root, &root.join("vanished"), &rules, &mut paths, None, 4)
                .unwrap_err()
                .code,
            ErrorCode::Cancelled
        ));
    }

    #[cfg(unix)]
    #[test]
    fn inaccessible_generated_subtree_preserves_source_and_text_results() {
        use std::os::unix::fs::PermissionsExt;
        let root = crate::test_support::temporary_root("search-unreadable-generated");
        let blocked = root.join(".build/blocked");
        fs::create_dir_all(&blocked).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/Name.txt"), "Name\n    useName\n").unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::set_permissions(
                    self.0.join(".build/blocked"),
                    fs::Permissions::from_mode(0o755),
                );
                invalidate_root(&self.0);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&blocked).is_ok() {
            // Privileged test runners bypass Unix mode bits; do not claim a permission regression ran.
            eprintln!("Skipping permission fixture: runner can enumerate mode-000 directories");
            return;
        }
        for text_only in [false, true] {
            invalidate_root(&root);
            let request = serde_json::from_value(serde_json::json!({
                "root": root, "query": "Name", "includeGeneratedFileNames": true,
                "maxResults": 100, "maxFileResults": if text_only { 0 } else { 100 },
                "maxSymbolResults": if text_only { 0 } else { 100 }
            }))
            .unwrap();
            let response = super::super::files::search_everywhere(request).unwrap();
            for kind in if text_only {
                vec!["content"]
            } else {
                vec!["file", "content"]
            } {
                assert!(
                    response
                        .matches
                        .iter()
                        .any(|item| item.path == "src/Name.txt" && item.kind == kind),
                    "Missing {kind} result after encountering an inaccessible generated directory"
                );
            }
        }
        let rules = VisibilityRules {
            hidden_directories: vec![],
            delegated_roots: Vec::new(),
            max_file_bytes: crate::files::MAX_SEARCH_FILE_SIZE,
            include_ignored: false,
            follow_symlinks: false,
            hidden_file_patterns: vec![],
        };
        let mut paths = Vec::new();
        assert!(matches!(
            collect_files(&blocked, &blocked, &rules, &mut paths, None, 4)
                .unwrap_err()
                .code,
            ErrorCode::PermissionDenied
        ));
    }

    #[test]
    fn directory_exclusions_prune_enumeration_and_incremental_updates() {
        let root = crate::test_support::temporary_root("search-directory-pruning");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                super::invalidate_root(&self.0);
                super::super::files::DIRECTORY_VISITS.with_borrow_mut(|visits| *visits = None);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        for path in [
            "cache/deep/Name.txt",
            ".cache/deep/Name.txt",
            "src/.cache/deep/Name.txt",
            "src/Name.log",
            "src/Name.txt",
        ] {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "Name before").unwrap();
        }
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/search/exclusions.json")).unwrap();
        // The patterns come from the shared fixture, so every host judges the
        // same list.
        let rules = VisibilityRules {
            hidden_directories: vec![],
            delegated_roots: Vec::new(),
            max_file_bytes: crate::files::MAX_SEARCH_FILE_SIZE,
            include_ignored: false,
            follow_symlinks: false,
            hidden_file_patterns: fixture["hiddenFilePatterns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pattern| pattern.as_str().unwrap().to_string())
                .collect(),
        };
        for case in fixture["cases"].as_array().unwrap() {
            assert_eq!(
                rules.is_hidden(
                    case["path"].as_str().unwrap(),
                    case["isDirectory"].as_bool().unwrap()
                ),
                case["hidden"].as_bool().unwrap(),
                "{case}"
            );
        }
        super::super::files::DIRECTORY_VISITS.with_borrow_mut(|visits| *visits = Some(Vec::new()));
        let content = get_or_build(&root, &rules).unwrap();
        let names = get_names(&root, &rules).unwrap();
        super::super::files::DIRECTORY_VISITS.with_borrow(|visits| {
            let visits = visits.as_ref().unwrap();
            assert!(visits.contains(&root));
            assert!(visits.contains(&root.join("src")));
            assert!(
                visits
                    .iter()
                    .all(|path| !path.starts_with(root.join("cache"))
                        && !path.starts_with(root.join(".cache"))
                        && !path.starts_with(root.join("src/.cache"))),
                "{visits:?}"
            );
        });
        assert_eq!(content.read().unwrap().stats().file_count, 1);
        assert_eq!(names.read().unwrap().stats().file_count, 1);
        assert!(matches!(
            update_paths(
                &root,
                &rules,
                &[
                    "cache/deep/Name.txt".into(),
                    "src/.cache/deep/Name.txt".into()
                ]
            ),
            UpdateOutcome::Updated
        ));
        assert_eq!(content.read().unwrap().stats().file_count, 1);
        assert_eq!(names.read().unwrap().stats().file_count, 1);
    }

    #[test]
    fn changing_exclusions_releases_old_indexes_and_bounds_resident_variants() {
        let root = crate::test_support::temporary_root("search-cache-exclusions");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                super::invalidate_root(&self.0);
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Name.txt"), "before").unwrap();
        let mut old = Vec::new();
        for index in 0..32 {
            let rules = VisibilityRules {
                hidden_directories: vec![],
                delegated_roots: Vec::new(),
                max_file_bytes: crate::files::MAX_SEARCH_FILE_SIZE,
                include_ignored: false,
                follow_symlinks: false,
                hidden_file_patterns: vec![format!("exclude-{index}/")],
            };
            let content = get_or_build(&root, &rules).unwrap();
            let names = get_names(&root, &rules).unwrap();
            assert!(
                old.iter()
                    .all(|weak: &std::sync::Weak<RwLock<WorkspaceSearchIndex>>| weak
                        .upgrade()
                        .is_none()),
                "old index allocations remain resident"
            );
            assert_eq!(
                cache()
                    .lock()
                    .unwrap()
                    .keys()
                    .filter(|key| key.root == root)
                    .count(),
                2
            );
            fs::write(root.join("Name.txt"), format!("after-{index}")).unwrap();
            assert!(matches!(
                update_paths(&root, &rules, &["Name.txt".into()]),
                UpdateOutcome::Updated
            ));
            for current in [&content, &names] {
                assert_eq!(current.read().unwrap().stats().file_count, 1);
            }
            let updated = content.read().unwrap();
            assert_eq!(
                updated
                    .candidate_ids(&format!("after-{index}"), false)
                    .len(),
                1
            );
            assert!(updated.candidate_ids("before", false).is_empty());
            drop(updated);
            old = vec![Arc::downgrade(&content), Arc::downgrade(&names)];
            // The same command the settings observer uses must remove both kinds.
            if index % 2 == 0 {
                invalidate_root(&root);
                assert_eq!(
                    cache()
                        .lock()
                        .unwrap()
                        .keys()
                        .filter(|key| key.root == root)
                        .count(),
                    0
                );
            }
        }
        invalidate_root(&root);
        assert!(old.iter().all(|weak| weak.upgrade().is_none()));
    }
}
