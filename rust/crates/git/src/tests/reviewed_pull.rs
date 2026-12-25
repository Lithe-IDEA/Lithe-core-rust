//! Real repositories for the review-to-write boundary. Nothing contacts a server.

use crate::{pull_preflight, test_request, write, GitCommandResponse};
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Repo {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("lithe-reviewed-pull-{}", rand::random::<u64>()));
        fs::create_dir(&root).unwrap();
        let repo = Self(root);
        repo.git(&["init", "-q", "--template=", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Fixture"),
            ("user.email", "test@example.invalid"),
            ("commit.gpgSign", "false"),
            ("core.autocrlf", "false"),
            ("core.hooksPath", ".git/no-hooks"),
            ("core.excludesFile", ".git/info/exclude"),
            ("pull.ff", "true"),
            ("submodule.recurse", "false"),
        ] {
            repo.git(&["config", key, value]);
        }
        repo.commit("base");
        // Deliberately unreachable: a second network fetch must fail this fixture.
        repo.git(&["remote", "add", "origin", "./missing.git"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["branch", "-u", "origin/main"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let output = crate::run_git(&self.0, args).unwrap();
        assert_eq!(
            output.exit_code,
            0,
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    }

    fn commit(&self, name: &str) {
        fs::write(self.0.join(name), name).unwrap();
        self.git(&["add", "--", name]);
        self.git(&["commit", "-qm", name]);
    }

    fn advance(&self) {
        self.git(&["switch", "-qc", "new-tip"]);
        self.commit("incoming");
        self.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        self.git(&["switch", "-q", "main"]);
    }

    fn target(&self) -> Value {
        let preflight = pull_preflight(test_request(json!({"root":self.0})).unwrap()).unwrap();
        let target = json!(preflight)["updateTarget"].clone();
        assert_eq!(target["branch"], "refs/heads/main");
        assert_eq!(target["head"], self.git(&["rev-parse", "HEAD"]));
        assert_eq!(
            target["upstream"],
            self.git(&["rev-parse", "--symbolic-full-name", "@{u}"])
        );
        assert_eq!(target["upstreamHead"], self.git(&["rev-parse", "@{u}"]));
        target
    }

    fn apply(&self, target: &Value, mode: &str) -> Result<GitCommandResponse, CoreError> {
        let request = test_request(json!({
            "root": self.0, "operation": "pullReviewed", "expectedUpdate": target, "mode": mode
        }))?;
        let mut result = write(request)?;
        match result.operation_error.take() {
            Some(error) => Err(error),
            None => Ok(result),
        }
    }
}

#[test]
fn stale_branch_head_tracking_ref_and_fetched_target_cannot_change_the_checkout() {
    let repo = Repo::new();
    repo.advance();
    let target = repo.target();
    for change in ["switched", "detached", "retargeted", "moved", "amended"] {
        match change {
            "switched" => {
                repo.git(&["switch", "-qc", "other"]);
                repo.git(&["branch", "-u", "origin/main"]);
            }
            "detached" => {
                repo.git(&["switch", "-q", "--detach"]);
            }
            "retargeted" => {
                repo.git(&["switch", "-q", "main"]);
                repo.git(&["branch", "-u", "new-tip"]);
            }
            "moved" => {
                repo.git(&["branch", "-u", "origin/main"]);
                repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
            }
            _ => {
                repo.git(&["update-ref", "refs/remotes/origin/main", "new-tip"]);
                repo.git(&["commit", "--amend", "-qm", "different local tip"]);
            }
        }
        let before = repo.git(&["rev-parse", "HEAD", "refs/heads/main"]);
        let error = repo.apply(&target, "merge").unwrap_err();
        assert!(
            matches!(error.code, ErrorCode::GitCheckoutChanged),
            "{change}: {error:?}"
        );
        assert_eq!(repo.git(&["rev-parse", "HEAD", "refs/heads/main"]), before);
        assert!(!repo.0.join("incoming").exists());
    }
}

#[test]
fn reviewed_merge_obeys_pull_ff_and_does_not_fetch_again() {
    let repo = Repo::new();
    repo.advance();
    repo.git(&["config", "pull.ff", "false"]);
    let target = repo.target();
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../fixtures/git/write.json")).unwrap();
    let operation = fixture["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["operation"] == "pullReviewed")
        .unwrap();
    let mut request = operation["payload"].clone();
    assert_eq!(request["expectedUpdate"]["branch"], target["branch"]);
    assert_eq!(request["expectedUpdate"]["upstream"], target["upstream"]);
    request["operation"] = operation["operation"].clone();
    request["root"] = json!(repo.0);
    request["expectedUpdate"]["head"] = target["head"].clone();
    request["expectedUpdate"]["upstreamHead"] = target["upstreamHead"].clone();
    let result = write(test_request(request).unwrap()).unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD^1"]), target["head"]);
    assert_eq!(repo.git(&["rev-parse", "HEAD^2"]), target["upstreamHead"]);
    assert!(result
        .invocations
        .iter()
        .all(|i| !matches!(i.arguments[0].as_str(), "pull" | "fetch")));
}

#[test]
fn local_upstream_fast_forwards_only_the_reviewed_branch() {
    let repo = Repo::new();
    repo.advance();
    repo.git(&["branch", "-u", "new-tip"]);
    let target = repo.target();
    assert_eq!(target["upstream"], "refs/heads/new-tip");
    let result = repo.apply(&target, "ffOnly").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
}

#[test]
fn rewrite_replays_only_the_local_patch_above_the_reflog_fork() {
    let repo = Repo::new();
    repo.advance();
    repo.commit("dropped");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.commit("local");
    repo.git(&["update-ref", "refs/remotes/origin/main", "new-tip"]);
    let target = repo.target();
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["log", "--format=%s"]), "local\nincoming\nbase");
    assert_eq!(repo.git(&["rev-parse", "HEAD^"]), target["upstreamHead"]);
    assert!(!repo.0.join("dropped").exists());
}

#[test]
fn edits_and_ignored_files_appearing_after_preflight_are_preserved() {
    let repo = Repo::new();
    repo.advance();
    let target = repo.target();
    fs::write(repo.0.join("base"), "dirty").unwrap();
    let error = repo.apply(&target, "merge").unwrap_err();
    assert!(matches!(error.code, ErrorCode::GitCheckoutChanged));
    assert_eq!(fs::read_to_string(repo.0.join("base")).unwrap(), "dirty");
    repo.git(&["restore", "base"]);
    fs::create_dir_all(repo.0.join(".git/info")).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "incoming\n").unwrap();
    fs::write(repo.0.join("incoming"), "private").unwrap();
    for mode in ["ffOnly", "merge", "rebase"] {
        let error = repo.apply(&target, mode).unwrap_err();
        assert!(error.message.contains("ignored"), "{error:?}");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert_eq!(
            fs::read_to_string(repo.0.join("incoming")).unwrap(),
            "private"
        );
    }
}

#[test]
fn recursive_updates_checkout_or_rebase_the_populated_submodule_and_report_failure() {
    for (mode, missing) in [("ffOnly", false), ("rebase", false), ("merge", true)] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &module.0.to_string_lossy().replace('\\', "/"),
            "dep",
        ]);
        repo.git(&["commit", "-qm", "add submodule"]);
        let before = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
        module.commit("dependency");
        let next = module.git(&["rev-parse", "HEAD"]);
        repo.git(&["switch", "-qc", "new-tip"]);
        repo.git(&["update-index", "--cacheinfo", "160000", &next, "dep"]);
        repo.git(&["commit", "-qm", "advance submodule"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
        if missing {
            repo.git(&["-C", "dep", "remote", "set-url", "origin", "./missing.git"]);
        } else {
            repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
        }
        assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), before);
        repo.git(&["config", "submodule.recurse", "true"]);
        let target = repo.target();
        let result = repo.apply(&target, mode).unwrap();
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
        let command = crate::execution_policy::command_index(&result.arguments).unwrap();
        assert_eq!(result.arguments[command], "submodule", "{result:?}");
        let action = if mode == "rebase" {
            "--rebase"
        } else {
            "--checkout"
        };
        assert_eq!(result.arguments.last().unwrap(), action);
        assert_eq!(result.exit_code != 0, missing, "{result:?}");
        assert_eq!(
            repo.git(&["-C", "dep", "rev-parse", "HEAD"]),
            if missing { before } else { next }
        );
    }
}

#[test]
fn recursive_rebase_rejects_locally_recorded_submodule_commits() {
    let repo = Repo::new();
    repo.advance();
    let tip = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        &tip,
        "dep",
    ]);
    fs::create_dir(repo.0.join("dep")).unwrap();
    repo.git(&["commit", "-qm", "local submodule update"]);
    repo.git(&["rm", "--cached", "-q", "dep"]);
    repo.git(&["commit", "-qm", "remove submodule"]);
    repo.git(&["commit", "--allow-empty", "-qm", "empty"]);
    repo.commit("unrelated");
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let error = repo.apply(&target, "rebase").unwrap_err();
    assert!(error.message.contains("locally recorded"), "{error:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
}

#[test]
fn targets_cannot_weaken_legacy_or_explicit_writes() {
    let repo = Repo::new();
    repo.advance();
    let target = repo.target();
    for mut payload in [
        json!({"operation":"pullReviewed", "mode":"merge"}),
        json!({"operation":"pull", "mode":"merge", "expectedUpdate":target}),
        json!({"operation":"pullReviewed", "mode":"copy", "expectedUpdate":target}),
        json!({"operation":"pullReviewed", "mode":"merge", "expectedUpdate":target, "autoStash":true}),
        json!({"operation":"pullReviewed", "mode":"merge", "expectedUpdate":target, "reference":"new-tip"}),
    ] {
        payload["root"] = json!(repo.0);
        let error = test_request(payload).and_then(write).unwrap_err();
        assert!(matches!(error.code, ErrorCode::InvalidRequest), "{error:?}");
    }
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
}

#[test]
fn merge_must_not_overwrite_an_ignored_rename_destination() {
    let repo = Repo::new();
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.git(&["mv", "base", "incoming"]);
    repo.git(&["commit", "-qm", "rename"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.commit("local");
    repo.git(&["config", "diff.renames", "true"]);
    fs::create_dir_all(repo.0.join(".git/info")).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "incoming\n").unwrap();
    fs::write(repo.0.join("incoming"), "private").unwrap();
    let target = repo.target();
    let error = repo.apply(&target, "merge").unwrap_err();
    assert!(error.message.contains("ignored"), "{error:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert_eq!(
        fs::read_to_string(repo.0.join("incoming")).unwrap(),
        "private"
    );
}

#[test]
fn ignored_files_survive_file_and_directory_replacements() {
    for replaces_directory in [true, false] {
        let repo = Repo::new();
        repo.git(&["switch", "-qc", "new-tip"]);
        let (incoming, private) = if replaces_directory {
            ("item", "item/private")
        } else {
            fs::create_dir(repo.0.join("item")).unwrap();
            ("item/new", "item")
        };
        repo.commit(incoming);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
        repo.commit("local");
        let target = repo.target();
        fs::create_dir_all(repo.0.join(".git/info")).unwrap();
        fs::write(repo.0.join(".git/info/exclude"), private).unwrap();
        if replaces_directory {
            fs::create_dir(repo.0.join("item")).unwrap();
        }
        fs::write(repo.0.join(private), "secret").unwrap();
        for mode in ["merge", "rebase"] {
            let error = repo.apply(&target, mode).unwrap_err();
            assert!(error.message.contains("ignored"), "{error:?}");
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
            assert_eq!(fs::read_to_string(repo.0.join(private)).unwrap(), "secret");
        }
    }
}

#[test]
fn rebase_preserves_ignored_files_written_only_by_intermediate_commits() {
    let repo = Repo::new();
    repo.advance();
    repo.git(&["config", "core.ignorecase", "true"]);
    repo.commit("creds[1]");
    repo.git(&["rm", "-q", "creds[1]"]);
    repo.git(&["commit", "-qm", "stop tracking credentials"]);
    repo.git(&["commit", "--allow-empty", "-qm", "empty"]);
    repo.commit("local");
    fs::create_dir_all(repo.0.join(".git/info")).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "creds*\n").unwrap();
    fs::write(repo.0.join("creds[1]"), "private").unwrap();
    let target = repo.target();
    let error = repo.apply(&target, "rebase").unwrap_err();
    assert!(error.message.contains("ignored"), "{error:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert_eq!(
        fs::read_to_string(repo.0.join("creds[1]")).unwrap(),
        "private"
    );
}

#[test]
fn reviewed_rebase_never_moves_unreviewed_local_branches() {
    let repo = Repo::new();
    repo.advance();
    repo.commit("first");
    repo.git(&["branch", "keep"]);
    let keep = repo.git(&["rev-parse", "keep"]);
    repo.commit("second");
    repo.git(&["config", "rebase.updateRefs", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD~2"]), target["upstreamHead"]);
    assert_eq!(repo.git(&["rev-parse", "keep"]), keep);
    assert_eq!(repo.git(&["config", "rebase.updateRefs"]), "true");
}
