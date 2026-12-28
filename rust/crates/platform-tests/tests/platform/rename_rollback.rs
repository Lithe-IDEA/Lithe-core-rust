//! Staged rename rollback on the filesystem of the test repository.

use crate::support::{TempDir, DEADLINE};
use lithe_git::{rollback_prepare_command, write, GitCommandResponse};
use lithe_protocol::{cancellation::Scope, CoreError, ErrorCode};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

const OLD: &str = "Draft.txt";
const ALIAS: &str = "draft.txt";
const MOVED: &str = "Moved.txt";
const HEAD_BYTES: &[u8] = b"checked in\n";
const OTHER_BYTES: &[u8] = b"new worktree contents\n";

struct Repository(TempDir);

impl Repository {
    fn new(destination: &str, padding: Option<&str>) -> Self {
        Self::with_source(OLD, destination, padding, |path| {
            fs::write(path, HEAD_BYTES).unwrap()
        })
    }

    fn with_source(
        source: &str,
        destination: &str,
        padding: Option<&str>,
        populate: impl FnOnce(&Path),
    ) -> Self {
        let repo = Self(TempDir::new("rename rollback filesystem"));
        repo.git(&["init", "-q", "--template="]);
        repo.git(&["config", "core.hooksPath", ".git/no-hooks"]);
        repo.git(&["config", "core.excludesFile", ".git/private-exclude"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.git(&["config", "status.renames", "true"]);
        repo.git(&["config", "core.precomposeUnicode", "true"]);
        repo.git(&["config", "core.quotePath", "false"]);
        populate(&repo.root().join(source));
        if let Some(padding) = padding {
            fs::write(repo.root().join(padding), HEAD_BYTES).unwrap();
        }
        repo.git(&["add", "--", "."]);
        repo.git(&[
            "-c",
            "user.name=Rename Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "add old name",
        ]);
        repo.git(&["mv", "-f", "--", source, destination]);
        assert_eq!(repo.status(), format!("R  {source} -> {destination}\n"));
        repo
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn git(&self, arguments: &[&str]) -> String {
        let mut command = Command::new("git");
        command.current_dir(self.root()).args(arguments);
        let timeout = Instant::now() + DEADLINE;
        let output = lithe_git_host::run(
            &mut command,
            None,
            || Instant::now() >= timeout,
            || {},
            |_, _| {},
        );
        assert!(
            output.failure.is_none(),
            "{arguments:?}: {:?}",
            output.failure
        );
        assert!(
            output.status.unwrap().success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn status(&self) -> String {
        self.git(&["status", "--short", "--untracked-files=all"])
    }

    fn prepare(&self, destination: &str, status: &str) -> Result<Value, CoreError> {
        self.prepare_from(OLD, destination, status)
    }

    fn prepare_from(
        &self,
        source: &str,
        destination: &str,
        status: &str,
    ) -> Result<Value, CoreError> {
        rollback_prepare_command(json!({
            "root": self.root(),
            "changes": [{"path": destination, "originalPath": source, "status": status}]
        }))
    }

    fn write(&self, mut plan: Value) -> GitCommandResponse {
        let mut step = plan["steps"][0].take();
        step["root"] = json!(self.root());
        write(serde_json::from_value(step).unwrap()).unwrap()
    }

    fn index(&self) -> Vec<u8> {
        fs::read(self.root().join(".git/index")).unwrap()
    }
}

fn assert_stale(error: CoreError) {
    assert!(matches!(error.code, ErrorCode::InvalidRequest), "{error:?}");
    assert_eq!(error.message, "GIT_ROLLBACK_STALE_SELECTION");
}

fn assert_read_only(response: &GitCommandResponse) {
    assert_eq!(
        response
            .invocations
            .iter()
            .map(|call| call.arguments[0].as_str())
            .collect::<Vec<_>>(),
        ["status"]
    );
}

#[test]
fn rollback_preserves_an_independent_case_variant() {
    let _deadline = Scope::begin(None, Some(15_000));
    let repo = Repository::new(MOVED, None);
    let confirmed = repo.prepare(MOVED, "R ").unwrap();
    let replacement = repo.root().join(ALIAS);
    fs::write(&replacement, OTHER_BYTES).unwrap();
    let aliases_old_slot = repo.root().join(OLD).try_exists().unwrap();
    let status_before = repo.status();
    assert!(status_before.ends_with(&format!("?? {ALIAS}\n")));
    let index = repo.index();

    let reprepare = repo.prepare(MOVED, "R ");
    assert_eq!(repo.index(), index);
    assert_eq!(fs::read(&replacement).unwrap(), OTHER_BYTES);
    let result = repo.write(confirmed);
    if aliases_old_slot {
        assert!(
            reprepare.is_err() && result.operation_error.is_some(),
            "existing case variant was accepted: {reprepare:?}; Git: {:?}; file: {:?}",
            result.invocations,
            fs::read(&replacement)
        );
        assert_read_only(&result);
        assert_stale(reprepare.unwrap_err());
        assert_stale(result.operation_error.unwrap());
        assert_eq!(repo.index(), index);
        assert_eq!(repo.status(), status_before);
        assert_eq!(fs::read(repo.root().join(MOVED)).unwrap(), HEAD_BYTES);
    } else {
        assert!(reprepare.is_ok(), "{reprepare:?}");
        assert_eq!(result.exit_code, 0, "{result:?}");
        assert_eq!(fs::read(repo.root().join(OLD)).unwrap(), HEAD_BYTES);
        assert_eq!(repo.status(), format!("?? {ALIAS}\n"));
    }
    assert_eq!(fs::read(replacement).unwrap(), OTHER_BYTES);
}

#[test]
fn rollback_restores_the_original_spelling_for_a_case_only_rename() {
    let _deadline = Scope::begin(None, Some(15_000));
    let repo = Repository::new(ALIAS, None);
    repo.git(&["config", "core.ignorecase", "false"]);
    fs::write(repo.root().join(ALIAS), OTHER_BYTES).unwrap();
    let plan = repo.prepare(ALIAS, "RM").unwrap();
    let response = repo.write(plan);
    assert_eq!(response.exit_code, 0, "{response:?}");
    let names = fs::read_dir(repo.root())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert!(
        names.iter().any(|name| name == OLD),
        "missing original name: {response:?}"
    );
    assert!(!names.iter().any(|name| name == ALIAS));
    assert_eq!(fs::read(repo.root().join(OLD)).unwrap(), HEAD_BYTES);
    assert_eq!(repo.git(&["ls-files"]), format!("{OLD}\n"));
    assert_eq!(repo.status(), "");
}

#[test]
fn rollback_does_not_confuse_a_directory_with_a_case_only_destination() {
    let _deadline = Scope::begin(None, Some(15_000));
    let repo = Repository::new(ALIAS, None);
    let plan = repo.prepare(ALIAS, "R ").unwrap();
    let source = repo.root().join(OLD);
    if source.try_exists().unwrap() {
        fs::remove_file(repo.root().join(ALIAS)).unwrap();
    }
    fs::create_dir(&source).unwrap();
    let child = source.join("keep.txt");
    fs::write(&child, OTHER_BYTES).unwrap();
    let status = repo.status();
    let index = repo.index();
    assert_stale(repo.prepare(ALIAS, "R ").unwrap_err());
    let response = repo.write(plan);
    assert_read_only(&response);
    assert_stale(response.operation_error.unwrap());
    assert_eq!(fs::read(child).unwrap(), OTHER_BYTES);
    assert_eq!(repo.index(), index);
    assert_eq!(repo.status(), status);
}

#[test]
fn rollback_handles_a_case_only_rename_across_status_batches() {
    let _deadline = Scope::begin(None, Some(15_000));
    let padding = "p".repeat(90);
    let repo = Repository::new(ALIAS, Some(&padding));
    let mut plan = repo.prepare(ALIAS, "R ").unwrap();
    let paths = plan["steps"][0]["paths"].as_array_mut().unwrap();
    paths.splice(1..1, std::iter::repeat_n(json!(padding), 190));
    let response = repo.write(plan);
    assert_eq!(response.exit_code, 0, "{response:?}");
    assert_eq!(fs::read(repo.root().join(OLD)).unwrap(), HEAD_BYTES);
    assert_eq!(repo.status(), "");
}

#[test]
fn rollback_joins_literal_unicode_names_split_between_batches() {
    let _deadline = Scope::begin(None, Some(15_000));
    let before = "öld.txt";
    let after = "Öld.txt";
    let padding = "q".repeat(100);
    let repo = Repository::with_source(before, after, Some(&padding), |path| {
        fs::write(path, HEAD_BYTES).unwrap();
    });
    let mut plan = repo.prepare_from(before, after, "R ").unwrap();
    plan["steps"][0]["paths"]
        .as_array_mut()
        .unwrap()
        .splice(1..1, std::iter::repeat_n(json!(padding), 180));

    let result = repo.write(plan);
    assert!(
        result.operation_error.is_none(),
        "rollback rejected the staged pair: {:?}",
        result.operation_error
    );
    assert_eq!(result.exit_code, 0, "{}", result.output);
    assert_eq!(fs::read(repo.root().join(before)).unwrap(), HEAD_BYTES);
    assert!(fs::read_dir(repo.root())
        .unwrap()
        .any(|entry| entry.unwrap().file_name() == before));
    assert_eq!(repo.status(), "");
}

#[cfg(unix)]
#[test]
fn rollback_accepts_unicode_spellings_of_one_dangling_link() {
    let _deadline = Scope::begin(None, Some(15_000));
    let before = "öld-link";
    let after = "Öld-link";
    let link_target = Path::new("not-present");
    let repo = Repository::with_source(before, after, None, |path| {
        std::os::unix::fs::symlink(link_target, path).unwrap();
    });
    let step = repo.prepare_from(before, after, "R ").unwrap();
    let result = repo.write(step);
    assert!(result.operation_error.is_none(), "{result:?}");
    assert_eq!(result.exit_code, 0, "{}", result.output);
    assert_eq!(
        fs::read_link(repo.root().join(before)).unwrap(),
        link_target
    );
    assert!(fs::read_dir(repo.root())
        .unwrap()
        .any(|entry| entry.unwrap().file_name() == before));
    assert_eq!(repo.status(), "");
}

#[cfg(unix)]
#[test]
fn rollback_preserves_a_distinct_neighbor_of_a_case_only_symlink() {
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::MetadataExt;

    let _deadline = Scope::begin(None, Some(15_000));
    let original = "STRASSE.txt";
    let moved = "strasse.txt";
    let missing = Path::new("missing-target");
    let repo = Repository::with_source(original, moved, None, |name| {
        std::os::unix::fs::symlink(missing, name).unwrap();
    });
    let sibling = repo.root().join("Straße.txt");
    let sibling = match fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&sibling)
    {
        Ok(mut entry) => {
            entry.write_all(OTHER_BYTES).unwrap();
            sibling
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            eprintln!("this volume also aliases Straße.txt; checking an ordinary neighbor");
            let sibling = repo.root().join("unselected.txt");
            fs::write(&sibling, OTHER_BYTES).unwrap();
            sibling
        }
        Err(error) => panic!("creating the neighbor failed: {error}"),
    };
    let moved_entry = fs::symlink_metadata(repo.root().join(moved)).unwrap();
    assert!(moved_entry.is_symlink());
    assert_ne!(
        fs::symlink_metadata(&sibling).unwrap().ino(),
        moved_entry.ino()
    );
    match fs::symlink_metadata(repo.root().join(original)) {
        Ok(old_entry) => {
            assert!(old_entry.is_symlink());
            assert_eq!(
                (old_entry.dev(), old_entry.ino()),
                (moved_entry.dev(), moved_entry.ino())
            );
        }
        Err(error) => assert_eq!(error.kind(), ErrorKind::NotFound),
    }

    let before = repo.status();
    let index = repo.index();
    let prepared = repo.prepare_from(original, moved, "R ");
    assert_eq!(repo.index(), index);
    assert_eq!(repo.status(), before);
    let response = repo.write(prepared.unwrap());
    assert!(response.operation_error.is_none(), "{response:?}");
    assert_eq!(response.exit_code, 0, "{}", response.output);
    assert_eq!(fs::read_link(repo.root().join(original)).unwrap(), missing);
    assert!(fs::read_dir(repo.root())
        .unwrap()
        .any(|entry| entry.unwrap().file_name() == original));
    assert_eq!(fs::read(&sibling).unwrap(), OTHER_BYTES);
    assert_eq!(
        repo.status(),
        format!("?? {}\n", sibling.file_name().unwrap().to_str().unwrap())
    );
}

#[cfg(unix)]
#[test]
fn rollback_does_not_treat_a_hard_link_as_the_staged_name() {
    let _deadline = Scope::begin(None, Some(15_000));
    let repo = Repository::new(MOVED, None);
    let destination = repo.root().join(MOVED);
    fs::write(&destination, OTHER_BYTES).unwrap();
    let step = repo.prepare(MOVED, "RM").unwrap();
    let extra_entry = repo.root().join(ALIAS);
    fs::hard_link(&destination, &extra_entry).unwrap();
    let before = repo.status();
    let index = repo.index();

    let occupies_old_path = repo.root().join(OLD).try_exists().unwrap();
    let candidate = repo.prepare(MOVED, "RM");
    assert_eq!(repo.index(), index);
    let result = repo.write(step);
    if occupies_old_path {
        assert_stale(candidate.unwrap_err());
        assert_read_only(&result);
        assert_stale(result.operation_error.unwrap());
        assert_eq!(repo.index(), index);
        assert_eq!(repo.status(), before);
        assert_eq!(fs::read(destination).unwrap(), OTHER_BYTES);
    } else {
        assert!(candidate.is_ok(), "{candidate:?}");
        assert!(result.operation_error.is_none(), "{result:?}");
        assert_eq!(result.exit_code, 0, "{}", result.output);
        assert_eq!(fs::read(repo.root().join(OLD)).unwrap(), HEAD_BYTES);
    }
    assert_eq!(fs::read(extra_entry).unwrap(), OTHER_BYTES);
}
