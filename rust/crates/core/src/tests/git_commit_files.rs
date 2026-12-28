//! Git's compatibility display and the raw identities of committed paths.

use super::support::{temporary_root, Cleanup};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LEADING_QUOTE: &[u8] = b"\"lead.txt";
const TRAILING_BACKSLASH: &[u8] = b"tail\\";
const LEGACY_SHOW: &[&str] = &[
    "-c",
    "core.quotepath=false",
    "show",
    "--pretty=format:",
    "--name-status",
    "--find-renames",
];

pub(super) fn git(root: &Path, arguments: &[&str], input: Option<&[u8]>) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let output = lithe_git_host::run(
        Command::new("git").current_dir(root).args(arguments),
        input,
        || Instant::now() >= deadline,
        || {},
        |_, _| {},
    );
    assert!(
        output.failure.is_none() && output.status.is_some_and(|status| status.success()),
        "{arguments:?}: {:?}: {}",
        output.failure,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn git_text(root: &Path, arguments: &[&str], input: Option<&[u8]>) -> String {
    String::from_utf8(git(root, arguments, input))
        .unwrap()
        .trim_end()
        .to_string()
}

fn repository(root: &Path) {
    fs::create_dir_all(root).unwrap();
    git(root, &["init", "-q", "-b", "main"], None);
    git(root, &["config", "user.name", "Lithe Tests"], None);
    git(root, &["config", "user.email", "test@example.com"], None);
    git(root, &["config", "commit.gpgsign", "false"], None);
}

fn blob(root: &Path, contents: &[u8]) -> String {
    git_text(root, &["hash-object", "-w", "--stdin"], Some(contents))
}

// Build entries directly with Git so the same test can name files that the
// host filesystem cannot create, such as a path containing invalid UTF-8.
fn tree(root: &Path, entries: &[(&[u8], &str)]) -> String {
    let mut input = Vec::new();
    for (path, blob) in entries {
        input.extend_from_slice(format!("100644 blob {blob}\t").as_bytes());
        input.extend_from_slice(path);
        input.push(0);
    }
    git_text(root, &["mktree", "-z"], Some(&input))
}

fn commit(root: &Path, tree: &str, parents: &[&str]) -> String {
    let mut arguments = vec!["commit-tree", tree, "-m", "fixture"];
    for parent in parents {
        arguments.extend(["-p", parent]);
    }
    git_text(root, &arguments, None)
}

pub(super) fn path_fixture(root: &Path) -> String {
    repository(root);
    let blob = blob(root, b"content\n");
    let paths: &[&[u8]] = &[
        LEADING_QUOTE,
        TRAILING_BACKSLASH,
        b"plain.txt",
        "日本語.txt".as_bytes(),
        "replacement-�.txt".as_bytes(),
        b"replacement-\xff.txt",
        b"ctrl-\x01\x07\x08\t\n\x0b\x0c\r\x1f\x7f.txt",
    ];
    let entries: Vec<_> = paths.iter().map(|&name| (name, blob.as_str())).collect();
    commit(root, &tree(root, &entries), &[])
}

pub(super) fn scope_fixture(root: &Path) -> String {
    let repository_root = root.join("repo");
    repository(&repository_root);
    fs::write(repository_root.join("x"), "root content\n").unwrap();
    git(&repository_root, &["add", "--", "x"], None);
    git(&repository_root, &["commit", "-qm", "root path"], None);

    let subdirectory = repository_root.join("sub");
    fs::create_dir_all(subdirectory.join("objects")).unwrap();
    fs::create_dir(subdirectory.join("refs")).unwrap();
    fs::write(subdirectory.join("HEAD"), "ordinary text\n").unwrap();
    fs::write(subdirectory.join("x"), "subdirectory content\n").unwrap();
    git(&repository_root, &["add", "--", "sub/x"], None);
    git(
        &repository_root,
        &["commit", "-qm", "same name in subdirectory"],
        None,
    );
    git(&repository_root, &["config", "diff.relative", "true"], None);
    git(
        &repository_root,
        &[
            "worktree",
            "add",
            "--detach",
            root.join("linked").to_str().unwrap(),
            "HEAD",
        ],
        None,
    );
    git(root, &["clone", "--bare", "repo", "bare.git"], None);
    assert_eq!(
        git_text(&subdirectory, &["rev-parse", "--show-prefix"], None),
        "sub/"
    );
    git_text(&repository_root, &["rev-parse", "HEAD"], None)
}

pub(super) fn scope_cases() -> Vec<Value> {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/git/commit-files-literal-path-v1.json"
    ))
    .unwrap();
    fixture["cases"].as_array().unwrap().clone()
}

fn expected_response(name: &str) -> Value {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/git/commit-files-response-v1.json"
    ))
    .unwrap();
    fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == name)
        .unwrap()["expected"]["files"]
        .clone()
}

pub(super) fn legacy_rows(root: &Path, revision: &str) -> Vec<Value> {
    let mut arguments = LEGACY_SHOW.to_vec();
    arguments.push(revision);
    let bytes = git(root, &arguments, None);
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let (status, paths) = line.split_once('\t')?;
            let path = paths.rsplit('\t').next().unwrap();
            Some(json!({"status": status, "path": path}))
        })
        .collect()
}

pub(super) fn assert_legacy(files: &Value, root: &Path, revision: &str) {
    let legacy: Vec<_> = files
        .as_array()
        .unwrap()
        .iter()
        .cloned()
        .map(|mut file| {
            file.as_object_mut().unwrap().remove("literalPath");
            file
        })
        .collect();
    assert_eq!(legacy, legacy_rows(root, revision));
}

fn query(root: &Path, revision: &str, record: bool) -> (Value, Vec<Value>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let recorded = events.clone();
    let response: Value = serde_json::from_str(&crate::execute_json_with_events(
        &json!({
            "id": format!("commit-files-{revision}"), "command": "git.commitFiles", "payload": {"root": root, "commit": revision},
            "gitExecution": {"consoleQueries": if record {vec!["log"]} else {vec![]}},
        })
        .to_string(),
        Arc::new(move |event| recorded.lock().unwrap().push(serde_json::from_str(event).unwrap())),
    ))
    .unwrap();
    assert_eq!(response["ok"], true, "{response}");
    let files = response["data"]["files"].clone();
    assert_legacy(&files, root, revision);
    let events = events.lock().unwrap().clone();
    (files, events)
}

#[test]
fn git_commit_files_returns_literal_paths_without_changing_legacy_display() {
    let root = temporary_root("git-commit-file-paths");
    let _cleanup = Cleanup(root.clone());
    let first = path_fixture(&root);
    let (files, events) = query(&root, &first, true);
    let starts: Vec<_> = events
        .iter()
        .filter(|event| event["type"] == "started")
        .collect();
    assert_eq!(starts.len(), 1, "{events:?}");
    assert_eq!(starts[0]["query"], true);
    assert_eq!(starts[0]["queryCategory"], "log");
    assert_eq!(
        events
            .iter()
            .filter(|event| event["type"] == "finished")
            .count(),
        1,
        "{events:?}"
    );

    let display = legacy_rows(&root, &first)[0]["path"]
        .as_str()
        .unwrap()
        .to_string();
    let introduced = blob(&root, b"another file\n");
    let first_tree = git_text(&root, &["rev-parse", &format!("{first}^{{tree}}")], None);
    let mut input = git(&root, &["ls-tree", "-z", &first_tree], None);
    input.extend_from_slice(format!("100644 blob {introduced}\t{display}\0").as_bytes());
    let second_tree = git_text(&root, &["mktree", "-z"], Some(&input));
    let second = commit(&root, &second_tree, &[&first]);
    let (collision, silent_events) = query(&root, &second, false);
    assert!(silent_events.iter().all(|event| event["type"] != "started"));

    assert_eq!(files, expected_response("paths and encoding"));
    assert_eq!(collision, expected_response("display collision"));
    assert_eq!(collision[0]["literalPath"], display);
    assert_ne!(files[0]["literalPath"], collision[0]["literalPath"]);
    assert_eq!(files[0]["path"], collision[0]["literalPath"]);
}

#[test]
fn git_commit_files_preserves_deleted_and_renamed_paths_and_combined_merge() {
    let root = temporary_root("git-commit-file-status");
    let _cleanup = Cleanup(root.clone());
    repository(&root);
    let deleted = blob(&root, b"delete me\n");
    let original = blob(&root, b"same content after rename\n");
    let changed = blob(&root, b"edit from the other parent\n");
    let resolved = blob(&root, b"merge result\n");
    let base_tree = tree(
        &root,
        &[(b"deleted\\", &deleted), (b"source.txt", &original)],
    );
    let base = commit(&root, &base_tree, &[]);
    let renamed = commit(&root, &tree(&root, &[(LEADING_QUOTE, &original)]), &[&base]);
    let other = commit(&root, &tree(&root, &[(LEADING_QUOTE, &changed)]), &[&base]);
    let (files, _) = query(&root, &renamed, false);
    assert_eq!(files, expected_response("rename and deletion"));

    let merge = commit(
        &root,
        &tree(&root, &[(LEADING_QUOTE, &resolved)]),
        &[&renamed, &other],
    );
    let (files, _) = query(&root, &merge, false);
    assert_eq!(files, expected_response("combined merge"));
}

#[test]
fn git_commit_files_proves_repository_scope_with_real_git() {
    let root = temporary_root("git-commit-file-scope");
    let _cleanup = Cleanup(root.clone());
    let revision = scope_fixture(&root);
    for case in scope_cases() {
        let directory = root.join(case["request"]["root"].as_str().unwrap());
        let (files, events) = query(&directory, &revision, true);
        let starts = events.iter().filter(|event| event["type"] == "started");
        assert_eq!(starts.count(), 1, "{events:?}");
        assert_eq!(files, case["expected"]["files"], "{}", case["name"]);
    }
}

pub(super) fn assert_multiline_git_diagnostics(
    git_root: &Path,
    revision: &str,
    mut request: Value,
) {
    const SETUP_BODY: &str = concat!(
        "09:08:07.000001 trace.c:316             setup: git_dir: .git\n",
        "09:08:07.000002 trace.c:317             setup: git_common_dir: .git\n",
        "09:08:07.000003 trace.c:318             setup: worktree: /fixture\n",
        "09:08:07.000004 trace.c:319             setup: cwd: /fixture\n",
        "09:08:07.000005 trace.c:320             setup: prefix: (null)",
    );
    for body in [
        "setup: cwd: ordinary diagnostic content",
        SETUP_BODY.lines().last().unwrap(),
        SETUP_BODY,
    ] {
        let commit = format!("{revision}:missing-lithe-path\n{body}\nlast path line");
        let deadline = Instant::now() + Duration::from_secs(10);
        let direct = lithe_git_host::run(
            Command::new("git")
                .current_dir(git_root)
                .env("LC_ALL", "C")
                .env("GIT_TRACE_SETUP", "0")
                .args(LEGACY_SHOW)
                .args(["-z", &commit]),
            None,
            || Instant::now() >= deadline,
            || {},
            |_, _| {},
        );
        assert!(direct.failure.is_none() && direct.status.is_some_and(|status| !status.success()));
        assert!(direct.stdout.is_empty());
        let stderr = String::from_utf8(direct.stderr).unwrap();
        assert!(
            stderr.ends_with('\n') && stderr.contains(body),
            "{stderr:?}"
        );

        request["id"] = json!(lithe_workspace::test_support::unique_id());
        request["payload"]["commit"] = json!(commit);
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let recorded = events.clone();
        let response: Value = serde_json::from_str(&crate::execute_json_with_events(
            &request.to_string(),
            Arc::new(move |event| {
                recorded
                    .lock()
                    .unwrap()
                    .push(serde_json::from_str(event).unwrap())
            }),
        ))
        .unwrap();
        assert_eq!(response["error"]["code"], "process_failed", "{response}");
        assert_eq!(response["error"]["details"], stderr, "{body:?}");

        let events = events.lock().unwrap();
        let started: Vec<_> = events
            .iter()
            .filter(|event| event["type"] == "started")
            .collect();
        assert_eq!(started.len(), 1, "{events:?}");
        assert_eq!(started[0]["queryCategory"], "log");
        assert!(
            started[0]["arguments"]
                .as_array()
                .unwrap()
                .iter()
                .any(|arg| arg == "show"),
            "{started:?}"
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event["type"] == "finished")
                .count(),
            1
        );
        let diagnostics: Vec<_> = events
            .iter()
            .filter(|event| event["type"] == "output" && event["stream"] == "stderr")
            .map(|event| event["text"].as_str().unwrap())
            .collect();
        assert_eq!(diagnostics, stderr.lines().collect::<Vec<_>>(), "{body:?}");
    }
}

#[test]
fn git_commit_files_preserves_multiline_git_diagnostics() {
    let root = temporary_root("git-commit-file-diagnostics");
    let _cleanup = Cleanup(root.clone());
    repository(&root);
    git(
        &root,
        &["commit", "--allow-empty", "-qm", "root commit"],
        None,
    );
    let revision = git_text(&root, &["rev-parse", "HEAD"], None);
    assert_multiline_git_diagnostics(
        &root,
        &revision,
        json!({
            "command": "git.commitFiles",
            "timeoutMilliseconds": 30_000,
            "gitExecution": {"consoleQueries": ["log"]},
            "payload": {"root": root},
        }),
    );
}

#[test]
fn git_commit_files_exact_path_filters_targets_and_rename_sources_in_one_query() {
    let root = temporary_root("git-commit-file-exact");
    let _cleanup = Cleanup(root.clone());
    let paths = path_fixture(&root);
    let original = blob(&root, b"one unchanged file\n");
    let distinct = blob(&root, b"backup content\n");
    let start = commit(&root, &tree(&root, &[(b"config.go", &original)]), &[]);
    let rename = commit(
        &root,
        &tree(
            &root,
            &[(b"moved.go", &original), (b"config.go.bak", &distinct)],
        ),
        &[&start],
    );
    let copy = commit(
        &root,
        &tree(&root, &[(b"config.go", &original), (b"copy.go", &original)]),
        &[&start],
    );
    assert!(git_text(
        &root,
        &[
            "diff-tree",
            "-r",
            "--no-commit-id",
            "--name-status",
            "-M",
            &start,
            &rename
        ],
        None
    )
    .lines()
    .any(|line| line == "R100\tconfig.go\tmoved.go"));
    assert!(git_text(
        &root,
        &[
            "diff-tree",
            "-r",
            "--no-commit-id",
            "--name-status",
            "--find-copies-harder",
            &start,
            &copy
        ],
        None
    )
    .lines()
    .any(|line| line == "C100\tconfig.go\tcopy.go"));
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/git/commit-files-exact-path-v1.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let revision = match case["revision"].as_str().unwrap() {
            "rename" => &rename,
            "copy" => &copy,
            "paths" => &paths,
            other => panic!("unknown exact path fixture revision {other}"),
        };
        let observed = Arc::new(Mutex::new(Vec::new()));
        let records = Arc::clone(&observed);
        let response: Value = serde_json::from_str(&crate::execute_json_with_events(
            &json!({
                "id":name,"command":"git.commitFiles",
                "payload":{"root":root,"commit":revision,"exactPath":case["exactPath"]},
                "gitExecution":{"consoleQueries":["log"]},
            })
            .to_string(),
            Arc::new(move |event| {
                records
                    .lock()
                    .unwrap()
                    .push(serde_json::from_str::<Value>(event).unwrap())
            }),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{name}: {response}");
        assert_eq!(response["data"], case["expected"], "{name}: {response}");
        let records = observed.lock().unwrap();
        assert_eq!(
            records
                .iter()
                .filter(|record| record["type"] == "started")
                .count(),
            1,
            "{name}: {records:?}"
        );
    }
    let nested = root.join("sub");
    fs::create_dir(&nested).unwrap();
    let response: Value = serde_json::from_str(&crate::execute_json(
        &json!({"id":"scope","command":"git.commitFiles","payload":{"root":nested,"commit":start,"exactPath":"config.go"}}).to_string(),
    )).unwrap();
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(response["error"]["code"], "invalid_request", "{response}");
}
