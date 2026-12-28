//! Resolve a file to its actual Git checkout, independently of UI selection.

mod menu;

use menu::FileMenu;

use lithe_platform::paths::slash_separated;
use lithe_platform::Platform;
use lithe_protocol::{CoreError, ErrorCode};
use regex::bytes::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

const MAX_PENDING_STAGING: usize = 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
/// A path, absolute or relative to `root`, to route to its owning checkout.
pub struct Request {
    root: String,
    path: String,
    #[serde(default)]
    for_history: bool,
    #[serde(default)]
    for_menu: bool,
    #[serde(default)]
    pending_staging: Vec<PendingStaging>,
}

/// An unapplied optimistic staging toggle queued in the host UI.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingStaging {
    root: String,
    stage: bool,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    paths: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
/// The checkout that owns a path, and the path relative to that checkout.
pub struct Context {
    root: String,
    path: String,
    ownership: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    history_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    menu: Option<FileMenu>,
}

/// Resolve the parent, keeping a missing suffix for deleted files. The final
/// component is never canonicalized: a tracked symlink belongs to the checkout
/// containing the link, not to the repository containing its target.
fn resolved_parent(path: &Path) -> Result<PathBuf, CoreError> {
    let mut candidate = path;
    let mut missing = Vec::new();
    loop {
        match super::canonicalize_simplified(candidate) {
            Ok(mut existing) => {
                if !super::fs::is_dir(&existing).map_err(super::git_path_error)? {
                    return Err(CoreError::new(
                        ErrorCode::InvalidRequest,
                        "Git file parent is not a directory",
                    ));
                }
                for name in missing.into_iter().rev() {
                    existing.push(name);
                }
                return Ok(existing);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let name = candidate
                    .file_name()
                    .ok_or_else(|| super::git_path_error(error))?;
                missing.push(name.to_os_string());
                candidate = candidate.parent().ok_or_else(|| {
                    CoreError::new(ErrorCode::InvalidRequest, "Invalid Git file path")
                })?;
            }
            Err(error) => return Err(super::git_path_error(error)),
        }
    }
}

fn validate_request(request: &Request) -> Result<(), CoreError> {
    if request.path.is_empty() || request.path.contains('\0') {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git file path",
        ));
    }
    if request.for_history && request.for_menu {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "File context cannot combine history and menu modes",
        ));
    }
    if !request.for_menu && !request.pending_staging.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Pending staging requires menu mode",
        ));
    }
    if request.pending_staging.len() > MAX_PENDING_STAGING {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many pending staging operations",
        ));
    }
    for op in &request.pending_staging {
        if op.root.is_empty() || op.root.contains('\0') {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Invalid pending staging repository root",
            ));
        }
        super::validate_windows_git_path(Path::new(&op.root)).map_err(super::git_path_error)?;
        if op.all && !op.paths.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Pending staging cannot combine all with explicit paths",
            ));
        }
        if op
            .paths
            .iter()
            .any(|path| path.is_empty() || path.contains('\0'))
        {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Invalid pending staging path",
            ));
        }
    }
    Ok(())
}

/// Resolve the deepest actual Git checkout and the file's path inside it.
/// Missing directories use their nearest existing ancestor; discovery failures
/// never silently fall back to the currently selected repository.
pub fn resolve(request: Request) -> Result<Option<Context>, CoreError> {
    validate_request(&request)?;
    let requested = Path::new(&request.path);
    let absolute = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        PathBuf::from(super::validate_root(&request.root)?).join(requested)
    };
    super::validate_windows_git_path(&absolute).map_err(super::git_path_error)?;
    // Ambiguous parent segments after a missing directory cannot be resolved
    // correctly against symbolic links; reject rather than guess ownership.
    if absolute
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git file path",
        ));
    }
    let name = absolute
        .file_name()
        .ok_or_else(|| CoreError::new(ErrorCode::InvalidRequest, "Invalid Git file path"))?;
    let parent = absolute
        .parent()
        .ok_or_else(|| CoreError::new(ErrorCode::InvalidRequest, "Invalid Git file path"))?;
    let resolved = resolved_parent(parent)?.join(name);
    let mut existing = resolved.parent().expect("resolved file has a parent");
    loop {
        match super::fs::is_dir(existing) {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(super::git_path_error(error)),
        }
        existing = existing.parent().ok_or_else(|| {
            CoreError::new(ErrorCode::WorkspaceNotFound, "Workspace does not exist")
        })?;
    }
    let Some(resolved_root) = super::discover_containing_repository(existing)? else {
        return Ok(None);
    };
    if request.for_history {
        let selected = super::validate_root(&request.root)?;
        let selected =
            super::canonicalize_simplified(Path::new(&selected)).map_err(super::git_path_error)?;
        if resolved_root != selected {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "File history requires the owning Git repository root",
            ));
        }
    }
    let relative = resolved.strip_prefix(&resolved_root).map_err(|_| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "File is outside its Git repository",
        )
    })?;
    let relative = relative
        .to_str()
        .ok_or_else(|| CoreError::new(ErrorCode::InvalidRequest, "Git file path is not UTF-8"))?;
    let relative = slash_separated(relative, Platform::HOST).into_owned();
    if relative.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid Git file path",
        ));
    }
    let root = resolved_root.to_str().ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Git repository path is not UTF-8",
        )
    })?;
    let root = slash_separated(root, Platform::HOST).into_owned();
    let history_path = request
        .for_history
        .then(|| {
            resolve_indexed_path(&root, &relative).map(|resolved| resolved.history_path(&relative))
        })
        .transpose()?;
    let menu = request
        .for_menu
        .then(|| menu::resolve_menu(&resolved_root, &root, &relative, &request.pending_staging))
        .transpose()?;
    Ok(Some(Context {
        root,
        path: relative,
        ownership: "git",
        history_path,
        menu,
    }))
}

/// Unique index identity resolved for a requested worktree-relative path.
pub(super) enum IndexedPath {
    Exact,
    Alias(String),
    MissingOrAmbiguous,
}

impl IndexedPath {
    fn history_path(&self, requested: &str) -> String {
        match self {
            Self::Alias(alias) => alias.clone(),
            Self::Exact | Self::MissingOrAmbiguous => requested.to_owned(),
        }
    }
}

fn resolve_indexed_path(root: &str, path: &str) -> Result<IndexedPath, CoreError> {
    resolve_indexed_path_with(root, path, || {
        super::commits::git_bool_config(root, "core.ignorecase")
    })
}

/// Resolve aliases only in the configuration scope used by the caller.
/// Most lookups finish before a configuration read is needed.
pub(super) fn resolve_indexed_path_with(
    root: &str,
    path: &str,
    ignore_case: impl FnOnce() -> Result<bool, CoreError>,
) -> Result<IndexedPath, CoreError> {
    let depth = path.bytes().filter(|&byte| byte == b'/').count();
    let narrow = scan_index(root, path, true, |candidate| {
        candidate.iter().filter(|&&byte| byte == b'/').count() == depth
    })?;
    if matches!(narrow, IndexMatch::Exact) {
        return Ok(IndexedPath::Exact);
    }
    if matches!(narrow, IndexMatch::Ambiguous) {
        return Ok(IndexedPath::MissingOrAmbiguous);
    }
    // In Unicode simple case folding, ASCII K and S can also match K and ſ.
    // Git's literal icase pathspec can miss that spelling in any component.
    let may_miss_unicode = path
        .bytes()
        .any(|byte| !byte.is_ascii() || matches!(byte, b'K' | b'k' | b'S' | b's'));
    if !may_miss_unicode && matches!(narrow, IndexMatch::Missing) {
        return Ok(IndexedPath::MissingOrAmbiguous);
    }
    if !ignore_case()? {
        return Ok(IndexedPath::MissingOrAmbiguous);
    }
    if !may_miss_unicode {
        return Ok(narrow.into_indexed_path());
    }

    let folded = Regex::new(&format!(r"(?i)\A{}\z", regex::escape(path))).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid Git history path")
            .with_details(error.to_string())
    })?;
    // Only candidates still present in this complete index read can supply
    // identity. Preserve Git's own match in addition to the folded spellings.
    let complete = scan_index(root, path, false, |candidate| {
        matches!(&narrow, IndexMatch::Unique(previous) if previous == candidate)
            || folded.is_match(candidate)
    })?;
    Ok(complete.into_indexed_path())
}

fn scan_index(
    root: &str,
    path: &str,
    narrow: bool,
    accepts: impl Fn(&[u8]) -> bool,
) -> Result<IndexMatch, CoreError> {
    let mut arguments = vec![
        "ls-files".to_string(),
        "--cached".to_string(),
        "--full-name".to_string(),
        "-z".to_string(),
    ];
    if narrow {
        arguments.extend([
            "--".to_string(),
            super::commits::format_literal_pathspec(path, true),
        ]);
    }

    // A literal same-depth Git match has the pathspec's byte length.
    // Simple case folding matches one Unicode scalar to one scalar.
    let max_path_bytes = path.chars().count().saturating_mul(4);
    let mut selection = IndexMatch::Missing;
    visit_index_paths(root, &arguments, max_path_bytes, |candidate| {
        if !matches!(selection, IndexMatch::Exact) && accepts(candidate) {
            selection.add(path.as_bytes(), candidate);
        }
    })?;
    Ok(selection)
}

/// Stream candidates no longer than a possible match. Require the end
/// marker before trusting the result, including for a remote workspace.
pub(super) fn visit_index_paths(
    root: &str,
    arguments: &[String],
    max_path_bytes: usize,
    mut visit: impl FnMut(&[u8]),
) -> Result<(), CoreError> {
    let mut records = IndexRecords::new(max_path_bytes);
    super::observe_git_index_paths(root, arguments, &mut |chunk| {
        records.read(chunk, &mut visit);
    })?;
    records.check_complete()
}

/// Raw identity counts, independent of repeated conflict stages or UTF-8 decoding.
enum IndexMatch {
    Missing,
    Exact,
    Unique(Vec<u8>),
    Ambiguous,
}

impl IndexMatch {
    fn add(&mut self, requested: &[u8], candidate: &[u8]) {
        if candidate == requested {
            *self = Self::Exact;
        } else {
            match self {
                Self::Missing => *self = Self::Unique(candidate.to_vec()),
                Self::Unique(previous) if previous != candidate => *self = Self::Ambiguous,
                Self::Exact | Self::Unique(_) | Self::Ambiguous => {}
            }
        }
    }

    fn into_indexed_path(self) -> IndexedPath {
        match self {
            Self::Exact => IndexedPath::Exact,
            Self::Unique(candidate) => super::parse::trusted_commit_path(&candidate)
                .map(|alias| IndexedPath::Alias(alias.to_owned()))
                .unwrap_or(IndexedPath::MissingOrAmbiguous),
            Self::Missing | Self::Ambiguous => IndexedPath::MissingOrAmbiguous,
        }
    }
}

/// A NUL-framed index read, retaining at most one path fragment that can match.
struct IndexRecords {
    partial: Vec<u8>,
    max_path_bytes: usize,
    skipping: bool,
    ended: bool,
    trailing_data: bool,
}

impl IndexRecords {
    fn new(max_path_bytes: usize) -> Self {
        Self {
            partial: Vec::new(),
            max_path_bytes,
            skipping: false,
            ended: false,
            trailing_data: false,
        }
    }

    fn read(&mut self, bytes: &[u8], mut accept: impl FnMut(&[u8])) {
        for field in bytes.split_inclusive(|&byte| byte == 0) {
            if self.ended {
                self.trailing_data = true;
                return;
            }
            let Some(record) = field.strip_suffix(b"\0") else {
                self.append(field);
                return;
            };
            if self.partial.is_empty() && !self.skipping {
                if record.is_empty() {
                    self.ended = true;
                } else if record.len() <= self.max_path_bytes {
                    accept(record);
                }
            } else {
                self.append(record);
                if !self.skipping {
                    accept(&self.partial);
                }
                self.partial.clear();
                self.skipping = false;
            }
        }
    }

    fn append(&mut self, fragment: &[u8]) {
        if self.skipping {
            return;
        }
        if fragment.len() > self.max_path_bytes - self.partial.len() {
            self.partial.clear();
            self.skipping = true;
        } else {
            self.partial.extend_from_slice(fragment);
        }
    }

    fn check_complete(&self) -> Result<(), CoreError> {
        if self.ended && !self.trailing_data {
            Ok(())
        } else {
            Err(CoreError::new(
                ErrorCode::ParseFailed,
                "Git did not return a complete index path list",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::menu::FileMenuActions;
    use super::*;
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Repositories(PathBuf);
    impl Repositories {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "lithe-file-context-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            for child in ["first", "second", "first/nested"] {
                let directory = root.join(child);
                fs::create_dir_all(&directory).unwrap();
                assert!(Command::new("git")
                    .args(["init", "-q"])
                    .current_dir(directory)
                    .status()
                    .unwrap()
                    .success());
            }
            Self(root)
        }
        fn root(&self, name: &str) -> String {
            lithe_platform::paths::slash_separated_path(
                &super::super::canonicalize_simplified(&self.0.join(name)).unwrap(),
                Platform::HOST,
            )
        }
        fn resolve(&self, root: &str, path: &str) -> Option<Context> {
            resolve(Request {
                root: root.into(),
                path: path.into(),
                for_history: false,
                for_menu: false,
                pending_staging: Vec::new(),
            })
            .unwrap()
        }
    }
    impl Drop for Repositories {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn index_records_keep_matching_paths_across_chunk_boundaries() {
        let input = "much-too-long-for-the-buffer\0école.go\0\0".as_bytes();
        for split in 0..=input.len() {
            let mut records = IndexRecords::new("école.go".len());
            let mut paths = Vec::new();
            for chunk in [&input[..split], &input[split..]] {
                records.read(chunk, |path| paths.push(path.to_vec()));
            }
            records.check_complete().unwrap();
            assert_eq!(paths, ["école.go".as_bytes()], "split at {split}");
        }
    }

    #[test]
    fn index_records_require_one_terminal_field_and_no_more_data() {
        for input in [
            &b""[..],
            b"match.go",
            b"match.go\0",
            b"match.go\0\0unexpected",
            b"match.go\0\0\0",
        ] {
            let mut records = IndexRecords::new(8);
            for chunk in input.chunks(1) {
                records.read(chunk, |_| {});
            }
            assert!(
                matches!(
                    records.check_complete().unwrap_err().code,
                    ErrorCode::ParseFailed
                ),
                "{input:?}"
            );
        }
    }

    #[test]
    fn observed_index_query_cancels_after_real_git_output() {
        let operation_id = format!("index-observer-cancel-{}", std::process::id());
        let _scope =
            lithe_protocol::cancellation::Scope::begin(Some(operation_id.clone()), Some(5_000));
        let repos = Repositories::new();
        let root = repos.root("first");
        fs::write(Path::new(&root).join("tracked.go"), "fixture\n").unwrap();
        let added = super::super::run_git(Path::new(&root), &["add", "--", "tracked.go"]).unwrap();
        assert_eq!(added.exit_code, 0, "{added:?}");

        let mut observed = Vec::new();
        let arguments = ["ls-files".into(), "-z".into()];
        let result = super::super::observe_git_index_paths(&root, &arguments, &mut |chunk| {
            if observed.is_empty() {
                assert!(lithe_protocol::cancellation::cancel(&operation_id));
            }
            observed.extend_from_slice(chunk);
        });
        assert!(!observed.is_empty());
        assert!(!observed.ends_with(b"\0\0"), "{observed:?}");
        assert!(matches!(result.unwrap_err().code, ErrorCode::Cancelled));
    }

    #[test]
    fn discovers_sibling_nested_and_deleted_files() {
        let repos = Repositories::new();
        let first = repos.root("first");
        let second = repos.root("second");
        let nested = repos.root("first/nested");
        let context = repos
            .resolve(&first, &format!("{second}/deleted/deep/file.txt"))
            .unwrap();
        assert_eq!(
            (
                context.root.as_str(),
                context.path.as_str(),
                context.ownership
            ),
            (second.as_str(), "deleted/deep/file.txt", "git")
        );
        let context = repos.resolve(&first, "nested/missing/file.txt").unwrap();
        assert_eq!(
            (context.root.as_str(), context.path.as_str()),
            (nested.as_str(), "missing/file.txt")
        );
        assert!(repos
            .resolve(&first, &format!("{}/outside.txt", repos.0.display()))
            .is_none());
    }

    #[cfg(unix)]
    #[test]
    fn follows_parent_links_but_not_the_file_symlink() {
        use std::os::unix::fs::symlink;
        let repos = Repositories::new();
        let first = repos.root("first");
        let second = repos.root("second");
        symlink(repos.0.join("second"), repos.0.join("first/linkdir")).unwrap();
        symlink(
            repos.0.join("second/target"),
            repos.0.join("first/linkfile"),
        )
        .unwrap();
        let context = repos.resolve(&first, "linkdir/missing/file.txt").unwrap();
        assert_eq!(
            (context.root.as_str(), context.path.as_str()),
            (second.as_str(), "missing/file.txt")
        );
        let context = repos.resolve(&first, r"literal\name.txt").unwrap();
        assert_eq!(context.path, r"literal\name.txt");
        let context = repos.resolve(&first, "linkfile").unwrap();
        assert_eq!(
            (context.root.as_str(), context.path.as_str()),
            (first.as_str(), "linkfile")
        );
    }

    #[test]
    fn rejects_ambiguous_parent_segments() {
        let repos = Repositories::new();
        let root = repos.root("first");
        assert!(resolve(Request {
            root,
            path: "missing/../file".into(),
            for_history: false,
            for_menu: false,
            pending_staging: Vec::new(),
        })
        .is_err());
    }

    #[test]
    fn rejects_invalid_menu_and_pending_staging_requests_before_git() {
        let missing_root = "/does-not-exist/lithe-file-context-missing";
        let valid_op = || PendingStaging {
            root: missing_root.into(),
            stage: true,
            all: false,
            paths: vec!["file.txt".into()],
        };
        let invalid_requests = [
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: true,
                for_menu: true,
                pending_staging: Vec::new(),
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: false,
                pending_staging: vec![valid_op()],
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: true,
                pending_staging: vec![valid_op(); MAX_PENDING_STAGING + 1],
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: true,
                pending_staging: vec![PendingStaging {
                    root: String::new(),
                    stage: true,
                    all: true,
                    paths: Vec::new(),
                }],
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: true,
                pending_staging: vec![PendingStaging {
                    root: "bad\0root".into(),
                    stage: true,
                    all: true,
                    paths: Vec::new(),
                }],
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: true,
                pending_staging: vec![PendingStaging {
                    root: "C:/repo/AUX".into(),
                    stage: true,
                    all: true,
                    paths: Vec::new(),
                }],
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: true,
                pending_staging: vec![PendingStaging {
                    root: missing_root.into(),
                    stage: true,
                    all: true,
                    paths: vec!["file.txt".into()],
                }],
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: true,
                pending_staging: vec![PendingStaging {
                    root: missing_root.into(),
                    stage: true,
                    all: false,
                    paths: vec![String::new()],
                }],
            },
            Request {
                root: missing_root.into(),
                path: "file.txt".into(),
                for_history: false,
                for_menu: true,
                pending_staging: vec![PendingStaging {
                    root: missing_root.into(),
                    stage: true,
                    all: false,
                    paths: vec!["bad\0path".into()],
                }],
            },
        ];
        for request in invalid_requests {
            let error = resolve(request).err().expect("expected boundary rejection");
            assert!(matches!(error.code, ErrorCode::InvalidRequest), "{error:?}");
        }
    }

    #[test]
    fn menu_keeps_staged_add_on_unborn_head() {
        let repos = Repositories::new();
        let root = repos.root("first");
        fs::write(Path::new(&root).join("added.txt"), "hello\n").unwrap();
        let added = super::super::run_git(Path::new(&root), &["add", "--", "added.txt"]).unwrap();
        assert_eq!(added.exit_code, 0, "{added:?}");

        let context = resolve(Request {
            root,
            path: "added.txt".into(),
            for_history: false,
            for_menu: true,
            pending_staging: Vec::new(),
        })
        .unwrap()
        .unwrap();
        let menu = context.menu.unwrap();
        assert!(!menu.tracked);
        assert!(!menu.ignored);
        let change = menu.change.unwrap();
        assert_eq!(change.status, "A ");
        assert!(change.original_path.is_none());
        assert_eq!(
            menu.actions,
            FileMenuActions {
                stage_and_commit: false,
                stage: false,
                unstage: true,
                show_diff: true,
                annotate: false,
                rollback: true,
            }
        );
    }

    #[test]
    fn menu_respects_status_renames_false() {
        let repos = Repositories::new();
        let root = repos.root("first");
        let repo = Path::new(&root);
        fs::write(repo.join("old.txt"), "line 1\nline 2\nline 3\n").unwrap();
        for args in [
            ["config", "user.name", "Tests"].as_slice(),
            ["config", "user.email", "test@example.com"].as_slice(),
            ["config", "commit.gpgsign", "false"].as_slice(),
            ["add", "--", "old.txt"].as_slice(),
            ["commit", "-qm", "initial"].as_slice(),
            ["mv", "old.txt", "new.txt"].as_slice(),
            ["config", "status.renames", "false"].as_slice(),
        ] {
            let result = super::super::run_git(repo, args).unwrap();
            assert_eq!(result.exit_code, 0, "{args:?}: {result:?}");
        }

        let context = resolve(Request {
            root,
            path: "new.txt".into(),
            for_history: false,
            for_menu: true,
            pending_staging: Vec::new(),
        })
        .unwrap()
        .unwrap();
        let menu = context.menu.unwrap();
        assert!(!menu.tracked);
        let change = menu.change.unwrap();
        assert_eq!(change.status, "A ");
        assert!(change.original_path.is_none());
    }

    #[test]
    fn index_match_prefers_exact_match_after_ambiguous_case_aliases() {
        let mut selection = IndexMatch::Missing;
        selection.add(b"readme.md", b"README.md");
        selection.add(b"readme.md", b"Readme.md");
        assert!(matches!(selection, IndexMatch::Ambiguous));

        selection.add(b"readme.md", b"readme.md");
        assert!(matches!(selection, IndexMatch::Exact));
        assert!(matches!(selection.into_indexed_path(), IndexedPath::Exact));
    }
}
