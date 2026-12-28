//! Listing the session files a source matches.

use std::fs;
use std::path::Path;

use lithe_protocol::ErrorCode;

use super::TempDir;
use crate::discover::{
    discover, discover_outside_with, Discovery, SessionSource, MAX_DISCOVERY_DEPTH,
};

/// Creates `levels` nested directories below `start` and writes a JSON Lines
/// file into every one of them. Returns the deepest directory.
fn nested_jsonl_tree(start: &Path, levels: usize) -> std::path::PathBuf {
    let mut current = start.to_path_buf();
    for level in 0..levels {
        current.push(format!("d{level}"));
        fs::create_dir_all(&current).expect("create a nested directory");
        fs::write(current.join(format!("f{level}.jsonl")), b"{}\n").expect("write a file");
    }
    current
}

fn tree() -> TempDir {
    let dir = TempDir::new("discover");
    for file in ["a.jsonl", "b.txt", "sub/c.jsonl", "sub/deep/d.jsonl"] {
        let path = dir.path().join(file);
        fs::create_dir_all(path.parent().expect("a parent directory")).expect("create a directory");
        fs::write(&path, b"{}\n").expect("write a file");
    }
    dir
}

fn source(root: &Path, include: &[&str]) -> SessionSource {
    SessionSource {
        root: root.to_path_buf(),
        include: include.iter().map(|pattern| pattern.to_string()).collect(),
    }
}

/// The files `include` lists, relative to the root, with `/` separators.
fn listed(dir: &TempDir, include: &[&str]) -> Vec<String> {
    let discovery = discover(&source(dir.path(), include)).expect("list the files");
    assert!(!discovery.truncated);
    assert_eq!(discovery.unreadable_entries, 0);
    discovery
        .files
        .iter()
        .map(|path| {
            path.strip_prefix(dir.path())
                .expect("a file below the root")
                .components()
                .map(|component| component.as_os_str().to_str().expect("a Unicode name"))
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect()
}

#[test]
fn patterns_match_paths_below_the_root() {
    let dir = tree();
    assert_eq!(listed(&dir, &["*.jsonl"]), ["a.jsonl"]);
    assert_eq!(
        listed(&dir, &["**/*.jsonl"]),
        ["a.jsonl", "sub/c.jsonl", "sub/deep/d.jsonl"]
    );
    assert_eq!(listed(&dir, &["sub/*.jsonl"]), ["sub/c.jsonl"]);
    assert_eq!(
        listed(&dir, &["*.txt", "sub/deep/*"]),
        ["b.txt", "sub/deep/d.jsonl"]
    );
    // Directories are not files to read.
    assert_eq!(listed(&dir, &["*"]), ["a.jsonl", "b.txt"]);
    assert!(listed(&dir, &[]).is_empty());
}

#[test]
fn direct_jsonl_globs_also_find_compressed_logs_but_not_raw_conversion_inputs() {
    let dir = tree();
    let root = dir.path().canonicalize().unwrap();
    for name in [
        "sub/log.jsonl.zst",
        "sub/log.txt.zst",
        "sub/c.jsonl.zst",
        "sub/c.jsonl.gz",
        "sub/log.jsonl.gz",
        "sub/old.jsonl.gz",
        "sub/old.txt.gz",
    ] {
        fs::write(root.join(name), b"data").unwrap();
    }
    // One copy of each log: the plain file, then Zstandard, then gzip.
    assert_eq!(
        listed(&dir, &["sub/*.jsonl"]),
        ["sub/c.jsonl", "sub/log.jsonl.zst", "sub/old.jsonl.gz"]
    );
    assert_eq!(listed(&dir, &["sub/log.jsonl.gz"]), ["sub/log.jsonl.gz"]);
    assert_eq!(listed(&dir, &["sub/log.jsonl.zst"]), ["sub/log.jsonl.zst"]);
    let input = source(&root, &["sub/*.jsonl"]);
    assert_eq!(
        crate::discover_inputs(&input, &root.join("cache"), 10).unwrap(),
        [root.join("sub/c.jsonl")]
    );
}

#[test]
fn raw_discovery_never_returns_a_truncated_snapshot_or_private_cache() {
    let dir = tree();
    let root = dir.path().canonicalize().unwrap();
    let input = source(&root, &["**/*.jsonl"]);
    let cache = root.join("sub/deep");
    let paths = crate::discover_inputs(&input, &cache, 2).unwrap();
    assert_eq!(paths, [root.join("a.jsonl"), root.join("sub/c.jsonl")]);
    let err = crate::discover_inputs(&input, &cache, 1).unwrap_err();
    assert_eq!(
        err.details.as_deref(),
        Some("agentSessions.conversionLimit")
    );
    let link = root.join("linked.jsonl");
    fs::hard_link(&paths[0], &link).unwrap();
    let err = crate::discover_inputs(&input, &cache, 3).unwrap_err();
    assert_eq!(
        err.details.as_deref(),
        Some("agentSessions.discoveryFailed")
    );
}

#[test]
fn a_missing_root_lists_nothing() {
    let dir = TempDir::new("discover-missing");
    let discovery =
        discover(&source(&dir.path().join("never-written"), &["**/*"])).expect("list the files");
    assert_eq!(discovery, Discovery::default());
}

#[test]
fn an_invalid_pattern_is_refused() {
    let dir = tree();
    for root in [dir.path().to_path_buf(), dir.path().join("never-written")] {
        let error = discover(&source(&root, &["*.jsonl", "a["])).expect_err("an invalid pattern");
        assert!(matches!(error.code, ErrorCode::InvalidRequest));
    }
}

#[cfg(unix)]
#[test]
fn symbolic_links_are_not_followed() {
    use std::os::unix::fs::symlink;

    let dir = tree();
    let outside = TempDir::new("discover-outside");
    fs::write(outside.path().join("x.jsonl"), b"{}\n").expect("write a file");
    symlink(outside.path(), dir.path().join("linked-dir")).expect("link a directory");
    symlink(
        outside.path().join("x.jsonl"),
        dir.path().join("linked.jsonl"),
    )
    .expect("link a file");
    assert_eq!(
        listed(&dir, &["**/*.jsonl"]),
        ["a.jsonl", "sub/c.jsonl", "sub/deep/d.jsonl"]
    );
}

#[test]
fn pruning_matches_exact_nested_and_flat_patterns() {
    let dir = TempDir::new("discover-prune");
    for file in [
        "root.jsonl",
        "s1/.system_generated/logs/transcript.jsonl",
        "s1/.system_generated/logs/nested/ignored.jsonl",
        "s1/scratch/deep/ignored.jsonl",
        "s2/.system_generated/logs/transcript.jsonl.zst",
        "other/sub/nested.jsonl",
    ] {
        let path = dir.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"{}\n").unwrap();
    }
    assert_eq!(
        listed(&dir, &["*/.system_generated/logs/transcript.jsonl"]),
        [
            "s1/.system_generated/logs/transcript.jsonl",
            "s2/.system_generated/logs/transcript.jsonl.zst",
        ]
    );
    assert_eq!(listed(&dir, &["*.jsonl"]), ["root.jsonl"]);
    assert_eq!(
        listed(&dir, &["other/**/*.jsonl"]),
        ["other/sub/nested.jsonl"]
    );
}

#[test]
fn pruning_never_opens_excluded_directories() {
    let dir = TempDir::new("discover-prune-never-open");
    let target = dir
        .path()
        .join("s1/.system_generated/logs/transcript.jsonl");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, b"{}\n").unwrap();

    // Populate a flat excluded sibling directory so WalkDir-style pre-reading
    // would have opened and enumerated it before filtering.
    let unrelated = dir.path().join("s1/scratch");
    fs::create_dir_all(&unrelated).unwrap();
    for i in 0..8 {
        fs::write(unrelated.join(format!("cache-{i}.tmp")), b"cache").unwrap();
    }

    let mut opened = Vec::new();
    let discovery = discover_outside_with(
        &source(dir.path(), &["*/.system_generated/logs/transcript.jsonl"]),
        None,
        |path| opened.push(path.to_path_buf()),
    )
    .expect("pruned discovery should succeed");

    assert_eq!(discovery.unreadable_entries, 0);
    assert_eq!(discovery.files, [target]);
    assert!(
        !opened.iter().any(|path| path == &unrelated),
        "excluded directory must never be opened: {opened:?}"
    );
    assert!(opened.contains(&dir.path().to_path_buf()));
    assert!(opened.contains(&dir.path().join("s1/.system_generated/logs")));
}

#[cfg(unix)]
#[test]
fn pruning_skips_unrelated_directories_without_descending() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("discover-prune-unreadable");
    let target = dir
        .path()
        .join("s1/.system_generated/logs/transcript.jsonl");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, b"{}\n").unwrap();

    let unrelated = dir.path().join("s1/scratch");
    fs::create_dir_all(&unrelated).unwrap();
    fs::write(unrelated.join("ignored.jsonl"), b"{}\n").unwrap();
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o000)).unwrap();

    let mut opened = Vec::new();
    let discovery = discover_outside_with(
        &source(dir.path(), &["*/.system_generated/logs/transcript.jsonl"]),
        None,
        |path| opened.push(path.to_path_buf()),
    )
    .expect("pruned discovery should succeed");

    // Restore permissions before assertions so TempDir cleanup always succeeds.
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o700)).unwrap();

    assert_eq!(discovery.unreadable_entries, 0);
    assert_eq!(discovery.files, [target]);
    assert!(
        !opened.iter().any(|path| path == &unrelated),
        "excluded unreadable directory must never be opened: {opened:?}"
    );
}

#[test]
fn a_literal_include_ignores_an_unrelated_tree_below_the_depth_limit() {
    let dir = TempDir::new("discover-literal-deep");
    let root = dir.path().canonicalize().expect("resolve the root");
    fs::write(root.join("chat_threads.db"), b"db").expect("write the database");
    let deep = nested_jsonl_tree(&root.join("workspaces/default/go/pkg/mod"), 24);
    assert!(
        deep.components().count() > root.components().count() + MAX_DISCOVERY_DEPTH,
        "the unrelated tree must be deeper than the discovery limit: {deep:?}"
    );

    let input = source(&root, &["chat_threads.db"]);
    assert_eq!(
        crate::discover_inputs(&input, &root.join("cache"), 10).expect("list the inputs"),
        [root.join("chat_threads.db")]
    );
    assert_eq!(listed(&dir, &["chat_threads.db"]), ["chat_threads.db"]);
}

#[cfg(unix)]
#[test]
fn an_unreadable_unrelated_directory_does_not_fail_raw_discovery() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("discover-literal-unreadable");
    let root = dir.path().canonicalize().expect("resolve the root");
    fs::write(root.join("chat_threads.db"), b"db").expect("write the database");
    let unrelated = root.join("workspaces/default");
    fs::create_dir_all(&unrelated).expect("create the unrelated directory");
    fs::write(unrelated.join("ignored.jsonl"), b"{}\n").expect("write a file");
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o000)).expect("deny reading");

    let input = source(&root, &["chat_threads.db"]);
    let inputs = crate::discover_inputs(&input, &root.join("cache"), 10);
    let discovery = discover(&input);

    // Restore permissions before assertions so TempDir cleanup always succeeds.
    fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o700)).expect("restore reading");

    assert_eq!(
        inputs.expect("an unrelated unreadable directory must not fail the listing"),
        [root.join("chat_threads.db")]
    );
    let discovery = discovery.expect("direct discovery ignores the unreadable directory");
    assert_eq!(discovery.unreadable_entries, 0);
    assert_eq!(discovery.files, [root.join("chat_threads.db")]);
}

#[test]
fn a_recursive_include_still_reports_the_limit_past_the_depth_limit() {
    let dir = TempDir::new("discover-recursive-depth");
    let root = dir.path().canonicalize().expect("resolve the root");
    let levels = MAX_DISCOVERY_DEPTH + 4;
    let deep = nested_jsonl_tree(&root, levels);
    assert!(deep.join(format!("f{}.jsonl", levels - 1)).is_file());

    let input = source(&root, &["**/*.jsonl"]);
    let error = crate::discover_inputs(&input, &root.join("cache"), 10_000)
        .expect_err("a matching subtree below the depth limit is a limit error");
    assert_eq!(
        error.details.as_deref(),
        Some("agentSessions.conversionLimit")
    );
}

#[test]
fn a_direct_child_include_only_descends_into_the_named_directory() {
    let dir = TempDir::new("discover-sub-only");
    let root = dir.path().canonicalize().expect("resolve the root");
    fs::create_dir_all(root.join("sub")).expect("create the named directory");
    fs::write(root.join("sub/a.jsonl"), b"{}\n").expect("write a file");
    // A deep sibling proves only `sub` is entered: descending into `other`
    // would be a limit error instead of a listing of `sub/a.jsonl`.
    nested_jsonl_tree(&root.join("other"), 24);

    let input = source(&root, &["sub/*.jsonl"]);
    assert_eq!(
        crate::discover_inputs(&input, &root.join("cache"), 10).expect("list the inputs"),
        [root.join("sub/a.jsonl")]
    );
    assert_eq!(listed(&dir, &["sub/*.jsonl"]), ["sub/a.jsonl"]);
}
