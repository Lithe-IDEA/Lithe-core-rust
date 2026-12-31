//! End-to-end `git.hooks`, `git.setHookEnabled`, and `noVerify` tests against real repositories.

use super::support::temporary_root;
use crate::execute_json;
use lithe_platform::fs::add_execute_bits;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Repository(PathBuf);

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repository {
    fn new(label: &str) -> Self {
        let repository = Self(temporary_root(label));
        fs::create_dir_all(&repository.0).unwrap();
        for arguments in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "Hooks Test"],
            &["config", "user.email", "hooks@example.invalid"],
            &["config", "commit.gpgSign", "false"],
        ] {
            repository.git(arguments);
        }
        repository
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .args(arguments)
            .current_dir(&self.0)
            .output()
            .expect("git should run");
        assert!(output.status.success(), "git {arguments:?}: {output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn call(&self, command: &str, mut payload: Value) -> Value {
        if payload.get("root").is_none() {
            payload["root"] = json!(self.0);
        }
        let request = json!({"id": "hooks", "command": command, "payload": payload});
        serde_json::from_str(&execute_json(&request.to_string())).unwrap()
    }

    fn write_hook(&self, relative_dir: &str, name: &str, script: &str) -> PathBuf {
        let dir = self.0.join(relative_dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, script).unwrap();
        add_execute_bits(&path).unwrap();
        path
    }
}

#[test]
fn hooks_list_toggle_and_no_verify_control_commit_execution() {
    let repo = Repository::new("git-hooks-toggle");
    fs::write(repo.0.join("file.txt"), "initial\n").unwrap();
    repo.git(&["add", "file.txt"]);
    repo.git(&["commit", "-q", "-m", "initial"]);

    repo.write_hook(
        ".git/hooks",
        "pre-commit",
        "#!/bin/sh\necho 'blocked by pre-commit hook' >&2\nexit 1\n",
    );

    let listed = repo.call("git.hooks", json!({}));
    assert_eq!(listed["ok"], true, "{listed}");
    assert_eq!(listed["data"]["source"], "default");
    assert_eq!(listed["data"]["editable"], true);
    let hooks = listed["data"]["hooks"].as_array().unwrap();
    let pre_commit = hooks
        .iter()
        .find(|entry| entry["name"] == "pre-commit")
        .expect("pre-commit should be listed");
    assert_eq!(pre_commit["status"], "active");
    assert_eq!(pre_commit["enabled"], true);
    assert_eq!(pre_commit["toggleable"], true);
    assert_eq!(pre_commit["standard"], true);

    // Enabled hook blocks a normal commit and surfaces stderr output.
    fs::write(repo.0.join("file.txt"), "change 1\n").unwrap();
    repo.git(&["add", "file.txt"]);
    let blocked = repo.call(
        "git.write",
        json!({"operation": "commit", "message": "blocked commit"}),
    );
    assert_eq!(blocked["ok"], true, "{blocked}");
    assert_ne!(blocked["data"]["exitCode"], 0);
    assert!(
        blocked["data"]["output"]
            .as_str()
            .unwrap_or_default()
            .contains("blocked by pre-commit hook"),
        "{blocked}"
    );

    // One-shot noVerify bypasses the failing hook.
    let bypassed = repo.call(
        "git.write",
        json!({"operation": "commit", "message": "bypassed commit", "noVerify": true}),
    );
    assert_eq!(bypassed["ok"], true, "{bypassed}");
    assert_eq!(bypassed["data"]["exitCode"], 0, "{bypassed}");

    // Selected-path commit also honors noVerify.
    fs::write(repo.0.join("file.txt"), "change 2\n").unwrap();
    let bypassed_selected = repo.call(
        "git.write",
        json!({
            "operation": "commit",
            "message": "bypassed selected",
            "paths": ["file.txt"],
            "noVerify": true
        }),
    );
    assert_eq!(bypassed_selected["ok"], true, "{bypassed_selected}");
    assert_eq!(
        bypassed_selected["data"]["exitCode"], 0,
        "{bypassed_selected}"
    );

    // Disabling the hook allows a regular commit without noVerify.
    let disabled = repo.call(
        "git.setHookEnabled",
        json!({"name": "pre-commit", "enabled": false}),
    );
    assert_eq!(disabled["ok"], true, "{disabled}");
    assert_eq!(disabled["data"]["enabled"], false);

    fs::write(repo.0.join("file.txt"), "change 3\n").unwrap();
    repo.git(&["add", "file.txt"]);
    let committed = repo.call(
        "git.write",
        json!({"operation": "commit", "message": "committed while disabled"}),
    );
    assert_eq!(committed["ok"], true, "{committed}");
    assert_eq!(committed["data"]["exitCode"], 0, "{committed}");

    // Re-enabling restores hook enforcement.
    let reenabled = repo.call(
        "git.setHookEnabled",
        json!({"name": "pre-commit", "enabled": true}),
    );
    assert_eq!(reenabled["ok"], true, "{reenabled}");
    assert_eq!(reenabled["data"]["enabled"], true);

    fs::write(repo.0.join("file.txt"), "change 4\n").unwrap();
    repo.git(&["add", "file.txt"]);
    let blocked_again = repo.call(
        "git.write",
        json!({"operation": "commit", "message": "blocked again"}),
    );
    assert_eq!(blocked_again["ok"], true, "{blocked_again}");
    assert_ne!(blocked_again["data"]["exitCode"], 0);
}

#[test]
fn custom_hooks_path_is_reported_read_only_and_never_mutated() {
    let repo = Repository::new("git-hooks-custom-path");
    let husky_hook = repo.write_hook(".husky", "pre-commit", "#!/bin/sh\nexit 0\n");
    repo.git(&["config", "core.hooksPath", ".husky"]);

    let listed = repo.call("git.hooks", json!({}));
    assert_eq!(listed["ok"], true, "{listed}");
    assert_eq!(listed["data"]["source"], "repositoryConfig");
    assert_eq!(listed["data"]["configuredPath"], ".husky");
    assert_eq!(listed["data"]["editable"], false);
    assert_eq!(listed["data"]["readOnlyReason"], "customHooksPath");

    let hooks = listed["data"]["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 1);
    assert_eq!(hooks[0]["name"], "pre-commit");
    assert_eq!(hooks[0]["toggleable"], false);

    let denied = repo.call(
        "git.setHookEnabled",
        json!({"name": "pre-commit", "enabled": false}),
    );
    assert_eq!(denied["ok"], false, "{denied}");
    assert_eq!(denied["error"]["code"], "invalid_request");
    assert!(
        husky_hook.exists(),
        "custom hook must not be renamed or removed"
    );
}

#[test]
fn no_verify_is_rejected_on_unsupported_write_operations_and_honored_on_push() {
    let repo = Repository::new("git-hooks-push");
    let remote = Repository(temporary_root("git-hooks-push-remote"));
    fs::create_dir_all(&remote.0).unwrap();
    let init_bare = Command::new("git")
        .args(["init", "-q", "--bare"])
        .current_dir(&remote.0)
        .output()
        .expect("bare git init");
    assert!(init_bare.status.success());

    fs::write(repo.0.join("readme.md"), "hello\n").unwrap();
    repo.git(&["add", "readme.md"]);
    repo.git(&["commit", "-q", "-m", "initial"]);
    repo.git(&["remote", "add", "origin", remote.0.to_str().unwrap()]);
    repo.write_hook(
        ".git/hooks",
        "pre-push",
        "#!/bin/sh\necho 'blocked by pre-push hook' >&2\nexit 1\n",
    );

    let rejected_op = repo.call(
        "git.write",
        json!({"operation": "stageAll", "noVerify": true}),
    );
    assert_eq!(rejected_op["ok"], false, "{rejected_op}");
    assert_eq!(rejected_op["error"]["code"], "invalid_request");

    let blocked_push = repo.call("git.write", json!({"operation": "push"}));
    assert_eq!(blocked_push["ok"], true, "{blocked_push}");
    assert_ne!(blocked_push["data"]["exitCode"], 0);

    let bypassed_push = repo.call("git.write", json!({"operation": "push", "noVerify": true}));
    assert_eq!(bypassed_push["ok"], true, "{bypassed_push}");
    assert_eq!(bypassed_push["data"]["exitCode"], 0, "{bypassed_push}");
}

#[test]
fn untrusted_workspace_blocks_git_hooks_inspection() {
    let repo = Repository::new("git-hooks-untrusted");
    let request = json!({
        "id": "untrusted-hooks",
        "command": "git.hooks",
        "gitExecution": {"projectCodeAllowed": false},
        "payload": {"root": repo.0}
    });
    let response: Value = serde_json::from_str(&execute_json(&request.to_string())).unwrap();
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(response["error"]["code"], "git_untrusted_workspace");
}

#[test]
fn ambiguous_hook_names_are_read_only_and_never_change_either_file() {
    let repo = Repository::new("git-hooks-conflict");
    let active = repo.write_hook(".git/hooks", "pre-commit", "#!/bin/sh\nexit 0\n");
    let disabled = repo.write_hook(
        ".git/hooks",
        "pre-commit.lithe-disabled",
        "#!/bin/sh\nexit 1\n",
    );
    let before = [fs::read(&active).unwrap(), fs::read(&disabled).unwrap()];
    let listed = repo.call("git.hooks", json!({}));
    let conflicting: Vec<_> = listed["data"]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["name"] == "pre-commit")
        .collect();
    assert_eq!(conflicting.len(), 2);
    for enabled in [true, false] {
        let response = repo.call(
            "git.setHookEnabled",
            json!({"name": "pre-commit", "enabled": enabled}),
        );
        assert_eq!(response["ok"], false, "{response}");
        assert_eq!(response["error"]["code"], "invalid_request");
    }
    assert!(conflicting.iter().all(|hook| hook["toggleable"] == false));
    assert_eq!(
        before,
        [fs::read(active).unwrap(), fs::read(disabled).unwrap()]
    );
    assert_eq!(listed, repo.call("git.hooks", json!({})));
}
