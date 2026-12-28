use lithe_core::execute_json;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);

struct GitFixture {
    root: PathBuf,
}

impl GitFixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be valid")
            .as_nanos();
        let fixture_id = NEXT_FIXTURE_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "lithe-git-push-{}-{nonce}-{fixture_id}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("Git fixture root should be creatable");
        Self { root }
    }
}

impl Drop for GitFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn git(directory: &Path, arguments: &[&str]) -> Output {
    Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()
        .expect("git should be available")
}

fn require_git(directory: &Path, arguments: &[&str]) {
    let output = git(directory, arguments);
    assert!(
        output.status.success(),
        "git {} failed: {}",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn core(command: &str, root: &Path, payload: Value) -> Value {
    let mut payload = payload.as_object().cloned().unwrap_or_default();
    payload.insert("root".into(), json!(root));
    let request = json!({
        "id": format!("test-{command}"),
        "command": command,
        "payload": payload
    });
    serde_json::from_str(&execute_json(
        &serde_json::to_string(&request).expect("Core request should encode"),
    ))
    .expect("Core response should be JSON")
}

fn initialize_repository(fixture: &GitFixture) -> (PathBuf, PathBuf) {
    let remote = fixture.root.join("remote.git");
    let repository = fixture.root.join("repository");
    fs::create_dir_all(&remote).expect("remote should be creatable");
    fs::create_dir_all(&repository).expect("repository should be creatable");
    require_git(&remote, &["init", "--bare", "-q"]);
    require_git(&repository, &["init", "-q"]);
    require_git(&repository, &["config", "user.email", "tests@lithe.local"]);
    require_git(&repository, &["config", "user.name", "Lithe Tests"]);
    fs::write(repository.join("tracked.txt"), "initial\n")
        .expect("tracked fixture should be writable");
    require_git(&repository, &["add", "tracked.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "initial"]);
    require_git(&repository, &["branch", "-M", "main"]);
    let remote_path = remote.to_string_lossy().into_owned();
    require_git(&repository, &["remote", "add", "origin", &remote_path]);
    require_git(&repository, &["push", "-q", "-u", "origin", "main"]);
    (repository, remote)
}

fn add_bare_remote(fixture: &GitFixture, repository: &Path, name: &str) -> PathBuf {
    let remote = fixture.root.join(format!("{}.git", name.replace('/', "-")));
    fs::create_dir_all(&remote).expect("additional remote should be creatable");
    require_git(&remote, &["init", "--bare", "-q"]);
    let remote_path = remote.to_string_lossy().into_owned();
    require_git(repository, &["remote", "add", name, &remote_path]);
    remote
}

fn push_expectation(preview: &Value) -> Value {
    json!({
        "localBranch": preview["data"]["localBranch"],
        "localHead": preview["data"]["localHead"],
        "remote": preview["data"]["remote"],
        "remoteBranch": preview["data"]["remoteBranch"],
        "targetKind": preview["data"]["targetKind"],
        "remoteTrackingOid": preview["data"]["remoteTrackingOid"],
        "tags": preview["data"]["tags"],
    })
}

/// The same payload without `targetKind`, shaped like a caller that predates it.
fn legacy_push_expectation(preview: &Value) -> Value {
    json!({
        "localBranch": preview["data"]["localBranch"],
        "localHead": preview["data"]["localHead"],
        "remote": preview["data"]["remote"],
        "remoteBranch": preview["data"]["remoteBranch"],
        "remoteTrackingOid": preview["data"]["remoteTrackingOid"],
        "tags": preview["data"]["tags"],
    })
}

/// Issue #1272: `targetKind` is an additive review field. A caller that omits it
/// must keep pushing exactly as before — treating the omission as a mismatch would
/// turn every reviewed push from an un-upgraded client into a stale-preview error.
#[test]
fn reviewed_push_without_target_kind_keeps_working() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    fs::write(repository.join("tracked.txt"), "initial\nsecond\n")
        .expect("fixture should be writable");
    require_git(&repository, &["commit", "-q", "-am", "second"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");

    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "expectedPush": legacy_push_expectation(&preview)
        }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert!(
        pushed["data"]["operationError"].is_null(),
        "omitting targetKind must not mark the preview stale: {pushed}"
    );
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
}

/// Issue #1272: an explicit but wrong `targetKind` is still a real mismatch, so the
/// compatibility allowance above must not weaken the review check.
#[test]
fn reviewed_push_with_a_wrong_target_kind_is_rejected() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    fs::write(repository.join("tracked.txt"), "initial\nsecond\n")
        .expect("fixture should be writable");
    require_git(&repository, &["commit", "-q", "-am", "second"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["data"]["targetKind"], "tracking");
    let mut expectation = push_expectation(&preview);
    expectation["targetKind"] = json!("divergent");

    let pushed = core(
        "git.write",
        &repository,
        json!({ "operation": "push", "expectedPush": expectation }),
    );
    assert_eq!(
        pushed["data"]["operationError"]["code"], "invalid_request",
        "a wrong targetKind must be rejected: {pushed}"
    );
    assert!(
        pushed["data"]["operationError"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("stale")),
        "the rejection must report a stale preview: {pushed}"
    );
}

#[test]
fn push_preview_and_write_share_destination_and_safe_options() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    fs::write(repository.join("tracked.txt"), "initial\nsecond\n")
        .expect("tracked fixture should be writable");
    require_git(&repository, &["commit", "-q", "-am", "second"]);
    require_git(&repository, &["tag", "-a", "v1", "-m", "version one"]);

    let preview = core(
        "git.pushPreview",
        &repository,
        json!({ "pushTags": "reachable" }),
    );
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["localBranch"], "main");
    assert_eq!(preview["data"]["remote"], "origin");
    assert_eq!(preview["data"]["remoteBranch"], "main");
    assert_eq!(preview["data"]["upstream"], "origin/main");
    assert_eq!(
        preview["data"]["localHead"],
        String::from_utf8_lossy(&git(&repository, &["rev-parse", "HEAD"]).stdout).trim()
    );
    assert_eq!(
        preview["data"]["remoteTrackingOid"],
        String::from_utf8_lossy(&git(&repository, &["rev-parse", "origin/main"]).stdout).trim()
    );
    assert_eq!(preview["data"]["commits"].as_array().map(Vec::len), Some(1));
    assert_eq!(preview["data"]["commits"][0]["subject"], "second");

    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "expectedPush": push_expectation(&preview),
            "force": true,
            "pushTags": "reachable"
        }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    let arguments = pushed["data"]["arguments"]
        .as_array()
        .expect("push arguments should be present")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    assert!(arguments
        .iter()
        .any(|argument| argument.starts_with("--force-with-lease=refs/heads/main:")));
    assert!(!arguments.contains(&"--force"));
    assert!(!arguments.contains(&"--follow-tags"));
    let reviewed_refspec = format!(
        "{}:refs/heads/main",
        preview["data"]["localHead"]
            .as_str()
            .expect("preview should contain the local head")
    );
    assert!(arguments.contains(&reviewed_refspec.as_str()));
    let reviewed_tag_refspec = format!(
        "{}:{}",
        preview["data"]["tags"][0]["objectId"]
            .as_str()
            .expect("preview should contain the tag object"),
        preview["data"]["tags"][0]["fullName"]
            .as_str()
            .expect("preview should contain the tag reference")
    );
    assert!(arguments.contains(&reviewed_tag_refspec.as_str()));

    let local_head = git(&repository, &["rev-parse", "HEAD"]);
    let remote_head = git(&remote, &["rev-parse", "refs/heads/main"]);
    assert_eq!(local_head.stdout, remote_head.stdout);
    require_git(&remote, &["show-ref", "--verify", "refs/tags/v1"]);
}

#[test]
fn push_rejects_a_preview_after_the_local_head_changes() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    let remote_before = git(&remote, &["rev-parse", "refs/heads/main"]).stdout;

    fs::write(repository.join("after-preview.txt"), "changed\n")
        .expect("fixture should be writable");
    require_git(&repository, &["add", "after-preview.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "after preview"]);

    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "expectedPush": push_expectation(&preview)
        }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(
        pushed["data"]["operationError"]["message"],
        "Git push preview is stale; refresh and try again."
    );
    assert!(!pushed["data"]["invocations"]
        .as_array()
        .expect("invocations should be present")
        .iter()
        .any(|invocation| invocation["arguments"][0] == "push"));
    assert_eq!(
        git(&remote, &["rev-parse", "refs/heads/main"]).stdout,
        remote_before
    );
}

#[test]
fn push_rejects_a_preview_after_the_configured_destination_changes() {
    let fixture = GitFixture::new();
    let (repository, origin) = initialize_repository(&fixture);
    let fork = add_bare_remote(&fixture, &repository, "fork");
    fs::write(repository.join("destination.txt"), "changed\n").expect("fixture should be writable");
    require_git(&repository, &["add", "destination.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "destination change"]);
    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["data"]["remote"], "origin");

    require_git(&repository, &["config", "branch.main.pushRemote", "fork"]);
    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "expectedPush": push_expectation(&preview)
        }),
    );

    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(
        pushed["data"]["operationError"]["message"],
        "Git push preview is stale; refresh and try again."
    );
    assert!(!pushed["data"]["invocations"]
        .as_array()
        .expect("invocations should be present")
        .iter()
        .any(|invocation| invocation["arguments"][0] == "push"));
    assert_ne!(
        git(&origin, &["rev-parse", "refs/heads/main"]).stdout,
        git(&repository, &["rev-parse", "HEAD"]).stdout
    );
    assert!(!git(&fork, &["show-ref", "--verify", "refs/heads/main"])
        .status
        .success());
}

#[test]
fn reviewed_push_uses_default_remote_and_sets_upstream_when_missing() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    require_git(&repository, &["switch", "-q", "-c", "feature"]);
    fs::write(repository.join("local.txt"), "local\n").expect("local fixture should be writable");
    require_git(&repository, &["add", "local.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "local only"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["remote"], "origin");
    assert_eq!(preview["data"]["remoteBranch"], "feature");
    assert!(preview["data"]["upstream"].is_null());
    assert_eq!(preview["data"]["commits"].as_array().map(Vec::len), Some(1));
    assert_eq!(preview["data"]["commits"][0]["subject"], "local only");

    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "expectedPush": push_expectation(&preview)
        }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
    assert_eq!(
        String::from_utf8_lossy(
            &git(&repository, &["rev-parse", "--abbrev-ref", "@{upstream}"]).stdout
        )
        .trim(),
        "origin/feature"
    );
}

#[test]
fn unreviewed_push_without_upstream_configures_tracking_once() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    require_git(&repository, &["switch", "-q", "-c", "feature"]);
    fs::write(repository.join("local.txt"), "local\n").expect("local fixture should be writable");
    require_git(&repository, &["add", "local.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "local only"]);

    let pushed = core("git.write", &repository, json!({ "operation": "push" }));
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
    assert!(pushed["data"]["warnings"]
        .as_array()
        .is_none_or(Vec::is_empty));

    let invocations = pushed["data"]["invocations"]
        .as_array()
        .expect("push invocations should be present");
    let push_invocations = invocations
        .iter()
        .filter(|invocation| invocation["arguments"][0] == "push")
        .collect::<Vec<_>>();
    assert_eq!(push_invocations.len(), 1, "response: {pushed}");
    assert!(!push_invocations[0]["arguments"]
        .as_array()
        .expect("push arguments should be present")
        .iter()
        .any(|argument| argument == "--set-upstream"));

    let remote_configuration_count = invocations
        .iter()
        .filter(|invocation| {
            invocation["arguments"]
                == json!([
                    "config",
                    "--local",
                    "--replace-all",
                    "branch.feature.remote",
                    "origin"
                ])
        })
        .count();
    let merge_configuration_count = invocations
        .iter()
        .filter(|invocation| {
            invocation["arguments"]
                == json!([
                    "config",
                    "--local",
                    "--replace-all",
                    "branch.feature.merge",
                    "refs/heads/feature"
                ])
        })
        .count();
    assert_eq!(remote_configuration_count, 1, "response: {pushed}");
    assert_eq!(merge_configuration_count, 1, "response: {pushed}");
    assert_eq!(
        String::from_utf8_lossy(
            &git(&repository, &["rev-parse", "--abbrev-ref", "@{upstream}"]).stdout
        )
        .trim(),
        "origin/feature"
    );
}

#[test]
fn push_preview_preserves_a_configured_remote_name_with_slashes() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    require_git(&repository, &["remote", "rename", "origin", "team/origin"]);
    fs::write(repository.join("nested-remote.txt"), "local\n")
        .expect("nested remote fixture should be writable");
    require_git(&repository, &["add", "nested-remote.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "nested remote"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["remote"], "team/origin");
    assert_eq!(preview["data"]["remoteBranch"], "main");
    assert_eq!(preview["data"]["upstream"], "team/origin/main");
    assert_eq!(preview["data"]["commits"][0]["subject"], "nested remote");
}

#[test]
fn branch_push_remote_overrides_the_tracking_remote_for_preview_and_push() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    let fork = add_bare_remote(&fixture, &repository, "fork");
    require_git(&repository, &["config", "branch.main.pushRemote", "fork"]);
    fs::write(repository.join("fork.txt"), "fork\n").expect("fixture should be writable");
    require_git(&repository, &["add", "fork.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "fork change"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["remote"], "fork");
    assert_eq!(preview["data"]["remoteBranch"], "main");
    assert_eq!(preview["data"]["upstream"], "origin/main");

    let pushed = core("git.write", &repository, json!({ "operation": "push" }));
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
    assert_eq!(
        git(&repository, &["rev-parse", "HEAD"]).stdout,
        git(&fork, &["rev-parse", "refs/heads/main"]).stdout
    );
}

#[test]
fn remote_push_default_overrides_the_tracking_remote() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    add_bare_remote(&fixture, &repository, "fork");
    require_git(&repository, &["config", "remote.pushDefault", "fork"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["remote"], "fork");
    assert_eq!(preview["data"]["remoteBranch"], "main");
    assert_eq!(preview["data"]["upstream"], "origin/main");
}

#[test]
fn typed_remote_deletion_preserves_remote_names_with_slashes() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    require_git(&repository, &["remote", "rename", "origin", "team/origin"]);
    require_git(
        &repository,
        &[
            "push",
            "-q",
            "team/origin",
            "refs/heads/main:refs/heads/feature/orders",
        ],
    );

    let deleted = core(
        "git.write",
        &repository,
        json!({
            "operation": "deleteRemoteBranch",
            "gitReference": {
                "fullName": "refs/remotes/team/origin/feature/orders",
                "shortName": "team/origin/feature/orders",
                "kind": "remote"
            }
        }),
    );
    assert_eq!(deleted["ok"], true, "response: {deleted}");
    assert_eq!(deleted["data"]["exitCode"], 0, "response: {deleted}");
    assert!(!git(
        &remote,
        &["show-ref", "--verify", "refs/heads/feature/orders"]
    )
    .status
    .success());
}

/// Regression for issue #1272: the fixed branch-creation path must not turn
/// "check out a remote branch" into a tracking-less checkout. Those are two
/// distinct semantics and the guard here keeps a future refactor from merging
/// them and silently dropping upstream tracking.
#[test]
fn checkout_of_remote_branch_still_creates_tracking_branch() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    require_git(&repository, &["switch", "-q", "-c", "topic"]);
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);
    require_git(&repository, &["push", "-q", "-u", "origin", "topic"]);
    require_git(&repository, &["switch", "-q", "main"]);
    require_git(&repository, &["branch", "-D", "topic"]);

    let checked_out = core(
        "git.write",
        &repository,
        json!({
            "operation": "checkout",
            "gitReference": {
                "fullName": "refs/remotes/origin/topic",
                "shortName": "origin/topic",
                "kind": "remote"
            }
        }),
    );
    assert_eq!(checked_out["ok"], true, "response: {checked_out}");
    assert_eq!(
        checked_out["data"]["exitCode"], 0,
        "response: {checked_out}"
    );
    assert_eq!(
        String::from_utf8_lossy(
            &git(&repository, &["rev-parse", "--abbrev-ref", "@{upstream}"]).stdout
        )
        .trim(),
        "origin/topic",
        "checking out a remote branch must still establish tracking"
    );
}

/// Issue #1272: a branch started at a local branch or an explicit commit never
/// had a remote upstream to inherit, and the fix must not introduce one.
#[test]
fn branch_created_from_local_start_has_no_upstream() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    require_git(&repository, &["switch", "-q", "-c", "topic"]);
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);
    require_git(&repository, &["switch", "-q", "main"]);

    let from_local = core(
        "git.write",
        &repository,
        json!({
            "operation": "createBranch",
            "name": "feature/from-local",
            "reference": "refs/heads/topic",
            "checkout": false
        }),
    );
    assert_eq!(from_local["ok"], true, "response: {from_local}");
    assert_eq!(from_local["data"]["exitCode"], 0, "response: {from_local}");
    assert_no_upstream(&repository, "feature/from-local");

    let head_oid = String::from_utf8_lossy(&git(&repository, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let from_commit = core(
        "git.write",
        &repository,
        json!({
            "operation": "createBranch",
            "name": "feature/from-commit",
            "reference": head_oid,
            "checkout": false
        }),
    );
    assert_eq!(from_commit["ok"], true, "response: {from_commit}");
    assert_eq!(
        from_commit["data"]["exitCode"], 0,
        "response: {from_commit}"
    );
    assert_no_upstream(&repository, "feature/from-commit");
}

/// Issue #1272: branches created from a remote no longer carry an upstream, so
/// the push preview falls back to excluding commits reachable from the selected
/// remote. That fallback must still list the branch's own new commits instead of
/// collapsing to an empty preview.
#[test]
fn preview_of_untracked_branch_still_lists_its_commits() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);

    let created = create_branch_from_remote(&repository, "feature/topic", "main");
    assert_eq!(created["ok"], true, "response: {created}");
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["upstream"], Value::Null);
    assert_eq!(
        preview["data"]["commits"].as_array().map(Vec::len),
        Some(1),
        "the branch's own commit must appear in the preview: {preview}"
    );
    assert_eq!(preview["data"]["commits"][0]["subject"], "topic work");
}

/// Asserts the branch has no configured upstream. Issue #1272: creating a
/// feature branch from `origin/main` must not inherit `main` as its upstream.
fn assert_no_upstream(repository: &Path, branch: &str) {
    let lookup = git(
        repository,
        &[
            "rev-parse",
            "--abbrev-ref",
            &format!("{branch}@{{upstream}}"),
        ],
    );
    assert!(
        !lookup.status.success(),
        "{branch} unexpectedly tracks {:?}",
        String::from_utf8_lossy(&lookup.stdout).trim()
    );
}

/// Issues the same Core request shape the Windows client sends when the user
/// picks "new branch from <reference>" on a remote reference.
fn create_branch_from_remote(repository: &Path, name: &str, remote_branch: &str) -> Value {
    core(
        "git.write",
        repository,
        json!({
            "operation": "createBranch",
            "name": name,
            "gitReference": {
                "fullName": format!("refs/remotes/origin/{remote_branch}"),
                "shortName": format!("origin/{remote_branch}"),
                "kind": "remote"
            },
            "checkout": true
        }),
    )
}

/// Regression for issue #1272: the first push of a branch created from
/// `origin/main` must never update the remote `main`.
#[test]
fn branch_created_from_remote_main_does_not_track_main() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    let main_oid_before =
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/main"]).stdout)
            .trim()
            .to_string();

    let created = create_branch_from_remote(&repository, "feature/topic", "main");
    assert_eq!(created["ok"], true, "response: {created}");
    assert_eq!(created["data"]["exitCode"], 0, "response: {created}");
    assert_no_upstream(&repository, "feature/topic");

    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["remote"], "origin");
    assert_eq!(preview["data"]["remoteBranch"], "feature/topic");
    assert_eq!(preview["data"]["upstream"], Value::Null);

    let pushed = core("git.write", &repository, json!({ "operation": "push" }));
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");

    assert!(
        git(
            &remote,
            &["show-ref", "--verify", "refs/heads/feature/topic"]
        )
        .status
        .success(),
        "the feature branch should be published to its own remote branch"
    );
    let main_oid_after =
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/main"]).stdout)
            .trim()
            .to_string();
    assert_eq!(
        main_oid_after, main_oid_before,
        "push from the feature branch must not move remote main"
    );
}

/// Regression for issue #1272: an already divergent upstream
/// (`feature/topic` tracking `origin/main`) must not be pushed to silently.
#[test]
fn divergent_upstream_requires_an_explicit_choice() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    let main_oid_before =
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/main"]).stdout)
            .trim()
            .to_string();

    // Reproduce the state Git itself leaves behind with autoSetupMerge enabled.
    require_git(
        &repository,
        &[
            "switch",
            "-q",
            "-c",
            "feature/topic",
            "refs/remotes/origin/main",
        ],
    );
    require_git(
        &repository,
        &[
            "branch",
            "-q",
            "--set-upstream-to=origin/main",
            "feature/topic",
        ],
    );
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    assert_eq!(preview["data"]["upstream"], "origin/main");
    assert_eq!(preview["data"]["targetKind"], "divergent");
    assert_eq!(preview["data"]["remoteBranch"], "feature/topic");
    assert_eq!(preview["data"]["createsRemoteBranch"], true);

    let refused = core("git.write", &repository, json!({ "operation": "push" }));
    assert!(
        refused["data"]["operationError"]["code"] == "invalid_request",
        "an unconfirmed divergent push must be refused: {refused}"
    );
    assert!(
        !git(
            &remote,
            &["show-ref", "--verify", "refs/heads/feature/topic"]
        )
        .status
        .success(),
        "a refused push must not publish the branch"
    );
    assert_eq!(
        String::from_utf8_lossy(
            &git(
                &repository,
                &["config", "--get", "branch.feature/topic.merge"]
            )
            .stdout
        )
        .trim(),
        "refs/heads/main",
        "a refused push must not rewrite the user's upstream configuration"
    );
    assert_eq!(
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/main"]).stdout).trim(),
        main_oid_before,
        "a refused push must not move remote main"
    );
}

/// Issue #1272: after confirming "publish to the same-named branch", a divergent
/// branch lands on its own remote branch and points its upstream there, while the
/// branch it used to track stays untouched.
#[test]
fn confirmed_publish_redirects_a_divergent_branch() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    let main_oid_before =
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/main"]).stdout)
            .trim()
            .to_string();
    require_git(
        &repository,
        &[
            "switch",
            "-q",
            "-c",
            "feature/topic",
            "refs/remotes/origin/main",
        ],
    );
    require_git(
        &repository,
        &[
            "branch",
            "-q",
            "--set-upstream-to=origin/main",
            "feature/topic",
        ],
    );
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);

    let pushed = core(
        "git.write",
        &repository,
        json!({ "operation": "push", "pushTarget": "publish" }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");

    assert!(
        git(
            &remote,
            &["show-ref", "--verify", "refs/heads/feature/topic"]
        )
        .status
        .success(),
        "the confirmed publish must create the same-named remote branch"
    );
    assert_eq!(
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/main"]).stdout).trim(),
        main_oid_before,
        "publishing must not move remote main"
    );
    assert_eq!(
        String::from_utf8_lossy(
            &git(&repository, &["rev-parse", "--abbrev-ref", "@{upstream}"]).stdout
        )
        .trim(),
        "origin/feature/topic",
        "a successful publish repoints the upstream at the same-named branch"
    );
}

/// Issue #1272: confirming "keep the existing upstream" must still be possible,
/// because some users intentionally publish a branch under another name.
#[test]
fn confirmed_upstream_push_keeps_the_divergent_destination() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    require_git(
        &repository,
        &[
            "switch",
            "-q",
            "-c",
            "feature/topic",
            "refs/remotes/origin/main",
        ],
    );
    require_git(
        &repository,
        &[
            "branch",
            "-q",
            "--set-upstream-to=origin/main",
            "feature/topic",
        ],
    );
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);

    let pushed = core(
        "git.write",
        &repository,
        json!({ "operation": "push", "pushTarget": "upstream" }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
    let remote_main =
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/main"]).stdout)
            .trim()
            .to_string();
    let local_head = String::from_utf8_lossy(&git(&repository, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    assert_eq!(
        remote_main, local_head,
        "an explicitly confirmed upstream push is the one path allowed to update a foreign branch: {pushed}"
    );
    assert_eq!(
        String::from_utf8_lossy(
            &git(
                &repository,
                &["config", "--get", "branch.feature/topic.merge"]
            )
            .stdout
        )
        .trim(),
        "refs/heads/main",
        "an intentional divergent upstream is preserved"
    );
}

/// Issue #1272: the confirmed upstream destination must be resolved with the same
/// remote/branch splitter the rest of the push path uses. An upstream short name is
/// `remote/branch` and either side may contain slashes, so taking the last segment
/// resolves a slashed branch name to the wrong remote branch.
#[test]
fn confirmed_upstream_push_resolves_a_slashed_branch_name() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    require_git(&repository, &["remote", "rename", "origin", "team/origin"]);
    // Publish a remote branch whose own name contains slashes.
    require_git(
        &repository,
        &["push", "-q", "team/origin", "main:refs/heads/team/release"],
    );
    require_git(&repository, &["fetch", "-q", "team/origin"]);
    require_git(
        &repository,
        &[
            "switch",
            "-q",
            "-c",
            "feature/topic",
            "team/origin/team/release",
        ],
    );
    require_git(
        &repository,
        &[
            "branch",
            "-q",
            "--set-upstream-to=team/origin/team/release",
            "feature/topic",
        ],
    );
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);
    let local_head = String::from_utf8_lossy(&git(&repository, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["data"]["upstream"], "team/origin/team/release");
    assert_eq!(preview["data"]["targetKind"], "divergent");

    let pushed = core(
        "git.write",
        &repository,
        json!({ "operation": "push", "pushTarget": "upstream" }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");

    let confirmed_remote_branch =
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/team/release"]).stdout)
            .trim()
            .to_string();
    assert_eq!(
        confirmed_remote_branch, local_head,
        "the confirmed upstream branch receives the commit: {pushed}"
    );
    let misresolved =
        String::from_utf8_lossy(&git(&remote, &["rev-parse", "refs/heads/release"]).stdout)
            .trim()
            .to_string();
    assert_ne!(
        misresolved, local_head,
        "a mis-resolved destination branch must not receive the commit: {pushed}"
    );
    assert_eq!(
        String::from_utf8_lossy(
            &git(
                &repository,
                &["config", "--get", "branch.feature/topic.merge"]
            )
            .stdout
        )
        .trim(),
        "refs/heads/team/release",
        "an intentional divergent upstream is preserved"
    );
}

/// Builds the state Git itself leaves behind with `autoSetupMerge` enabled: a
/// feature branch with one commit of its own that tracks `origin/main`.
fn divergent_feature_branch(fixture: &GitFixture) -> (PathBuf, PathBuf) {
    let (repository, remote) = initialize_repository(fixture);
    require_git(
        &repository,
        &[
            "switch",
            "-q",
            "-c",
            "feature/topic",
            "refs/remotes/origin/main",
        ],
    );
    require_git(
        &repository,
        &[
            "branch",
            "-q",
            "--set-upstream-to=origin/main",
            "feature/topic",
        ],
    );
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);
    (repository, remote)
}

fn rev_parse(directory: &Path, revision: &str) -> String {
    String::from_utf8_lossy(&git(directory, &["rev-parse", revision]).stdout)
        .trim()
        .to_string()
}

/// The preview must describe the destination the user is about to choose, not a
/// fixed guess: the same request with each `pushTarget` shows the branch that
/// choice will update, so a confirmation can bind to what was displayed.
#[test]
fn preview_follows_the_chosen_destination_of_a_divergent_branch() {
    let fixture = GitFixture::new();
    let (repository, _) = divergent_feature_branch(&fixture);
    let main_oid = rev_parse(&repository, "origin/main");

    let upstream = core(
        "git.pushPreview",
        &repository,
        json!({ "pushTarget": "upstream" }),
    );
    assert_eq!(upstream["ok"], true, "response: {upstream}");
    assert_eq!(upstream["data"]["targetKind"], "divergent");
    assert_eq!(upstream["data"]["remote"], "origin");
    assert_eq!(upstream["data"]["remoteBranch"], "main");
    assert_eq!(upstream["data"]["upstream"], "origin/main");
    assert_eq!(upstream["data"]["createsRemoteBranch"], false);
    assert_eq!(upstream["data"]["remoteTrackingOid"], main_oid);

    let publish = core(
        "git.pushPreview",
        &repository,
        json!({ "pushTarget": "publish" }),
    );
    assert_eq!(publish["ok"], true, "response: {publish}");
    assert_eq!(publish["data"]["targetKind"], "divergent");
    assert_eq!(publish["data"]["remoteBranch"], "feature/topic");
    assert_eq!(publish["data"]["createsRemoteBranch"], true);
    assert_eq!(publish["data"]["remoteTrackingOid"], Value::Null);
}

/// Reviewed push bound to the upstream choice: the lease must be taken on the
/// upstream branch the user saw, not on the same-named branch, otherwise the
/// "reviewed" force push would lease an unrelated (missing) ref.
#[test]
fn reviewed_force_push_to_the_chosen_upstream_leases_that_branch() {
    let fixture = GitFixture::new();
    let (repository, remote) = divergent_feature_branch(&fixture);
    let main_oid = rev_parse(&repository, "origin/main");
    let local_head = rev_parse(&repository, "HEAD");

    let preview = core(
        "git.pushPreview",
        &repository,
        json!({ "pushTarget": "upstream" }),
    );
    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "pushTarget": "upstream",
            "force": true,
            "expectedPush": push_expectation(&preview)
        }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
    let arguments = pushed["data"]["arguments"]
        .as_array()
        .expect("push arguments should be present")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let lease = format!("--force-with-lease=refs/heads/main:{main_oid}");
    assert!(
        arguments.contains(&lease.as_str()),
        "the lease must name the upstream branch and its observed oid: {arguments:?}"
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), local_head);
}

/// The exact stale-preview hole from review: the user reviews "update
/// `origin/main`", then the upstream is repointed at another remote branch before
/// the push. The reviewed push must be rejected, because the effective
/// destination is no longer the one that was shown.
#[test]
fn reviewed_upstream_push_is_rejected_when_the_upstream_moves() {
    let fixture = GitFixture::new();
    let (repository, remote) = divergent_feature_branch(&fixture);
    let main_before = rev_parse(&remote, "refs/heads/main");

    let preview = core(
        "git.pushPreview",
        &repository,
        json!({ "pushTarget": "upstream" }),
    );
    assert_eq!(preview["data"]["remoteBranch"], "main");

    // Same commit on both branches, so only the branch name can tell them apart.
    require_git(
        &repository,
        &["push", "-q", "origin", "main:refs/heads/release"],
    );
    require_git(&repository, &["fetch", "-q", "origin"]);
    require_git(
        &repository,
        &[
            "branch",
            "-q",
            "--set-upstream-to=origin/release",
            "feature/topic",
        ],
    );

    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "pushTarget": "upstream",
            "expectedPush": push_expectation(&preview)
        }),
    );
    assert_eq!(
        pushed["data"]["operationError"]["message"],
        "Git push preview is stale; refresh and try again.",
        "response: {pushed}"
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), main_before);
    assert_eq!(rev_parse(&remote, "refs/heads/release"), main_before);
}

/// A confirmation answers one question. Reusing a "publish" preview with the
/// "upstream" choice (or the reverse) is a different destination and must be stale.
#[test]
fn reviewed_push_rejects_a_different_destination_choice() {
    let fixture = GitFixture::new();
    let (repository, remote) = divergent_feature_branch(&fixture);
    let main_before = rev_parse(&remote, "refs/heads/main");

    let publish_preview = core(
        "git.pushPreview",
        &repository,
        json!({ "pushTarget": "publish" }),
    );
    let pushed = core(
        "git.write",
        &repository,
        json!({
            "operation": "push",
            "pushTarget": "upstream",
            "expectedPush": push_expectation(&publish_preview)
        }),
    );
    assert_eq!(
        pushed["data"]["operationError"]["message"],
        "Git push preview is stale; refresh and try again.",
        "response: {pushed}"
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), main_before);
}

/// Choices only mean something for a divergent upstream: a routine branch keeps
/// pushing to its own tracked branch no matter what a stale client sends.
#[test]
fn push_target_choice_is_ignored_for_a_branch_that_tracks_its_own_name() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    fs::write(repository.join("tracked.txt"), "initial\nsecond\n")
        .expect("fixture should be writable");
    require_git(&repository, &["commit", "-q", "-am", "second"]);

    for choice in ["publish", "upstream"] {
        let preview = core(
            "git.pushPreview",
            &repository,
            json!({ "pushTarget": choice }),
        );
        assert_eq!(preview["data"]["targetKind"], "tracking", "{choice}");
        assert_eq!(preview["data"]["remoteBranch"], "main", "{choice}");
    }
    let pushed = core(
        "git.write",
        &repository,
        json!({ "operation": "push", "pushTarget": "publish" }),
    );
    assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
    assert_eq!(
        rev_parse(&remote, "refs/heads/main"),
        rev_parse(&repository, "HEAD")
    );
}

/// Issue #1272 asks whether new worktrees carry the same implicit-tracking risk.
/// The worktree path already freezes tracking explicitly: a remote start tracks
/// that remote branch, and an explicit commit start does not track anything.
#[test]
fn new_worktree_freezes_tracking_semantics() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    require_git(&repository, &["switch", "-q", "-c", "topic"]);
    fs::write(repository.join("topic.txt"), "topic\n").expect("fixture should be writable");
    require_git(&repository, &["add", "topic.txt"]);
    require_git(&repository, &["commit", "-q", "-m", "topic work"]);
    require_git(&repository, &["push", "-q", "-u", "origin", "topic"]);
    require_git(&repository, &["switch", "-q", "main"]);

    let remote_worktree = fixture.root.join("worktree-remote");
    let from_remote = core(
        "git.write",
        &repository,
        json!({
            "operation": "createWorktree",
            "destination": remote_worktree.to_string_lossy(),
            "name": "feature/from-remote",
            "gitReference": {
                "fullName": "refs/remotes/origin/topic",
                "shortName": "origin/topic",
                "kind": "remote"
            }
        }),
    );
    assert_eq!(from_remote["ok"], true, "response: {from_remote}");
    assert_eq!(
        from_remote["data"]["exitCode"], 0,
        "response: {from_remote}"
    );
    assert_eq!(
        String::from_utf8_lossy(
            &git(
                &repository,
                &[
                    "rev-parse",
                    "--abbrev-ref",
                    "feature/from-remote@{upstream}"
                ]
            )
            .stdout
        )
        .trim(),
        "origin/topic",
        "a remote-started worktree branch keeps tracking that remote branch"
    );

    let head_oid = String::from_utf8_lossy(&git(&repository, &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let pinned_worktree = fixture.root.join("worktree-pinned");
    let from_commit = core(
        "git.write",
        &repository,
        json!({
            "operation": "createWorktree",
            "destination": pinned_worktree.to_string_lossy(),
            "name": "feature/from-commit",
            "gitReference": {
                "fullName": "refs/heads/main",
                "shortName": "main",
                "kind": "local"
            },
            "revision": head_oid
        }),
    );
    assert_eq!(from_commit["ok"], true, "response: {from_commit}");
    assert_eq!(
        from_commit["data"]["exitCode"], 0,
        "response: {from_commit}"
    );
    assert_no_upstream(&repository, "feature/from-commit");
}

fn workspace_push_preview(payload: Value) -> Value {
    let request = json!({
        "id": "test-git.workspacePushPreview",
        "command": "git.workspacePushPreview",
        "payload": payload
    });
    serde_json::from_str(&execute_json(
        &serde_json::to_string(&request).expect("Core request should encode"),
    ))
    .expect("Core response should be JSON")
}

/// A repository with one commit on `main` and no remote.
fn local_repository(directory: &Path) {
    fs::create_dir_all(directory).expect("repository should be creatable");
    require_git(directory, &["init", "-q"]);
    require_git(directory, &["config", "user.email", "tests@lithe.local"]);
    require_git(directory, &["config", "user.name", "Lithe Tests"]);
    fs::write(directory.join("file.txt"), "initial\n").expect("fixture should be writable");
    require_git(directory, &["add", "file.txt"]);
    require_git(directory, &["commit", "-q", "-m", "initial"]);
    require_git(directory, &["branch", "-M", "main"]);
}

fn commit_file(directory: &Path, name: &str, subject: &str) {
    fs::write(directory.join(name), format!("{subject}\n")).expect("fixture should be writable");
    require_git(directory, &["add", name]);
    require_git(directory, &["commit", "-q", "-m", subject]);
}

fn binding(id: &str, root: &Path) -> Value {
    json!({ "id": id, "root": root })
}

fn subjects(repository: &Value) -> Vec<String> {
    repository["preview"]["commits"]
        .as_array()
        .expect("a preview lists its commits")
        .iter()
        .map(|commit| commit["subject"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// IDEA's Push dialog lists every repository of the project. Core says which can
/// push and why the others cannot, and lists a submodule before the repository
/// that records it, so pushing the checked ones in order passes
/// `--recurse-submodules=check`.
#[test]
fn workspace_push_preview_reviews_every_repository_in_push_order() {
    let fixture = GitFixture::new();
    let (parent, _) = initialize_repository(&fixture);
    let child = parent.join("child");
    local_repository(&child);
    add_bare_remote(&fixture, &child, "origin");
    require_git(&child, &["push", "-q", "-u", "origin", "main"]);
    commit_file(&child, "child.txt", "child work");
    require_git(&parent, &["add", "child"]);
    require_git(&parent, &["commit", "-q", "-m", "record child"]);

    let current = fixture.root.join("current");
    local_repository(&current);
    add_bare_remote(&fixture, &current, "current-origin");
    require_git(&current, &["push", "-q", "-u", "current-origin", "main"]);
    let local = fixture.root.join("local");
    local_repository(&local);
    let empty = fixture.root.join("empty");
    fs::create_dir_all(&empty).expect("repository should be creatable");
    require_git(&empty, &["init", "-q", "-b", "main"]);
    let detached = fixture.root.join("detached");
    local_repository(&detached);
    require_git(&detached, &["switch", "-q", "--detach"]);
    let plain = fixture.root.join("plain");
    fs::create_dir_all(&plain).expect("folder should be creatable");

    let response = workspace_push_preview(json!({
        "repositories": [
            binding("repository", &parent),
            binding("repository/child", &child),
            binding("current", &current),
            binding("local", &local),
            binding("empty", &empty),
            binding("detached", &detached),
            binding("plain", &plain),
        ]
    }));
    assert_eq!(response["ok"], true, "response: {response}");
    let repositories = response["data"]["repositories"]
        .as_array()
        .expect("the response lists the repositories");
    let ids: Vec<_> = repositories
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "repository/child",
            "repository",
            "current",
            "local",
            "empty",
            "detached",
            "plain"
        ],
        "a submodule pushes before the repository that records it"
    );
    let states: Vec<_> = repositories
        .iter()
        .map(|r| r["state"].as_str().unwrap())
        .collect();
    assert_eq!(
        states,
        [
            "ready",
            "ready",
            "upToDate",
            "noRemote",
            "emptyRepository",
            "detachedHead",
            "failed"
        ]
    );
    assert_eq!(subjects(&repositories[0]), ["child work"]);
    assert_eq!(subjects(&repositories[1]), ["record child"]);
    assert_eq!(repositories[1]["records"], json!(["repository/child"]));
    assert_eq!(repositories[0]["records"], json!([]));
    assert!(subjects(&repositories[2]).is_empty());
    for (index, branch) in [
        (0, "main"),
        (1, "main"),
        (2, "main"),
        (3, "main"),
        (4, "main"),
    ] {
        assert_eq!(
            repositories[index]["branch"], branch,
            "response: {response}"
        );
    }
    assert!(repositories[5].get("branch").is_none());
    assert!(repositories[3].get("preview").is_none());
    assert!(repositories[6]["detail"]
        .as_str()
        .is_some_and(|d| !d.is_empty()));
    assert!(repositories.iter().all(|r| r["needsTarget"] == false));

    // Each preview is the review its repository's push is checked against. Pushed in
    // the listed order, the parent passes the submodule check; before the child it
    // would not.
    let early = core(
        "git.write",
        &parent,
        json!({
            "operation": "push",
            "checkSubmodules": true,
            "expectedPush": workspace_expectation(&repositories[1]),
        }),
    );
    assert_eq!(early["ok"], true, "response: {early}");
    assert_ne!(early["data"]["exitCode"], 0, "response: {early}");
    assert!(
        early["data"]["stderr"]
            .as_str()
            .is_some_and(|stderr| stderr.contains("child")),
        "Git names the submodule it could not find: {early}"
    );
    for (repository, root) in [(&repositories[0], &child), (&repositories[1], &parent)] {
        let pushed = core(
            "git.write",
            root,
            json!({
                "operation": "push",
                "checkSubmodules": true,
                "expectedPush": workspace_expectation(repository),
            }),
        );
        assert_eq!(pushed["ok"], true, "response: {pushed}");
        assert_eq!(pushed["data"]["exitCode"], 0, "response: {pushed}");
    }
    let again = workspace_push_preview(json!({
        "repositories": [binding("repository", &parent), binding("repository/child", &child)]
    }));
    let states: Vec<_> = again["data"]["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["upToDate", "upToDate"], "response: {again}");
}

fn workspace_expectation(repository: &Value) -> Value {
    push_expectation(&json!({ "data": repository["preview"] }))
}

/// A divergent upstream is still reviewed, but marked as needing a destination
/// until the request picks one for that repository.
#[test]
fn workspace_push_preview_asks_for_a_divergent_destination() {
    let fixture = GitFixture::new();
    let (repository, _) = divergent_feature_branch(&fixture);
    let unanswered = workspace_push_preview(json!({
        "repositories": [binding("topic", &repository)]
    }));
    let review = &unanswered["data"]["repositories"][0];
    assert_eq!(review["state"], "ready", "response: {unanswered}");
    assert_eq!(review["needsTarget"], true, "response: {unanswered}");
    assert_eq!(review["preview"]["targetKind"], "divergent");

    let answered = workspace_push_preview(json!({
        "repositories": [binding("topic", &repository)],
        "pushTargets": { "topic": "upstream" }
    }));
    let review = &answered["data"]["repositories"][0];
    assert_eq!(review["needsTarget"], false, "response: {answered}");
    assert_eq!(review["preview"]["remoteBranch"], "main");
}

#[test]
fn workspace_push_preview_rejects_requests_discovery_cannot_produce() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    for payload in [
        json!({ "repositories": [binding("a", &repository), binding("a", &fixture.root)] }),
        json!({ "repositories": [binding("a", &repository)], "pushTags": "some" }),
        json!({ "repositories": [binding("a", &repository)], "pushTargets": { "b": "publish" } }),
        json!({ "repositories": [binding("a", &repository)], "unknown": true }),
    ] {
        let response = workspace_push_preview(payload.clone());
        assert_eq!(response["ok"], false, "payload: {payload}");
        assert_eq!(
            response["error"]["code"], "invalid_request",
            "payload: {payload}"
        );
    }
}

/// Clones `remote` next to the repository and pushes one commit that changes
/// `file` to `contents`, so the repository's next push is refused.
fn push_from_another_clone(fixture: &GitFixture, remote: &Path, file: &str, contents: &str) {
    let other = fixture.root.join("other");
    if !other.exists() {
        let remote_path = remote.to_string_lossy().into_owned();
        let other_path = other.to_string_lossy().into_owned();
        require_git(
            &fixture.root,
            &["clone", "-q", "-b", "main", &remote_path, &other_path],
        );
        require_git(&other, &["config", "user.email", "other@lithe.local"]);
        require_git(&other, &["config", "user.name", "Other Clone"]);
    } else {
        require_git(&other, &["pull", "-q", "--ff-only"]);
    }
    fs::write(other.join(file), contents).expect("other clone should be writable");
    require_git(&other, &["add", file]);
    require_git(
        &other,
        &["commit", "-q", "-m", &format!("other changes {file}")],
    );
    require_git(&other, &["push", "-q", "origin", "main"]);
}

fn commit_contents(repository: &Path, file: &str, contents: &str) {
    fs::write(repository.join(file), contents).expect("fixture should be writable");
    require_git(repository, &["add", file]);
    require_git(
        repository,
        &["commit", "-q", "-m", &format!("local changes {file}")],
    );
}

fn push_update(repository: &Path, mode: &str, extra: Value) -> Value {
    let mut payload = json!({
        "operation": "pushUpdate",
        "gitReference": { "fullName": "refs/heads/main", "shortName": "main", "kind": "local" },
        "mode": mode,
    });
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap_or_default());
    core("git.write", repository, payload)
}

#[test]
fn rejected_push_reports_why_the_remote_refused_it() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    push_from_another_clone(&fixture, &remote, "other.txt", "theirs\n");
    commit_contents(&repository, "mine.txt", "mine\n");

    let preview = core("git.pushPreview", &repository, json!({}));
    assert_eq!(preview["ok"], true, "response: {preview}");
    let pushed = core(
        "git.write",
        &repository,
        json!({ "operation": "push", "expectedPush": push_expectation(&preview) }),
    );
    assert_eq!(pushed["ok"], true, "response: {pushed}");
    assert_eq!(
        pushed["data"]["operationError"]["code"],
        "git_push_rejected"
    );
    assert_eq!(pushed["data"]["pushRejection"]["reason"], "fetchFirst");
    assert_eq!(pushed["data"]["pushRejection"]["updatable"], true);
    assert!(
        pushed["data"]["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|argument| argument == "--porcelain"),
        "response: {pushed}"
    );
}

#[test]
fn push_update_merges_the_remote_commits_and_pushes() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    push_from_another_clone(&fixture, &remote, "other.txt", "theirs\n");
    commit_contents(&repository, "mine.txt", "mine\n");

    let updated = push_update(&repository, "merge", json!({}));
    assert_eq!(updated["ok"], true, "response: {updated}");
    assert_eq!(
        updated["data"]["pushUpdate"]["outcome"], "pushed",
        "response: {updated}"
    );
    assert!(
        updated["data"].get("operationError").is_none(),
        "response: {updated}"
    );
    assert!(
        updated["data"]["invocations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|invocation| invocation["arguments"][0] == "fetch"),
        "the remote branch is fetched: {updated}"
    );
    assert_eq!(
        rev_parse(&remote, "refs/heads/main"),
        rev_parse(&repository, "HEAD")
    );
    // A merge keeps the local commit as it was, beside the remote one.
    let parents = git(&repository, &["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(
        String::from_utf8_lossy(&parents.stdout)
            .split_whitespace()
            .count(),
        3
    );
    let subject = git(&repository, &["log", "-1", "--format=%s"]);
    assert_eq!(
        String::from_utf8_lossy(&subject.stdout).trim(),
        "Merge remote-tracking branch 'origin/main'"
    );
    assert!(repository.join("other.txt").exists());
}

#[test]
fn push_update_rebases_only_after_local_changes_may_be_stashed() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    push_from_another_clone(&fixture, &remote, "other.txt", "theirs\n");
    commit_contents(&repository, "mine.txt", "mine\n");
    fs::write(repository.join("tracked.txt"), "initial\nuncommitted\n")
        .expect("fixture should be writable");
    let remote_before = rev_parse(&remote, "refs/heads/main");

    let refused = push_update(&repository, "rebase", json!({}));
    assert_eq!(refused["ok"], true, "response: {refused}");
    assert_eq!(
        refused["data"]["operationError"]["message"],
        "Commit or stash the local changes before updating"
    );
    assert_ne!(
        rev_parse(&remote, "refs/heads/main"),
        rev_parse(&repository, "HEAD")
    );

    let updated = push_update(&repository, "rebase", json!({ "autoStash": true }));
    assert_eq!(
        updated["data"]["pushUpdate"]["outcome"], "pushed",
        "response: {updated}"
    );
    assert_eq!(
        rev_parse(&remote, "refs/heads/main"),
        rev_parse(&repository, "HEAD")
    );
    // The local commit was replayed on top of the remote one, and the
    // uncommitted change came back.
    assert_eq!(rev_parse(&repository, "HEAD~1"), remote_before);
    assert_eq!(
        fs::read_to_string(repository.join("tracked.txt")).unwrap(),
        "initial\nuncommitted\n"
    );
}

#[test]
fn push_update_stops_on_conflicts_and_pushes_once_they_are_resolved() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    push_from_another_clone(&fixture, &remote, "tracked.txt", "theirs\n");
    commit_contents(&repository, "tracked.txt", "mine\n");
    let remote_before = rev_parse(&remote, "refs/heads/main");

    let stopped = push_update(&repository, "merge", json!({}));
    assert_eq!(stopped["ok"], true, "response: {stopped}");
    assert_eq!(
        stopped["data"]["pushUpdate"]["outcome"], "conflicts",
        "response: {stopped}"
    );
    assert_eq!(stopped["data"]["pushUpdate"]["operation"]["kind"], "merge");
    assert_eq!(
        stopped["data"]["pushUpdate"]["operation"]["conflictedPaths"],
        json!(["tracked.txt"])
    );
    let marked = fs::read_to_string(repository.join("tracked.txt")).expect("conflicted file");
    assert!(
        marked.contains(">>>>>>> refs/remotes/origin/main"),
        "conflict markers name the remote branch: {marked}"
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);

    let busy = push_update(&repository, "merge", json!({}));
    assert_eq!(
        busy["data"]["operationError"]["message"],
        "Finish or abort the Git operation in progress before pushing",
        "response: {busy}"
    );

    fs::write(repository.join("tracked.txt"), "resolved\n").expect("fixture should be writable");
    let staged = core(
        "git.write",
        &repository,
        json!({ "operation": "stage", "paths": ["tracked.txt"] }),
    );
    assert_eq!(staged["data"]["exitCode"], 0, "response: {staged}");
    let continued = core(
        "git.write",
        &repository,
        json!({ "operation": "operationContinue" }),
    );
    assert_eq!(continued["data"]["exitCode"], 0, "response: {continued}");

    // The branch already contains the fetched commit, so this only pushes.
    let resumed = push_update(&repository, "merge", json!({}));
    assert_eq!(
        resumed["data"]["pushUpdate"]["outcome"], "pushed",
        "response: {resumed}"
    );
    assert!(!resumed["data"]["invocations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|invocation| invocation["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|argument| argument == "merge")));
    assert_eq!(
        rev_parse(&remote, "refs/heads/main"),
        rev_parse(&repository, "HEAD")
    );
}

#[test]
fn push_update_refuses_requests_it_cannot_carry_out_safely() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    let recorded = push_update(&repository, "rebase", json!({ "keepLocalCommits": true }));
    assert_eq!(recorded["ok"], false, "response: {recorded}");
    assert_eq!(
        recorded["error"]["message"],
        "Local commits recorded by another repository cannot be rebased"
    );
    let unknown = push_update(&repository, "ffOnly", json!({}));
    assert_eq!(
        unknown["error"]["code"], "invalid_request",
        "response: {unknown}"
    );

    require_git(&repository, &["branch", "topic"]);
    let elsewhere = core(
        "git.write",
        &repository,
        json!({
            "operation": "pushUpdate",
            "gitReference": { "fullName": "refs/heads/topic", "shortName": "topic", "kind": "local" },
            "mode": "merge",
        }),
    );
    assert_eq!(
        elsewhere["data"]["operationError"]["message"],
        "Only the checked-out branch can be updated before a push",
        "response: {elsewhere}"
    );
}

#[test]
fn pull_preflight_prefers_the_branch_rebase_setting_and_reads_changes_without_upstream() {
    let fixture = GitFixture::new();
    let (repository, _) = initialize_repository(&fixture);
    require_git(&repository, &["config", "pull.rebase", "true"]);
    require_git(&repository, &["config", "branch.main.rebase", "false"]);
    let preflight = core("git.pullPreflight", &repository, json!({}));
    assert_eq!(
        preflight["data"]["configuredStrategy"], "merge",
        "response: {preflight}"
    );

    require_git(&repository, &["switch", "-q", "-c", "local-only"]);
    fs::write(repository.join("tracked.txt"), "changed\n").expect("fixture should be writable");
    let preflight = core("git.pullPreflight", &repository, json!({}));
    assert_eq!(
        preflight["data"]["upstream"],
        Value::Null,
        "response: {preflight}"
    );
    assert_eq!(preflight["data"]["hasLocalChanges"], true);
    assert_eq!(preflight["data"]["configuredStrategy"], "rebase");
}

#[test]
fn push_update_reports_rebase_conflicts_without_pushing() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    push_from_another_clone(&fixture, &remote, "added.txt", "theirs\n");
    commit_contents(&repository, "added.txt", "mine\n");
    let remote_before = rev_parse(&remote, "refs/heads/main");

    let stopped = push_update(&repository, "rebase", json!({}));
    assert_eq!(
        stopped["data"]["pushUpdate"]["outcome"], "conflicts",
        "response: {stopped}"
    );
    assert_eq!(stopped["data"]["pushUpdate"]["operation"]["kind"], "rebase");
    assert_eq!(
        stopped["data"]["pushUpdate"]["operation"]["conflictedPaths"],
        json!(["added.txt"])
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);
}

/// Git can refuse an integration before any conflict exists, here to protect an
/// untracked file the remote commits would replace. Its own nonzero result is
/// the answer: the conflict probe that follows must not turn it into success.
#[test]
fn push_update_reports_a_refused_integration_as_failed() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    push_from_another_clone(&fixture, &remote, "notes.txt", "theirs\n");
    commit_contents(&repository, "mine.txt", "mine\n");
    fs::write(repository.join("notes.txt"), "untracked\n").expect("fixture should be writable");
    let remote_before = rev_parse(&remote, "refs/heads/main");

    let refused = push_update(&repository, "merge", json!({}));
    assert_eq!(refused["ok"], true, "response: {refused}");
    assert_ne!(refused["data"]["exitCode"], 0, "response: {refused}");
    assert!(
        refused["data"]["pushUpdate"].is_null(),
        "response: {refused}"
    );
    assert!(
        refused["data"]["output"]
            .as_str()
            .unwrap()
            .contains("would be overwritten"),
        "response: {refused}"
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);
    assert_eq!(
        fs::read_to_string(repository.join("notes.txt")).unwrap(),
        "untracked\n"
    );
}

/// Git's merge silently replaces ignored files, and rebase has no option to
/// stop it, while autostash never saves them. A remote commit that starts
/// tracking a path the user keeps as an ignored file is refused up front.
#[test]
fn push_update_never_overwrites_ignored_files() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    commit_contents(&repository, ".gitignore", "local.env\n");
    require_git(&repository, &["push", "-q", "origin", "main"]);
    let other = fixture.root.join("other");
    require_git(
        &fixture.root,
        &[
            "clone",
            "-q",
            "-b",
            "main",
            &remote.to_string_lossy(),
            &other.to_string_lossy(),
        ],
    );
    require_git(&other, &["config", "user.email", "other@lithe.local"]);
    require_git(&other, &["config", "user.name", "Other Clone"]);
    fs::write(other.join("local.env"), "theirs\n").expect("other clone should be writable");
    require_git(&other, &["add", "-f", "local.env"]);
    require_git(&other, &["commit", "-q", "-m", "track local.env"]);
    require_git(&other, &["push", "-q", "origin", "main"]);
    commit_contents(&repository, "mine.txt", "mine\n");
    fs::write(repository.join("local.env"), "mine\n").expect("fixture should be writable");
    let remote_before = rev_parse(&remote, "refs/heads/main");
    let head_before = rev_parse(&repository, "HEAD");

    for (mode, extra) in [
        ("merge", json!({})),
        ("rebase", json!({ "autoStash": true })),
    ] {
        let refused = push_update(&repository, mode, extra);
        assert_eq!(
            refused["data"]["operationError"]["code"], "invalid_request",
            "{mode}: {refused}"
        );
        assert!(
            refused["data"]["operationError"]["details"]
                .as_str()
                .unwrap_or_default()
                .contains("local.env"),
            "{mode}: {refused}"
        );
        assert_eq!(
            fs::read_to_string(repository.join("local.env")).unwrap(),
            "mine\n",
            "{mode}"
        );
        assert_eq!(rev_parse(&repository, "HEAD"), head_before, "{mode}");
        assert_eq!(
            rev_parse(&remote, "refs/heads/main"),
            remote_before,
            "{mode}"
        );
    }
}

/// A branch can stop tracking a file and keep it as an ignored local copy (a
/// `.env`, say). A merge leaves that copy alone unless the remote changed the
/// file too, so only that merge is refused. A rebase checks out the remote
/// branch, file included, before it replays the commit that stopped tracking
/// it, so it is refused either way.
#[test]
fn push_update_keeps_a_file_the_branch_stopped_tracking() {
    let scenario = |remote_file: &str| {
        let fixture = GitFixture::new();
        let (repository, remote) = initialize_repository(&fixture);
        push_from_another_clone(&fixture, &remote, remote_file, "theirs\n");
        require_git(&repository, &["rm", "-q", "--cached", "tracked.txt"]);
        commit_contents(&repository, ".gitignore", "tracked.txt\n");
        fs::write(repository.join("tracked.txt"), "private\n").expect("fixture should be writable");
        (fixture, repository, remote)
    };

    let (_fixture, repository, remote) = scenario("other.txt");
    let merged = push_update(&repository, "merge", json!({}));
    assert_eq!(
        merged["data"]["pushUpdate"]["outcome"], "pushed",
        "response: {merged}"
    );
    assert_eq!(
        fs::read_to_string(repository.join("tracked.txt")).unwrap(),
        "private\n"
    );
    let pushed = git(&remote, &["ls-tree", "--name-only", "refs/heads/main"]);
    let pushed = String::from_utf8_lossy(&pushed.stdout);
    assert!(
        pushed.lines().any(|path| path == "other.txt")
            && !pushed.lines().any(|path| path == "tracked.txt"),
        "pushed tree: {pushed}"
    );

    for (mode, remote_file) in [("rebase", "other.txt"), ("merge", "tracked.txt")] {
        let (_fixture, repository, remote) = scenario(remote_file);
        let remote_before = rev_parse(&remote, "refs/heads/main");
        let head_before = rev_parse(&repository, "HEAD");
        let refused = push_update(&repository, mode, json!({}));
        assert_eq!(
            refused["data"]["operationError"]["code"], "invalid_request",
            "{mode} with {remote_file}: {refused}"
        );
        assert!(
            refused["data"]["operationError"]["details"]
                .as_str()
                .unwrap_or_default()
                .contains("tracked.txt"),
            "{mode} with {remote_file}: {refused}"
        );
        assert_eq!(
            fs::read_to_string(repository.join("tracked.txt")).unwrap(),
            "private\n",
            "{mode} with {remote_file}"
        );
        assert_eq!(rev_parse(&repository, "HEAD"), head_before);
        assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);
    }
}

/// `git merge` reads `branch.<name>.mergeOptions`, which `merge-tree` does not,
/// so a preview of the merge can place a remote file somewhere other than the
/// merge will. Here the local branch renamed `old/` to `new/`: the preview
/// follows the directory rename, but `-Xno-renames` makes the merge write the
/// remote file at `old/local.conf`, over the ignored copy kept there.
#[test]
fn push_update_does_not_trust_a_preview_the_branch_merge_options_change() {
    let scenario = |merge_options: Option<&str>| {
        let fixture = GitFixture::new();
        let (repository, remote) = initialize_repository(&fixture);
        fs::create_dir_all(repository.join("old")).expect("fixture should be writable");
        commit_contents(&repository, "old/app.conf", "app\n");
        require_git(&repository, &["push", "-q", "origin", "main"]);
        push_from_another_clone(&fixture, &remote, "old/local.conf", "theirs\n");
        fs::create_dir_all(repository.join("new")).expect("fixture should be writable");
        require_git(&repository, &["mv", "old/app.conf", "new/app.conf"]);
        commit_contents(&repository, ".gitignore", "old/local.conf\n");
        fs::create_dir_all(repository.join("old")).expect("fixture should be writable");
        fs::write(repository.join("old/local.conf"), "private\n")
            .expect("fixture should be writable");
        require_git(&repository, &["config", "merge.directoryRenames", "true"]);
        if let Some(options) = merge_options {
            require_git(
                &repository,
                &["config", "branch.main.mergeOptions", options],
            );
        }
        (fixture, repository, remote)
    };

    // Without branch options the preview is the merge: the file lands in `new/`.
    let (_fixture, repository, remote) = scenario(None);
    let merged = push_update(&repository, "merge", json!({}));
    assert_eq!(
        merged["data"]["pushUpdate"]["outcome"], "pushed",
        "response: {merged}"
    );
    assert_eq!(
        fs::read_to_string(repository.join("old/local.conf")).unwrap(),
        "private\n"
    );
    let pushed = git(
        &remote,
        &["ls-tree", "-r", "--name-only", "refs/heads/main"],
    );
    assert!(
        String::from_utf8_lossy(&pushed.stdout)
            .lines()
            .any(|path| path == "new/local.conf"),
        "pushed tree: {}",
        String::from_utf8_lossy(&pushed.stdout)
    );

    let (_fixture, repository, remote) = scenario(Some("-Xno-renames"));
    let remote_before = rev_parse(&remote, "refs/heads/main");
    let head_before = rev_parse(&repository, "HEAD");
    let refused = push_update(&repository, "merge", json!({}));
    assert_eq!(
        refused["data"]["operationError"]["code"], "invalid_request",
        "response: {refused}"
    );
    assert!(
        refused["data"]["operationError"]["details"]
            .as_str()
            .unwrap_or_default()
            .contains("old/local.conf"),
        "response: {refused}"
    );
    assert_eq!(
        fs::read_to_string(repository.join("old/local.conf")).unwrap(),
        "private\n"
    );
    assert_eq!(rev_parse(&repository, "HEAD"), head_before);
    assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);
}

/// The targeted Fetch updates the one remote-tracking ref and no other: it
/// neither follows the remote's tags into the repository nor prunes local ones,
/// whatever `fetch.prune`, `fetch.pruneTags` or the Git version would do.
#[test]
fn push_update_fetches_the_branch_without_touching_tags() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    require_git(&repository, &["tag", "release-candidate"]);
    require_git(&repository, &["config", "fetch.prune", "true"]);
    require_git(&repository, &["config", "fetch.pruneTags", "true"]);
    push_from_another_clone(&fixture, &remote, "other.txt", "theirs\n");
    let other = fixture.root.join("other");
    require_git(&other, &["tag", "theirs-v1"]);
    require_git(&other, &["push", "-q", "origin", "theirs-v1"]);
    commit_contents(&repository, "mine.txt", "mine\n");

    let updated = push_update(&repository, "merge", json!({}));
    assert_eq!(
        updated["data"]["pushUpdate"]["outcome"], "pushed",
        "response: {updated}"
    );
    assert!(
        git(
            &repository,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "refs/tags/release-candidate"
            ]
        )
        .status
        .success(),
        "the local-only tag survives the update"
    );
    assert!(
        !git(
            &repository,
            &["rev-parse", "--verify", "--quiet", "refs/tags/theirs-v1"]
        )
        .status
        .success(),
        "the remote's tag is not followed into the repository"
    );
}

/// Lithe's write lease does not stop Git in a terminal. A checkout that moves
/// to another branch while the Fetch waits on the network must not receive the
/// remote commits meant for the rejected branch.
#[cfg(unix)]
#[test]
fn push_update_refuses_when_the_checkout_changes_during_the_fetch() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    require_git(&repository, &["branch", "topic"]);
    push_from_another_clone(&fixture, &remote, "other.txt", "theirs\n");
    commit_contents(&repository, "mine.txt", "mine\n");
    // The local transport runs this program as the remote side of the Fetch,
    // which lets the test switch branches exactly while the Fetch is running.
    let upload_pack = fixture.root.join("upload-pack.sh");
    fs::write(
        &upload_pack,
        format!(
            "#!/bin/sh\ngit -C '{}' checkout -q topic\nexec git-upload-pack \"$@\"\n",
            repository.display()
        ),
    )
    .expect("upload-pack wrapper should be writable");
    fs::set_permissions(&upload_pack, fs::Permissions::from_mode(0o755))
        .expect("upload-pack wrapper should be executable");
    require_git(
        &repository,
        &[
            "config",
            "remote.origin.uploadpack",
            &upload_pack.to_string_lossy(),
        ],
    );
    let main_before = rev_parse(&repository, "refs/heads/main");
    let topic_before = rev_parse(&repository, "refs/heads/topic");
    let remote_before = rev_parse(&remote, "refs/heads/main");

    let refused = push_update(&repository, "merge", json!({}));
    assert_eq!(
        refused["data"]["operationError"]["message"],
        "The checked-out branch changed during the update; review and retry",
        "response: {refused}"
    );
    assert_eq!(rev_parse(&repository, "refs/heads/topic"), topic_before);
    assert_eq!(rev_parse(&repository, "refs/heads/main"), main_before);
    assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);
}

/// Git finishes a merge and then may fail to restore the autostash, exiting
/// zero with the user's uncommitted edits left conflicted and kept in the
/// stash. Nothing is pushed while paths are unmerged, also on a later retry.
#[test]
fn push_update_stops_before_pushing_while_restored_changes_conflict() {
    let fixture = GitFixture::new();
    let (repository, remote) = initialize_repository(&fixture);
    push_from_another_clone(&fixture, &remote, "tracked.txt", "theirs\n");
    commit_contents(&repository, "mine.txt", "mine\n");
    fs::write(repository.join("tracked.txt"), "uncommitted\n").expect("fixture should be writable");
    let remote_before = rev_parse(&remote, "refs/heads/main");

    let stopped = push_update(&repository, "merge", json!({ "autoStash": true }));
    assert_eq!(stopped["ok"], true, "response: {stopped}");
    assert_ne!(stopped["data"]["exitCode"], 0, "response: {stopped}");
    assert_eq!(
        stopped["data"]["pushUpdate"]["outcome"], "unresolvedConflicts",
        "response: {stopped}"
    );
    assert_eq!(
        stopped["data"]["pushUpdate"]["operation"]["conflictedPaths"],
        json!(["tracked.txt"])
    );
    assert_eq!(
        stopped["data"]["stashRestore"]["stashReference"],
        "stash@{0}"
    );
    assert_eq!(
        stopped["data"]["stashRestore"]["conflictedPaths"],
        json!(["tracked.txt"])
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);
    // The merge itself completed.
    assert_eq!(rev_parse(&repository, "HEAD^2"), remote_before);

    let retried = push_update(&repository, "merge", json!({}));
    assert_eq!(
        retried["data"]["pushUpdate"]["outcome"], "unresolvedConflicts",
        "response: {retried}"
    );
    assert!(
        retried["data"]["stashRestore"].is_null(),
        "response: {retried}"
    );
    assert_eq!(rev_parse(&remote, "refs/heads/main"), remote_before);

    fs::write(repository.join("tracked.txt"), "resolved\n").expect("fixture should be writable");
    require_git(&repository, &["add", "tracked.txt"]);
    let pushed = push_update(&repository, "merge", json!({}));
    assert_eq!(
        pushed["data"]["pushUpdate"]["outcome"], "pushed",
        "response: {pushed}"
    );
    assert_eq!(
        rev_parse(&remote, "refs/heads/main"),
        rev_parse(&repository, "HEAD")
    );
}
