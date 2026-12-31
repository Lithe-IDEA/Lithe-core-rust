use super::support::{temporary_root, Cleanup};
use crate::execute_json;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn call(command: &str, payload: Value) -> Value {
    let request = json!({
        "id": format!("test-{command}"),
        "command": command,
        "timeoutMilliseconds": 10_000,
        "payload": payload,
    });
    serde_json::from_str(&execute_json(&request.to_string())).expect("Core response should be JSON")
}

fn require_git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git should be runnable");
    assert!(
        output.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_repo_with_remote(root: &Path, name: &str) -> (PathBuf, PathBuf) {
    let local = root.join(format!("{name}-local"));
    let remote = root.join(format!("{name}-remote.git"));
    fs::create_dir_all(&local).unwrap();
    fs::create_dir_all(&remote).unwrap();
    require_git(&remote, &["init", "--bare", "-q"]);
    require_git(&local, &["init", "-q", "-b", "main"]);
    require_git(&local, &["config", "user.name", "Lithe Fixture"]);
    require_git(&local, &["config", "user.email", "fixture@example.invalid"]);
    require_git(&local, &["config", "commit.gpgSign", "false"]);
    require_git(
        &local,
        &["config", "core.hooksPath", "disabled-fixture-hooks"],
    );
    fs::write(local.join("README.md"), "base\n").unwrap();
    require_git(&local, &["add", "README.md"]);
    require_git(&local, &["commit", "-qm", "base"]);
    require_git(
        &local,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    require_git(&local, &["push", "-q", "-u", "origin", "main"]);
    (local, remote)
}

fn commit_file(local: &Path, file: &str, content: &str, message: &str) -> String {
    fs::write(local.join(file), content).unwrap();
    require_git(local, &["add", file]);
    require_git(local, &["commit", "-qm", message]);
    require_git(local, &["rev-parse", "HEAD"])
}

fn assert_no_mutating_invocations(response: &Value) {
    assert_eq!(response["data"]["arguments"], json!([]), "{response}");
    let invocations = response["data"]["invocations"].as_array().unwrap();
    for invocation in invocations {
        let subcommand = invocation["arguments"]
            .get(0)
            .and_then(|arg| arg.as_str())
            .unwrap_or_default();
        assert!(
            !matches!(
                subcommand,
                "push" | "fetch" | "merge" | "rebase" | "switch" | "update-ref"
            ),
            "protected write must not invoke mutating git '{subcommand}': {response}"
        );
    }
}

#[test]
fn branch_protection_check_evaluates_valid_and_rejects_invalid_rules() {
    let response = call(
        "git.branchProtectionCheck",
        json!({
            "rules": [
                {
                    "pattern": "main",
                    "blockForcePush": true,
                    "blockDelete": true,
                    "blockDirectPush": false
                },
                {
                    "pattern": "release/*",
                    "blockForcePush": true
                },
                {
                    "pattern": "**",
                    "blockDelete": true,
                    "source": "remote"
                }
            ],
            "branches": ["main", "refs/heads/release/1.0", "feature/wip"]
        }),
    );
    assert_eq!(response["ok"], true, "{response}");
    let evals = response["data"]["evaluations"].as_array().unwrap();
    assert_eq!(evals.len(), 3);
    assert_eq!(
        evals[0],
        json!({
            "branch": "main",
            "blockForcePush": true,
            "blockDelete": true,
            "blockDirectPush": false,
            "matchedRules": [
                {
                    "pattern": "main",
                    "source": "local",
                    "blockForcePush": true,
                    "blockDelete": true,
                    "blockDirectPush": false
                },
                {
                    "pattern": "**",
                    "source": "remote",
                    "blockForcePush": false,
                    "blockDelete": true,
                    "blockDirectPush": false
                }
            ]
        })
    );
    assert_eq!(
        evals[1],
        json!({
            "branch": "release/1.0",
            "blockForcePush": true,
            "blockDelete": true,
            "blockDirectPush": false,
            "matchedRules": [
                {
                    "pattern": "release/*",
                    "source": "local",
                    "blockForcePush": true,
                    "blockDelete": false,
                    "blockDirectPush": false
                },
                {
                    "pattern": "**",
                    "source": "remote",
                    "blockForcePush": false,
                    "blockDelete": true,
                    "blockDirectPush": false
                }
            ]
        })
    );
    assert_eq!(evals[2]["branch"], "feature/wip");

    // Unmatched branches still return an evaluation with all false and empty matchedRules.
    let unmatched = call(
        "git.branchProtectionCheck",
        json!({
            "rules": [{ "pattern": "main", "blockDelete": true }],
            "branches": ["feature/a", "main"]
        }),
    );
    assert_eq!(unmatched["ok"], true, "{unmatched}");
    assert_eq!(
        unmatched["data"]["evaluations"][0],
        json!({
            "branch": "feature/a",
            "blockForcePush": false,
            "blockDelete": false,
            "blockDirectPush": false,
            "matchedRules": []
        })
    );

    // Invalid pattern and unknown fields are rejected as invalid_request.
    for payload in [
        json!({ "rules": [{ "pattern": "a..b", "blockDelete": true }], "branches": [] }),
        json!({ "rules": [{ "pattern": "/main", "blockDelete": true }], "branches": ["main"] }),
        json!({ "rules": [], "branches": [], "unexpectedField": true }),
    ] {
        let invalid = call("git.branchProtectionCheck", payload.clone());
        assert_eq!(invalid["ok"], false, "{payload}");
        assert_eq!(invalid["error"]["code"], "invalid_request", "{invalid}");
    }
}

#[test]
fn push_preview_and_workspace_push_preview_evaluate_rules_and_per_repo_overrides() {
    let temp = Cleanup(temporary_root("branch-protection-preview"));
    let (repo_main, _) = init_repo_with_remote(&temp.0, "repo-main");
    let (repo_release, _) = init_repo_with_remote(&temp.0, "repo-release");
    let (repo_feature, _) = init_repo_with_remote(&temp.0, "repo-feature");

    commit_file(&repo_main, "a.txt", "a\n", "ahead on main");

    require_git(&repo_release, &["switch", "-qc", "release/1.0"]);
    commit_file(&repo_release, "r.txt", "r\n", "ahead on release");

    require_git(&repo_feature, &["switch", "-qc", "feature/topic"]);
    commit_file(&repo_feature, "f.txt", "f\n", "ahead on feature");

    // Legacy pushPreview without rules omits branchProtection field.
    let legacy = call("git.pushPreview", json!({ "root": repo_main }));
    assert_eq!(legacy["ok"], true, "{legacy}");
    assert!(legacy["data"].get("branchProtection").is_none(), "{legacy}");

    // pushPreview with rules matching target.remote_branch includes branchProtection.
    let matched = call(
        "git.pushPreview",
        json!({
            "root": repo_main,
            "branchProtectionRules": [
                { "pattern": "main", "blockForcePush": true, "blockDirectPush": true }
            ]
        }),
    );
    assert_eq!(matched["ok"], true, "{matched}");
    assert_eq!(
        matched["data"]["branchProtection"],
        json!({
            "branch": "main",
            "blockForcePush": true,
            "blockDelete": false,
            "blockDirectPush": true,
            "matchedRules": [{
                "pattern": "main",
                "source": "local",
                "blockForcePush": true,
                "blockDelete": false,
                "blockDirectPush": true
            }]
        })
    );

    // Unmatched pushPreview omits branchProtection.
    let unmatched = call(
        "git.pushPreview",
        json!({
            "root": repo_feature,
            "branchProtectionRules": [
                { "pattern": "main", "blockDirectPush": true }
            ]
        }),
    );
    assert_eq!(unmatched["ok"], true, "{unmatched}");
    assert!(
        unmatched["data"].get("branchProtection").is_none(),
        "{unmatched}"
    );

    // workspacePushPreview applies global rules and per-repo overrides (including empty [] clearing globals).
    let workspace = call(
        "git.workspacePushPreview",
        json!({
            "repositories": [
                { "id": "main-repo", "root": repo_main },
                { "id": "release-repo", "root": repo_release },
                { "id": "feature-repo", "root": repo_feature }
            ],
            "branchProtectionRules": [
                { "pattern": "main", "blockForcePush": true, "blockDirectPush": true }
            ],
            "repositoryBranchProtectionRules": {
                "main-repo": [],
                "release-repo": [
                    { "pattern": "release/*", "blockForcePush": true, "blockDelete": true }
                ]
            }
        }),
    );
    assert_eq!(workspace["ok"], true, "{workspace}");
    let repos = workspace["data"]["repositories"].as_array().unwrap();
    // main-repo override `[]` clears global rule.
    assert!(
        repos[0]["preview"].get("branchProtection").is_none(),
        "{workspace}"
    );
    // release-repo gets its override rule.
    assert_eq!(
        repos[1]["preview"]["branchProtection"]["branch"],
        "release/1.0"
    );
    assert_eq!(
        repos[1]["preview"]["branchProtection"]["blockForcePush"],
        true
    );
    assert_eq!(repos[1]["preview"]["branchProtection"]["blockDelete"], true);
    // feature-repo falls back to global rules (unmatched -> omitted).
    assert!(
        repos[2]["preview"].get("branchProtection").is_none(),
        "{workspace}"
    );

    // Unknown repo ID or invalid pattern in workspacePushPreview is rejected up front.
    let unknown_repo = call(
        "git.workspacePushPreview",
        json!({
            "repositories": [{ "id": "main-repo", "root": repo_main }],
            "repositoryBranchProtectionRules": {
                "missing": [{ "pattern": "main", "blockDelete": true }]
            }
        }),
    );
    assert_eq!(unknown_repo["ok"], false);
    assert_eq!(unknown_repo["error"]["code"], "invalid_request");

    let invalid_rule = call(
        "git.workspacePushPreview",
        json!({
            "repositories": [{ "id": "main-repo", "root": repo_main }],
            "repositoryBranchProtectionRules": {
                "main-repo": [{ "pattern": "bad//pattern", "blockDelete": true }]
            }
        }),
    );
    assert_eq!(invalid_rule["ok"], false);
    assert_eq!(invalid_rule["error"]["code"], "invalid_request");
}

#[test]
fn git_write_blocks_all_five_protected_paths_without_mutating_repository() {
    let temp = Cleanup(temporary_root("branch-protection-write"));
    let (local, remote) = init_repo_with_remote(&temp.0, "repo");

    // 1. Direct push (`push` with force=false)
    let base_remote_main = require_git(&remote, &["rev-parse", "refs/heads/main"]);
    let ahead = commit_file(&local, "one.txt", "one\n", "ahead commit");

    // Force-push-only rule allows normal push.
    let blocked_force_only_check = call(
        "git.write",
        json!({
            "root": local,
            "operation": "push",
            "branchProtectionRules": [
                { "pattern": "main", "blockForcePush": true, "blockDelete": true, "blockDirectPush": false }
            ]
        }),
    );
    assert_eq!(
        blocked_force_only_check["ok"], true,
        "{blocked_force_only_check}"
    );
    assert_eq!(
        blocked_force_only_check["data"]["exitCode"], 0,
        "{blocked_force_only_check}"
    );
    assert_eq!(
        require_git(&remote, &["rev-parse", "refs/heads/main"]),
        ahead
    );

    // Skipping Git hooks must still enforce direct-push protection before touching the remote.
    let ahead2 = commit_file(&local, "two.txt", "two\n", "second commit");
    let blocked_direct = call(
        "git.write",
        json!({
            "root": local,
            "operation": "push",
            "noVerify": true,
            "branchProtectionRules": [
                { "pattern": "main", "blockDirectPush": true }
            ]
        }),
    );
    assert_eq!(blocked_direct["ok"], true, "{blocked_direct}");
    assert_eq!(blocked_direct["data"]["exitCode"], 1);
    assert_no_mutating_invocations(&blocked_direct);
    assert_eq!(
        blocked_direct["data"]["operationError"]["code"],
        "git_branch_protected"
    );
    assert_eq!(
        blocked_direct["data"]["branchProtection"]["action"],
        "directPush"
    );
    assert_eq!(blocked_direct["data"]["branchProtection"]["branch"], "main");
    assert_eq!(
        require_git(&remote, &["rev-parse", "refs/heads/main"]),
        ahead
    );

    // 2. Force push (`push` with force=true)
    // Blocked by blockForcePush -> action: forcePush
    let blocked_force = call(
        "git.write",
        json!({
            "root": local,
            "operation": "push",
            "force": true,
            "branchProtectionRules": [
                { "pattern": "main", "blockForcePush": true }
            ]
        }),
    );
    assert_eq!(blocked_force["ok"], true, "{blocked_force}");
    assert_eq!(blocked_force["data"]["exitCode"], 1);
    assert_no_mutating_invocations(&blocked_force);
    assert_eq!(
        blocked_force["data"]["operationError"]["code"],
        "git_branch_protected"
    );
    assert_eq!(
        blocked_force["data"]["branchProtection"]["action"],
        "forcePush"
    );
    assert_eq!(
        require_git(&remote, &["rev-parse", "refs/heads/main"]),
        ahead
    );

    // Force push is also blocked by blockDirectPush alone -> action: directPush
    let blocked_force_by_direct = call(
        "git.write",
        json!({
            "root": local,
            "operation": "push",
            "force": true,
            "branchProtectionRules": [
                { "pattern": "main", "blockDirectPush": true }
            ]
        }),
    );
    assert_eq!(
        blocked_force_by_direct["data"]["operationError"]["code"],
        "git_branch_protected"
    );
    assert_eq!(
        blocked_force_by_direct["data"]["branchProtection"]["action"],
        "directPush"
    );
    assert_eq!(
        require_git(&remote, &["rev-parse", "refs/heads/main"]),
        ahead
    );

    // 3. `pushUpdate` (merge and rebase) must block BEFORE fetching or integrating.
    let other = temp.0.join("other-clone");
    require_git(
        &temp.0,
        &[
            "clone",
            "-q",
            "-b",
            "main",
            remote.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    require_git(&other, &["config", "user.name", "Other"]);
    require_git(&other, &["config", "user.email", "other@example.invalid"]);
    let remote_new = commit_file(&other, "remote.txt", "remote\n", "remote diverged");
    require_git(&other, &["push", "-q", "origin", "main"]);
    let tracking_before = require_git(&local, &["rev-parse", "refs/remotes/origin/main"]);
    assert_eq!(tracking_before, ahead);
    assert_ne!(remote_new, ahead);

    for mode in ["merge", "rebase"] {
        let blocked_update = call(
            "git.write",
            json!({
                "root": local,
                "operation": "pushUpdate",
                "mode": mode,
                "gitReference": {
                    "fullName": "refs/heads/main",
                    "shortName": "main",
                    "kind": "local"
                },
                "branchProtectionRules": [
                    { "pattern": "main", "blockDirectPush": true }
                ]
            }),
        );
        assert_eq!(blocked_update["ok"], true, "{mode}: {blocked_update}");
        assert_eq!(blocked_update["data"]["exitCode"], 1, "{mode}");
        assert_no_mutating_invocations(&blocked_update);
        assert_eq!(
            blocked_update["data"]["operationError"]["code"], "git_branch_protected",
            "{mode}"
        );
        assert_eq!(
            blocked_update["data"]["branchProtection"]["action"], "directPush",
            "{mode}"
        );
        assert_eq!(
            require_git(&local, &["rev-parse", "HEAD"]),
            ahead2,
            "local HEAD must not be modified by {mode}"
        );
        assert_eq!(
            require_git(&local, &["rev-parse", "refs/remotes/origin/main"]),
            tracking_before,
            "pushUpdate must not fetch when blocked ({mode})"
        );
        assert_eq!(
            require_git(&remote, &["rev-parse", "refs/heads/main"]),
            remote_new,
            "remote main must stay untouched ({mode})"
        );
    }

    // 4. `publishBranch` from detached HEAD must block BEFORE switching or pushing.
    require_git(&local, &["switch", "-q", "--detach", &base_remote_main]);
    let detached_head = require_git(&local, &["rev-parse", "HEAD"]);
    let blocked_publish = call(
        "git.write",
        json!({
            "root": local,
            "operation": "publishBranch",
            "name": "release/2.0",
            "branchProtectionRules": [
                { "pattern": "release/*", "blockDirectPush": true }
            ]
        }),
    );
    assert_eq!(blocked_publish["ok"], true, "{blocked_publish}");
    assert_eq!(blocked_publish["data"]["exitCode"], 1);
    assert_no_mutating_invocations(&blocked_publish);
    assert_eq!(
        blocked_publish["data"]["operationError"]["code"],
        "git_branch_protected"
    );
    assert_eq!(
        blocked_publish["data"]["branchProtection"]["action"],
        "directPush"
    );
    assert_eq!(
        blocked_publish["data"]["branchProtection"]["branch"],
        "release/2.0"
    );
    assert!(
        require_git(&local, &["branch", "--list", "release/2.0"]).is_empty(),
        "publishBranch must not create local branch when protected"
    );
    assert!(
        require_git(&remote, &["branch", "--list", "release/2.0"]).is_empty(),
        "publishBranch must not create remote branch when protected"
    );
    assert_eq!(require_git(&local, &["rev-parse", "HEAD"]), detached_head);

    // 5. `deleteBranch` (both normal -d and forced -D) must block without deleting local branch.
    require_git(&local, &["switch", "-q", "main"]);
    require_git(&local, &["switch", "-qc", "protected/topic"]);
    let topic_tip = commit_file(&local, "topic.txt", "topic\n", "topic commit");
    require_git(&local, &["switch", "-q", "main"]);

    for (force, expected_target) in [(false, Value::Null), (true, json!(topic_tip))] {
        let blocked_delete = call(
            "git.write",
            json!({
                "root": local,
                "operation": "deleteBranch",
                "gitReference": {
                    "fullName": "refs/heads/protected/topic",
                    "shortName": "protected/topic",
                    "kind": "local"
                },
                "force": force,
                "expectedTarget": expected_target,
                "branchProtectionRules": [
                    { "pattern": "protected/**", "blockDelete": true }
                ]
            }),
        );
        assert_eq!(
            blocked_delete["ok"], true,
            "force={force}: {blocked_delete}"
        );
        assert_eq!(blocked_delete["data"]["exitCode"], 1);
        assert_no_mutating_invocations(&blocked_delete);
        assert_eq!(
            blocked_delete["data"]["operationError"]["code"],
            "git_branch_protected"
        );
        assert_eq!(
            blocked_delete["data"]["branchProtection"]["action"],
            "deleteLocal"
        );
        assert_eq!(
            blocked_delete["data"]["branchProtection"]["branch"],
            "protected/topic"
        );
        assert_eq!(
            require_git(&local, &["rev-parse", "refs/heads/protected/topic"]),
            topic_tip
        );
    }

    // 6. `deleteRemoteBranch` must block without deleting remote branch.
    require_git(&local, &["push", "-q", "origin", "protected/topic"]);
    let blocked_remote_delete = call(
        "git.write",
        json!({
            "root": local,
            "operation": "deleteRemoteBranch",
            "gitReference": {
                "fullName": "refs/remotes/origin/protected/topic",
                "shortName": "origin/protected/topic",
                "kind": "remote"
            },
            "branchProtectionRules": [
                { "pattern": "protected/**", "blockDelete": true }
            ]
        }),
    );
    assert_eq!(blocked_remote_delete["ok"], true, "{blocked_remote_delete}");
    assert_eq!(blocked_remote_delete["data"]["exitCode"], 1);
    assert_no_mutating_invocations(&blocked_remote_delete);
    assert_eq!(
        blocked_remote_delete["data"]["operationError"]["code"],
        "git_branch_protected"
    );
    assert_eq!(
        blocked_remote_delete["data"]["branchProtection"]["action"],
        "deleteRemote"
    );
    assert_eq!(
        blocked_remote_delete["data"]["branchProtection"]["branch"],
        "protected/topic"
    );
    assert_eq!(
        require_git(&remote, &["rev-parse", "refs/heads/protected/topic"]),
        topic_tip
    );

    // 7. Backward compatibility: omitting branchProtectionRules allows deleteRemoteBranch & deleteBranch as before.
    let allowed_remote_delete = call(
        "git.write",
        json!({
            "root": local,
            "operation": "deleteRemoteBranch",
            "gitReference": {
                "fullName": "refs/remotes/origin/protected/topic",
                "shortName": "origin/protected/topic",
                "kind": "remote"
            }
        }),
    );
    assert_eq!(allowed_remote_delete["ok"], true, "{allowed_remote_delete}");
    assert_eq!(allowed_remote_delete["data"]["exitCode"], 0);
    assert!(
        allowed_remote_delete["data"]
            .get("branchProtection")
            .is_none(),
        "{allowed_remote_delete}"
    );
    assert!(require_git(&remote, &["branch", "--list", "protected/topic"]).is_empty());

    let allowed_local_delete = call(
        "git.write",
        json!({
            "root": local,
            "operation": "deleteBranch",
            "gitReference": {
                "fullName": "refs/heads/protected/topic",
                "shortName": "protected/topic",
                "kind": "local"
            },
            "force": true,
            "expectedTarget": topic_tip
        }),
    );
    assert_eq!(allowed_local_delete["ok"], true, "{allowed_local_delete}");
    assert_eq!(allowed_local_delete["data"]["exitCode"], 0);
    assert!(
        allowed_local_delete["data"]
            .get("branchProtection")
            .is_none(),
        "{allowed_local_delete}"
    );
    assert!(require_git(&local, &["branch", "--list", "protected/topic"]).is_empty());
}

#[test]
fn git_write_rejects_invalid_branch_protection_rules_before_running_git() {
    let temp = Cleanup(temporary_root("branch-protection-write-invalid"));
    let (local, _remote) = init_repo_with_remote(&temp.0, "bp-write-invalid");
    let assert_invalid_pattern = |response: &Value| {
        assert_eq!(response["ok"], false, "{response}");
        assert_eq!(response["error"]["code"], "invalid_request", "{response}");
        let message = response["error"]["message"].as_str().unwrap_or("");
        assert!(
            message.contains("Branch protection pattern"),
            "expected branch protection validation error before Git execution, got: {response}"
        );
    };

    // Current-branch deleteBranch must reject invalid rules before resolving refs or current branch.
    let invalid_delete = call(
        "git.write",
        json!({
            "root": local,
            "operation": "deleteBranch",
            "gitReference": {
                "fullName": "refs/heads/main",
                "shortName": "main",
                "kind": "local"
            },
            "branchProtectionRules": [
                { "pattern": "../escape", "blockDelete": true }
            ]
        }),
    );
    assert_invalid_pattern(&invalid_delete);

    // Nonexistent remote ref deleteRemoteBranch must fail on invalid rules before running Git.
    let invalid_remote_delete = call(
        "git.write",
        json!({
            "root": local,
            "operation": "deleteRemoteBranch",
            "gitReference": {
                "fullName": "refs/remotes/origin/missing",
                "shortName": "origin/missing",
                "kind": "remote"
            },
            "branchProtectionRules": [
                { "pattern": "/leading", "blockDelete": true }
            ]
        }),
    );
    assert_invalid_pattern(&invalid_remote_delete);

    // Detached HEAD push and invalid publishBranch name must fail on invalid rules before running Git.
    require_git(&local, &["checkout", "-q", "--detach", "HEAD"]);
    let invalid_push = call(
        "git.write",
        json!({
            "root": local,
            "operation": "push",
            "branchProtectionRules": [
                { "pattern": "bad pattern", "blockDirectPush": true }
            ]
        }),
    );
    assert_invalid_pattern(&invalid_push);

    let invalid_publish = call(
        "git.write",
        json!({
            "root": local,
            "operation": "publishBranch",
            "name": "not..valid",
            "branchProtectionRules": [
                { "pattern": "release//1", "blockDirectPush": true }
            ]
        }),
    );
    assert_invalid_pattern(&invalid_publish);

    // Even a missing root directory fails on invalid rules before root validation or spawning Git.
    let missing_root = temp.0.join("does-not-exist");
    let invalid_missing_root = call(
        "git.write",
        json!({
            "root": missing_root,
            "operation": "pushUpdate",
            "branchProtectionRules": [
                { "pattern": "", "blockDirectPush": true }
            ]
        }),
    );
    assert_invalid_pattern(&invalid_missing_root);
}

#[test]
fn branch_protection_settings_preserve_absence_and_empty_overrides() {
    let defaults = call(
        "git.branchProtectionCheck",
        json!({"branches": ["main", "master"]}),
    );
    assert_eq!(defaults["ok"], true, "{defaults}");
    let rules = defaults["data"]["effectiveRules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    for branch in defaults["data"]["evaluations"].as_array().unwrap() {
        assert_eq!(branch["blockForcePush"], true);
        assert_eq!(branch["blockDelete"], true);
        assert_eq!(branch["blockDirectPush"], false);
    }
    for payload in [
        json!({"rules": []}),
        json!({"repositoryRules": []}),
        json!({"rules": rules, "repositoryRules": []}),
    ] {
        let empty = call("git.branchProtectionCheck", payload);
        assert_eq!(empty["data"]["effectiveRules"], json!([]), "{empty}");
    }
    let custom = call(
        "git.branchProtectionCheck",
        json!({
            "rules": rules, "repositoryRules": [{"pattern": "stable", "blockDelete": true}],
            "branches": ["main", "stable"]
        }),
    );
    assert_eq!(custom["data"]["evaluations"][0]["blockDelete"], false);
    assert_eq!(custom["data"]["evaluations"][1]["blockDelete"], true);
}

#[test]
fn branch_protection_draft_reports_structured_input_issues_without_mutating_rules() {
    for (pattern, issue) in [
        ("", "empty"),
        ("a b", "whitespace"),
        ("bad//name", "slashes"),
        ("release/..", "slashes"),
        (&"长".repeat(257), "tooLong"),
    ] {
        let preview = call(
            "git.branchProtectionCheck",
            json!({"rules": [], "candidatePattern": pattern}),
        );
        assert_eq!(preview["data"]["inputIssue"], issue, "{preview}");
        assert_eq!(preview["data"]["effectiveRules"], json!([]));
    }
    let rules: Vec<_> = (0..256)
        .map(|i| json!({"pattern": format!("topic/{i}")}))
        .collect();
    for (pattern, issue) in [("extra", json!("tooMany")), ("topic/15", Value::Null)] {
        let preview = call(
            "git.branchProtectionCheck",
            json!({"rules": rules, "candidatePattern": pattern}),
        );
        assert_eq!(preview["ok"], true);
        assert_eq!(preview["data"]["inputIssue"], issue);
    }
}
