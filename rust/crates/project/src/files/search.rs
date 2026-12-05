//! Text search, with and without the search index.

use super::*;
use crate::contracts::SearchNameRange;
use lithe_platform::paths::relative_path_contains;
use lithe_platform::Platform;
use lithe_text::{line_preview, Utf16Span};
use lithe_workspace as workspace;

/// Applies workspace matching to provider snapshots in one bounded request.
pub fn search_text_batch(request: SearchTextBatchRequest) -> Result<serde_json::Value, CoreError> {
    if request.files.len() > 32
        || request
            .files
            .iter()
            .any(|file| file.text.len() > MAX_FILE_SIZE as usize)
        || request
            .files
            .iter()
            .map(|file| file.text.len())
            .sum::<usize>()
            > 16 * 1024 * 1024
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Text search batch is too large",
        ));
    }
    let query = request.query.trim();
    if query.is_empty() {
        return Ok(serde_json::json!({"files": []}));
    }
    let matcher = Matcher::new(
        query,
        request.case_sensitive,
        request.whole_words,
        request.regular_expression,
    )?;
    let context = request.context_lines.min(20);
    let mut files = Vec::new();
    for file in request.files {
        lithe_protocol::cancellation::check()?;
        if file.text.contains('\0') {
            continue;
        }
        let lines: Vec<_> = file.text.split('\n').map(line_content).collect();
        let mut matches = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if !matcher.matches(line) {
                continue;
            }
            let ranges = matcher.content_ranges(line);
            matches.push(
                serde_json::json!({"line": index + 1, "lineText": line, "ranges": ranges,
                "contextBefore": &lines[index.saturating_sub(context)..index],
                "contextAfter": &lines[index + 1..(index + 1 + context).min(lines.len())]}),
            );
        }
        if !matches.is_empty() {
            files.push(serde_json::json!({"path": file.path, "matches": matches}));
        }
    }
    Ok(serde_json::json!({"files": files}))
}

/// Searches visible file paths and current file contents using the shared index.
pub fn search(request: SearchRequest) -> Result<SearchResponse, CoreError> {
    search_with_page(request, None)
}

/// Counts every matching occurrence without retaining previews or delaying a result page.
pub fn search_counts(
    mut request: SearchRequest,
    count_paths: &[String],
) -> Result<serde_json::Value, CoreError> {
    parse_search_scope(
        &request.scope_expression,
        &mut request.scope_paths,
        &mut request.include_path_patterns,
        &mut request.exclude_path_patterns,
    )?;
    let root = existing_root(&request.root)?;
    let rules = VisibilityRules::new(
        request.hidden_directory_names.clone(),
        request.hidden_file_patterns.clone(),
    )
    .with_workspace_roots(&root, &request.workspace_roots)
    .with_search_options(request.max_file_bytes, request.include_ignored)?
    .with_search_visibility(
        request.include_generated,
        request.follow_symlinks,
        &request.hidden_directory_names,
    );
    let index = search_index::get_for_text(&root, &rules)?;
    let index = index
        .read()
        .map_err(|_| CoreError::new(ErrorCode::Unknown, "Search index lock was poisoned"))?;
    let matcher = Matcher::new(
        request.query.trim(),
        request.case_sensitive,
        request.whole_words,
        request.regular_expression,
    )?;
    let masks = parse_file_mask(&request.file_mask);
    let filters = SearchPathFilters::new(
        &request.include_path_patterns,
        &request.exclude_path_patterns,
        &request.path_filter_prefix,
    )?;
    let mut file_occurrences = std::collections::BTreeMap::new();
    let aliases = canonical_text_overrides(&root, &request.text_overrides, request.follow_symlinks);
    let (mut files, mut lines, mut occurrences) = (0usize, 0usize, 0usize);
    if count_paths.len() > 200 {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many file count paths",
        ));
    }
    if !request.query.trim().is_empty() {
        for id in index.all_file_ids() {
            lithe_protocol::cancellation::check()?;
            let Some(file) = index.file(id) else { continue };
            let path = &file.path;
            if !scope_allows(&request.scope_paths, path)
                || !file_mask_allows(&masks, path)
                || !filters.allows(path)
            {
                continue;
            }
            let Ok(absolute) = safe_relative_path(&root, path) else {
                continue;
            };
            let text = request
                .text_overrides
                .get(path)
                .map(String::as_str)
                .or_else(|| aliases.get(&absolute).copied())
                .map(str::to_owned)
                .or_else(|| read_searchable_text_limit(&absolute, rules.max_file_bytes));
            let Some(text) = text else { continue };
            let mut count = 0;
            for line in text.split('\n').map(line_content) {
                lithe_protocol::cancellation::check()?;
                let n = matcher.occurrence_count(line);
                lines += usize::from(n > 0);
                count += n;
            }
            if count > 0 {
                files += 1;
                occurrences += count;
                if count_paths.contains(path) {
                    file_occurrences.insert(path.clone(), count);
                }
            }
        }
    }
    if let Some(policy) = crate::indexing::context(&root) {
        policy.check()?;
    }
    Ok(
        serde_json::json!({"files":files, "lines":lines, "occurrences":occurrences, "fileOccurrences":file_occurrences}),
    )
}

/// Continues a content query inside the matcher, before applying its page budget.
pub(crate) fn search_with_page(
    mut request: SearchRequest,
    page: Option<&SearchPage>,
) -> Result<SearchResponse, CoreError> {
    parse_search_scope(
        &request.scope_expression,
        &mut request.scope_paths,
        &mut request.include_path_patterns,
        &mut request.exclude_path_patterns,
    )?;
    let root = existing_root(&request.root)?;
    let indexing_policy = crate::indexing::context(&root);
    let query = request.query.trim().to_string();
    if query.is_empty() {
        return Ok(SearchResponse {
            matches: Vec::new(),
        });
    }

    let rules = VisibilityRules::new(
        request.hidden_directory_names.clone(),
        request.hidden_file_patterns.clone(),
    )
    .with_workspace_roots(&root, &request.workspace_roots)
    .with_search_options(request.max_file_bytes, request.include_ignored)?
    .with_search_visibility(
        request.include_generated,
        request.follow_symlinks,
        &request.hidden_directory_names,
    );
    // Interactive pages must not build trigrams for every file before the first
    // result. Reuse warmed postings, or read candidates from the names inventory.
    let index = if page.is_some() {
        search_index::get_for_text(&root, &rules)?
    } else {
        search_index::get_or_build(&root, &rules)?
    };
    let index = index
        .read()
        .map_err(|_| CoreError::new(ErrorCode::Unknown, "Search index lock was poisoned"))?;
    let result = search_with_index(&root, &request, &query, &index, page)?;
    if let Some(policy) = &indexing_policy {
        policy.check()?;
    }
    Ok(result)
}

pub(crate) fn scope_allows(scopes: &[String], path: &str) -> bool {
    scopes.is_empty()
        || scopes
            .iter()
            .any(|scope| scope.is_empty() || relative_path_contains(scope, path, Platform::HOST))
}

pub(crate) fn search_with_index(
    root: &Path,
    request: &SearchRequest,
    query: &str,
    index: &WorkspaceSearchIndex,
    page: Option<&SearchPage>,
) -> Result<SearchResponse, CoreError> {
    let matcher = Matcher::new(
        query,
        request.case_sensitive,
        request.whole_words,
        request.regular_expression,
    )?;
    let masks = parse_file_mask(&request.file_mask);
    let path_filters = SearchPathFilters::new(
        &request.include_path_patterns,
        &request.exclude_path_patterns,
        &request.path_filter_prefix,
    )?;
    let limit = request.max_results.clamp(1, 10_000);
    let file_limit = request.max_file_results.unwrap_or(limit).min(limit);
    let content_limit = request.max_content_results.unwrap_or(limit).min(limit);
    let mut matches = Vec::new();
    let mut file_matches = 0;

    for id in index.all_file_ids() {
        lithe_protocol::cancellation::check()?;
        if matches.len() >= limit || file_matches >= file_limit {
            break;
        }
        let Some(indexed_file) = index.file(id) else {
            continue;
        };
        let path = &indexed_file.path;
        if !scope_allows(&request.scope_paths, path)
            || !file_mask_allows(&masks, path)
            || !path_filters.allows(path)
        {
            continue;
        }
        if matcher.matches(path) {
            matches.push(SearchMatch {
                kind: "file".to_string(),
                path: path.clone(),
                line: None,
                preview: path.clone(),
                symbol_name: None,
                name_match_ranges: Vec::new(),
                source_line: None,
                content_match_ranges: Vec::new(),
                preview_ranges: Vec::new(),
                matching_degree: None,
                is_ignored: None,
            });
            file_matches += 1;
        }
    }

    let mut content_matches = 0;
    let aliases = canonical_text_overrides(root, &request.text_overrides, request.follow_symlinks);
    let mut candidates = if aliases.is_empty() {
        index.candidate_ids(query, request.regular_expression)
    } else {
        // An alias may have no disk posting for a word present only in its editor snapshot.
        index.all_file_ids()
    };
    for path in request.text_overrides.keys() {
        if let Some(id) = index.id_for_path(path) {
            if !candidates.contains(&id) {
                candidates.push(id);
            }
        }
    }
    if page.is_some() {
        candidates.sort_by_key(|id| index.file(*id).map(|file| file.path.as_str()));
    }
    let folders = ScannedFolders::default();
    // The content matches of one file in line order, at most `cap` of them.
    let scan = |id: u32, cap: usize| -> Result<Vec<SearchMatch>, CoreError> {
        let mut found = Vec::new();
        let Some(indexed_file) = index.file(id) else {
            return Ok(found);
        };
        let path = &indexed_file.path;
        if page.is_some_and(|page| !page.accepts_path(path))
            || !scope_allows(&request.scope_paths, path)
            || !file_mask_allows(&masks, path)
            || !path_filters.allows(path)
        {
            return Ok(found);
        }
        let Some((file, length)) = folders.file(root, path) else {
            return Ok(found);
        };
        let text = request
            .text_overrides
            .get(path)
            .map(String::as_str)
            .or_else(|| aliases.get(&file).copied())
            .map(str::to_owned)
            .or_else(|| {
                let limit = request.max_file_bytes.unwrap_or(MAX_SEARCH_FILE_SIZE);
                match length {
                    Some(length) => read_searchable_text_of_length(&file, length, limit),
                    None => read_searchable_text_limit(&file, limit),
                }
            });
        let Some(text) = text else {
            return Ok(found);
        };
        for (index, line) in text.split('\n').map(line_content).enumerate() {
            lithe_protocol::cancellation::check()?;
            if found.len() >= cap {
                break;
            }
            if matcher.matches(line) {
                let (preview, content_match_ranges, preview_ranges) =
                    if request.include_content_ranges {
                        content_preview(line, matcher.content_ranges(line))
                    } else {
                        (line.trim().to_string(), Vec::new(), Vec::new())
                    };
                let result = SearchMatch {
                    kind: "content".to_string(),
                    path: path.clone(),
                    line: Some(index + 1),
                    preview,
                    symbol_name: None,
                    name_match_ranges: Vec::new(),
                    source_line: request.include_content_ranges.then(|| line.to_string()),
                    content_match_ranges,
                    preview_ranges,
                    matching_degree: None,
                    is_ignored: None,
                };
                if page.is_some_and(|page| !page.accepts(&result)) {
                    continue;
                }
                found.push(result);
            }
        }
        Ok(found)
    };
    // Files are read a batch at a time, in order. The first batch is read on this thread: a
    // query with matches in the first files fills its page there and starts no thread. A
    // query whose matches are rare reads many files for one page, so the batches after it are
    // read on several threads and their matches taken in the order of the files, which gives
    // what reading one file after the other gives. A workspace on another host is read through
    // the host this thread holds, one file after the other.
    let workers = if workspace::current().is_some() {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_SCAN_WORKERS)
    };
    let mut batch_size = FIRST_SCAN_BATCH;
    let mut next = 0;
    'files: while next < candidates.len() {
        let batch = &candidates[next..candidates.len().min(next + batch_size)];
        let threaded = workers > 1 && next > 0 && batch.len() >= 2 * workers;
        let mut scanned = if threaded {
            lithe_protocol::cancellation::check()?;
            let cap = (limit - matches.len()).min(content_limit - content_matches);
            scan_on_threads(batch, workers, |id| scan(id, cap))?.into_iter()
        } else {
            Vec::new().into_iter()
        };
        for &id in batch {
            lithe_protocol::cancellation::check()?;
            if matches.len() >= limit || content_matches >= content_limit {
                break 'files;
            }
            let cap = (limit - matches.len()).min(content_limit - content_matches);
            let mut found = match scanned.next() {
                Some(found) => found,
                None => scan(id, cap)?,
            };
            found.truncate(cap);
            content_matches += found.len();
            matches.append(&mut found);
        }
        next += batch.len();
        batch_size = (batch_size * 4).min(MAX_SCAN_BATCH);
    }

    Ok(SearchResponse { matches })
}

/// How many files a content search reads on its own thread before it reads on several.
const FIRST_SCAN_BATCH: usize = 32;
/// The most files read ahead of the page's budget: what one batch on several threads holds.
const MAX_SCAN_BATCH: usize = 1024;
/// More threads than this read no faster and leave none for the rest of the application.
const MAX_SCAN_WORKERS: usize = 8;

/// Runs `scan` for every id of `batch` on `workers` threads and returns the results in the
/// order of `batch`. The threads hold no cancellation scope and no workspace host: the caller
/// checks for cancellation between batches and reads a workspace on another host itself.
fn scan_on_threads<T: Send>(
    batch: &[u32],
    workers: usize,
    scan: impl Fn(u32) -> Result<T, CoreError> + Sync,
) -> Result<Vec<T>, CoreError> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut results: Vec<Option<Result<T, CoreError>>> = Vec::new();
    results.resize_with(batch.len(), || None);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&id) = batch.get(at) else {
                            return done;
                        };
                        done.push((at, scan(id)));
                    }
                })
            })
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(done) => {
                    for (at, result) in done {
                        results[at] = Some(result);
                    }
                }
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
    results
        .into_iter()
        .map(|result| result.expect("every file of the batch was scanned"))
        .collect()
}

/// The preview of a content match's line and its matches in it, as every
/// result row shows a line ([`line_preview`]), next to the matches in the line.
fn content_preview(
    line: &str,
    ranges: Vec<SearchNameRange>,
) -> (String, Vec<SearchNameRange>, Vec<SearchNameRange>) {
    let highlights: Vec<Utf16Span> = ranges
        .iter()
        .map(|range| Utf16Span {
            start: range.start,
            length: range.length,
        })
        .collect();
    let shown = line_preview(line, &highlights, None);
    let preview_ranges = shown
        .ranges
        .iter()
        .map(|span| SearchNameRange {
            start: span.start,
            length: span.length,
        })
        .collect();
    (shown.text, ranges, preview_ranges)
}

/// Builds or reuses the search index and reports its current size.
pub fn warm_search_index(
    request: SearchIndexRequest,
) -> Result<SearchIndexStatusResponse, CoreError> {
    let root = existing_root(&request.root)?;
    let rules = VisibilityRules::new(request.hidden_directory_names, request.hidden_file_patterns)
        .with_workspace_roots(&root, &request.workspace_roots)
        .with_search_options(request.max_file_bytes, request.include_ignored)?;
    let index = search_index::get_or_build(&root, &rules)?;
    let index = index
        .read()
        .map_err(|_| CoreError::new(ErrorCode::Unknown, "Search index lock was poisoned"))?;
    let stats = index.stats();
    Ok(SearchIndexStatusResponse {
        file_count: stats.file_count,
        symbol_count: 0,
        posting_count: stats.posting_count,
        rebuilt: false,
    })
}

/// Applies changed paths to a cached index, rebuilding when its rules changed.
/// `update_providers` reconciles the root's running providers once Git
/// decisions are rebuilt, as for [`crate::indexing::configure`].
pub fn update_search_index(
    request: SearchIndexUpdateRequest,
    mut update_providers: impl FnMut(&Path) -> Result<(), CoreError>,
) -> Result<SearchIndexStatusResponse, CoreError> {
    let root = existing_root(&request.root)?;
    let rules = VisibilityRules::new(request.hidden_directory_names, request.hidden_file_patterns)
        .with_workspace_roots(&root, &request.workspace_roots)
        .with_search_options(request.max_file_bytes, request.include_ignored)?;
    if request.paths.iter().any(|path| {
        path.ends_with(".gitignore")
            || path.contains(".git/")
            || path.ends_with(".git")
            || root.join(path).is_dir()
    }) {
        crate::indexing::refresh(&root)?;
    }
    let outcome = search_index::update_paths(&root, &rules, &request.paths);
    let rebuilt = matches!(outcome, UpdateOutcome::RequiresRebuild);
    if rebuilt {
        search_index::invalidate_root(&root);
    }
    let index = search_index::get_or_build(&root, &rules)?;
    // Refresh starts with no Git decisions. Publish only after traversal has
    // resolved them, otherwise providers briefly (or permanently) lose exclusions.
    update_providers(&root)?;
    let index = index
        .read()
        .map_err(|_| CoreError::new(ErrorCode::Unknown, "Search index lock was poisoned"))?;
    let stats = index.stats();
    Ok(SearchIndexStatusResponse {
        file_count: stats.file_count,
        symbol_count: 0,
        posting_count: stats.posting_count,
        rebuilt: rebuilt || matches!(outcome, UpdateOutcome::NotIndexed),
    })
}

/// Drops the cached index for one validated workspace root.
pub fn invalidate_search_index(request: SearchIndexRequest) -> Result<(), CoreError> {
    let requested_root = PathBuf::from(&request.root);
    let root = search_index::canonicalize_with_missing_components(&requested_root)
        .unwrap_or(requested_root);
    search_index::invalidate_root(&root);
    Ok(())
}

/// Where the folders of the files a content search reads are on disk, each looked up once.
///
/// A file is read at its canonical path, which must be inside the workspace. Asking the system
/// for it once per file costs several calls per file, which is most of the time of a search
/// that reads thousands of small files. The canonical path of a regular file is its name in the
/// canonical path of its folder, so the folder is asked once and the file once, for what kind
/// of entry it is and how long. A link, and anything else that is no regular file, is asked
/// the long way.
#[derive(Default)]
struct ScannedFolders(std::sync::Mutex<HashMap<String, Option<PathBuf>>>);

impl ScannedFolders {
    /// The canonical path of the workspace file `path`, and its length when the file is a
    /// regular file whose length is known. `None` when the file cannot be read or is outside
    /// the workspace.
    fn file(&self, root: &Path, path: &str) -> Option<(PathBuf, Option<u64>)> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let known = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(folder)
            .cloned();
        let canonical = match known {
            Some(canonical) => canonical,
            None => {
                let canonical = if folder.is_empty() {
                    fs::canonicalize(root)
                        .ok()
                        .filter(|found| found.starts_with(root))
                } else {
                    safe_relative_path(root, folder).ok()
                };
                self.0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(folder.to_string(), canonical.clone());
                canonical
            }
        };
        if let Some(folder) = canonical {
            let file = folder.join(name);
            if let Some(metadata) = fs::symlink_metadata(&file)
                .ok()
                .filter(|metadata| metadata.is_file())
            {
                return Some((file, Some(metadata.len())));
            }
        }
        safe_relative_path(root, path).ok().map(|file| (file, None))
    }
}

#[cfg(all(test, unix))]
mod scanned_folders_tests {
    use super::*;

    /// A file found through its folder is the file `safe_relative_path` finds, whether it is a
    /// regular file, a link, inside a linked folder, missing, or outside the workspace.
    #[test]
    fn a_file_found_through_its_folder_is_the_one_found_on_its_own() {
        let base = crate::test_support::temporary_root("scanned-folders");
        std::fs::create_dir_all(base.join("root/in/deep")).unwrap();
        std::fs::create_dir_all(base.join("outside")).unwrap();
        let base = base.canonicalize().unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let _cleanup = Cleanup(base.clone());
        let root = base.join("root");
        std::fs::write(root.join("top.txt"), "top").unwrap();
        std::fs::write(root.join("in/plain.txt"), "plain!").unwrap();
        std::fs::write(root.join("in/deep/far.txt"), "").unwrap();
        std::fs::write(base.join("outside/secret.txt"), "secret").unwrap();
        let link = std::os::unix::fs::symlink;
        link(root.join("in/plain.txt"), root.join("in/inside-link.txt")).unwrap();
        link(
            base.join("outside/secret.txt"),
            root.join("in/outside-link.txt"),
        )
        .unwrap();
        link(base.join("outside"), root.join("linked-out")).unwrap();
        link(root.join("in/deep"), root.join("linked-in")).unwrap();
        link(root.join("in/missing.txt"), root.join("in/broken-link.txt")).unwrap();

        let folders = ScannedFolders::default();
        for (path, length) in [
            ("top.txt", Some(3)),
            ("in/plain.txt", Some(6)),
            ("in/deep/far.txt", Some(0)),
            // A file in a linked folder is a regular file of the folder the link leads to.
            ("linked-in/far.txt", Some(0)),
            ("in/inside-link.txt", None),
            ("in/outside-link.txt", None),
            ("in/broken-link.txt", None),
            ("in/missing.txt", None),
            ("in/deep", None),
            ("linked-out/secret.txt", None),
            ("missing/file.txt", None),
        ] {
            // Twice: the second time the folder is known.
            for _ in 0..2 {
                let found = folders.file(&root, path);
                assert_eq!(
                    found.as_ref().map(|(file, _)| file.clone()),
                    safe_relative_path(&root, path).ok(),
                    "{path}"
                );
                assert_eq!(found.and_then(|(_, length)| length), length, "{path}");
            }
        }
        assert!(folders.file(&root, "in/outside-link.txt").is_none());
        assert!(folders.file(&root, "linked-out/secret.txt").is_none());
        assert_eq!(
            folders.file(&root, "linked-in/far.txt").unwrap().0,
            root.join("in/deep/far.txt")
        );
    }
}
