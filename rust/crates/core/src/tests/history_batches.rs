use super::support::temporary_root;
use crate::execute_json;
use serde_json::{json, Value};
use std::{fs, path::Path, path::PathBuf};

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../fixtures/history/snapshot-batch-v1.json"
    ))
    .expect("history batch fixture should be JSON")
}

fn execute(command: &str, payload: Value) -> Value {
    serde_json::from_str(&execute_json(
        &json!({
            "id": "history-batch", "command": command, "timeoutMilliseconds": 10000,
            "payload": payload
        })
        .to_string(),
    ))
    .expect("core response should be JSON")
}

fn data(command: &str, payload: Value) -> Value {
    let response = execute(command, payload);
    assert_eq!(response["ok"], true, "{command}: {response}");
    response["data"].clone()
}

// The owner removes the repository and every storage root on success and assertion failure.
struct Workspace {
    root: PathBuf,
    storage: PathBuf,
}

impl Workspace {
    fn new() -> Self {
        let root = temporary_root("history-batch");
        fs::create_dir_all(&root).unwrap();
        let storage = temporary_root("history-batch-storage");
        Self { root, storage }
    }

    fn git(&self, arguments: &[&str]) {
        let result = data(
            "git.command",
            json!({"root": self.root, "arguments": arguments}),
        );
        assert_eq!(result["exitCode"], 0, "{arguments:?}: {result}");
    }

    fn write(&self, files: &Value) {
        for (path, text) in files.as_object().unwrap() {
            let file = self.root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text.as_str().unwrap()).unwrap();
        }
    }

    fn commit(&self, change: &Value, message: &str) {
        self.write(&change["write"]);
        for path in change["remove"].as_array().unwrap() {
            fs::remove_file(self.root.join(path.as_str().unwrap())).unwrap();
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
    }

    /// Builds the fixture repository: main and other diverge from base, and main has an
    /// uncommitted change.
    fn repository(repository: &Value) -> Self {
        let workspace = Self::new();
        workspace.git(&["init", "-q", "-b", "main"]);
        workspace.git(&["config", "user.name", "Lithe Fixture"]);
        workspace.git(&["config", "user.email", "fixture@example.invalid"]);
        workspace.git(&["config", "commit.gpgSign", "false"]);
        workspace.git(&["config", "core.hooksPath", "disabled-fixture-hooks"]);
        workspace.write(&repository["base"]);
        workspace.git(&["add", "-A"]);
        workspace.git(&["commit", "-qm", "base"]);
        workspace.git(&["switch", "-qc", "other"]);
        workspace.commit(&repository["otherCommit"], "other");
        workspace.git(&["switch", "-q", "main"]);
        workspace.commit(&repository["mainCommit"], "main");
        workspace.write(&repository["working"]["write"]);
        workspace
    }

    fn storage(&self, name: &str) -> PathBuf {
        self.storage.join(name)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        for path in [&self.root, &self.storage] {
            if path.exists() {
                if let Err(error) = fs::remove_dir_all(path) {
                    eprintln!("Could not remove history batch fixture: {error}");
                }
            }
        }
    }
}

fn recorded_paths(batch: &Value) -> Vec<String> {
    batch["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["relativePath"].as_str().unwrap().to_string())
        .collect()
}

fn batch(workspace: &Workspace, storage: &Path, case: &Value) -> Value {
    let mut payload = json!({
        "workspaceRoot": workspace.root,
        "storageRoot": storage,
        "reason": case["reason"],
        "paths": case.get("paths").cloned().unwrap_or(json!([])),
    });
    if let Some(vcs) = case.get("vcs") {
        let mut vcs = vcs.clone();
        vcs["repositoryRoot"] = json!(workspace.root);
        payload["vcs"] = vcs;
    }
    data("history.snapshotBatch", payload)
}

#[test]
fn snapshot_batches_record_the_files_an_operation_changes() {
    let fixture = fixture();
    let workspace = Workspace::repository(&fixture["repository"]);
    for (index, case) in fixture["cases"].as_array().unwrap().iter().enumerate() {
        let storage = workspace.storage(&format!("case-{index}"));
        let result = batch(&workspace, &storage, case);
        assert_eq!(
            json!(recorded_paths(&result)),
            case["recorded"],
            "{}",
            case["name"]
        );
        assert_eq!(result["truncated"], false, "{}", case["name"]);
        let operation = result["operationId"].as_str().unwrap();
        for entry in result["entries"].as_array().unwrap() {
            assert_eq!(entry["operationId"], operation, "{}", case["name"]);
            assert_eq!(entry["reason"], case["reason"], "{}", case["name"]);
        }
        // Snapshotting again before anything changes stores nothing twice.
        let again = batch(&workspace, &storage, case);
        assert_eq!(again["entries"], json!([]), "{}", case["name"]);
    }
}

#[test]
fn snapshot_batches_accept_only_batch_reasons_and_safe_revisions() {
    let fixture = fixture();
    let workspace = Workspace::new();
    for reason in fixture["batchReasons"].as_array().unwrap() {
        assert!(crate::project::is_valid_reason(reason.as_str().unwrap()));
    }
    for reason in fixture["rejectedReasons"].as_array().unwrap() {
        let response = execute(
            "history.snapshotBatch",
            json!({"workspaceRoot": workspace.root, "storageRoot": workspace.storage("rejected"),
                   "reason": reason, "paths": []}),
        );
        assert_eq!(response["error"]["code"], "invalid_request", "{reason}");
    }
    let response = execute(
        "history.snapshotBatch",
        json!({"workspaceRoot": workspace.root, "storageRoot": workspace.storage("option"),
               "reason": "beforeVcsCheckout",
               "vcs": {"repositoryRoot": workspace.root, "target": "--output=x"}}),
    );
    assert_eq!(response["error"]["code"], "invalid_request", "{response}");
}

#[test]
fn snapshots_keep_who_caused_them() {
    let fixture = fixture();
    let workspace = Workspace::new();
    fs::write(workspace.root.join("a.txt"), "one\n").unwrap();
    let storage = workspace.storage("actors");
    for (index, actor) in fixture["actors"].as_array().unwrap().iter().enumerate() {
        let recorded = data(
            "history.record",
            json!({"workspaceRoot": workspace.root, "storageRoot": storage, "path": "a.txt",
                   "reason": "saved", "content": format!("text {index}\n"), "actor": actor}),
        );
        assert_eq!(&recorded["actor"], actor, "{recorded}");
    }
    let unattributed = data(
        "history.record",
        json!({"workspaceRoot": workspace.root, "storageRoot": storage, "path": "a.txt",
               "reason": "saved", "content": "plain\n"}),
    );
    assert!(unattributed.get("actor").is_none(), "{unattributed}");
    let listed = data(
        "history.entries",
        json!({"workspaceRoot": workspace.root, "storageRoot": storage, "path": "a.txt"}),
    );
    let mut actors = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry.get("actor").cloned())
        .collect::<Vec<_>>();
    actors.reverse();
    assert_eq!(json!(actors), fixture["actors"], "{listed}");

    let user = json!({"kind": "user"});
    let batch = data(
        "history.snapshotBatch",
        json!({"workspaceRoot": workspace.root, "storageRoot": workspace.storage("batch"),
               "reason": "beforeDelete", "paths": ["a.txt"], "actor": user}),
    );
    let entries = batch["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{batch}");
    assert_eq!(entries[0]["actor"], user);

    for actor in fixture["rejectedActors"].as_array().unwrap() {
        let record = execute(
            "history.record",
            json!({"workspaceRoot": workspace.root, "storageRoot": storage, "path": "a.txt",
                   "reason": "saved", "content": "rejected\n", "actor": actor}),
        );
        assert_eq!(
            record["error"]["code"], "invalid_request",
            "{actor}: {record}"
        );
        let batch = execute(
            "history.snapshotBatch",
            json!({"workspaceRoot": workspace.root, "storageRoot": storage,
                   "reason": "beforeDelete", "paths": ["a.txt"], "actor": actor}),
        );
        assert_eq!(
            batch["error"]["code"], "invalid_request",
            "{actor}: {batch}"
        );
    }
}

#[test]
fn directory_events_group_batches_and_mark_deleted_files() {
    let fixture = fixture();
    let workspace = Workspace::repository(&fixture["repository"]);
    let storage = workspace.storage("events");
    let deletion = batch(
        &workspace,
        &storage,
        &json!({"reason": "beforeDelete", "paths": ["dir"]}),
    );
    fs::remove_dir_all(workspace.root.join("dir")).unwrap();
    data(
        "history.record",
        json!({"workspaceRoot": workspace.root, "storageRoot": storage,
               "path": "a.txt", "reason": "saved"}),
    );
    let request = |directory: Value, deleted_only: bool| {
        data(
            "history.directoryEvents",
            json!({"workspaceRoot": workspace.root, "storageRoot": storage,
                   "directory": directory, "deletedOnly": deleted_only}),
        )
    };

    let all = request(Value::Null, false);
    assert_eq!(all["deletedPaths"], json!(["dir/sub/y.txt", "dir/x.txt"]));
    assert_eq!(all["truncated"], false);
    let events = all["events"].as_array().unwrap();
    assert_eq!(events.len(), 2, "{all}");
    let group = events
        .iter()
        .find(|event| event["batch"] == true)
        .expect("the deletion is one event");
    assert_eq!(group["id"], deletion["operationId"]);
    assert_eq!(group["reason"], "beforeDelete");
    let paths = group["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| (entry["relativePath"].clone(), entry["exists"].clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        vec![
            (json!("dir/sub/y.txt"), json!(false)),
            (json!("dir/x.txt"), json!(false))
        ]
    );

    let inside = request(json!("dir/sub"), false);
    assert_eq!(inside["deletedPaths"], json!(["dir/sub/y.txt"]));
    assert_eq!(inside["events"].as_array().unwrap().len(), 1);

    // A sibling whose name only starts with the directory's is not inside it.
    assert_eq!(request(json!("di"), false)["events"], json!([]));

    let deleted = request(Value::Null, true);
    assert_eq!(deleted["events"].as_array().unwrap().len(), 1, "{deleted}");
}

/// Reads one line Git prints in dir.
fn git_output(dir: &Path, arguments: &[&str]) -> String {
    let result = data("git.command", json!({"root": dir, "arguments": arguments}));
    assert_eq!(result["exitCode"], 0, "{arguments:?}: {result}");
    result["output"].as_str().unwrap().trim().to_string()
}

#[test]
fn snapshot_batches_leave_submodule_files_alone() {
    let workspace = Workspace::new();
    workspace.git(&["init", "-q", "-b", "main"]);
    workspace.git(&["config", "user.name", "Lithe Fixture"]);
    workspace.git(&["config", "user.email", "fixture@example.invalid"]);
    workspace.git(&["config", "commit.gpgSign", "false"]);
    workspace.git(&["config", "core.hooksPath", "disabled-fixture-hooks"]);
    workspace.write(&json!({"src/main.rs": "one\n"}));
    // An initialized submodule at deps/vendor: its own repository, recorded by the parent as a
    // gitlink at one commit and then at the next.
    let vendor = workspace.root.join("deps/vendor");
    fs::create_dir_all(&vendor).unwrap();
    let commit_vendor = |text: &str| {
        fs::write(vendor.join("a.txt"), text).unwrap();
        git_output(&vendor, &["add", "-A"]);
        git_output(&vendor, &["commit", "-qm", text]);
        git_output(&vendor, &["rev-parse", "HEAD"])
    };
    git_output(&vendor, &["init", "-q", "-b", "main"]);
    for setting in [
        ["user.name", "Lithe Fixture"],
        ["user.email", "fixture@example.invalid"],
        ["commit.gpgSign", "false"],
        ["core.hooksPath", "disabled-fixture-hooks"],
    ] {
        git_output(&vendor, &["config", setting[0], setting[1]]);
    }
    let first = commit_vendor("first\n");
    workspace.git(&["add", "src/main.rs"]);
    workspace.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{first},deps/vendor"),
    ]);
    workspace.git(&["commit", "-qm", "base"]);
    let second = commit_vendor("second\n");
    workspace.git(&[
        "update-index",
        "--cacheinfo",
        &format!("160000,{second},deps/vendor"),
    ]);
    workspace.git(&["commit", "-qm", "vendor"]);
    // A reset to base moves the submodule's commit back and overwrites the edit of main.rs.
    fs::write(workspace.root.join("src/main.rs"), "edited\n").unwrap();
    let storage = workspace.storage("submodule");
    let result = batch(
        &workspace,
        &storage,
        &json!({"reason": "beforeVcsReset",
                "vcs": {"target": "HEAD~1", "mergeBase": false, "workingChanges": true}}),
    );
    assert_eq!(
        json!(recorded_paths(&result)),
        json!(["src/main.rs"]),
        "{result}"
    );
}
