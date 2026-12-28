//! Real repositories for the review-to-write boundary. Nothing contacts a server.

mod safety;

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

    // Store the fixture's metadata exactly as another host could write it.
    fn raw_git(&self, args: &[&str]) -> String {
        self.git(&[&["-c", "core.precomposeunicode=false"][..], args].concat())
    }

    fn commit(&self, name: &str) {
        self.commit_text(name, name);
    }

    fn commit_text(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
        self.git(&["add", "--", name]);
        self.git(&["commit", "-qm", name]);
    }

    fn transient_file(&self, name: &str) {
        fs::write(self.0.join(name), "incoming").unwrap();
        self.git(&["add", "-f", "--", name]);
        self.git(&["commit", "-qm", "add temporary file"]);
        self.git(&["rm", "-q", "--", name]);
        self.git(&["commit", "-qm", "remove temporary file"]);
    }

    fn advance(&self) {
        self.git(&["switch", "-qc", "new-tip"]);
        self.commit("incoming");
        self.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        self.git(&["switch", "-q", "main"]);
    }

    fn add_module(&self, module: &Self) {
        self.add_module_at(module, "dep", "dep");
    }

    fn add_module_at(&self, module: &Self, name: &str, path: &str) {
        self.raw_git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--name",
            name,
            "-q",
            &module.0.to_string_lossy().replace('\\', "/"),
            path,
        ]);
        self.git(&["commit", "-qm", "add submodule"]);
    }

    fn advance_module(&self, next: &str) {
        self.advance_module_at(next, "dep");
    }

    fn advance_module_at(&self, next: &str, path: &str) {
        self.git(&["switch", "-qc", "new-tip"]);
        self.raw_git(&["update-index", "--cacheinfo", "160000", next, path]);
        self.git(&["commit", "-qm", "advance submodule"]);
        self.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        self.git(&["switch", "-q", "main"]);
    }

    fn ignore_secret(&self, relative: &str) -> PathBuf {
        let excludes = self.0.join(".git/info/exclude");
        fs::create_dir_all(excludes.parent().unwrap()).unwrap();
        fs::write(&excludes, "secret.txt\n").unwrap();
        self.git(&[
            "-C",
            relative,
            "config",
            "core.excludesFile",
            &excludes.to_string_lossy(),
        ]);
        let path = self.0.join(relative).join("secret.txt");
        fs::write(&path, "local").unwrap();
        // check-ignore rejects all pathspec magic, including inherited literal mode.
        self.git(&[
            "--no-literal-pathspecs",
            "-C",
            relative,
            "check-ignore",
            "-q",
            "secret.txt",
        ]);
        path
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
    assert_eq!(target["upstreamRemote"], ".");
    assert_eq!(target["upstreamSourceRef"], "refs/heads/new-tip");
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
        repo.add_module(&module);
        let before = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
        module.commit("dependency");
        let next = module.git(&["rev-parse", "HEAD"]);
        repo.advance_module(&next);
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
fn recursive_updates_preserve_ignored_files_before_moving_either_checkout() {
    for (mode, fetched) in [("ffOnly", true), ("rebase", true), ("merge", false)] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.add_module(&module);
        let secret = repo.ignore_secret("dep");
        let before = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
        module.commit("secret.txt");
        repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
        if fetched {
            repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
        }
        repo.git(&["config", "submodule.recurse", "true"]);
        let target = repo.target();
        let result = repo.apply(&target, mode);
        assert_eq!(
            fs::read_to_string(&secret).unwrap(),
            "local",
            "{mode}: {result:?}"
        );
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), before);
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
    }
}

#[test]
fn recursive_updates_reject_hidden_checkout_drift_even_when_the_gitlink_is_unchanged() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    let secret = repo.ignore_secret("dep");
    module.commit("secret.txt");
    let next = module.git(&["rev-parse", "HEAD"]);
    repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
    repo.git(&["update-index", "--cacheinfo", "160000", &next, "dep"]);
    repo.git(&["commit", "-qm", "advance without updating child checkout"]);
    repo.git(&["config", "submodule.dep.ignore", "all"]);
    repo.advance();
    repo.git(&["config", "submodule.recurse", "true"]);
    assert!(repo.git(&["status", "--porcelain"]).is_empty());
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly");
    assert_eq!(fs::read_to_string(&secret).unwrap(), "local", "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::GitCheckoutChanged
    ));
}

#[test]
fn recursive_updates_allow_unrelated_ignored_files_in_changed_and_unchanged_modules() {
    for changed in [false, true] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.add_module(&module);
        let secret = repo.ignore_secret("dep");
        if changed {
            module.commit("elsewhere");
            repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
            repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
        } else {
            repo.advance();
        }
        repo.git(&["config", "submodule.recurse", "true"]);
        let target = repo.target();
        assert_eq!(repo.apply(&target, "ffOnly").unwrap().exit_code, 0);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
        assert_eq!(fs::read_to_string(&secret).unwrap(), "local");
    }
}

#[test]
fn recursive_updates_check_nested_module_destinations() {
    let repo = Repo::new();
    let module = Repo::new();
    let nested = Repo::new();
    module.add_module(&nested);
    repo.add_module(&module);
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "-C",
        "dep",
        "submodule",
        "update",
        "--init",
    ]);
    let secret = repo.ignore_secret("dep/dep");
    nested.commit("secret.txt");
    let tip = nested.git(&["rev-parse", "HEAD"]);
    module.git(&["update-index", "--cacheinfo", "160000", &tip, "dep"]);
    module.git(&["commit", "-qm", "advance nested module"]);
    repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
    repo.git(&["-C", "dep/dep", "fetch", "-q", "origin"]);
    repo.git(&[
        "-C",
        "dep",
        "fetch",
        "--no-recurse-submodules",
        "-q",
        "origin",
    ]);
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly");
    assert_eq!(fs::read_to_string(&secret).unwrap(), "local", "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn recursive_rebase_scans_merge_parents_only_when_git_recreates_the_merge() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    repo.git(&["branch", "old-side"]);
    module.commit("new-dependency");
    repo.git(&["-C", "dep", "pull", "--ff-only"]);
    repo.git(&["add", "dep"]);
    repo.git(&["commit", "-qm", "upstream advances dependency"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);

    // Only the merge's second parent has the old gitlink. The two
    // non-merge commits to replay both change ordinary files.
    repo.git(&["switch", "-q", "old-side"]);
    repo.commit("old-side.txt");
    repo.git(&["switch", "-q", "main"]);
    repo.commit("local");
    repo.git(&["merge", "--no-edit", "--no-ff", "old-side"]);
    repo.git(&["switch", "-qc", "new-tip", "origin/main"]);
    repo.commit("incoming");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();

    repo.git(&["config", "log.diffMerges", "combined"]);
    repo.git(&["config", "rebase.rebaseMerges", "true"]);
    let error = repo.apply(&target, "rebase").unwrap_err();
    assert!(error.message.contains("locally recorded"), "{error:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    repo.git(&["config", "rebase.rebaseMerges", "false"]);
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-list", "--count", "origin/main..HEAD"]), "2");
    assert_eq!(repo.git(&["show", "HEAD:local"]), "local");
    assert_eq!(repo.git(&["show", "HEAD:old-side.txt"]), "old-side.txt");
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
fn inherited_literal_pathspecs_cannot_hide_ignored_files() {
    let repo = Repo::new();
    fs::create_dir_all(repo.0.join(".git/info")).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "cache*\n").unwrap();
    fs::write(repo.0.join("cache[1]"), "local").unwrap();
    fs::write(repo.0.join("cache1"), "other").unwrap();
    let path = crate::commits::format_literal_pathspec("cache[1]", false);
    let args = crate::push::LocalFiles::Ignored.query(&[path], true);
    let output = crate::capture_git_with_environment(
        &repo.0.to_string_lossy(),
        &args,
        None,
        true,
        &[("GIT_LITERAL_PATHSPECS".into(), "1".into())],
    )
    .unwrap();
    assert_eq!(output.exit_code, 0, "{output:?}");
    assert_eq!(output.stdout, b"cache[1]\0");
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

#[test]
fn invalid_pull_ff_whitespace_never_creates_a_merge_commit() {
    let repo = Repo::new();
    repo.advance();
    repo.git(&["config", "pull.ff", " false "]);
    let target = repo.target();
    let error = repo.apply(&target, "merge").unwrap_err();
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
}

#[test]
fn recursive_merge_checks_the_result_tree_not_the_older_remote_gitlink() {
    let repo = Repo::new();
    let module = Repo::new();
    module.commit("secret.txt");
    repo.add_module(&module);
    repo.advance();
    module.git(&["rm", "secret.txt"]);
    module.git(&["commit", "-qm", "stop tracking the secret"]);
    repo.git(&["-C", "dep", "pull", "--ff-only"]);
    repo.git(&["add", "dep"]);
    repo.git(&["commit", "-qm", "local gitlink update"]);
    let path = repo.ignore_secret("dep");
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "merge").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(
        repo.git(&["rev-parse", "HEAD:dep"]),
        module.git(&["rev-parse", "HEAD"])
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "local");
}

#[test]
fn recursive_updates_skip_unregistered_gitlinks_alongside_a_registered_submodule() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    repo.git(&["clone", "-q", &module.0.to_string_lossy(), "embedded"]);
    repo.git(&["add", "embedded"]);
    repo.git(&["commit", "-qm", "a gitlink without a mapping"]);
    repo.advance();
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
}

#[test]
fn recursive_updates_skip_inactive_submodules_without_moving_the_child() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    let secret = repo.ignore_secret("dep");
    let before = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
    module.commit("secret.txt");
    repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
    repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
    repo.git(&["config", "submodule.dep.active", "false"]);
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
    assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), before);
    assert_eq!(fs::read_to_string(secret).unwrap(), "local");
}

#[test]
fn recursive_updates_accept_the_host_spelling_of_a_submodule_path() {
    let repo = Repo::new();
    let module = Repo::new();
    let child = if cfg!(windows) {
        "vendor/dep"
    } else {
        r"vendor\dep"
    };
    repo.add_module_at(&module, "dep", child);
    module.commit("incoming");
    let next = module.git(&["rev-parse", "HEAD"]);
    repo.advance_module_at(&next, child);
    repo.git(&["-C", child, "fetch", "-q", "origin"]);
    repo.git(&["config", "submodule.recurse", "true"]);
    let result = repo.apply(&repo.target(), "ffOnly").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["-C", child, "rev-parse", "HEAD"]), next);
}

#[test]
fn unicode_remote_check_uses_the_same_argument_as_git_fetch() {
    let repo = Repo::new();
    repo.git(&["config", "core.precomposeunicode", "true"]);
    let remote = "Cafe\u{301}";
    let key = format!("remote.{remote}.url");
    repo.raw_git(&["config", &key, "./decomposed"]);
    repo.raw_git(&["config", "remote.Café.url", "./composed"]);
    // ls-remote --get-url resolves the CLI name without contacting a server.
    let native = repo.git(&["ls-remote", "--get-url", remote]);
    assert_eq!(
        crate::fetch_remote_url(&repo.0.to_string_lossy(), remote).unwrap(),
        Some(native)
    );
}

#[test]
fn reviewed_unicode_branch_uses_its_own_ref_and_configuration() {
    let repo = Repo::new();
    repo.advance();
    repo.git(&["config", "core.precomposeunicode", "true"]);
    let branch = "Cafe\u{301}";
    repo.raw_git(&["branch", "-m", branch]);
    repo.raw_git(&["pack-refs", "--all"]);
    repo.raw_git(&["config", "branch.Café.rebase", "false"]);
    repo.raw_git(&["config", &format!("branch.{branch}.rebase"), "true"]);
    repo.raw_git(&[
        "config",
        &format!("branch.{branch}.mergeOptions"),
        "--no-ff",
    ]);

    let preflight = pull_preflight(test_request(json!({"root":repo.0})).unwrap()).unwrap();
    assert_eq!(preflight.configured_strategy, Some("rebase"));
    let target = preflight.update_target.unwrap();
    assert_eq!(target.branch, format!("refs/heads/{branch}"));
    // A branch-specific option requires checking upstream destinations
    // in addition to Git's default merge preview.
    let trees = crate::push::check_update_paths(
        &repo.0.to_string_lossy(),
        branch,
        &target.upstream_head,
        None,
    )
    .unwrap();
    assert!(trees.candidates.contains(&target.upstream_head));
}

// Git reads the stored bytes directly when updating. macOS may compose
// argv first when those same names are passed to a separate probe.
fn check_unicode_module(name: &str, path: &str, settings: &[(&str, &str)], active: bool) {
    let repo = Repo::new();
    let module = Repo::new();
    repo.git(&["config", "core.precomposeunicode", "true"]);
    repo.add_module_at(&module, name, path);
    let secret = repo.ignore_secret(path);
    module.commit("secret.txt");
    repo.advance_module_at(&module.git(&["rev-parse", "HEAD"]), path);
    repo.git(&["-C", path, "fetch", "-q", "origin"]);
    let before = repo.git(&["-C", path, "rev-parse", "HEAD"]);
    repo.raw_git(&["config", "--remove-section", &format!("submodule.{name}")]);
    for (key, value) in settings {
        repo.raw_git(&["config", "--add", key, value]);
    }
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly");
    assert_eq!(fs::read_to_string(secret).unwrap(), "local", "{result:?}");
    assert_eq!(repo.git(&["-C", path, "rev-parse", "HEAD"]), before);
    if active {
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
    } else {
        assert_eq!(result.unwrap().exit_code, 0);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
    }
}

#[test]
fn recursive_unicode_pathspec_preserves_both_exclusions_and_inclusions() {
    check_unicode_module(
        "dep",
        "Café",
        &[
            ("submodule.active", "."),
            ("submodule.active", ":(exclude)Cafe\u{301}"),
        ],
        true,
    );
    check_unicode_module("dep", "Café", &[("submodule.active", "Cafe\u{301}")], false);
}

#[test]
fn recursive_unicode_name_does_not_inherit_another_sections_active_flag() {
    check_unicode_module(
        "Cafe\u{301}",
        "dep",
        &[
            ("submodule.Cafe\u{301}.active", "true"),
            ("submodule.Café.active", "false"),
        ],
        true,
    );
}

#[test]
fn recursive_unicode_name_preserves_url_fallback() {
    check_unicode_module(
        "Cafe\u{301}",
        "dep",
        &[("submodule.Cafe\u{301}.url", "./local")],
        true,
    );
}

#[test]
fn recursive_unicode_path_matches_the_exact_tree_and_index_spelling() {
    check_unicode_module(
        "dep",
        "Cafe\u{301}",
        &[("submodule.dep.active", "true")],
        true,
    );
}

fn moved_directory(source: &str, destination: &str) -> Repo {
    let repo = Repo::new();
    fs::create_dir_all(repo.0.join(source)).unwrap();
    repo.commit(&format!("{source}/one"));
    repo.commit(&format!("{source}/two"));
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.git(&["mv", source, "intermediate"]);
    repo.git(&["commit", "-qm", "move again"]);
    fs::create_dir_all(repo.0.join(destination).parent().unwrap()).unwrap();
    repo.git(&["mv", "intermediate", destination]);
    repo.git(&["commit", "-qm", "move upstream directory"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo
}

#[test]
fn rebase_directory_moves_cannot_replace_ignored_files() {
    for (source, destination, nested, setting) in [
        ("a", "b", "", "conflict"),
        ("src/src", "dst/dst", "deeper/", "true"),
        ("old/pkg", "new/pkg", "", "true"),
    ] {
        let repo = moved_directory(source, destination);
        let original = format!("{source}/{nested}secret.txt");
        fs::create_dir_all(repo.0.join(&original).parent().unwrap()).unwrap();
        repo.commit(&original);
        repo.git(&["rm", &original]);
        repo.git(&["commit", "-qm", "removed before tip"]);
        let conflict = format!("{destination}/{nested}secret.txt");
        let secret = repo.0.join(&conflict);
        fs::create_dir_all(secret.parent().unwrap()).unwrap();
        fs::create_dir_all(repo.0.join(".git/info")).unwrap();
        fs::write(repo.0.join(".git/info/exclude"), &conflict).unwrap();
        fs::write(&secret, "local").unwrap();
        repo.git(&["config", "merge.directoryRenames", setting]);
        let target = repo.target();
        let result = repo.apply(&target, "rebase");
        assert_eq!(
            fs::read_to_string(&secret).unwrap(),
            "local",
            "{source}: {result:?}"
        );
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
    }
}

#[test]
fn rebase_directory_moves_preserve_git_behavior_without_an_ignored_collision() {
    for enabled in [true, false] {
        let repo = moved_directory("src", "dst");
        repo.commit("src/new.txt");
        let ignored = if enabled {
            "dst/other.txt"
        } else {
            "dst/new.txt"
        };
        fs::create_dir_all(repo.0.join("dst")).unwrap();
        fs::create_dir_all(repo.0.join(".git/info")).unwrap();
        fs::write(repo.0.join(".git/info/exclude"), ignored).unwrap();
        fs::write(repo.0.join(ignored), "local").unwrap();
        repo.git(&[
            "config",
            "merge.directoryRenames",
            if enabled { "true" } else { "false" },
        ]);
        let result = repo.apply(&repo.target(), "rebase").unwrap();
        assert_eq!(result.exit_code, 0, "{result:?}");
        let expected = if enabled {
            "dst/new.txt"
        } else {
            "src/new.txt"
        };
        assert_eq!(
            fs::read_to_string(repo.0.join(expected)).unwrap(),
            "src/new.txt"
        );
        assert_eq!(fs::read_to_string(repo.0.join(ignored)).unwrap(), "local");
    }
}

#[test]
fn rebase_directory_moves_do_not_infer_a_move_if_the_old_directory_still_exists() {
    let repo = Repo::new();
    fs::create_dir(repo.0.join("src")).unwrap();
    repo.commit("src/stays");
    repo.commit("src/moves");
    repo.git(&["switch", "-qc", "new-tip"]);
    fs::create_dir(repo.0.join("dst")).unwrap();
    repo.git(&["mv", "src/moves", "dst/moves"]);
    repo.git(&["commit", "-qm", "move one file only"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.commit("src/new.txt");
    fs::create_dir_all(repo.0.join("dst")).unwrap();
    fs::create_dir_all(repo.0.join(".git/info")).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "dst/new.txt").unwrap();
    fs::write(repo.0.join("dst/new.txt"), "local").unwrap();
    let result = repo.apply(&repo.target(), "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(
        fs::read_to_string(repo.0.join("src/new.txt")).unwrap(),
        "src/new.txt"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("dst/new.txt")).unwrap(),
        "local"
    );
}

#[test]
fn recursive_rebase_checks_registrations_restored_by_local_commits() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    let registration = repo.0.join(".gitmodules");
    let contents = fs::read(&registration).unwrap();
    repo.git(&["rm", "-q", ".gitmodules"]);
    repo.git(&["commit", "-qm", "base has only the gitlink"]);
    let secret = repo.ignore_secret("dep");
    let before = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
    module.commit("secret.txt");
    repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
    repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
    fs::write(registration, contents).unwrap();
    repo.git(&["add", ".gitmodules"]);
    repo.git(&["commit", "-qm", "register the existing checkout locally"]);
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "rebase");
    assert_eq!(fs::read_to_string(secret).unwrap(), "local", "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), before);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn recursive_update_rejects_drift_hidden_by_the_previous_submodule_name() {
    for setting in [
        "unset", "pattern", "disabled", "url", "other", "mixed", "exclude",
    ] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.add_module(&module);
        repo.git(&["switch", "-qc", "new-tip"]);
        repo.git(&[
            "config",
            "-f",
            ".gitmodules",
            "--rename-section",
            "submodule.dep",
            "submodule.renamed",
        ]);
        repo.git(&["commit", "-qam", "rename mapping without moving checkout"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
        module.commit("local");
        let before = module.git(&["rev-parse", "HEAD"]);
        repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
        repo.git(&["-C", "dep", "checkout", "-q", "--detach", &before]);
        repo.git(&["config", "submodule.dep.ignore", "all"]);
        if matches!(setting, "pattern" | "disabled") {
            repo.git(&["config", "submodule.active", "."]);
        }
        if setting == "disabled" {
            repo.git(&["config", "submodule.renamed.active", "false"]);
        }
        if matches!(setting, "other" | "mixed") {
            repo.git(&["config", "submodule.active", "other"]);
        }
        if setting == "mixed" {
            repo.git(&["config", "--add", "submodule.active", "dep*"]);
        }
        if setting == "exclude" {
            repo.git(&["config", "submodule.active", "dep*"]);
            repo.git(&["config", "--add", "submodule.active", ":(exclude)dep"]);
        }
        if matches!(setting, "url" | "other" | "exclude") {
            repo.git(&["config", "submodule.renamed.url", "./local"]);
        }
        repo.git(&["config", "submodule.recurse", "true"]);
        assert!(repo.git(&["status", "--porcelain"]).is_empty());
        let target = repo.target();
        let result = repo.apply(&target, "ffOnly");
        assert_eq!(
            repo.git(&["-C", "dep", "rev-parse", "HEAD"]),
            before,
            "{result:?}"
        );
        if matches!(setting, "unset" | "disabled" | "other" | "exclude") {
            assert_eq!(result.unwrap().exit_code, 0);
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
            continue;
        }
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::GitCheckoutChanged
        ));
    }
}

#[test]
fn recursive_update_can_add_the_first_gitlink_for_an_empty_registration() {
    for occupied in [false, true] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.git(&["config", "-f", ".gitmodules", "submodule.dep.path", "dep"]);
        repo.git(&[
            "config",
            "-f",
            ".gitmodules",
            "submodule.dep.url",
            &module.0.to_string_lossy().replace('\\', "/"),
        ]);
        repo.git(&["add", ".gitmodules"]);
        repo.git(&["commit", "-qm", "register the path only"]);
        let next = module.git(&["rev-parse", "HEAD"]);
        repo.git(&["switch", "-qc", "new-tip"]);
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000",
            &next,
            "dep",
        ]);
        repo.git(&["commit", "-qm", "add first gitlink"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
        if occupied {
            module.commit("unrelated");
            repo.git(&["clone", "-q", &module.0.to_string_lossy(), "dep"]);
            repo.git(&["config", "submodule.active", "."]);
        }
        repo.git(&["config", "submodule.recurse", "true"]);
        let target = repo.target();
        if occupied {
            let result = repo.apply(&target, "ffOnly");
            assert!(matches!(
                result.unwrap_err().code,
                ErrorCode::GitCheckoutChanged
            ));
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
            assert_eq!(
                repo.git(&["-C", "dep", "rev-parse", "HEAD"]),
                module.git(&["rev-parse", "HEAD"])
            );
            continue;
        }
        let result = repo.apply(&target, "ffOnly").unwrap();
        assert_eq!(result.exit_code, 0, "{result:?}");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
        assert_eq!(repo.git(&["rev-parse", "HEAD:dep"]), next);
        assert!(!repo.0.join("dep/.git").exists());
    }
}

/// Run the real write with an isolated, inherited Git environment. Use the
/// same bounded process-tree cleanup as other Git integration tests.
fn isolated(test: &mut std::process::Command, case: &str) {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(60);
    let result = lithe_git_host::run(test, None, || Instant::now() >= deadline, || {}, |_, _| {});
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.failure.is_none()
            && result.status.is_some_and(|status| status.success())
            && stdout.contains("test result: ok. 1 passed;"),
        "{case}: {stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn explicit_pull_settings_use_the_same_file_for_inspection_and_save() {
    const ROOT: &str = "LITHE_TEST_SCOPED_PULL_SETTINGS";
    if let Ok(root) = std::env::var(ROOT) {
        for scope in ["local", "global"] {
            let update = |expected: &str, value: Option<&str>| {
                crate::configuration::dispatch(
                    json!({
                        "root": root, "scope": scope, "key": "pull.ff",
                        "expectedValues": [expected], "value": value,
                    }),
                    true,
                )
            };
            let values = |view: Value| {
                view["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|field| field["key"] == "pull.ff")
                    .unwrap()["configuredValues"]
                    .clone()
            };
            let view =
                crate::configuration::dispatch(json!({"root":root,"scope":scope}), false).unwrap();
            assert_eq!(values(view), json!(["true"]));
            assert_eq!(
                values(update("true", Some("only")).unwrap()),
                json!(["only"])
            );
            let stale = update("true", Some("false")).unwrap_err();
            assert!(matches!(stale.code, ErrorCode::InvalidRequest));
            assert_eq!(values(update("only", None).unwrap()), json!([]));
        }
        return;
    }
    let repo = Repo::new();
    let selected = repo.0.join(".git/selected-config");
    let global = repo.0.join(".git/test-global");
    let inherited = "[pull]\nff = false\n";
    fs::write(&selected, inherited).unwrap();
    fs::write(&global, "[pull]\nff = true\n").unwrap();
    let mut test = std::process::Command::new(std::env::current_exe().unwrap());
    test.args([
        "--exact",
        "tests::reviewed_pull::explicit_pull_settings_use_the_same_file_for_inspection_and_save",
    ])
    .env(ROOT, &repo.0)
    .env("HOME", &repo.0)
    .env("USERPROFILE", &repo.0)
    .env("XDG_CONFIG_HOME", &repo.0)
    .env("GIT_CONFIG", &selected)
    .env("GIT_CONFIG_GLOBAL", &global);
    isolated(&mut test, "scoped pull configuration under GIT_CONFIG");
    assert_eq!(fs::read_to_string(selected).unwrap(), inherited);
    assert!(!fs::read_to_string(global).unwrap().contains("ff ="));
    assert!(!repo
        .git(&["config", "--local", "--list"])
        .contains("pull.ff="));
}

#[test]
fn update_checks_use_the_settings_of_the_git_command_they_guard() {
    const REQUEST: &str = "LITHE_TEST_SELECTED_CONFIG_UPDATE";
    if let Ok(request) = std::env::var(REQUEST) {
        let (request, protect): (Value, bool) = serde_json::from_str(&request).unwrap();
        let result = write(test_request(request).unwrap()).unwrap();
        if protect {
            assert!(
                matches!(
                    result.operation_error.as_ref().map(|error| &error.code),
                    Some(ErrorCode::InvalidRequest)
                ),
                "{result:?}"
            );
            return;
        }
        assert!(
            result.operation_error.is_none() && result.exit_code == 0,
            "{result:?}"
        );
        return;
    }
    let apply = |repo: &Repo,
                 target: &Value,
                 mode: &str,
                 config_text: &str,
                 literal: bool,
                 protect: bool| {
        let config = repo.0.join(".git/selected-config");
        fs::write(&config, config_text).unwrap();
        let request = json!({"root":repo.0, "operation":"pullReviewed", "expectedUpdate":target, "mode":mode});
        let mut test = std::process::Command::new(std::env::current_exe().unwrap());
        test.args([
            "--exact",
            "tests::reviewed_pull::update_checks_use_the_settings_of_the_git_command_they_guard",
        ]);
        test.env(REQUEST, json!([request, protect]).to_string())
            .env("GIT_CONFIG", &config)
            .env_remove("GIT_LITERAL_PATHSPECS");
        if literal {
            test.env("GIT_LITERAL_PATHSPECS", "1");
        }
        isolated(
            &mut test,
            &format!("selected configuration, mode={mode}, literal={literal}, protect={protect}"),
        );
    };
    for (recursive, literal, protect) in [
        (true, true, false),
        (false, false, false),
        (true, false, true),
    ] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.add_module(&module);
        let secret = protect.then(|| repo.ignore_secret("dep"));
        // On case-insensitive hosts this spelling would replace the local file.
        let incoming = if repo.0.join("dep/SECRET.txt").exists() {
            repo.git(&["-C", "dep", "config", "core.ignorecase", "true"]);
            "SECRET.txt"
        } else {
            "secret.txt"
        };
        module.commit(incoming);
        let next = module.git(&["rev-parse", "HEAD"]);
        repo.advance_module(&next);
        repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
        let old = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
        // Git pull ignores the file selected only for git config.
        let chosen = if recursive {
            repo.git(&["config", "submodule.recurse", "true"]);
            repo.git(&["config", "pull.ff", "false"]);
            "[submodule]\n  recurse = false\n  active = other\n[pull]\n  ff = true\n"
        } else {
            "[submodule]\n  recurse = true\n[pull]\n  ff = false\n"
        };
        let target = repo.target();
        apply(&repo, &target, "merge", chosen, literal, protect);
        if let Some(secret) = secret {
            assert_eq!(fs::read_to_string(secret).unwrap(), "local");
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
            continue;
        }
        if recursive {
            assert_eq!(repo.git(&["rev-parse", "HEAD^2"]), target["upstreamHead"]);
            assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), next);
        } else {
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
            assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), old);
        }
    }
    // A selected file cannot disable a directory move that rebase will
    // carry out using the repository's own settings.
    let repo = moved_directory("a", "b");
    repo.commit("a/secret.txt");
    repo.git(&["config", "merge.directoryRenames", "true"]);
    fs::create_dir_all(repo.0.join("b")).unwrap();
    let secret = repo.ignore_secret("b");
    let target = repo.target();
    apply(
        &repo,
        &target,
        "rebase",
        "[merge]\n  directoryRenames = false\n",
        false,
        true,
    );
    assert_eq!(fs::read_to_string(secret).unwrap(), "local");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
}

#[test]
fn recursive_updates_keep_activity_patterns_when_protecting_ignored_files() {
    const EXPECTED: &str = "LITHE_TEST_DEP_ACTIVITY";
    // Give each Git invocation the same inherited setting as its preflight.
    // Never change the parent test process's environment.
    let Ok(expected) = std::env::var(EXPECTED) else {
        for (mode, expected) in [
            (Some("1"), "skip"),
            (Some("0"), "protect"),
            (None, "protect"),
            (Some("on"), "skip"),
            (Some("off"), "protect"),
            (Some("2"), "skip"),
            (Some("1"), "explicit"),
            (None, "excluded"),
            (None, "oversized"),
            (None, "attribute"),
        ] {
            let mut test = std::process::Command::new(std::env::current_exe().unwrap());
            test.args(["--exact", "tests::reviewed_pull::recursive_updates_keep_activity_patterns_when_protecting_ignored_files"]);
            test.env(EXPECTED, expected)
                .env_remove("GIT_LITERAL_PATHSPECS");
            if let Some(value) = mode {
                test.env("GIT_LITERAL_PATHSPECS", value);
            }
            isolated(
                &mut test,
                &format!("literal mode {mode:?} should {expected}"),
            );
        }
        return;
    };
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    let secret = repo.ignore_secret("dep");
    module.commit("secret.txt");
    repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
    repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
    if expected == "attribute" {
        repo.git(&["switch", "-q", "new-tip"]);
        fs::write(repo.0.join(".gitattributes"), "dep incoming\n").unwrap();
        repo.git(&["add", ".gitattributes"]);
        repo.git(&["commit", "-qm", "activate dep on the incoming tree"]);
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
    }
    // Remove the per-module override so Git evaluates submodule.active.
    repo.git(&["config", "submodule.dep.active", "true"]);
    repo.git(&["config", "--unset", "submodule.dep.active"]);
    let selector = match expected.as_str() {
        "explicit" => "dep".to_owned(),
        "excluded" => ":(exclude)dep".to_owned(),
        "oversized" => "x".repeat(crate::LS_FILES_PATHSPEC_BUDGET),
        "attribute" => ":(attr:incoming)dep".to_owned(),
        _ => "dep*".to_owned(),
    };
    repo.git(&["config", "submodule.active", &selector]);
    repo.git(&["config", "submodule.recurse", "true"]);
    let before = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly");
    assert_eq!(fs::read_to_string(secret).unwrap(), "local", "{result:?}");
    assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), before);
    if matches!(expected.as_str(), "skip" | "excluded") {
        assert_eq!(result.unwrap().exit_code, 0);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
        return;
    }
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn recursive_rebase_skips_registrations_removed_upstream_without_a_local_patch() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    let secret = repo.ignore_secret("dep");
    let before = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
    module.commit("secret.txt");
    let next = module.git(&["rev-parse", "HEAD"]);
    repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.git(&["rm", "-q", ".gitmodules"]);
    repo.git(&["update-index", "--cacheinfo", "160000", &next, "dep"]);
    repo.git(&[
        "commit",
        "-qm",
        "remove registration and advance the embedded repository",
    ]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.commit("unrelated");
    repo.git(&["config", "submodule.recurse", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD^"]), target["upstreamHead"]);
    assert!(!repo.0.join(".gitmodules").exists());
    assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), before);
    assert_eq!(fs::read_to_string(secret).unwrap(), "local");
}
