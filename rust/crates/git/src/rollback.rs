//! Plans whole-file rollback and rechecks confirmed selections before mutation.

use super::{
    execute_git_with_environment, is_safe_pathspec, parse_status, validate_root,
    LS_FILES_PATHSPEC_BUDGET,
};
use caseless::Caseless;
use lithe_protocol::{CoreError, ErrorCode};
use lithe_workspace::fs;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use std::io::ErrorKind;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

const MAX_CHANGES: usize = 10_000;

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Request {
    changes: Vec<Change>,
    #[serde(default)]
    delete_added_files: bool,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Change {
    path: String,
    #[serde(default)]
    original_path: Option<String>,
    status: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    operation: &'static str,
    paths: Vec<String>,
    /// Staged rename sources whose untracked worktree copies must be protected.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    rename_sources: Vec<String>,
}

fn push_step(
    steps: &mut Vec<Step>,
    operation: &'static str,
    paths: Vec<String>,
    rename_source: Option<String>,
) {
    // Batch the stdin-backed operations so large selections do not spawn Git
    // once per file. Discard uses argv and must retain its bounded path count.
    if operation != "discard" {
        if let Some(last) = steps.last_mut().filter(|last| last.operation == operation) {
            last.paths.extend(paths);
            last.rename_sources.extend(rename_source);
            return;
        }
    }
    steps.push(Step {
        operation,
        paths,
        rename_sources: rename_source.into_iter().collect(),
    });
}

fn invalid() -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, "Invalid Git rollback selection")
}

/// Reports that the confirmed rollback no longer matches the repository.
pub(crate) fn stale_selection() -> CoreError {
    CoreError::new(ErrorCode::InvalidRequest, "GIT_ROLLBACK_STALE_SELECTION")
}

/// Verifies a staged rename's original worktree slot. Git can omit an
/// occupant from a literal status query, or report only its descendants.
/// Returns the staged destination if it occupies the original slot itself.
pub(super) fn verify_original_slot(
    root: &str,
    original: &str,
    staged_destination: impl FnOnce() -> Result<Option<String>, CoreError>,
) -> Result<Option<String>, CoreError> {
    let source = Path::new(root).join(original);
    let source_type = match fs::symlink_metadata(&source) {
        Ok(entry) => entry.file_type(),
        // log-exempt: Expected absence: moving a tracked file normally vacates its old path.
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) if err.kind() == ErrorKind::NotADirectory => return Err(stale_selection()),
        Err(err) => return Err(err.into()),
    };
    if !source_type.is_file() && !source_type.is_symlink() {
        return Err(stale_selection());
    }
    let destination = staged_destination()?.ok_or_else(stale_selection)?;
    let target = Path::new(root).join(&destination);
    let target_type = match fs::symlink_metadata(&target) {
        Ok(entry) => entry.file_type(),
        Err(err) if err.kind() == ErrorKind::NotFound => return Err(stale_selection()),
        Err(err) => return Err(err.into()),
    };
    // Compare entry identity rather than canonical spellings: on a casefolded
    // Linux worktree `realpath` keeps each spelling, so a case-only rename
    // would otherwise look like a different file at the original slot.
    let shares_slot = (source_type.is_file() && target_type.is_file()
        || source_type.is_symlink() && target_type.is_symlink())
        && fs::same_named_entry(&source, &target)?;
    if shares_slot {
        // Both spellings name one entry. When the folder part differs, the
        // rename only recased a parent directory: moving the file between two
        // spellings of one folder would not restore the folder's spelling, so
        // refuse the selection before any move instead of reporting success.
        if Path::new(original).parent() != Path::new(&destination).parent() {
            return Err(invalid());
        }
        Ok(Some(destination))
    } else {
        Err(stale_selection())
    }
}

/// Finds candidate spellings of a name. The host lookup and Git records
/// still determine whether the candidate is the selected rename destination.
pub(super) fn folded_spelling(name: &str) -> String {
    name.nfd().default_case_fold().nfd().collect()
}

fn safe_path(path: &str) -> bool {
    is_safe_pathspec(path) && !path.contains('\0')
}

/// Handles `git.rollbackPlan`: plans whole-file rollback from Git change identities.
pub fn rollback_plan_command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|_| invalid())?;
    if request.changes.len() > MAX_CHANGES {
        return Err(invalid());
    }
    plan(request)
}

fn plan(request: Request) -> Result<Value, CoreError> {
    let mut identities = HashSet::new();
    let mut claimed = HashSet::new();
    let mut steps = Vec::new();
    for change in request.changes {
        if !safe_path(&change.path)
            || change
                .original_path
                .as_deref()
                .is_some_and(|path| !safe_path(path))
        {
            return Err(invalid());
        }
        let status = change.status.as_bytes();
        if status.len() != 2
            || status.iter().any(|ch| !b" MADRCUT?".contains(ch))
            || (status.contains(&b'?') && status != b"??")
            || status == b"  "
        {
            return Err(invalid());
        }
        if !identities.insert((
            change.path.clone(),
            change.original_path.clone(),
            change.status.clone(),
        )) {
            continue;
        }
        let (index, worktree) = (status[0], status[1]);
        let conflicted = index == b'U' || worktree == b'U' || status == b"AA" || status == b"DD";
        let untracked = status == b"??";
        let copied = index == b'C' || worktree == b'C';
        let renamed = index == b'R' || worktree == b'R';
        if copied && renamed {
            return Err(invalid());
        }
        if change.original_path.is_some() && !copied && !renamed {
            return Err(invalid());
        }
        let mut paths = vec![change.path.clone()];
        let mut rename_source = None;
        if renamed && !copied {
            let source = change.original_path.ok_or_else(invalid)?;
            if source == change.path {
                return Err(invalid());
            }
            if index == b'R' {
                rename_source = Some(source.clone());
            }
            paths.insert(0, source);
        }
        if paths.iter().any(|path| !claimed.insert(path.clone())) {
            return Err(invalid());
        }
        if untracked {
            if request.delete_added_files {
                push_step(&mut steps, "discardAll", paths, None);
            }
        } else if !conflicted && (index == b'A' || worktree == b'A' || copied) {
            if index != b' ' || worktree == b'A' || copied {
                push_step(&mut steps, "unstage", paths.clone(), None);
            }
            if request.delete_added_files {
                push_step(&mut steps, "discard", paths, None);
            }
        } else {
            push_step(&mut steps, "discardAll", paths, rename_source);
        }
    }
    Ok(json!({"steps": steps}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrepareRequest {
    root: String,
    changes: Vec<Change>,
    #[serde(default)]
    delete_added_files: bool,
}

/// Handles `git.rollbackPrepare`: rechecks the selected identities after
/// confirmation, then plans the rollback.
///
/// It never enumerates an entire repository, and keeps both sides of a rename in
/// the same bounded Git call.
pub fn rollback_prepare_command(payload: Value) -> Result<Value, CoreError> {
    let request: PrepareRequest = serde_json::from_value(payload).map_err(|_| invalid())?;
    rollback_plan_command(
        json!({"changes": request.changes, "deleteAddedFiles": request.delete_added_files}),
    )?;
    let root = validate_root(&request.root)?;
    let literal = [("GIT_LITERAL_PATHSPECS".to_string(), "1".to_string())];
    let mut actual = HashSet::new();
    let mut batch = Vec::new();
    let mut bytes = 0usize;
    let mut has_staged_rename = false;
    let collect = |paths: &mut Vec<String>,
                   actual: &mut HashSet<(String, Option<String>, String)>,
                   include_ignored: bool|
     -> Result<(), CoreError> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = vec![
            "status".into(),
            "--porcelain=v2".into(),
            "-z".into(),
            "--untracked-files=all".into(),
        ];
        // Query ignored files when a staged rename is present. File-level
        // records are needed even when an ignore rule matches the parent.
        if include_ignored {
            args.push("--ignored=traditional".into());
        }
        args.push("--".into());
        args.append(paths);
        let output = execute_git_with_environment(&root, &args, None, true, &literal)?;
        if output.exit_code != 0 {
            return Err(CoreError::new(
                ErrorCode::ProcessFailed,
                "Git rollback status check failed",
            ));
        }
        actual.extend(
            parse_status(output.stdout.as_bytes(), true)
                .into_iter()
                .map(|change| (change.path, change.original_path, change.status)),
        );
        Ok(())
    };
    for change in &request.changes {
        let group = std::iter::once(&change.path)
            .chain(change.original_path.iter())
            .collect::<Vec<_>>();
        let size = group.iter().map(|path| path.len() + 1).sum::<usize>();
        if size > LS_FILES_PATHSPEC_BUDGET {
            return Err(invalid());
        }
        if bytes + size > LS_FILES_PATHSPEC_BUDGET {
            collect(&mut batch, &mut actual, has_staged_rename)?;
            bytes = 0;
            has_staged_rename = false;
        }
        batch.extend(group.into_iter().cloned());
        bytes += size;
        has_staged_rename |= change.status.starts_with('R');
    }
    collect(&mut batch, &mut actual, has_staged_rename)?;
    let mut untracked = BTreeSet::new();
    let mut ignored = HashSet::new();
    let mut tracked = BTreeSet::new();
    for (path, original, status) in &actual {
        match status.as_str() {
            "??" => {
                untracked.insert(path.clone());
            }
            "!!" => {
                ignored.insert(path);
            }
            _ => {
                tracked.insert(path.clone());
                if let Some(source) = original {
                    tracked.insert(source.clone());
                }
            }
        }
    }
    let mut verified = Vec::new();
    for change in request.changes {
        if change.status != "??" {
            let recreated_rename_source = change.status.starts_with('R')
                && change
                    .original_path
                    .as_ref()
                    .is_some_and(|source| untracked.contains(source) || ignored.contains(source));
            if recreated_rename_source
                || !actual.contains(&(
                    change.path.clone(),
                    change.original_path.clone(),
                    change.status.clone(),
                ))
            {
                return Err(stale_selection());
            }
            if let Some(source) = change
                .original_path
                .as_deref()
                .filter(|_| change.status.starts_with('R'))
            {
                drop(verify_original_slot(&root, source, || {
                    Ok(Some(change.path.clone()))
                })?);
            }
            verified.push(change);
        } else if change.path.ends_with('/') {
            // Expand a directory to the observed files so files created after
            // preparation cannot be swept up by a later directory clean.
            if tracked
                .range(change.path.clone()..)
                .next()
                .is_some_and(|p| p.starts_with(&change.path))
            {
                return Err(stale_selection());
            }
            let files: Vec<_> = untracked
                .range(change.path.clone()..)
                .take_while(|p| p.starts_with(&change.path))
                .cloned()
                .collect();
            if files.is_empty() {
                return Err(stale_selection());
            }
            verified.extend(files.into_iter().map(|path| Change {
                path,
                original_path: None,
                status: "??".into(),
            }));
        } else {
            if !untracked.contains(&change.path) || tracked.contains(&change.path) {
                return Err(stale_selection());
            }
            verified.push(change);
        }
    }
    // The client selection is bounded above; a single reviewed directory may
    // legitimately expand to more files than that selection limit.
    plan(Request {
        changes: verified,
        delete_added_files: request.delete_added_files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::{fs, path::PathBuf, sync::atomic::Ordering};

    const SOURCE: &str = "Original.txt";
    const DESTINATION: &str = "B.txt";
    const HEAD_TEXT: &[u8] = b"first\n";
    const EDITED_TEXT: &[u8] = b"edit at the destination\n";
    const RECREATED_TEXT: &[u8] = b"independent text at the source\n";

    struct RenameRepository {
        root: PathBuf,
        source: &'static str,
    }

    impl RenameRepository {
        fn new(status: &str, source: &'static str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "lithe-rollback-rename-{}-{}",
                std::process::id(),
                crate::TEMPORARY_INDEX_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            let repo = Self { root: path, source };
            repo.git(&["init", "-q", "--template="]);
            repo.git(&["config", "core.autocrlf", "false"]);
            repo.git(&["config", "status.renames", "true"]);
            // Control excludes and signing so global preferences cannot hide the fixture.
            repo.git(&["config", "core.excludesFile", ".git/info/exclude"]);
            repo.git(&["config", "core.hooksPath", ".git/no-hooks"]);
            fs::create_dir_all(repo.root.join(".git/info")).unwrap();
            fs::write(repo.root.join(".git/info/exclude"), b"").unwrap();
            let source_file = repo.root.join(source);
            fs::create_dir_all(source_file.parent().unwrap()).unwrap();
            fs::write(source_file, HEAD_TEXT).unwrap();
            repo.git(&["add", "--", source]);
            repo.git(&[
                "-c",
                "user.name=Rollback Fixture",
                "-c",
                "user.email=rollback@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "initial",
            ]);
            repo.git(&["mv", "--", source, DESTINATION]);
            if status == "RM" {
                fs::write(repo.root.join(DESTINATION), EDITED_TEXT).unwrap();
            }
            assert_eq!(
                repo.porcelain(false),
                format!("{status} {source} -> {DESTINATION}\n")
            );
            let head_blob = repo.git(&["rev-parse", &format!("HEAD:{source}")]);
            assert_eq!(
                repo.index(),
                format!("100644 {} 0\t{DESTINATION}\n", head_blob.trim())
            );
            repo
        }

        fn git(&self, arguments: &[&str]) -> String {
            let out = crate::run_git(&self.root, arguments).unwrap();
            assert_eq!(
                out.exit_code,
                0,
                "{arguments:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        }

        fn porcelain(&self, ignored: bool) -> String {
            let mut args = vec!["status", "--porcelain=v1", "--untracked-files=all"];
            if ignored {
                args.push("--ignored=traditional");
            }
            self.git(&args)
        }

        fn index(&self) -> String {
            self.git(&["ls-files", "--stage"])
        }

        fn recreate_source(&self, ignore_pattern: Option<&str>) {
            if let Some(pattern) = ignore_pattern {
                fs::write(self.root.join(".git/info/exclude"), format!("{pattern}\n")).unwrap();
            }
            let source = self.root.join(self.source);
            fs::create_dir_all(source.parent().unwrap()).unwrap();
            fs::write(source, RECREATED_TEXT).unwrap();
            let preflight = if ignore_pattern.is_some() { "!!" } else { "??" };
            assert!(self
                .porcelain(true)
                .contains(&format!("{preflight} {}\n", self.source)));
        }

        fn prepare(&self, status: &str) -> Result<Value, CoreError> {
            rollback_prepare_command(json!({
                "root": self.root,
                "changes": [{"path": DESTINATION, "originalPath": self.source, "status": status}],
            }))
        }

        fn execute(&self, step: &Value) -> Result<crate::GitCommandResponse, CoreError> {
            let mut request = step.clone();
            request["root"] = json!(self.root);
            crate::test_request(request).and_then(crate::write)
        }

        fn assert_preserved(&self, status: &str, porcelain: &str, index: &str) {
            assert_eq!(self.porcelain(true), porcelain);
            assert_eq!(self.index(), index);
            assert_eq!(
                fs::read(self.root.join(self.source)).unwrap(),
                RECREATED_TEXT
            );
            let destination = if status == "RM" {
                EDITED_TEXT
            } else {
                HEAD_TEXT
            };
            assert_eq!(fs::read(self.root.join(DESTINATION)).unwrap(), destination);
        }
    }

    impl Drop for RenameRepository {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.root) {
                eprintln!("Could not remove rollback fixture: {error}");
            }
        }
    }

    fn assert_stale(error: &CoreError) {
        assert!(matches!(error.code, ErrorCode::InvalidRequest), "{error:?}");
        assert_eq!(error.message, "GIT_ROLLBACK_STALE_SELECTION");
    }

    #[test]
    fn prepare_rejects_recreated_staged_rename_sources() {
        for status in ["R ", "RM"] {
            for ignored in [false, true] {
                let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(15_000));
                let repo = RenameRepository::new(status, SOURCE);
                repo.recreate_source(ignored.then_some("/Original.txt"));
                let before = repo.porcelain(true);
                let index = repo.index();
                let raw_index = fs::read(repo.root.join(".git/index")).unwrap();
                let result = repo.prepare(status);
                assert_eq!(fs::read(repo.root.join(".git/index")).unwrap(), raw_index);
                repo.assert_preserved(status, &before, &index);
                assert_stale(&result.expect_err("recreated source must invalidate preparation"));
            }
        }
    }

    #[test]
    fn write_rechecks_staged_rename_sources_recreated_after_prepare() {
        for status in ["R ", "RM"] {
            for ignored in [false, true] {
                let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(15_000));
                let repo = RenameRepository::new(status, SOURCE);
                let plan = repo.prepare(status).unwrap();
                let step = &plan["steps"][0];
                let index = repo.index();
                repo.recreate_source(ignored.then_some("/Original.txt"));
                let before = repo.porcelain(true);
                let result = repo.execute(step).unwrap();
                let error =
                    result.operation_error.unwrap_or_else(|| {
                        panic!(
                        "recreated source went through Git writes: {:?}; status={:?}, index={:?}",
                        result.invocations, repo.porcelain(true), repo.index()
                    )
                    });
                assert_stale(&error);
                assert_eq!(
                    result
                        .invocations
                        .iter()
                        .map(|call| call.arguments[0].as_str())
                        .collect::<Vec<_>>(),
                    ["status"]
                );
                repo.assert_preserved(status, &before, &index);
            }
        }
    }

    #[test]
    fn an_ignored_parent_does_not_hide_the_recreated_rename_source() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(15_000));
        let repo = RenameRepository::new("RM", "sources/Original.txt");
        fs::write(repo.root.join(".git/info/exclude"), b"/sources/\n").unwrap();
        fs::create_dir_all(repo.root.join("sources")).unwrap();
        fs::write(
            repo.root.join("sources/sibling.txt"),
            b"keep the ignored sibling\n",
        )
        .unwrap();

        // An ignored sibling alone makes no claim on the selected source.
        let prepared = repo.prepare("RM").unwrap();
        repo.recreate_source(Some("/sources/"));
        let before = repo.porcelain(true);
        let index = repo.index();

        assert_stale(
            &repo
                .prepare("RM")
                .expect_err("a directory ignore must not hide the source at prepare"),
        );
        let response = repo.execute(&prepared["steps"][0]).unwrap();
        assert_stale(&response.operation_error.unwrap());
        assert_eq!(response.invocations.len(), 1);
        assert_eq!(response.invocations[0].arguments[0], "status");
        repo.assert_preserved("RM", &before, &index);
        assert_eq!(
            fs::read(repo.root.join("sources/sibling.txt")).unwrap(),
            b"keep the ignored sibling\n"
        );
    }

    fn check_occupied_directory(ignored: bool) {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(15_000));
        let repo = RenameRepository::new("RM", SOURCE);
        let prepared = repo.prepare("RM").unwrap();
        let child = format!("{SOURCE}/subdir/keep.txt");
        fs::create_dir_all(repo.root.join(SOURCE).join("subdir")).unwrap();
        fs::write(repo.root.join(&child), RECREATED_TEXT).unwrap();
        if ignored {
            fs::write(repo.root.join(".git/info/exclude"), format!("/{SOURCE}/\n")).unwrap();
        }
        let status_before = repo.porcelain(true);
        assert!(status_before.contains(&format!("{} {child}\n", if ignored { "!!" } else { "??" })));
        let index_file = repo.root.join(".git/index");
        let index_before = fs::read(&index_file).unwrap();
        let prepare_result = repo.prepare("RM");
        assert_eq!(fs::read(&index_file).unwrap(), index_before);
        assert_eq!(fs::read(repo.root.join(&child)).unwrap(), RECREATED_TEXT);

        let write = repo.execute(&prepared["steps"][0]).unwrap();
        let child_after = fs::read(repo.root.join(child));
        assert!(
            prepare_result.is_err() && write.operation_error.is_some(),
            "replacement directory must block both phases; prepare: {prepare_result:?}, Git: {:?}, child: {child_after:?}, index: {}",
            write.invocations,
            repo.index(),
        );
        assert_stale(&prepare_result.unwrap_err());
        assert_stale(write.operation_error.as_ref().unwrap());
        assert_eq!(
            write
                .invocations
                .iter()
                .map(|call| call.arguments[0].as_str())
                .collect::<Vec<_>>(),
            ["status"],
        );
        assert_eq!(fs::read(index_file).unwrap(), index_before);
        assert_eq!(child_after.unwrap(), RECREATED_TEXT);
        assert_eq!(fs::read(repo.root.join(DESTINATION)).unwrap(), EDITED_TEXT);
        assert_eq!(repo.porcelain(true), status_before);
    }

    #[test]
    fn rollback_refuses_an_untracked_child_under_the_rename_source() {
        check_occupied_directory(false);
    }

    #[test]
    fn rollback_refuses_an_ignored_child_under_the_rename_source() {
        check_occupied_directory(true);
    }

    #[test]
    fn rollback_can_restore_a_source_next_to_a_similarly_named_directory() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(15_000));
        let repo = RenameRepository::new("R ", SOURCE);
        let neighbor = format!("{SOURCE}-extra");
        fs::create_dir(repo.root.join(&neighbor)).unwrap();
        let contents = repo.root.join(&neighbor).join("keep.txt");
        fs::write(&contents, RECREATED_TEXT).unwrap();
        let plan = repo.prepare("R ").unwrap();
        let write = repo.execute(&plan["steps"][0]).unwrap();
        assert_eq!(write.exit_code, 0, "{}", write.output);
        assert!(write.operation_error.is_none());
        assert_eq!(fs::read(&contents).unwrap(), RECREATED_TEXT);
        assert_eq!(fs::read(repo.root.join(SOURCE)).unwrap(), HEAD_TEXT);
        assert_eq!(repo.porcelain(false), format!("?? {neighbor}/keep.txt\n"));
    }

    #[test]
    fn write_checks_rename_sources_in_later_batches_before_restore() {
        let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(15_000));
        let repo = RenameRepository::new("RM", SOURCE);
        repo.recreate_source(Some("/Original.txt"));
        let before = repo.porcelain(true);
        let index = repo.index();

        // Put the two sides in different batches. The destination alone cannot
        // supply a rename record for the batch containing the ignored source.
        let mut paths = vec![DESTINATION.to_string()];
        let padding = "x".repeat(200);
        paths.extend(
            (0..LS_FILES_PATHSPEC_BUDGET / padding.len())
                .map(|i| format!("unmatched-{i}-{padding}.txt")),
        );
        paths.push(SOURCE.to_string());
        assert_eq!(
            crate::pathspec_batches(&paths, LS_FILES_PATHSPEC_BUDGET).len(),
            2
        );

        let result = repo
            .execute(&json!({
                "operation": "discardAll",
                "paths": paths,
                "renameSources": [SOURCE],
            }))
            .unwrap();
        assert_stale(&result.operation_error.unwrap());
        assert_eq!(result.invocations.len(), 2);
        let first = &result.invocations[0];
        let second = &result.invocations[1];
        assert_eq!(first.arguments[0], "status");
        assert_eq!(second.arguments[0], "status");
        assert!(first.arguments.iter().any(|arg| arg == DESTINATION));
        assert!(!first
            .arguments
            .iter()
            .any(|arg| arg.starts_with("--ignored")));
        assert!(second.arguments.iter().any(|arg| arg == SOURCE));
        assert!(second.stdout.contains("! Original.txt\0"));
        repo.assert_preserved("RM", &before, &index);
    }

    #[test]
    fn write_rejects_invalid_rename_sources_before_opening_a_repository() {
        for (operation, paths, rename_sources) in [
            ("discard", vec![SOURCE], vec![SOURCE]),
            ("discardAll", vec![SOURCE], vec![]),
            ("discardAll", vec![DESTINATION], vec![SOURCE]),
        ] {
            let error = crate::test_request(json!({
                "root": "",
                "operation": operation,
                "paths": paths,
                "renameSources": rename_sources,
            }))
            .and_then(crate::write)
            .unwrap_err();
            assert!(matches!(error.code, ErrorCode::InvalidRequest), "{error:?}");
            assert_eq!(
                error.message,
                "Rename sources must be a nonempty subset of discardAll paths"
            );
        }
    }

    #[test]
    fn prepared_staged_rename_without_recreated_source_restores_head() {
        for status in ["R ", "RM"] {
            let _deadline = lithe_protocol::cancellation::Scope::begin(None, Some(15_000));
            let repo = RenameRepository::new(status, SOURCE);
            let plan = repo.prepare(status).unwrap();
            assert_eq!(
                plan["steps"],
                json!([{
                    "operation": "discardAll",
                    "paths": [SOURCE, DESTINATION],
                    "renameSources": [SOURCE],
                }])
            );
            let response = repo.execute(&plan["steps"][0]).unwrap();
            assert_eq!(response.exit_code, 0, "{}", response.output);
            assert!(response.operation_error.is_none());
            assert_eq!(
                response
                    .invocations
                    .iter()
                    .map(|call| call.arguments[0].as_str())
                    .collect::<Vec<_>>(),
                ["status", "restore"]
            );
            assert_eq!(fs::read(repo.root.join(SOURCE)).unwrap(), HEAD_TEXT);
            assert!(!repo.root.join(DESTINATION).exists());
            assert!(repo.porcelain(false).is_empty());
            let head_blob = repo.git(&["rev-parse", "HEAD:Original.txt"]);
            assert_eq!(
                repo.index(),
                format!("100644 {} 0\t{SOURCE}\n", head_blob.trim())
            );
        }
    }

    #[test]
    fn expanded_directory_is_not_limited_by_client_selection_count() {
        let changes = (0..=MAX_CHANGES)
            .map(|index| Change {
                path: format!("directory/file-{index}"),
                original_path: None,
                status: "??".into(),
            })
            .collect();
        let result = plan(Request {
            changes,
            delete_added_files: true,
        })
        .unwrap();
        assert_eq!(
            result["steps"][0]["paths"].as_array().unwrap().len(),
            MAX_CHANGES + 1
        );
    }
}
