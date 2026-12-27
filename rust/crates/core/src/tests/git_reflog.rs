//! `git.reflog` against a real repository whose history was reset and amended.

use super::support::temporary_root;
use crate::execute_json;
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
            &["config", "user.name", "Reflog Test"],
            &["config", "user.email", "reflog@example.invalid"],
            &["config", "commit.gpgSign", "false"],
            &["config", "core.logAllRefUpdates", "true"],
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

    fn reflog(&self, mut payload: Value) -> Value {
        payload["root"] = json!(self.0);
        let request = json!({"id": "reflog", "command": "git.reflog", "payload": payload});
        serde_json::from_str(&execute_json(&request.to_string())).unwrap()
    }
}

#[test]
fn reflog_lists_moves_newest_first_and_marks_commits_only_it_keeps() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../fixtures/git/reflog-v1.json")).unwrap();
    let repository = Repository::new("git-reflog");

    let empty = repository.reflog(json!({}));
    assert_eq!(empty["ok"], true, "{empty}");
    assert_eq!(
        empty["data"],
        json!({"reference": "HEAD", "entries": [], "truncated": false})
    );

    for message in ["base", "lost"] {
        repository.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }
    let lost = repository.git(&["rev-parse", "HEAD"]);
    repository.git(&["reset", "-q", "--hard", "HEAD~1"]);
    repository.git(&["commit", "-q", "--allow-empty", "-m", "kept"]);
    repository.git(&[
        "commit",
        "-q",
        "--allow-empty",
        "--amend",
        "-m",
        "kept again",
    ]);

    let response = repository.reflog(fixture["request"].clone());
    assert_eq!(response["ok"], true, "{response}");
    let data = &response["data"];
    let entries: Vec<Value> = data["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            assert!(entry["time"].as_i64().unwrap() > 0, "{entry}");
            assert!(entry["oid"]
                .as_str()
                .unwrap()
                .starts_with(entry["shortOid"].as_str().unwrap()));
            let mut entry = entry.clone();
            for varying in ["oid", "shortOid", "time"] {
                entry.as_object_mut().unwrap().remove(varying);
            }
            entry
        })
        .collect();
    assert_eq!(json!(entries), fixture["entries"]);
    assert_eq!(data["truncated"], fixture["truncated"]);
    assert_eq!(data["entries"][3]["oid"], json!(lost));

    // A branch at the lost commit makes it referenced again.
    repository.git(&["branch", "rescued", &lost]);
    let rescued = repository.reflog(json!({"reference": "HEAD", "limit": 4}));
    assert_eq!(
        rescued["data"]["entries"][3]["referenced"], true,
        "{rescued}"
    );

    let branch = repository.reflog(json!({"reference": "main", "limit": 1}));
    assert_eq!(
        branch["data"]["entries"][0]["selector"], "main@{0}",
        "{branch}"
    );
    assert_eq!(branch["data"]["truncated"], true, "{branch}");

    for refused in [
        json!({"reference": "--output=x"}),
        json!({"reference": "a b"}),
        json!({"limit": 0}),
        json!({"limit": 1001}),
    ] {
        let response = repository.reflog(refused.clone());
        assert_eq!(response["ok"], false, "{refused} was accepted: {response}");
    }
}
