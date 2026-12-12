use super::support::temporary_root;
use crate::execute_json;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

// Real Git runs through Core's bounded process owner; Drop also cleans fixtures
// when an assertion fails. The timed runner bounds each complete integration case.
struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let root = temporary_root("repository-discovery");
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn initialize(&self, path: &str) -> PathBuf {
        let root = self.0.join(path);
        fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "--template=", "-q", "-b", "main"]);
        root
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("Could not remove repository discovery fixture: {error}");
        }
    }
}

fn data(command: &str, payload: Value) -> Value {
    let response: Value = serde_json::from_str(&execute_json(
        &json!({
            "command": command, "timeoutMilliseconds": 5000, "payload": payload
        })
        .to_string(),
    ))
    .unwrap();
    assert_eq!(response["ok"], true, "{response}");
    response["data"].clone()
}

fn git(root: &Path, arguments: &[&str]) {
    let result = data("git.command", json!({"root": root, "arguments": arguments}));
    assert_eq!(result["exitCode"], 0, "{result}");
}

fn discover(root: &Path) -> Vec<String> {
    data("workspace.repositories", json!({"root": root}))["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect()
}

fn canonical(root: &Path) -> String {
    lithe_git::simplified_canonical_path(root.canonicalize().unwrap())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

fn folder_name(root: &Path) -> String {
    canonical(root).rsplit('/').next().unwrap().to_owned()
}

/// Role, ID and name of every discovered repository, in discovery order.
fn identities(root: &Path) -> Vec<(String, String, String)> {
    data("workspace.repositories", json!({"root": root}))["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let field = |name: &str| entry[name].as_str().unwrap().to_owned();
            (field("role"), field("id"), field("name"))
        })
        .collect()
}

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../../fixtures/workspace/repository-visibility-v1.json"
    ))
    .unwrap()
}

#[test]
fn discovery_excludes_hidden_and_generated_repositories_before_status_aggregation() {
    let workspace = Workspace::new();
    let fixture = fixture();
    for path in fixture["repositoryPaths"].as_array().unwrap() {
        workspace.initialize(path.as_str().unwrap());
    }
    fs::write(workspace.0.join(".gitignore"), ".build/\nmacos/.build/\n").unwrap();
    fs::write(
        workspace.0.join(".build/checkouts/SwiftTerm/local.txt"),
        "generated change",
    )
    .unwrap();
    let actual = discover(&workspace.0);
    let expected: Vec<_> = fixture["expectedRepositoryPaths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| canonical(&workspace.0.join(path.as_str().unwrap())))
        .collect();
    assert_eq!(actual, expected);
    // The parent ignores its cache and no dependency root is handed to the
    // product's status aggregation. This must not merely hide reference rows.
    let status = data(
        "git.status",
        json!({"root": workspace.0, "repositoryRoots": actual}),
    );
    assert!(!status["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|change| change["path"].as_str().unwrap().starts_with(".build/")));
}

#[test]
fn discovery_honors_explicit_hidden_roots_and_their_visible_nested_repositories() {
    let workspace = Workspace::new();
    for path in fixture()["explicitRepositoryPaths"].as_array().unwrap() {
        let path = path.as_str().unwrap();
        let root = workspace.initialize(path);
        let child = workspace.initialize(&format!("{path}/source"));
        workspace.initialize(&format!("{path}/.build/dependency"));
        assert_eq!(discover(&root), vec![canonical(&root), canonical(&child)]);
        let subdirectory = root.join("src");
        fs::create_dir_all(&subdirectory).unwrap();
        assert_eq!(discover(&subdirectory), vec![canonical(&root)]);
    }
}

#[test]
fn discovery_preserves_linked_worktrees_but_excludes_their_build_checkouts() {
    let workspace = Workspace::new();
    let root = workspace.initialize(".");
    git(
        &root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "initial",
        ],
    );
    let mut expected = vec![canonical(&root)];
    for container in [".worktree", ".worktrees"] {
        let checkout = root.join(container).join("topic");
        git(
            &root,
            &[
                "worktree",
                "add",
                "--detach",
                "-q",
                checkout.to_str().unwrap(),
                "HEAD",
            ],
        );
        assert!(checkout.join(".git").is_file());
        expected.push(canonical(&checkout));
        workspace.initialize(&format!("{container}/topic/.build/checkouts/dependency"));
    }
    assert_eq!(discover(&root), expected);
}

#[test]
fn discovery_respects_explicit_depth_limits() {
    let workspace = Workspace::new();
    let root = workspace.initialize(".");
    workspace.initialize("source/nested");
    let response = data(
        "workspace.repositories",
        json!({"root": root, "maxDepth": 0}),
    );
    assert_eq!(response["truncated"], true, "{response}");
    assert_eq!(response["maxDepth"], 0, "{response}");
    assert_eq!(
        response["repositories"],
        json!([{
            "path": canonical(&root), "id": ".",
            "name": folder_name(&root), "role": "workspace"
        }])
    );
}

#[cfg(unix)]
#[test]
fn discovery_does_not_follow_directory_symlinks() {
    let workspace = Workspace::new();
    let outside = Workspace::new();
    let root = workspace.initialize(".");
    outside.initialize(".");
    std::os::unix::fs::symlink(&outside.0, root.join("external")).unwrap();
    std::os::unix::fs::symlink(&root, root.join("cycle")).unwrap();
    assert_eq!(discover(&root), vec![canonical(&root)]);
}

#[test]
fn discovery_keys_repositories_by_their_place_relative_to_the_opened_folder() {
    let owned =
        |role: &str, id: &str, name: &str| (role.to_owned(), id.to_owned(), name.to_owned());
    let workspace = Workspace::new();
    // A folder outside every repository has no workspace repository; each nested
    // one is keyed and named by its path below the folder.
    workspace.initialize("backend");
    workspace.initialize("frontend/web");
    assert_eq!(
        identities(&workspace.0),
        vec![
            owned("nested", "backend", "backend"),
            owned("nested", "frontend/web", "frontend/web"),
        ]
    );

    // A folder inside a repository reaches the enclosing repository through `..`
    // segments, and that repository keeps its own folder name.
    let enclosing = workspace.initialize("mono");
    let opened = enclosing.join("packages").join("app");
    fs::create_dir_all(&opened).unwrap();
    workspace.initialize("mono/packages/app/vendor/lib");
    assert_eq!(
        identities(&opened),
        vec![
            owned("workspace", "../..", &folder_name(&enclosing)),
            owned("nested", "vendor/lib", "vendor/lib"),
        ]
    );

    // The repository at the opened folder is the workspace repository with ID `.`.
    assert_eq!(
        identities(&enclosing)[0],
        owned("workspace", ".", &folder_name(&enclosing))
    );
}

#[test]
fn discovery_excludes_nested_repositories_inside_gitignored_directories() {
    let workspace = Workspace::new();
    let root = workspace.initialize(".");
    workspace.initialize("ignored/child-a");
    workspace.initialize("ignored/nested/child-b");
    workspace.initialize("nested/ignored-dir/child-c");
    let visible = workspace.initialize("visible");
    fs::write(root.join(".gitignore"), "ignored/\nnested/ignored-dir/\n").unwrap();

    assert_eq!(discover(&root), vec![canonical(&root), canonical(&visible)]);

    // Explicit opt-out keeps scanning inside ignored directories.
    let all: Vec<String> = data(
        "workspace.repositories",
        json!({"root": root, "respectGitIgnore": false}),
    )["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(all.len(), 5, "{all:?}");
}

#[test]
fn discovery_excludes_nested_repositories_inside_excluded_directories_and_indexing_policy() {
    let workspace = Workspace::new();
    let root = workspace.initialize(".");
    let excluded_child = workspace.initialize("excluded/child-a");
    let sibling = workspace.initialize("excluded-sibling");
    let nested_excluded = workspace.initialize("nested/cache/child-b");
    let visible = workspace.initialize("visible");

    // Explicit excludedDirectories excludes exact subtree, not prefix-similar siblings.
    let explicit: Vec<String> = data(
        "workspace.repositories",
        json!({
            "root": root,
            "excludedDirectories": ["excluded", "nested/cache"]
        }),
    )["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        explicit,
        vec![canonical(&root), canonical(&sibling), canonical(&visible)]
    );

    // Active workspace.configureIndexing manual exclusions apply automatically to
    // workspace.repositories and clear when the exclusion is removed.
    struct LeaseGuard(PathBuf, u64);
    impl Drop for LeaseGuard {
        fn drop(&mut self) {
            let _ = serde_json::from_str::<Value>(&execute_json(
                &json!({
                    "command": "workspace.releaseIndexing",
                    "timeoutMilliseconds": 5000,
                    "payload": {"root": self.0, "ownerId": "git-discovery-test", "revision": self.1}
                })
                .to_string(),
            ));
        }
    }

    let status = data(
        "workspace.configureIndexing",
        json!({
            "root": root,
            "ownerId": "git-discovery-test",
            "manualExcludedDirectories": ["excluded", "nested/cache"],
            "includedDirectories": [],
            "gitIgnoreEnabled": true
        }),
    );
    let mut lease = LeaseGuard(root.clone(), status["revision"].as_u64().unwrap());

    assert_eq!(
        discover(&root),
        vec![canonical(&root), canonical(&sibling), canonical(&visible)]
    );

    // Explicitly opening an excluded directory as the workspace root still discovers it.
    assert_eq!(discover(&excluded_child), vec![canonical(&excluded_child)]);

    let updated = data(
        "workspace.configureIndexing",
        json!({
            "root": root,
            "ownerId": "git-discovery-test",
            "manualExcludedDirectories": [],
            "includedDirectories": [],
            "gitIgnoreEnabled": true
        }),
    );
    lease.1 = updated["revision"].as_u64().unwrap();

    assert_eq!(
        discover(&root),
        vec![
            canonical(&root),
            canonical(&sibling),
            canonical(&visible),
            canonical(&excluded_child),
            canonical(&nested_excluded),
        ]
    );
}

#[test]
fn discovery_preserves_tracked_git_submodules_inside_ignored_or_excluded_directories() {
    let workspace = Workspace::new();
    let source = workspace.initialize("upstream-submod");
    git(&source, &["config", "user.name", "Fixture"]);
    git(
        &source,
        &["config", "user.email", "fixture@example.invalid"],
    );
    git(&source, &["config", "commit.gpgsign", "false"]);
    fs::write(source.join("lib.txt"), "submodule\n").unwrap();
    git(&source, &["add", "lib.txt"]);
    git(&source, &["commit", "-qm", "submodule initial"]);

    let root = workspace.initialize("parent");
    git(&root, &["config", "user.name", "Fixture"]);
    git(&root, &["config", "user.email", "fixture@example.invalid"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("README.md"), "parent\n").unwrap();
    git(&root, &["add", "README.md"]);
    git(&root, &["commit", "-qm", "parent initial"]);

    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            "deps/submod",
        ],
    );
    git(&root, &["commit", "-qm", "add submodule"]);

    // Add an independent nested repo inside the same parent directory.
    let independent = workspace.initialize("parent/deps/independent");
    let submod = root.join("deps/submod");

    // 1. .gitignore hides `deps/`: independent repo is excluded, real submodule stays.
    fs::write(root.join(".gitignore"), "deps/\n").unwrap();
    assert_eq!(discover(&root), vec![canonical(&root), canonical(&submod)]);

    // Explicitly opening the ignored nested repo directly still works.
    assert_eq!(discover(&independent), vec![canonical(&independent)]);

    // 2. Manual exclusion of `deps` (with gitignore cleared): independent repo is excluded,
    // real submodule stays.
    fs::write(root.join(".gitignore"), "").unwrap();
    let excluded: Vec<String> = data(
        "workspace.repositories",
        json!({"root": root, "excludedDirectories": ["deps"]}),
    )["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(excluded, vec![canonical(&root), canonical(&submod)]);
}

#[test]
fn discovery_matches_shared_ignored_and_excluded_visibility_fixture() {
    for case in fixture()["ignoredExclusionCases"].as_array().unwrap() {
        let workspace = Workspace::new();
        let source = workspace.initialize("upstream-submod");
        git(&source, &["config", "user.name", "Fixture"]);
        git(
            &source,
            &["config", "user.email", "fixture@example.invalid"],
        );
        git(&source, &["config", "commit.gpgsign", "false"]);
        fs::write(source.join("lib.txt"), "submodule\n").unwrap();
        git(&source, &["add", "lib.txt"]);
        git(&source, &["commit", "-qm", "submodule initial"]);

        let root = workspace.initialize("workspace");
        git(&root, &["config", "user.name", "Fixture"]);
        git(&root, &["config", "user.email", "fixture@example.invalid"]);
        git(&root, &["config", "commit.gpgsign", "false"]);
        fs::write(root.join("README.md"), "root\n").unwrap();
        git(&root, &["add", "README.md"]);
        git(&root, &["commit", "-qm", "root initial"]);

        for submodule in case["trackedSubmodules"].as_array().unwrap() {
            git(
                &root,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "-q",
                    source.to_str().unwrap(),
                    submodule.as_str().unwrap(),
                ],
            );
        }
        git(&root, &["commit", "-qm", "submodules"]);

        for repo in case["independentRepositories"].as_array().unwrap() {
            workspace.initialize(&format!("workspace/{}", repo.as_str().unwrap()));
        }
        if let Some(gitignore) = case.get("gitignore").and_then(Value::as_str) {
            fs::write(root.join(".gitignore"), gitignore).unwrap();
        }
        let mut payload = json!({"root": root});
        if let Some(excluded) = case.get("excludedDirectories") {
            payload["excludedDirectories"] = excluded.clone();
        }

        let actual: Vec<String> = data("workspace.repositories", payload)["repositories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["path"].as_str().unwrap().to_owned())
            .collect();
        let expected: Vec<String> = case["expectedRepositoryPaths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|path| canonical(&root.join(path.as_str().unwrap())))
            .collect();
        assert_eq!(actual, expected, "{}", case["name"]);
    }
}

#[test]
fn discovery_respects_indexing_policy_git_ignore_toggle_and_included_directories() {
    let workspace = Workspace::new();
    let root = workspace.initialize(".");
    let ignored_a = workspace.initialize("ignored/a");
    let ignored_b = workspace.initialize("ignored/b");
    let opted_in_nested = workspace.initialize("vendor/opted-in");
    workspace.initialize("vendor/other-ignored");
    fs::write(root.join(".gitignore"), "ignored/\nvendor/\n").unwrap();

    struct LeaseGuard(PathBuf, u64);
    impl Drop for LeaseGuard {
        fn drop(&mut self) {
            let _ = serde_json::from_str::<Value>(&execute_json(
                &json!({
                    "command": "workspace.releaseIndexing",
                    "timeoutMilliseconds": 5000,
                    "payload": {"root": self.0, "ownerId": "git-discovery-policy-test", "revision": self.1}
                })
                .to_string(),
            ));
        }
    }

    // 1. includedDirectories opts `vendor/opted-in` back in despite `.gitignore`.
    let status = data(
        "workspace.configureIndexing",
        json!({
            "root": root,
            "ownerId": "git-discovery-policy-test",
            "manualExcludedDirectories": [],
            "includedDirectories": ["vendor/opted-in"],
            "gitIgnoreEnabled": true
        }),
    );
    let mut lease = LeaseGuard(root.clone(), status["revision"].as_u64().unwrap());
    assert_eq!(
        discover(&root),
        vec![canonical(&root), canonical(&opted_in_nested)]
    );

    // 2. Manual exclusion still wins over includedDirectories.
    let status = data(
        "workspace.configureIndexing",
        json!({
            "root": root,
            "ownerId": "git-discovery-policy-test",
            "manualExcludedDirectories": ["vendor/opted-in"],
            "includedDirectories": ["vendor/opted-in"],
            "gitIgnoreEnabled": true
        }),
    );
    lease.1 = status["revision"].as_u64().unwrap();
    assert_eq!(discover(&root), vec![canonical(&root)]);

    // 3. Disabling gitIgnoreEnabled in indexing policy lets ignored repos appear,
    // while explicit `respectGitIgnore: true` overrides the policy back on.
    let status = data(
        "workspace.configureIndexing",
        json!({
            "root": root,
            "ownerId": "git-discovery-policy-test",
            "manualExcludedDirectories": ["vendor/opted-in"],
            "includedDirectories": [],
            "gitIgnoreEnabled": false
        }),
    );
    lease.1 = status["revision"].as_u64().unwrap();
    assert_eq!(
        discover(&root),
        vec![
            canonical(&root),
            canonical(&ignored_a),
            canonical(&ignored_b),
            canonical(&root.join("vendor/other-ignored")),
        ]
    );
    let forced: Vec<String> = data(
        "workspace.repositories",
        json!({"root": root, "respectGitIgnore": true}),
    )["repositories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(forced, vec![canonical(&root)]);
}
