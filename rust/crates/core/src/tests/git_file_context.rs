//! `git.resolveFileContext` routes a path to the innermost repository that owns it.

use super::{git_commit_files::git, support::temporary_root};
use crate::execute_json;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let workspace = Self(temporary_root("file-context"));
        for child in ["first", "first/nested"] {
            let directory = workspace.0.join(child);
            fs::create_dir_all(&directory).unwrap();
            git(&directory, &["init", "-q"], None);
        }
        workspace
    }

    fn root(&self, name: &str) -> String {
        lithe_git::simplified_canonical_path(self.0.join(name).canonicalize().unwrap())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn routes_a_nested_path_to_the_nested_repository() {
    let workspace = Workspace::new();
    let response: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "resolve", "command": "git.resolveFileContext",
            "payload": {"root": workspace.root("first"), "path": "nested/file.txt"}
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["data"]["root"], workspace.root("first/nested"));
    assert_eq!(response["data"]["path"], "file.txt");
    assert_eq!(response["data"]["ownership"], "git");
}

#[test]
fn git_file_context_history_ignores_git_config_trace() {
    use std::process::Command;
    use std::time::{Duration, Instant};

    // Scope the trace environment to one test executable. The regular history
    // fixtures run against real Git under the same request dispatch as usual.
    let mut test = Command::new(std::env::current_exe().unwrap());
    test.env("GIT_TRACE", "1").args([
        "--exact",
        "tests::git_file_context::git_file_context_history_resolves_index_paths_in_the_selected_repository",
    ]);
    let deadline = Instant::now() + Duration::from_secs(10);
    let result = lithe_git_host::run(
        &mut test,
        None,
        || Instant::now() >= deadline,
        || {},
        |_, _| {},
    );
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.failure.is_none()
            && result.status.is_some_and(|status| status.success())
            && stdout.contains("test result: ok. 1 passed;"),
        "traced Git history fixture failed ({:?}):\n{stdout}\n{}",
        result.failure,
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn git_file_context_history_resolves_index_paths_in_the_selected_repository() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    let repository = Path::new(&root);
    git(
        repository,
        &["config", "core.precomposeUnicode", "false"],
        None,
    );
    let blob = String::from_utf8(git(
        repository,
        &["hash-object", "-w", "--stdin"],
        Some(b"fixture\n"),
    ))
    .unwrap();
    let blob = blob.trim();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/git/file-history-path-v1.json"
    ))
    .unwrap();

    let mut mismatches = Vec::new();
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let ignore_case = if case["ignoreCase"] == true {
            "true"
        } else {
            "false"
        };
        git(
            repository,
            &["config", "core.ignorecase", ignore_case],
            None,
        );
        git(repository, &["read-tree", "--empty"], None);
        let mut entries = Vec::new();
        for entry in case["index"].as_array().unwrap() {
            let stage = entry["stage"].as_u64().unwrap_or(0);
            write!(&mut entries, "100644 {blob} {stage}\t").unwrap();
            if let Some(path) = entry.as_str().or_else(|| entry["path"].as_str()) {
                entries.extend_from_slice(path.as_bytes());
            } else {
                entries.extend(
                    entry["bytes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|byte| u8::try_from(byte.as_u64().unwrap()).unwrap()),
                );
            }
            entries.push(0);
        }
        git(
            repository,
            &["update-index", "-z", "--index-info"],
            Some(&entries),
        );
        let response: Value = serde_json::from_str(&execute_json(
            &json!({
                "id": name, "command": "git.resolveFileContext",
                "payload": {"root":root,"path":case["path"],"forHistory":true},
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{name}: {response}");
        assert_eq!(response["data"]["path"], case["path"], "{name}");
        assert_eq!(response["data"]["root"], root, "{name}");
        assert_eq!(response["data"]["ownership"], "git", "{name}");
        if response["data"]["historyPath"] != case["historyPath"] {
            mismatches.push(format!(
                "{name}: returned {}, expected {}",
                response["data"]["historyPath"], case["historyPath"]
            ));
        }
    }

    let response: Value = serde_json::from_str(&execute_json(
        &json!({
            "id":"different checkout", "command":"git.resolveFileContext",
            "payload":{"root":root,"path":"nested/file.go","forHistory":true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(response["error"]["code"], "invalid_request", "{response}");
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

pub(super) fn large_history_index(repository: &Path) -> &'static str {
    git(repository, &["config", "core.ignorecase", "true"], None);
    let blob = git(
        repository,
        &["hash-object", "-w", "--stdin"],
        Some(b"fixture\n"),
    );
    let entry = format!("100644 {}\t", std::str::from_utf8(&blob).unwrap().trim());
    let padding = "x".repeat(231);
    // Each unrelated path takes 240 bytes including its NUL. The sole match
    // follows 33,600,000 bytes in Git's byte-sorted index output.
    let mut input = Vec::with_capacity(140_001 * (entry.len() + 240));
    for number in 0..140_000 {
        write!(input, "{entry}f{number:06}-{padding}\0").unwrap();
    }
    write!(input, "{entry}école.go\0").unwrap();
    git(
        repository,
        &["update-index", "-z", "--index-info"],
        Some(&input),
    );
    "école.go"
}

#[test]
fn git_file_context_history_reads_the_match_after_the_capture_limit() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    let expected = large_history_index(Path::new(&root));
    let response: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "large-history-index", "command": "git.resolveFileContext",
            "timeoutMilliseconds": 10_000,
            "payload": {"root":root,"path":"ÉCOLE.go","forHistory":true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["data"]["root"], root);
    assert_eq!(response["data"]["path"], "ÉCOLE.go");
    assert_eq!(response["data"]["historyPath"], expected);
}

#[test]
fn git_file_context_history_preserves_the_ordinary_git_capture_limit() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    large_history_index(Path::new(&root));
    let response: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "ordinary-index-capture", "command": "git.command",
            "timeoutMilliseconds": 12_000,
            "payload": {"root":root,"arguments":["ls-files", "-z"]},
        })
        .to_string(),
    ))
    .unwrap();
    assert_index_capture_limit(&response);
}

#[test]
fn git_file_context_menu_matches_shared_fixture() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    let other_root = workspace.root("first/nested");
    let repo = Path::new(&root);
    let submod_source = workspace.0.join("submod-source");
    fs::create_dir_all(&submod_source).unwrap();

    for (dir, args) in [
        (&submod_source, ["init", "-q", "-b", "main"].as_slice()),
        (
            &submod_source,
            ["config", "user.name", "Lithe Tests"].as_slice(),
        ),
        (
            &submod_source,
            ["config", "user.email", "test@example.com"].as_slice(),
        ),
        (
            &submod_source,
            ["config", "commit.gpgsign", "false"].as_slice(),
        ),
        (
            &submod_source,
            ["config", "core.autocrlf", "false"].as_slice(),
        ),
    ] {
        git(dir, args, None);
    }
    fs::write(submod_source.join("a.txt"), "submodule\n").unwrap();
    git(&submod_source, &["add", "--", "a.txt"], None);
    git(&submod_source, &["commit", "-qm", "submod initial"], None);

    for args in [
        ["config", "user.name", "Lithe Tests"].as_slice(),
        ["config", "user.email", "test@example.com"].as_slice(),
        ["config", "commit.gpgsign", "false"].as_slice(),
        ["config", "core.autocrlf", "false"].as_slice(),
    ] {
        git(repo, args, None);
    }

    let write = |rel: &str, contents: &str| {
        let full = repo.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(full, contents).unwrap();
    };

    write(".gitignore", "*.ignored\nignored_dir/\n");
    write("clean.txt", "clean\n");
    write("modified.txt", "initial\n");
    write("staged.txt", "initial\n");
    write("partial.txt", "initial\n");
    write(
        "rename-clean-src.txt",
        "rename clean 1\nrename clean 2\nrename clean 3\n",
    );
    write(
        "rename-mod-src.txt",
        "rename mod 1\nrename mod 2\nrename mod 3\nrename mod 4\n",
    );
    write(
        "rename-del-src.txt",
        "rename del 1\nrename del 2\nrename del 3\n",
    );
    write("dual.txt", "dual\n");
    write("bulk-other/tracked.txt", "sibling\n");
    write("force.ignored", "force clean\n");
    write("force-mod.ignored", "force initial\n");
    write("..notes.go", "notes initial\n");
    write("CASE[1].go", "case initial\n");
    write("-leading.txt", "leading initial\n");

    git(
        repo,
        &[
            "add",
            "--",
            ".gitignore",
            "clean.txt",
            "modified.txt",
            "staged.txt",
            "partial.txt",
            "rename-clean-src.txt",
            "rename-mod-src.txt",
            "rename-del-src.txt",
            "dual.txt",
            "bulk-other/tracked.txt",
            "..notes.go",
            "CASE[1].go",
            "-leading.txt",
        ],
        None,
    );
    git(
        repo,
        &["add", "-f", "--", "force.ignored", "force-mod.ignored"],
        None,
    );
    let submod_url = submod_source.to_string_lossy().replace('\\', "/");
    git(
        repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &submod_url,
            "submod",
        ],
        None,
    );
    git(repo, &["commit", "-qm", "initial"], None);

    write("modified.txt", "modified\n");
    write("staged.txt", "staged\n");
    git(repo, &["add", "--", "staged.txt"], None);
    write("partial.txt", "staged\n");
    git(repo, &["add", "--", "partial.txt"], None);
    write("partial.txt", "unstaged\n");
    write("added.txt", "added\n");
    git(repo, &["add", "--", "added.txt"], None);
    write("added-mod.txt", "added\n");
    git(repo, &["add", "--", "added-mod.txt"], None);
    write("added-mod.txt", "added modified\n");
    write("added-del.txt", "added deleted\n");
    git(repo, &["add", "--", "added-del.txt"], None);
    fs::remove_file(repo.join("added-del.txt")).unwrap();
    write("intent.txt", "intent\n");
    git(repo, &["add", "-N", "--", "intent.txt"], None);
    git(
        repo,
        &["mv", "rename-clean-src.txt", "rename-clean-dst.txt"],
        None,
    );
    git(
        repo,
        &["mv", "rename-mod-src.txt", "rename-mod-dst.txt"],
        None,
    );
    write(
        "rename-mod-dst.txt",
        "rename mod 1\nrename mod 2\nrename mod 3\nrename mod 4\nextra\n",
    );
    git(
        repo,
        &["mv", "rename-del-src.txt", "rename-del-dst.txt"],
        None,
    );
    fs::remove_file(repo.join("rename-del-dst.txt")).unwrap();
    git(repo, &["rm", "--cached", "-q", "--", "dual.txt"], None);

    for index in 1..=105 {
        write(&format!("bulk/item-{index:03}.txt"), "bulk\n");
    }
    write("bulk/a-sub/deep.txt", "deep\n");
    write("bulk/a-skip.ignored", "ignored\n");
    write("root.ignored", "ignored\n");
    write("ignored_dir/sub/inside.txt", "ignored\n");
    write("force-mod.ignored", "force modified\n");
    git(
        &repo.join("submod"),
        &["config", "core.autocrlf", "false"],
        None,
    );
    write("submod/a.txt", "dirty submodule\n");
    write("..notes.go", "notes modified\n");
    write("-leading.txt", "leading modified\n");

    let alias = {
        #[cfg(unix)]
        {
            let link = workspace.0.join("menu-alias");
            std::os::unix::fs::symlink(repo, &link).unwrap();
            link.to_string_lossy().into_owned()
        }
        #[cfg(not(unix))]
        {
            format!("{root}/.")
        }
    };

    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/git/file-menu-context-v1.json"
    ))
    .unwrap();
    let substitute = |value: &str| -> String {
        match value {
            "$ROOT" => root.clone(),
            "$ALIAS" => alias.clone(),
            "$OTHER" => other_root.clone(),
            other => other.to_string(),
        }
    };

    let mut mismatches = Vec::new();
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut payload = case["request"].clone();
        payload["root"] = json!(root);
        if let Some(entries) = payload
            .get_mut("pendingStaging")
            .and_then(Value::as_array_mut)
        {
            for entry in entries {
                if let Some(op_root) = entry.get("root").and_then(Value::as_str) {
                    entry["root"] = json!(substitute(op_root));
                }
            }
        }
        let response: Value = serde_json::from_str(&execute_json(
            &json!({
                "id": name,
                "command": "git.resolveFileContext",
                "timeoutMilliseconds": 10_000,
                "payload": payload,
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(response["ok"], true, "{name}: {response}");
        let mut expected = case["expected"].clone();
        expected["root"] = json!(root);
        if response["data"] != expected {
            mismatches.push(format!(
                "{name}:\n  actual:   {}\n  expected: {}",
                response["data"], expected
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn git_file_context_menu_handles_large_index_beyond_capture_limit() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    let repository = Path::new(&root);
    for args in [
        ["config", "user.name", "Lithe Tests"].as_slice(),
        ["config", "user.email", "test@example.com"].as_slice(),
        ["config", "commit.gpgsign", "false"].as_slice(),
    ] {
        git(repository, args, None);
    }

    let filler_blob = String::from_utf8(git(
        repository,
        &["hash-object", "-w", "--stdin"],
        Some(b"fixture\n"),
    ))
    .unwrap();
    let filler_blob = filler_blob.trim();
    let modified_blob = String::from_utf8(git(
        repository,
        &["hash-object", "-w", "--stdin"],
        Some(b"fixture v2\n"),
    ))
    .unwrap();
    let modified_blob = modified_blob.trim();
    let target_blob = String::from_utf8(git(
        repository,
        &["hash-object", "-w", "--stdin"],
        Some(b"target rename fixture\n"),
    ))
    .unwrap();
    let target_blob = target_blob.trim();
    let padding = "x".repeat(227);

    let mut head_entries = Vec::with_capacity(140_002 * 300);
    for number in 0..140_000 {
        write!(
            head_entries,
            "100644 {filler_blob}\tclean-dir/f{number:06}-{padding}\0"
        )
        .unwrap();
    }
    write!(head_entries, "100644 {filler_blob}\técole.go\0").unwrap();
    write!(head_entries, "100644 {target_blob}\ttarget-old.txt\0").unwrap();
    git(
        repository,
        &["update-index", "-z", "--index-info"],
        Some(&head_entries),
    );
    let tree = String::from_utf8(git(repository, &["write-tree"], None))
        .unwrap()
        .trim()
        .to_string();
    let commit = String::from_utf8(git(
        repository,
        &["commit-tree", &tree, "-m", "large index"],
        None,
    ))
    .unwrap()
    .trim()
    .to_string();
    git(repository, &["update-ref", "HEAD", &commit], None);

    git(repository, &["read-tree", "--empty"], None);
    let mut staged_entries = Vec::with_capacity(140_002 * 300);
    for number in 0..140_000 {
        write!(
            staged_entries,
            "100644 {modified_blob}\tclean-dir/f{number:06}-{padding}\0"
        )
        .unwrap();
    }
    write!(staged_entries, "100644 {filler_blob}\técole.go\0").unwrap();
    write!(staged_entries, "100644 {target_blob}\ttarget-new.txt\0").unwrap();
    git(
        repository,
        &["update-index", "-z", "--index-info"],
        Some(&staged_entries),
    );
    fs::write(repository.join("école.go"), "fixture\n").unwrap();
    fs::write(repository.join("target-new.txt"), "target rename fixture\n").unwrap();

    for arguments in [
        vec!["ls-files", "-z", "--", "clean-dir"],
        vec![
            "-c",
            "core.quotepath=false",
            "diff",
            "--cached",
            "--name-status",
            "-M",
            "-z",
            "HEAD",
        ],
    ] {
        let exceeded: Value = serde_json::from_str(&execute_json(
            &json!({
                "id": "exceeds-limit",
                "command": "git.command",
                "timeoutMilliseconds": 15_000,
                "payload": {"root": root, "arguments": arguments},
            })
            .to_string(),
        ))
        .unwrap();
        assert_index_capture_limit(&exceeded);
    }

    let clean: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "large-menu-clean",
            "command": "git.resolveFileContext",
            "timeoutMilliseconds": 30_000,
            "payload": {"root": root, "path": "école.go", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(clean["ok"], true, "{clean}");
    assert_eq!(clean["data"]["menu"]["tracked"], true, "{clean}");
    assert_eq!(
        clean["data"]["menu"]["actions"]["annotate"], true,
        "{clean}"
    );

    let directory: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "large-menu-directory",
            "command": "git.resolveFileContext",
            "timeoutMilliseconds": 30_000,
            "payload": {"root": root, "path": "clean-dir", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(directory["ok"], true, "{directory}");
    assert_eq!(directory["data"]["menu"]["tracked"], false, "{directory}");
    assert_eq!(directory["data"]["menu"]["ignored"], false, "{directory}");
    assert!(
        directory["data"]["menu"].get("change").is_none(),
        "{directory}"
    );

    let rename: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "large-menu-rename",
            "command": "git.resolveFileContext",
            "timeoutMilliseconds": 30_000,
            "payload": {"root": root, "path": "target-new.txt", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(rename["ok"], true, "{rename}");
    assert_eq!(rename["data"]["menu"]["tracked"], true, "{rename}");
    assert_eq!(rename["data"]["menu"]["change"]["status"], "R ", "{rename}");
    assert_eq!(
        rename["data"]["menu"]["change"]["originalPath"], "target-old.txt",
        "{rename}"
    );
}

#[test]
fn git_file_context_menu_handles_unborn_outside_and_untrusted_workspaces() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    let repo = Path::new(&root);
    fs::write(repo.join("staged.txt"), "staged\n").unwrap();
    git(repo, &["add", "--", "staged.txt"], None);
    fs::write(repo.join("untracked.txt"), "untracked\n").unwrap();

    let staged: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "unborn-staged",
            "command": "git.resolveFileContext",
            "payload": {"root": root, "path": "staged.txt", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(staged["ok"], true, "{staged}");
    assert_eq!(staged["data"]["menu"]["tracked"], false, "{staged}");
    assert_eq!(staged["data"]["menu"]["change"]["status"], "A ", "{staged}");
    assert_eq!(
        staged["data"]["menu"]["actions"]["unstage"], true,
        "{staged}"
    );

    let untracked: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "unborn-untracked",
            "command": "git.resolveFileContext",
            "payload": {"root": root, "path": "untracked.txt", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(untracked["ok"], true, "{untracked}");
    assert_eq!(untracked["data"]["menu"]["tracked"], false, "{untracked}");
    assert_eq!(
        untracked["data"]["menu"]["change"]["status"], "??",
        "{untracked}"
    );
    assert_eq!(
        untracked["data"]["menu"]["actions"]["stage"], true,
        "{untracked}"
    );

    let outside: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "outside-repo",
            "command": "git.resolveFileContext",
            "payload": {
                "root": root,
                "path": workspace.0.join("outside.txt"),
                "forMenu": true
            },
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(outside["ok"], true, "{outside}");
    assert!(outside["data"].is_null(), "{outside}");

    let untrusted: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "untrusted",
            "command": "git.resolveFileContext",
            "gitExecution": {"projectCodeAllowed": false},
            "payload": {"root": root, "path": "staged.txt", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(untrusted["ok"], false, "{untrusted}");
    assert_eq!(
        untrusted["error"]["code"], "git_untrusted_workspace",
        "{untrusted}"
    );
}

#[test]
fn git_file_context_menu_resolves_case_alias_for_clean_and_modified_files() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    let repo = Path::new(&root);
    for args in [
        ["config", "user.name", "Lithe Tests"].as_slice(),
        ["config", "user.email", "test@example.com"].as_slice(),
        ["config", "commit.gpgsign", "false"].as_slice(),
        ["config", "core.autocrlf", "false"].as_slice(),
        ["config", "core.ignorecase", "true"].as_slice(),
    ] {
        git(repo, args, None);
    }
    fs::write(repo.join("README.md"), "line 1\nline 2\n").unwrap();
    git(repo, &["add", "--", "README.md"], None);
    git(repo, &["commit", "-qm", "initial"], None);

    let clean_menu: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "case-alias-clean-menu",
            "command": "git.resolveFileContext",
            "payload": {"root": root, "path": "readme.md", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(clean_menu["ok"], true, "{clean_menu}");
    assert_eq!(clean_menu["data"]["path"], "readme.md", "{clean_menu}");
    assert!(clean_menu["data"]["historyPath"].is_null(), "{clean_menu}");
    assert_eq!(clean_menu["data"]["menu"]["tracked"], true, "{clean_menu}");
    assert_eq!(clean_menu["data"]["menu"]["ignored"], false, "{clean_menu}");
    assert!(
        clean_menu["data"]["menu"]["change"].is_null(),
        "{clean_menu}"
    );
    assert_eq!(
        clean_menu["data"]["menu"]["actions"]["annotate"], true,
        "{clean_menu}"
    );
    assert_eq!(
        clean_menu["data"]["menu"]["actions"]["showDiff"], false,
        "{clean_menu}"
    );

    fs::write(repo.join("README.md"), "line 1\nline 2 modified\n").unwrap();
    let modified: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "case-alias-modified",
            "command": "git.resolveFileContext",
            "payload": {"root": root, "path": "readme.md", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(modified["ok"], true, "{modified}");
    assert_eq!(modified["data"]["path"], "readme.md", "{modified}");
    assert_eq!(modified["data"]["menu"]["tracked"], true, "{modified}");
    assert_eq!(
        modified["data"]["menu"]["change"]["path"], "README.md",
        "{modified}"
    );
    assert_eq!(
        modified["data"]["menu"]["change"]["status"], " M",
        "{modified}"
    );
    assert_eq!(
        modified["data"]["menu"]["actions"]["showDiff"], true,
        "{modified}"
    );
    assert_eq!(
        modified["data"]["menu"]["actions"]["stage"], true,
        "{modified}"
    );
    assert_eq!(
        modified["data"]["menu"]["actions"]["rollback"], true,
        "{modified}"
    );
    assert_eq!(
        modified["data"]["menu"]["actions"]["annotate"], true,
        "{modified}"
    );

    git(repo, &["checkout", "--", "README.md"], None);
    let blob = String::from_utf8(git(
        repo,
        &["hash-object", "-w", "--stdin"],
        Some(b"line 1\nline 2\n"),
    ))
    .unwrap();
    let alias_entry = format!("100644 {} 0\tReadme.md\0", blob.trim());
    git(
        repo,
        &["update-index", "-z", "--index-info"],
        Some(alias_entry.as_bytes()),
    );

    let ambiguous: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "case-alias-ambiguous",
            "command": "git.resolveFileContext",
            "payload": {"root": root, "path": "readme.md", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(ambiguous["ok"], true, "{ambiguous}");
    assert_eq!(ambiguous["data"]["menu"]["tracked"], false, "{ambiguous}");
    assert_eq!(
        ambiguous["data"]["menu"]["actions"]["annotate"], false,
        "{ambiguous}"
    );

    let exact_with_ambiguous_sibling: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "case-alias-exact-wins",
            "command": "git.resolveFileContext",
            "payload": {"root": root, "path": "README.md", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(
        exact_with_ambiguous_sibling["ok"], true,
        "{exact_with_ambiguous_sibling}"
    );
    assert_eq!(
        exact_with_ambiguous_sibling["data"]["menu"]["tracked"], true,
        "{exact_with_ambiguous_sibling}"
    );
    assert_eq!(
        exact_with_ambiguous_sibling["data"]["menu"]["actions"]["annotate"], true,
        "{exact_with_ambiguous_sibling}"
    );

    git(repo, &["update-index", "--force-remove", "Readme.md"], None);
    git(repo, &["config", "core.ignorecase", "false"], None);
    let case_sensitive: Value = serde_json::from_str(&execute_json(
        &json!({
            "id": "case-alias-disabled",
            "command": "git.resolveFileContext",
            "payload": {"root": root, "path": "readme.md", "forMenu": true},
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(case_sensitive["ok"], true, "{case_sensitive}");
    assert_eq!(
        case_sensitive["data"]["menu"]["tracked"], false,
        "{case_sensitive}"
    );
    assert_eq!(
        case_sensitive["data"]["menu"]["actions"]["annotate"], false,
        "{case_sensitive}"
    );
}

#[test]
fn git_file_context_menu_honors_status_rename_limit_for_inexact_staged_renames() {
    let workspace = Workspace::new();
    let root = workspace.root("first");
    let repo = Path::new(&root);
    for args in [
        ["config", "user.name", "Lithe Tests"].as_slice(),
        ["config", "user.email", "test@example.com"].as_slice(),
        ["config", "commit.gpgsign", "false"].as_slice(),
        ["config", "core.autocrlf", "false"].as_slice(),
    ] {
        git(repo, args, None);
    }

    let alpha_old: String = (1..=30)
        .map(|line| format!("alpha-line-{line}\n"))
        .collect();
    let beta_old: String = (1..=30).map(|line| format!("beta-line-{line}\n")).collect();
    fs::write(repo.join("alpha-old.txt"), &alpha_old).unwrap();
    fs::write(repo.join("beta-old.txt"), &beta_old).unwrap();
    git(repo, &["add", "--", "alpha-old.txt", "beta-old.txt"], None);
    git(repo, &["commit", "-qm", "initial"], None);

    git(repo, &["rm", "-q", "alpha-old.txt", "beta-old.txt"], None);
    let alpha_new = format!("{alpha_old}alpha-edited\n");
    let beta_new = format!("{beta_old}beta-edited\n");
    fs::write(repo.join("gamma-new.txt"), alpha_new).unwrap();
    fs::write(repo.join("delta-new.txt"), beta_new).unwrap();
    git(repo, &["add", "--", "gamma-new.txt", "delta-new.txt"], None);

    let query = |id: &str| -> Value {
        serde_json::from_str(&execute_json(
            &json!({
                "id": id,
                "command": "git.resolveFileContext",
                "payload": {"root": root, "path": "gamma-new.txt", "forMenu": true},
            })
            .to_string(),
        ))
        .unwrap()
    };

    // status.renameLimit overrides a lower diff.renameLimit.
    git(repo, &["config", "diff.renameLimit", "1"], None);
    git(repo, &["config", "status.renameLimit", "10"], None);
    let overridden = query("status-limit-override");
    assert_eq!(overridden["ok"], true, "{overridden}");
    assert_eq!(overridden["data"]["menu"]["tracked"], true, "{overridden}");
    assert_eq!(
        overridden["data"]["menu"]["change"]["status"], "R ",
        "{overridden}"
    );
    assert_eq!(
        overridden["data"]["menu"]["change"]["originalPath"], "alpha-old.txt",
        "{overridden}"
    );

    // status.renameLimit=0 disables the limit even when diff.renameLimit=1.
    git(repo, &["config", "status.renameLimit", "0"], None);
    let unlimited = query("status-limit-zero");
    assert_eq!(unlimited["ok"], true, "{unlimited}");
    assert_eq!(
        unlimited["data"]["menu"]["change"]["status"], "R ",
        "{unlimited}"
    );
    assert_eq!(
        unlimited["data"]["menu"]["change"]["originalPath"], "alpha-old.txt",
        "{unlimited}"
    );

    // Unsetting status.renameLimit falls back to diff.renameLimit=1.
    git(repo, &["config", "--unset", "status.renameLimit"], None);
    let fallback_to_diff = query("status-limit-unset");
    assert_eq!(fallback_to_diff["ok"], true, "{fallback_to_diff}");
    assert_eq!(
        fallback_to_diff["data"]["menu"]["tracked"], false,
        "{fallback_to_diff}"
    );
    assert_eq!(
        fallback_to_diff["data"]["menu"]["change"]["status"], "A ",
        "{fallback_to_diff}"
    );
    assert!(
        fallback_to_diff["data"]["menu"]["change"]["originalPath"].is_null(),
        "{fallback_to_diff}"
    );

    // A lower status.renameLimit also caps detection even when diff.renameLimit is higher.
    git(repo, &["config", "diff.renameLimit", "10"], None);
    git(repo, &["config", "status.renameLimit", "1"], None);
    let capped_by_status = query("status-limit-lower");
    assert_eq!(capped_by_status["ok"], true, "{capped_by_status}");
    assert_eq!(
        capped_by_status["data"]["menu"]["tracked"], false,
        "{capped_by_status}"
    );
    assert_eq!(
        capped_by_status["data"]["menu"]["change"]["status"], "A ",
        "{capped_by_status}"
    );
    assert!(
        capped_by_status["data"]["menu"]["change"]["originalPath"].is_null(),
        "{capped_by_status}"
    );
}

pub(super) fn assert_index_capture_limit(response: &Value) {
    assert_eq!(response["error"]["code"], "process_failed");
    assert_eq!(
        response["error"]["message"],
        "Git output exceeded the capture limit"
    );
}
