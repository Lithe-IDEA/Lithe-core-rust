//! Protect names and local contents across all stages of an integration.

use super::*;

#[test]
fn missing_upstreams_with_the_same_short_name_keep_their_exact_destination() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/git/tracking-overview-v1.json"
    ))
    .unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 2);
    for case in cases {
        let repo = Repo::new();
        repo.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
        repo.git(&[
            "config",
            "remote.origin.fetch",
            case["fetch"].as_str().unwrap(),
        ]);
        let overview = || crate::tracking::command(json!({"root": repo.0})).unwrap();
        let missing = &overview()["branches"][0];
        for (key, expected) in case["missing"].as_object().unwrap() {
            assert_eq!(&missing[key], expected, "{key}: {missing}");
        }
        let preflight = pull_preflight(test_request(json!({"root": repo.0})).unwrap()).unwrap();
        assert!(preflight.update_target.is_none());

        // Restoring the destination gives preflight a commit to review.
        repo.git(&[
            "update-ref",
            missing["upstreamRef"].as_str().unwrap(),
            "HEAD",
        ]);
        let restored = &overview()["branches"][0];
        assert_eq!(restored["state"], "tracking");
        assert_eq!(restored["upstreamRef"], missing["upstreamRef"]);
        assert_eq!(repo.target()["upstream"], missing["upstreamRef"]);
    }
}

#[test]
fn tracking_never_promotes_an_unqualified_destination_to_a_full_ref() {
    let repo = Repo::new();
    repo.git(&["config", "remote.origin.fetch", "+refs/heads/main:main"]);
    let overview = crate::tracking::command(json!({"root": repo.0})).unwrap();
    let current = &overview["branches"][0];
    assert_eq!(current["upstreamSourceRef"], "refs/heads/main");
    assert!(current.get("upstreamRef").is_none(), "{current}");
}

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
        assert_eq!(after["upstreamSourceRef"], source_ref);
        assert!(!repo.0.join("incoming").exists());
    }
}

#[test]
fn reviewed_source_distinguishes_a_branch_named_after_a_tag() {
    let repo = Repo::new();
    repo.advance();
    let select = |source: &str| {
        repo.git(&[
            "config",
            "remote.origin.fetch",
            &format!("+{source}:refs/remotes/origin/main"),
        ]);
        repo.git(&["config", "branch.main.merge", source]);
        let branches = crate::tracking::command(json!({"root":repo.0})).unwrap();
        let branch = branches["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["current"] == true)
            .unwrap();
        assert_eq!(branch["upstreamBranch"], "refs/tags/release");
        (repo.target(), branch["upstreamSourceRef"].clone())
    };
    let (target, source) = select("refs/heads/refs/tags/release");
    let (after, next) = select("refs/tags/release");
    for key in [
        "branch",
        "head",
        "upstream",
        "upstreamHead",
        "upstreamRemote",
    ] {
        assert_eq!(target[key], after[key], "{key}");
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
    assert_eq!(source, "refs/heads/refs/tags/release");
    assert_eq!(next, "refs/tags/release");
    assert_eq!(target["upstreamSourceRef"], source);
    assert_eq!(after["upstreamSourceRef"], next);
}

#[test]
fn source_identity_never_uses_a_lossy_conversion() {
    let repo = Repo::new();
    repo.advance();
    let source = "refs/heads/r\u{fffd}";
    repo.raw_git(&[
        "config",
        "remote.origin.fetch",
        &format!("+{source}:refs/remotes/origin/main"),
    ]);
    repo.raw_git(&["config", "branch.main.merge", source]);
    let target = repo.target();
    assert_eq!(target["upstreamSourceRef"], source);
    // A different source can have identical lossy display text.
    let file = repo.0.join(".git/config");
    let mut bytes = fs::read(&file).unwrap();
    while let Some(at) = bytes
        .windows(3)
        .position(|part| part == "\u{fffd}".as_bytes())
    {
        bytes.splice(at..at + 3, [0xff]);
    }
    fs::write(&file, bytes).unwrap();
    let result = repo.apply(&target, "ffOnly");
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        target["head"],
        "{result:?}"
    );
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn a_legacy_target_is_readable_but_does_not_authorize_integration() {
    let repo = Repo::new();
    repo.advance();
    repo.commit("local");
    let pre = pull_preflight(test_request(json!({"root":repo.0})).unwrap()).unwrap();
    let mut legacy = json!(pre);
    for field in ["upstreamRemote", "upstreamSourceRef"] {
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

enum Skipped {
    Equivalent,
    IdenticalTips,
    DroppedMerge,
}

fn skipped_patch_destination(duplicate_move: bool, cause: Skipped) {
    let round_trip = matches!(cause, Skipped::IdenticalTips);
    let repo = Repo::new();
    fs::create_dir(repo.0.join("src")).unwrap();
    repo.commit("src/original");
    if !duplicate_move {
        repo.commit("src/secret.txt");
    }
    let shared_change = |description: &str| {
        if duplicate_move {
            repo.git(&["mv", "src", "dest"]);
        } else {
            repo.git(&["rm", "src/secret.txt"]);
        }
        repo.git(&["commit", "-qm", description]);
    };
    if matches!(cause, Skipped::DroppedMerge) {
        repo.advance();
        repo.git(&["switch", "-qc", "side"]);
        repo.commit("side");
        repo.git(&["switch", "-q", "main"]);
        repo.commit("first");
        repo.git(&["merge", "--no-ff", "--no-commit", "side"]);
        repo.git(&["config", "rebase.rebaseMerges", "false"]);
    } else {
        repo.git(&["switch", "-qc", "new-tip"]);
        shared_change("upstream patch");
        if duplicate_move {
            repo.git(&["mv", "dest", "src"]);
            repo.git(&["commit", "-qm", "restore directory"]);
        } else if round_trip {
            repo.commit("src/secret.txt");
        } else {
            repo.commit_text("src/secret.txt", "incoming");
        }
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
    }
    shared_change("local patch");
    let path = if duplicate_move {
        repo.commit_text("dest/secret.txt", "local patch");
        if round_trip {
            repo.git(&["rm", "dest/secret.txt"]);
            repo.git(&["commit", "-qm", "remove temporary patch"]);
            repo.git(&["mv", "dest", "src"]);
            repo.git(&["commit", "-qm", "local restore"]);
        }
        fs::create_dir_all(repo.0.join("src")).unwrap();
        "src/secret.txt"
    } else {
        repo.git(&["mv", "src", "dest"]);
        repo.git(&["commit", "-qm", "move remaining files"]);
        if round_trip {
            repo.git(&["mv", "dest", "src"]);
            repo.git(&["commit", "-qm", "local restore"]);
            repo.commit("src/secret.txt");
            fs::create_dir(repo.0.join("dest")).unwrap();
        }
        "dest/secret.txt"
    };
    if round_trip {
        assert_eq!(
            repo.git(&["rev-parse", "HEAD^{tree}"]),
            repo.git(&["rev-parse", "new-tip^{tree}"])
        );
    }
    assert_protected_relocation(&repo, path);
}

fn assert_protected_relocation(repo: &Repo, path: &str) -> (PathBuf, Value) {
    repo.git(&["config", "merge.directoryRenames", "true"]);
    fs::create_dir_all(repo.0.join(".git/info")).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), path).unwrap();
    let secret = repo.0.join(path);
    fs::write(&secret, "precious").unwrap();
    let target = repo.target();
    let result = repo.apply(&target, "rebase");
    assert_eq!(
        fs::read_to_string(&secret).ok().as_deref(),
        Some("precious"),
        "{result:?}"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
    (secret, target)
}

#[test]
fn skipped_deletion_can_relocate_a_restored_upstream_file() {
    skipped_patch_destination(false, Skipped::IdenticalTips);
    skipped_patch_destination(false, Skipped::Equivalent);
}

#[test]
fn skipped_rename_can_relocate_a_local_addition() {
    skipped_patch_destination(true, Skipped::IdenticalTips);
    skipped_patch_destination(true, Skipped::Equivalent);
}

#[test]
fn dropped_merge_deletion_can_relocate_a_restored_upstream_file() {
    skipped_patch_destination(false, Skipped::DroppedMerge);
}

#[test]
fn dropped_merge_rename_can_relocate_a_local_addition() {
    skipped_patch_destination(true, Skipped::DroppedMerge);
}

fn parallel_patch_destination(side_moves: bool, upstream_includes_main: bool) {
    let repo = Repo::new();
    fs::create_dir(repo.0.join("src")).unwrap();
    repo.commit("src/original");
    if !upstream_includes_main {
        repo.advance();
    }
    let change = |moves: bool| {
        if moves {
            repo.git(&["mv", "src", "dest"]);
            repo.git(&["commit", "-qm", "move directory"]);
        } else {
            repo.commit("src/secret.txt");
        }
    };
    repo.git(&["switch", "-qc", "side"]);
    change(side_moves);
    repo.git(&["switch", "-q", "main"]);
    change(!side_moves);
    if upstream_includes_main {
        repo.advance();
    }
    repo.git(&[
        "-c",
        "merge.directoryRenames=false",
        "merge",
        "--no-ff",
        "-m",
        "merge",
        "side",
    ]);
    repo.git(&["config", "rebase.rebaseMerges", "false"]);
    assert_protected_relocation(&repo, "dest/secret.txt");
}

#[test]
fn dropped_merge_can_replay_independent_changes_on_top_of_each_other() {
    parallel_patch_destination(false, false);
}

#[test]
fn parallel_move_may_fork_before_the_common_addition() {
    parallel_patch_destination(true, true);
}

#[test]
fn parallel_addition_may_fork_before_the_common_move() {
    parallel_patch_destination(false, true);
}

#[test]
fn directory_move_checks_files_inside_a_collapsed_untracked_repository() {
    for destination in ["dest", "dest/sub"] {
        let repo = moved_directory("src", destination);
        repo.commit("src/secret.txt");
        repo.git(&["init", "-q", "--template=", "dest"]);
        fs::create_dir_all(repo.0.join(destination)).unwrap();
        let (secret, target) =
            assert_protected_relocation(&repo, &format!("{destination}/secret.txt"));
        let unrelated = repo.0.join("dest/other.txt");
        fs::rename(&secret, &unrelated).unwrap();
        let result = repo.apply(&target, "rebase").unwrap();
        assert_eq!(result.exit_code, 0, "{result:?}");
        assert_eq!(fs::read_to_string(&unrelated).unwrap(), "precious");
    }
}

fn gitlink_replacement(mode: &str, directory: bool, link: &str) {
    let repo = Repo::new();
    let sub = Repo::new();
    repo.add_module_at(&sub, "dep", link);
    let dep = repo.0.join("dep");
    if directory {
        fs::create_dir(repo.0.join("src")).unwrap();
        repo.commit("src/original");
        repo.git(&["rm", ".gitmodules"]);
        repo.git(&["commit", "-qm", "keep only gitlink"]);
    }
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.git(&["rm", "-q", "--cached", link]);
    let saved = repo.0.join("saved-dep");
    fs::rename(&dep, &saved).unwrap();
    if directory {
        repo.git(&["mv", "src", "dep"]);
        repo.git(&["commit", "-qm", "move over gitlink"]);
    } else {
        repo.commit_text("dep", "ordinary file");
    }
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    if repo.0.join(link).exists() {
        fs::remove_dir(repo.0.join(link)).unwrap();
    }
    if dep.exists() {
        fs::remove_dir(&dep).unwrap();
    }
    fs::rename(&saved, &dep).unwrap();
    if directory {
        repo.git(&["config", "merge.directoryRenames", "true"]);
        repo.commit("src/secret.txt");
    }
    let path = repo.ignore_secret(link);
    let target = repo.target();
    let result = repo.apply(&target, mode);
    assert_eq!(
        fs::read_to_string(&path).ok().as_deref(),
        Some("local"),
        "{result:?}"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
    // Empty checkout directories need no protection.
    fs::rename(&dep, &saved).unwrap();
    fs::create_dir_all(repo.0.join(link)).unwrap();
    let result = repo.apply(&target, mode).unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
}

#[test]
fn replacing_a_gitlink_with_a_file_protects_the_checkout() {
    for mode in ["ffOnly", "merge", "rebase"] {
        gitlink_replacement(mode, false, "dep");
    }
}

#[test]
fn replacing_a_gitlink_with_a_moved_directory_protects_the_checkout() {
    gitlink_replacement("rebase", true, "dep");
}

#[test]
fn replacing_a_parent_of_a_gitlink_protects_the_checkout() {
    gitlink_replacement("ffOnly", false, "dep/checkout");
}

#[test]
fn restoring_a_gitlink_during_nonrecursive_replay_keeps_the_checkout() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    repo.advance();
    let oid = repo.git(&["rev-parse", "HEAD:dep"]);
    repo.git(&["rm", "-q", "--cached", "dep"]);
    repo.git(&["commit", "-qm", "remove only the pointer"]);
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        &oid,
        "dep",
    ]);
    repo.git(&["commit", "-qm", "restore only the pointer"]);
    let secret = repo.ignore_secret("dep");
    let target = repo.target();
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD:dep"]), oid);
    assert_eq!(repo.git(&["-C", "dep", "rev-parse", "HEAD"]), oid);
    assert_eq!(repo.git(&["rev-parse", "HEAD~2"]), target["upstreamHead"]);
    assert_eq!(fs::read_to_string(secret).unwrap(), "local");
}

#[test]
fn restoring_a_gitlink_cannot_hide_an_intermediate_file_or_child_gitlink() {
    for (mode, source, destination) in [
        ("100644", "HEAD:base", "dep"),
        ("160000", "HEAD:dep", "dep/child"),
    ] {
        let repo = Repo::new();
        let module = Repo::new();
        repo.add_module(&module);
        repo.advance();
        let oid = repo.git(&["rev-parse", source]);
        // Stage both changes without touching the populated checkout.
        repo.git(&["rm", "-q", "--cached", "dep"]);
        repo.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            mode,
            &oid,
            destination,
        ]);
        repo.git(&["commit", "-qm", "temporary replacement"]);
        repo.git(&["read-tree", "HEAD^"]);
        repo.git(&["commit", "-qm", "restore the pointer"]);
        let secret = repo.ignore_secret("dep");
        let target = repo.target();
        let result = repo.apply(&target, "rebase");
        assert_eq!(
            repo.git(&["rev-parse", "HEAD"]),
            target["head"],
            "{result:?}"
        );
        assert_eq!(fs::read_to_string(secret).unwrap(), "local");
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
    }
}

// The checkout survives a nonrecursive removal even though the parent's
// index no longer protects it when a later directory move is replayed.
fn relocated_over_checkout(link: &str, source: &str, added_last: bool, blocked: bool) {
    let repo = Repo::new();
    let module = Repo::new();
    fs::create_dir(repo.0.join("src")).unwrap();
    repo.commit("src/tracked");
    if !added_last {
        repo.add_module_at(&module, "dep", link);
    }
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.commit_text(&format!("src/{source}"), "incoming");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    if !added_last {
        repo.git(&["rm", "-q", "--cached", link]);
        repo.git(&["commit", "-qm", "remove pointer"]);
    }
    repo.git(&["mv", "src/tracked", "tracked"]);
    repo.git(&["commit", "-qm", "lift src to the root"]);
    if added_last {
        repo.add_module_at(&module, "dep", link);
    } else {
        let oid = module.git(&["rev-parse", "HEAD"]);
        repo.git(&["update-index", "--add", "--cacheinfo", "160000", &oid, link]);
        repo.git(&["commit", "-qm", "restore pointer"]);
    }
    repo.git(&["config", "merge.directoryRenames", "true"]);
    let note = repo.ignore_secret(link);
    fs::write(repo.0.join(".git/info/exclude"), "/dep\nsecret.txt\n").unwrap();
    assert!(repo.git(&["ls-files", "--others"]).is_empty());
    let target = repo.target();
    let result = repo.apply(&target, "rebase");
    assert_eq!(
        fs::read_to_string(&note).ok().as_deref(),
        Some("local"),
        "checkout changed during relocation: {result:?}"
    );
    if blocked {
        assert!(repo.0.join(link).join(".git").is_file());
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
        assert!(matches!(
            result.unwrap_err().code,
            ErrorCode::InvalidRequest
        ));
    } else {
        assert_eq!(result.unwrap().exit_code, 0);
        assert_eq!(fs::read_to_string(repo.0.join(source)).unwrap(), "incoming");
    }
}

#[test]
fn directory_move_protects_a_checkout_removed_during_replay() {
    relocated_over_checkout("dep", "dep", false, true);
    // A possible alias must be protected even if core.ignorecase
    // disagrees with the filesystem containing the checkout.
    relocated_over_checkout("dep", "DEP", false, true);
}

#[test]
fn directory_move_protects_a_checkout_removed_when_switching_to_the_target() {
    relocated_over_checkout("dep", "dep", true, true);
}

#[test]
fn directory_move_protects_an_ancestor_of_a_removed_checkout() {
    relocated_over_checkout("dep/child", "dep", false, true);
}

#[test]
fn directory_move_allows_a_distinct_sibling_of_a_restored_checkout() {
    relocated_over_checkout("dep", "dep2", false, false);
}

#[test]
fn directory_move_protects_a_file_inside_a_removed_checkout() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    fs::create_dir(repo.0.join("src")).unwrap();
    repo.commit("src/tracked");
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.commit_text("src/secret.txt", "incoming");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    let tracked = repo.git(&["rev-parse", "HEAD:src/tracked"]);
    let oid = repo.git(&["rev-parse", "HEAD:dep"]);
    repo.git(&["rm", "-q", "--cached", "dep"]);
    repo.git(&["commit", "-qm", "remove pointer"]);
    repo.git(&["rm", "-q", "src/tracked"]);
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "100644",
        &tracked,
        "dep/tracked",
    ]);
    repo.git(&["commit", "-qm", "relocate the directory"]);
    repo.git(&["rm", "-q", "--cached", "dep/tracked"]);
    repo.git(&["commit", "-qm", "remove marker"]);
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        &oid,
        "dep",
    ]);
    repo.git(&["commit", "-qm", "restore pointer"]);
    let note = repo.ignore_secret("dep");
    fs::write(repo.0.join(".git/info/exclude"), "/dep\nsecret.txt\n").unwrap();
    repo.git(&["config", "merge.directoryRenames", "true"]);
    let target = repo.target();
    let result = repo.apply(&target, "rebase");
    assert_eq!(fs::read_to_string(note).unwrap(), "local");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), target["head"]);
    assert!(matches!(
        result.unwrap_err().code,
        ErrorCode::InvalidRequest
    ));
}

#[test]
fn restoring_two_named_pointers_does_not_move_one_checkout_over_the_other() {
    rebase_restored_pointers(false);
}

#[test]
fn restoring_two_pointers_also_allows_a_following_unrelated_commit() {
    rebase_restored_pointers(true);
}

fn rebase_restored_pointers(follow_up: bool) {
    let repo = Repo::new();
    let module = Repo::new();
    let paths = ["a/dep", "b/dep"];
    repo.add_module_at(&module, "one", paths[0]);
    repo.add_module_at(&module, "two", paths[1]);
    let links = paths.map(|path| repo.git(&["rev-parse", &format!("HEAD:{path}")]));
    repo.advance();
    repo.git(&["rm", "-q", "--cached", paths[0], paths[1]]);
    repo.git(&["commit", "-qm", "drop both pointers"]);
    repo.git(&["read-tree", "HEAD^"]);
    repo.git(&["commit", "-qm", "restore both pointers"]);
    let base = if follow_up {
        repo.commit("unrelated");
        "HEAD~3"
    } else {
        "HEAD~2"
    };
    let notes = paths.map(|path| repo.ignore_secret(path));
    let target = repo.target();
    let result = repo.apply(&target, "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", base]), target["upstreamHead"]);
    assert_eq!(
        paths.map(|path| repo.git(&["rev-parse", &format!("HEAD:{path}")])),
        links
    );
    for note in notes {
        assert_eq!(fs::read_to_string(note).unwrap(), "local");
    }
}

#[test]
fn restoring_a_pointer_does_not_add_a_root_destination_to_another_patch() {
    let repo = Repo::new();
    let module = Repo::new();
    repo.add_module(&module);
    fs::create_dir(repo.0.join("src")).unwrap();
    repo.commit("src/tracked");
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.commit_text("src/dep", "incoming");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    let oid = repo.git(&["rev-parse", "HEAD:dep"]);
    repo.git(&["rm", "-q", "--cached", "dep"]);
    repo.git(&["commit", "-qm", "drop pointer"]);
    repo.git(&["mv", "src", "dest"]);
    repo.git(&["commit", "-qm", "move src to dest"]);
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        &oid,
        "dep",
    ]);
    repo.git(&["commit", "-qm", "restore pointer"]);
    repo.git(&["config", "merge.directoryRenames", "true"]);
    let note = repo.ignore_secret("dep");
    let result = repo.apply(&repo.target(), "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD:dep"]), oid);
    assert_eq!(
        fs::read_to_string(repo.0.join("dest/dep")).unwrap(),
        "incoming"
    );
    assert_eq!(fs::read_to_string(note).unwrap(), "local");
}

#[test]
fn temporary_removal_of_a_nested_pointer_is_not_a_directory_move() {
    let repo = Repo::new();
    let module = Repo::new();
    let link = "mods/dep";
    repo.add_module_at(&module, "dep", link);
    repo.advance();
    let oid = repo.git(&["rev-parse", "HEAD:mods/dep"]);
    repo.git(&["rm", "-q", "--cached", link]);
    repo.git(&["commit", "-qm", "remove only the pointer"]);
    repo.git(&["update-index", "--add", "--cacheinfo", "160000", &oid, link]);
    repo.git(&["commit", "-qm", "restore only the pointer"]);
    let note = repo.ignore_secret(link);
    let result = repo.apply(&repo.target(), "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD:mods/dep"]), oid);
    assert_eq!(fs::read_to_string(note).unwrap(), "local");
}

#[test]
fn directory_move_leaves_an_unrelated_root_file_of_the_same_name_alone() {
    let repo = Repo::new();
    fs::create_dir(repo.0.join("src")).unwrap();
    repo.commit("src/tracked");
    repo.git(&["switch", "-qc", "new-tip"]);
    repo.commit_text("src/note.txt", "incoming");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.git(&["mv", "src", "dest"]);
    repo.git(&["commit", "-qm", "move to another directory"]);
    repo.git(&["config", "merge.directoryRenames", "true"]);
    let note = repo.0.join("note.txt");
    fs::write(&note, "local").unwrap();
    let result = repo.apply(&repo.target(), "rebase").unwrap();
    assert_eq!(result.exit_code, 0, "{result:?}");
    assert_eq!(fs::read_to_string(&note).unwrap(), "local");
    assert_eq!(
        fs::read_to_string(repo.0.join("dest/note.txt")).unwrap(),
        "incoming"
    );
}

#[test]
fn directory_move_checks_the_root_even_when_a_nested_suffix_survives() {
    for (source, destination) in [
        ("src/tracked", "tracked"),
        ("src/nested/tracked", "nested/tracked"),
        ("src/nested/deeper/tracked", "nested/deeper/renamed"),
    ] {
        let repo = Repo::new();
        fs::create_dir_all(repo.0.join(source).parent().unwrap()).unwrap();
        repo.commit(source);
        repo.git(&["switch", "-qc", "new-tip"]);
        repo.commit("src/secret.txt");
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["switch", "-q", "main"]);
        fs::create_dir_all(repo.0.join(destination).parent().unwrap()).unwrap();
        repo.git(&["mv", source, destination]);
        repo.git(&["commit", "-qm", "lift contents of src"]);
        assert_protected_relocation(&repo, "secret.txt");
    }
}

#[test]
fn ordinary_deletion_needs_no_utf8_name_but_writes_and_removed_gitlinks_do() {
    // Build byte-exact trees without requiring a filesystem that can
    // materialize a legacy filename. Only the direction of the diff varies.
    for gitlink in [false, true] {
        let repo = Repo::new();
        let root = repo.0.to_str().unwrap();
        let clean = repo.git(&["rev-parse", "HEAD"]);
        let base = repo.git(&["rev-parse", "HEAD:base"]);
        let entry = if gitlink {
            format!("160000 commit {clean}")
        } else {
            format!("100644 blob {base}")
        };
        let tree = crate::execute_git(
            root,
            &["mktree".into()],
            Some(format!(
                "100644 blob {base}\tbase\n{entry}\t\"legacy-\\351\"\n"
            )),
        )
        .unwrap();
        assert_eq!(tree.exit_code, 0, "{tree:?}");
        let old = repo.git(&["commit-tree", tree.stdout.trim(), "-m", "legacy name"]);
        assert!(crate::push::check_tree_paths(root, &old, None).is_err());
        repo.git(&["update-ref", "HEAD", &old]);
        let deleted = crate::push::check_tree_paths(root, &clean, None);
        if gitlink {
            assert!(deleted.is_err());
        } else {
            assert!(!deleted.unwrap());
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
        assert_eq!(target["upstreamSourceRef"], "refs/heads/upstream");
        assert_eq!(target["upstreamSourceRef"], branch["upstreamSourceRef"]);
        assert_eq!(target["upstream"], branch["upstreamRef"]);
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
