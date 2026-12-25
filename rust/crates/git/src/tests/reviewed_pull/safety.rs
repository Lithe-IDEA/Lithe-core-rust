//! Protect names and local contents across all stages of an integration.

use super::*;

#[test]
fn switching_upstream_source_without_changing_the_tracking_ref_stops_the_write() {
    for (remote, source) in [("mirror", "main"), ("origin", "release/topic")] {
        let repo = Repo::new();
        repo.advance();
        let target = repo.target();
        if remote == "mirror" {
            repo.git(&["remote", "add", "mirror", "./other.git"]);
        }
        let source_ref = format!("refs/heads/{source}");
        repo.git(&[
            "config",
            &format!("remote.{remote}.fetch"),
            &format!("+{source_ref}:refs/remotes/origin/main"),
        ]);
        repo.git(&["config", "branch.main.remote", remote]);
        repo.git(&["config", "branch.main.merge", &source_ref]);
        let after = repo.target();
        for key in ["branch", "head", "upstream", "upstreamHead"] {
            assert_eq!(after[key], target[key], "{key}");
        }
        let result = repo.apply(&target, "ffOnly");
        assert_eq!(
            repo.git(&["rev-parse", "HEAD"]),
            target["head"],
            "{result:?}"
        );
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::GitCheckoutChanged
        ));
        assert_eq!(after["upstreamRemote"], remote);
        assert_eq!(after["upstreamBranch"], source);
        assert!(!repo.0.join("incoming").exists());
    }
}

#[test]
fn a_legacy_target_is_readable_but_does_not_authorize_integration() {
    let repo = Repo::new();
    repo.advance();
    repo.commit("local");
    let pre = pull_preflight(test_request(json!({"root":repo.0})).unwrap()).unwrap();
    let mut legacy = json!(pre);
    for field in ["upstreamRemote", "upstreamBranch"] {
        legacy["updateTarget"]
            .as_object_mut()
            .unwrap()
            .remove(field);
    }
    let result = repo.apply(&legacy["updateTarget"], "merge");
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        legacy["updateTarget"]["head"],
        "{result:?}"
    );
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::GitCheckoutChanged
    ));
    let confirm = |preflight: &Value| {
        crate::update_plan::command(json!({
            "stage":"inspect", "preflight":preflight, "interactive":true,
            "confirmation":{"preflight":legacy,"strategy":"merge"}
        }))
        .unwrap()
    };
    assert_eq!(confirm(&legacy)["step"], "pull");
    assert_eq!(confirm(&json!(pre))["blocker"], "stateChanged");
}

#[test]
fn replay_cannot_move_an_upstream_addition_over_local_files() {
    for round_trip in [false, true] {
        let repo = Repo::new();
        fs::create_dir(repo.0.join("src")).unwrap();
        repo.commit("src/tracked");
        repo.git(&["switch", "-qc", "new-tip"]);
        repo.commit_text("src/secret.txt", "remote");
        if round_trip {
            repo.commit_text(".gitignore", "*.txt\n");
        }
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
        repo.git(&["mv", "src", "dest"]);
        repo.git(&["commit", "-qm", "move source"]);
        if round_trip {
            repo.git(&["mv", "dest", "src"]);
            repo.git(&["commit", "-qm", "restore source"]);
            repo.git(&["config", "merge.directoryRenames", "true"]);
            fs::create_dir(repo.0.join("dest")).unwrap();
        } else {
            repo.git(&["config", "merge.directoryRenames", "conflict"]);
            fs::create_dir_all(repo.0.join(".git/info")).unwrap();
            fs::write(repo.0.join(".git/info/exclude"), "*.txt\n").unwrap();
        }
        let secret = repo.0.join("dest/secret.txt");
        fs::write(&secret, "precious").unwrap();
        let target = repo.target();
        let result = repo.apply(&target, "rebase");
        assert_eq!(
            fs::read_to_string(&secret).ok().as_deref(),
            Some("precious"),
            "{result:?}"
        );
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        if round_trip {
            fs::rename(&secret, repo.0.join("dest/unrelated.txt")).unwrap();
            let result = repo.apply(&target, "rebase").unwrap();
            assert_eq!(result.exit_code, 0, "{result:?}");
            assert_eq!(
                fs::read_to_string(repo.0.join("dest/unrelated.txt")).unwrap(),
                "precious"
            );
        }
    }
}

#[test]
fn missing_upstream_cannot_resolve_to_a_tag_with_its_full_name() {
    let repo = Repo::new();
    let remote = Repo::new();
    repo.git(&[
        "remote",
        "set-url",
        "origin",
        &remote.0.to_string_lossy().replace('\\', "/"),
    ]);
    repo.git(&["push", "-q", "origin", "main:upstream"]);
    repo.git(&["branch", "-u", "origin/upstream"]);
    let target = repo.target();
    remote.git(&["switch", "-qc", "other", "upstream"]);
    remote.commit("unrelated");
    remote.git(&["tag", "refs/remotes/origin/upstream"]);
    remote.git(&["branch", "-D", "upstream"]);
    repo.git(&["fetch", "-q", "--prune", "--", "origin"]);
    assert_eq!(
        repo.git(&["rev-parse", "refs/tags/refs/remotes/origin/upstream"]),
        remote.git(&["rev-parse", "HEAD"])
    );
    let preflight = pull_preflight(test_request(json!({"root":repo.0})).unwrap()).unwrap();
    assert!(preflight.update_target.is_none(), "{preflight:?}");
    assert_eq!((preflight.ahead, preflight.behind), (0, 0));
    let error = repo.apply(&target, "ffOnly").unwrap_err();
    assert!(matches!(error.code, ErrorCode::GitCheckoutChanged));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(!repo.0.join("unrelated").exists());
}

#[test]
fn replay_uses_the_upstream_reflog_even_with_an_ambiguous_tag() {
    let repo = Repo::new();
    repo.advance();
    repo.commit("dropped");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["tag", "refs/remotes/origin/main"]);
    repo.commit("local");
    repo.git(&["update-ref", "refs/remotes/origin/main", "new-tip"]);
    let preflight = pull_preflight(test_request(json!({"root":repo.0})).unwrap()).unwrap();
    assert_eq!((preflight.ahead, preflight.behind), (2, 1));
    let target = json!(preflight)["updateTarget"].clone();
    assert_eq!(target["upstreamHead"], repo.git(&["rev-parse", "new-tip"]));
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["log", "--format=%s"]), "local\nincoming\nbase");
}

#[test]
fn recursive_updates_reject_hidden_tracked_edits_before_moving_the_parent() {
    for staged in [false, true] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.add_module(&module);
        let old = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
        module.commit_text(if staged { "different" } else { "base" }, "incoming");
        repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
        repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
        repo.git(&["config", "submodule.dep.ignore", "all"]);
        repo.git(&["config", "submodule.recurse", "true"]);
        let target = repo.target();
        fs::write(repo.0.join("dep/base"), "local").unwrap();
        if staged {
            repo.git(&["-C", "dep", "add", "base"]);
        }
        assert!(repo
            .git(&["status", "--porcelain", "--untracked-files=no"])
            .is_empty());
        let result = repo.apply(&target, "ffOnly");
        assert_eq!(
            repo.git(&["rev-parse", "HEAD"]),
            target["head"],
            "{result:?}"
        );
        assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), old);
        assert_eq!(
            fs::read_to_string(repo.0.join("dep/base")).unwrap(),
            "local"
        );
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::GitCheckoutChanged
        ));
    }
}

#[test]
fn recursive_updates_check_hidden_tracked_edits_in_nested_modules() {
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
    repo.advance();
    repo.git(&["config", "submodule.recurse", "true"]);
    repo.git(&["-C", "dep", "config", "submodule.dep.ignore", "all"]);
    let target = repo.target();
    fs::write(repo.0.join("dep/dep/base"), "local").unwrap();
    assert!(repo
        .git(&["status", "--porcelain", "--untracked-files=no"])
        .is_empty());
    let result = repo.apply(&target, "rebase");
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        target["head"],
        "{result:?}"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("dep/dep/base")).unwrap(),
        "local"
    );
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::GitCheckoutChanged
    ));
}

#[test]
fn recursive_updates_protect_unregistered_children_of_an_unfetched_module() {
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
    module.git(&["rm", ".gitmodules"]);
    module.git(&["commit", "-qm", "keep only the gitlink"]);
    repo.git(&["-C", "dep", "pull", "--ff-only"]);
    repo.git(&["add", "dep"]);
    repo.git(&["commit", "-qm", "accept removed registration"]);
    let secret = repo.ignore_secret("dep/dep");
    nested.commit("secret.txt");
    let tip = nested.git(&["rev-parse", "HEAD"]);
    module.git(&[
        "restore",
        "--source=HEAD^",
        "--staged",
        "--worktree",
        ".gitmodules",
    ]);
    module.git(&["update-index", "--cacheinfo", "160000", &tip, "dep"]);
    module.git(&["commit", "-qm", "restore registration and move child"]);
    repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
    repo.git(&["config", "submodule.recurse", "true"]);
    // No network is needed, even if a faulty check attempts the update.
    repo.git(&["-C", "dep", "remote", "set-url", "origin", "./missing.git"]);
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly");
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        target["head"],
        "{result:?}"
    );
    assert_eq!(fs::read_to_string(&secret).unwrap(), "local");
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn merge_checks_paths_moved_by_a_branch_strategy_option() {
    for collision in [true, false] {
        let repo = Repo::new();
        fs::create_dir(repo.0.join("a")).unwrap();
        repo.commit("a/seed");
        repo.git(&["switch", "-qc", "new-tip"]);
        repo.commit("a/secret.txt");
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
        repo.git(&["mv", "a", "b"]);
        repo.git(&["commit", "-qm", "move locally"]);
        repo.git(&["config", "merge.directoryRenames", "true"]);
        repo.git(&["config", "merge.renames", "false"]);
        repo.git(&["config", "branch.main.mergeOptions", "-Xfind-renames"]);
        let path = if collision { "b" } else { "other" };
        fs::create_dir_all(repo.0.join(path)).unwrap();
        let secret = repo.ignore_secret(path);
        let target = repo.target();
        let result = repo.apply(&target, "merge");
        assert_eq!(fs::read_to_string(&secret).unwrap(), "local", "{result:?}");
        if collision {
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
            assert!(matches!(
                result.unwrap_err().code,
                ErrorCode::InvalidRequest
            ));
        } else {
            assert_eq!(result.unwrap().exit_code, 0);
            assert_eq!(
                fs::read_to_string(repo.0.join("b/secret.txt")).unwrap(),
                "a/secret.txt"
            );
        }
    }
}

#[test]
fn merge_does_not_trust_a_preview_for_a_different_strategy() {
    let repo = Repo::new();
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.commit("secret.txt");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    fs::create_dir(repo.0.join("b")).unwrap();
    repo.git(&["mv", "base", "b/base"]);
    repo.git(&["commit", "-qm", "nest repository"]);
    repo.git(&["config", "pull.twohead", "subtree"]);
    let secret = repo.ignore_secret("b");
    let target = repo.target();
    let result = repo.apply(&target, "merge");
    assert_eq!(fs::read_to_string(&secret).unwrap(), "local", "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn replay_checks_physical_aliases_in_file_and_directory_names() {
    for (tracked, local, ignore_case) in [
        ("Été.txt", "été.txt", "true"),
        ("A/secret.txt", "a/secret.txt", "false"),
    ] {
        let repo = Repo::new();
        repo.advance();
        repo.git(&["config", "core.ignorecase", ignore_case]);
        fs::create_dir_all(repo.0.join(tracked).parent().unwrap()).unwrap();
        repo.transient_file(tracked);
        fs::create_dir_all(repo.0.join(local).parent().unwrap()).unwrap();
        fs::create_dir_all(repo.0.join(".git/info")).unwrap();
        fs::write(repo.0.join(".git/info/exclude"), "*.txt\n").unwrap();
        fs::write(repo.0.join(local), "precious").unwrap();
        let aliases = repo.0.join(tracked).exists();
        let target = repo.target();
        let result = repo.apply(&target, "rebase");
        assert_eq!(
            fs::read_to_string(repo.0.join(local)).ok().as_deref(),
            Some("precious"),
            "{tracked}: {result:?}"
        );
        if aliases {
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
            assert!(matches!(
                result.unwrap_err().code,
                ErrorCode::InvalidRequest
            ));
        } else {
            assert_eq!(result.unwrap().exit_code, 0);
        }
    }
}

// A later replay step can overwrite this file when the preceding step
// introduced an ignore rule. It is visible and untracked at preflight.
fn check_untracked_replay(repo: &Repo, path: &str) {
    let target = repo.target();
    let secret = repo.0.join(path);
    fs::write(&secret, "precious local").unwrap();
    assert_eq!(
        repo.git(&["ls-files", "--others", "--exclude-standard", "--", path]),
        path
    );
    let result = repo.apply(&target, "rebase");
    assert_eq!(
        fs::read_to_string(&secret).ok().as_deref(),
        Some("precious local"),
        "{result:?}"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn replay_preserves_untracked_files_ignored_only_on_the_new_base() {
    let repo = Repo::new();
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.commit_text(".gitignore", "secret.txt\n");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.transient_file("secret.txt");
    check_untracked_replay(&repo, "secret.txt");
}

#[test]
fn replay_preserves_untracked_files_under_temporary_nested_rules() {
    let repo = Repo::new();
    repo.advance();
    fs::create_dir(repo.0.join("dir")).unwrap();
    repo.commit_text("dir/.gitignore", "secret.txt\n");
    repo.transient_file("dir/secret.txt");
    repo.git(&["rm", "dir/.gitignore"]);
    repo.git(&["commit", "-qm", "remove ignore rule"]);
    fs::create_dir_all(repo.0.join("dir")).unwrap();
    check_untracked_replay(&repo, "dir/secret.txt");
}

#[test]
fn replay_preserves_untracked_files_at_moved_destinations() {
    let repo = moved_directory("src", "dst");
    repo.git(&["config", "merge.directoryRenames", "true"]);
    repo.git(&["switch", "-q", "new-tip"]);
    repo.commit_text("dst/.gitignore", "secret.txt\n");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.transient_file("src/secret.txt");
    fs::create_dir_all(repo.0.join("dst")).unwrap();
    check_untracked_replay(&repo, "dst/secret.txt");
}

#[test]
fn replay_allows_unrelated_untracked_files_and_keeps_git_refusals() {
    let repo = Repo::new();
    repo.advance();
    repo.transient_file("secret.txt");
    let target = repo.target();
    fs::write(repo.0.join("incoming"), "local").unwrap();
    for mode in ["merge", "rebase"] {
        // An untracked collision at the initial checkout is a Git command
        // failure, not a preflight error.
        let result = repo.apply(&target, mode).unwrap();
        assert_ne!(result.exit_code, 0, "{result:?}");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert_eq!(
            fs::read_to_string(repo.0.join("incoming")).unwrap(),
            "local"
        );
    }
    fs::remove_file(repo.0.join("incoming")).unwrap();
    fs::create_dir(repo.0.join("other")).unwrap();
    fs::write(repo.0.join("other/secret.txt"), "local").unwrap();
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(
        fs::read_to_string(repo.0.join("other/secret.txt")).unwrap(),
        "local"
    );
}

#[test]
fn replay_preserves_untracked_files_in_submodules() {
    for fetched in [true, false] {
        let repo = Repo::new();
        let module = Repo::new();
        module.transient_file("secret.txt");
        repo.add_module(&module);
        let old = repo.git(&["-C", "dep", "rev-parse", "HEAD"]);
        module.git(&["switch", "-qc", "incoming", "HEAD~2"]);
        module.commit_text(".gitignore", "secret.txt\n");
        repo.advance_module(&module.git(&["rev-parse", "HEAD"]));
        if fetched {
            repo.git(&["-C", "dep", "fetch", "-q", "origin"]);
        } else {
            repo.git(&["-C", "dep", "remote", "set-url", "origin", "./missing.git"]);
        }
        repo.git(&["config", "submodule.recurse", "true"]);
        let target = repo.target();
        let secret = repo.0.join("dep/secret.txt");
        fs::write(&secret, "precious local").unwrap();
        let result = repo.apply(&target, "rebase");
        assert_eq!(
            fs::read_to_string(&secret).ok().as_deref(),
            Some("precious local"),
            "{fetched}: {result:?}"
        );
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), old);
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
    }
}

#[test]
fn replay_checks_the_root_commit_regardless_of_log_settings() {
    let repo = Repo::new();
    repo.git(&["switch", "--orphan", "other"]);
    repo.transient_file("secret.txt");
    repo.git(&["branch", "-M", "main"]);
    repo.git(&["branch", "-u", "origin/main"]);
    repo.git(&["config", "log.showRoot", "false"]);
    repo.git(&["config", "log.showSignature", "true"]);
    repo.git(&["config", "log.showNotes", "true"]);
    repo.git(&["notes", "add", "-m", "extra log output"]);
    let secret = repo.ignore_secret(".");
    let target = repo.target();
    let result = repo.apply(&target, "rebase");
    assert_eq!(
        fs::read_to_string(&secret).ok().as_deref(),
        Some("local"),
        "{result:?}"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn replay_checks_the_whole_tree_from_a_nested_request() {
    let repo = Repo::new();
    fs::create_dir(repo.0.join("nested")).unwrap();
    repo.commit("nested/file");
    repo.advance();
    repo.transient_file("secret.txt");
    repo.git(&["config", "diff.relative", "true"]);
    let secret = repo.ignore_secret(".");
    let target = repo.target();
    let request = test_request(json!({
        "root":repo.0.join("nested"), "operation":"pullReviewed", "mode":"rebase", "expectedUpdate":target
    })).unwrap();
    let result = write(request).unwrap();
    assert_eq!(
        fs::read_to_string(&secret).ok().as_deref(),
        Some("local"),
        "{result:?}"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.operation_error.unwrap().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn replay_directory_moves_check_aliases_even_when_ignorecase_is_disabled() {
    let repo = moved_directory("src", "dst");
    repo.git(&["config", "merge.directoryRenames", "true"]);
    repo.git(&["config", "core.ignorecase", "false"]);
    repo.commit("src/SECRET.txt");
    fs::create_dir_all(repo.0.join("dst")).unwrap();
    let secret = repo.ignore_secret("dst");
    fs::write(repo.0.join(".git/info/exclude"), "*.txt\n").unwrap();
    let aliases = repo.0.join("dst/SECRET.txt").exists();
    let target = repo.target();
    let result = repo.apply(&target, "rebase");
    assert_eq!(fs::read_to_string(&secret).unwrap(), "local", "{result:?}");
    if aliases {
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
    } else {
        assert_eq!(result.unwrap().exit_code, 0);
    }
}

#[test]
fn a_case_only_rename_of_the_tracked_file_is_safe() {
    let repo = Repo::new();
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.git(&["mv", "base", "temporary"]);
    repo.git(&["mv", "temporary", "BASE"]);
    repo.git(&["commit", "-qm", "rename tracked path"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    let target = repo.target();
    let result = repo.apply(&target, "ffOnly").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["upstreamHead"]);
    assert_eq!(repo.git(&["ls-files"]), "BASE");
}

#[cfg(unix)]
#[test]
fn replay_does_not_follow_an_untracked_symlink_in_a_parent_component() {
    let repo = Repo::new();
    let outside = Repo::new();
    repo.advance();
    fs::create_dir(repo.0.join("link")).unwrap();
    repo.transient_file("link/secret.txt");
    let link = repo.0.join("link");
    lithe_platform::entries::create_symlink(&outside.0, &link).unwrap();
    let target = repo.target();
    let result = repo.apply(&target, "rebase");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert_eq!(fs::read_link(&link).unwrap(), outside.0);
    assert!(!outside.0.join("secret.txt").exists());
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn update_fetch_follows_the_real_upstream_when_a_config_file_is_selected() {
    const REQUEST: &str = "LITHE_TEST_UPDATE_FETCH_ROOT";
    if let Ok(root) = std::env::var(REQUEST) {
        // Ordinary configuration display still respects the selected file.
        assert_eq!(
            crate::read_git_config_value(&root, "remote.origin.url").unwrap(),
            None
        );
        let global =
            crate::configuration::dispatch(json!({"root":root, "scope":"global"}), false).unwrap();
        assert!(
            global["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|field| field["key"] == "pull.ff"
                    && field["configuredValues"] == json!(["only"]))
        );
        let tracking = crate::tracking::command(json!({"root":root})).unwrap();
        let branch = tracking["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["current"] == true)
            .unwrap();
        assert_eq!(branch["upstreamRemote"], "origin", "{branch}");
        assert_eq!(branch["upstreamBranch"], "upstream", "{branch}");
        assert!(tracking["remotes"]
            .as_array()
            .unwrap()
            .contains(&branch["upstreamRemote"]));
        // Desktop resolves the repository preferences through git.executionInspect
        // before supplying the tracked remote for this single invocation.
        let settings = crate::configuration::dispatch(json!({"root":root}), false).unwrap();
        assert!(settings["fetchError"].is_null(), "{settings}");
        let mut options = settings["fetchOptions"].clone();
        assert_eq!(options["prune"], false);
        assert_eq!(options["tags"], "none");
        options["remote"] = branch["upstreamRemote"].clone();
        let result = write(
            test_request(json!({
                "root":root, "operation":"fetch", "fetchOptions":options
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(
            result.operation_error.is_none() && result.exit_code == 0,
            "{result:?}"
        );
        let preflight = pull_preflight(test_request(json!({"root":root})).unwrap()).unwrap();
        assert_eq!((preflight.ahead, preflight.behind), (0, 1));
        let target = json!(preflight)["updateTarget"].clone();
        assert_eq!(target["upstreamRemote"], branch["upstreamRemote"]);
        assert_eq!(target["upstreamBranch"], branch["upstreamBranch"]);
        let plan = crate::update_plan::command(json!({
            "stage":"inspect", "interactive":true, "preflight":preflight
        }))
        .unwrap();
        assert_eq!(plan["step"], "pull");
        let result = write(
            test_request(json!({
                "root": root, "operation": "pullReviewed",
                "mode":plan["strategy"], "expectedUpdate":preflight.update_target
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(
            result.operation_error.is_none() && result.exit_code == 0,
            "{result:?}"
        );
        return;
    }
    let repo = Repo::new();
    let remote = Repo::new();
    repo.git(&[
        "remote",
        "set-url",
        "origin",
        &remote.0.to_string_lossy().replace('\\', "/"),
    ]);
    repo.git(&["push", "-qu", "origin", "main:upstream"]);
    remote.git(&["switch", "-q", "upstream"]);
    remote.git(&["mv", "base", "temporary"]);
    remote.git(&["mv", "temporary", "BASE"]);
    remote.commit("new");
    repo.git(&["config", "lithe.fetch.prune", "false"]);
    repo.git(&["config", "lithe.fetch.tags", "none"]);
    repo.git(&["config", "remote.origin.skipFetchAll", "true"]);
    let previous = repo.target();
    assert_eq!(previous["head"], previous["upstreamHead"]);
    let config = repo.0.join(".git/empty");
    fs::write(&config, "").unwrap();
    let mut test = std::process::Command::new(std::env::current_exe().unwrap());
    test.args(["--exact", "tests::reviewed_pull::safety::update_fetch_follows_the_real_upstream_when_a_config_file_is_selected"]);
    let global = repo.0.join(".git/test-global");
    fs::write(&global, "[pull]\nff = only\n").unwrap();
    test.env(REQUEST, &repo.0)
        .env("GIT_CONFIG", &config)
        .env("GIT_CONFIG_GLOBAL", global);
    isolated(&mut test, "current branch update under GIT_CONFIG");
    let updated = repo.target();
    assert_eq!(updated["upstreamHead"], remote.git(&["rev-parse", "HEAD"]));
    assert_eq!(updated["head"], updated["upstreamHead"]);
    assert_eq!(fs::read_to_string(repo.0.join("new")).unwrap(), "new");
    assert_eq!(repo.git(&["ls-files", "--", "BASE"]), "BASE");
    assert_eq!(fs::read_to_string(config).unwrap(), "");
}
