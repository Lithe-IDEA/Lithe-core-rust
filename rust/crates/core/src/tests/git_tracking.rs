//! `git.trackingOverview`, `git.conflictVersions`, the push remote writes and
//! `diff.mergeLayout` against a real conflicted checkout.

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
        repository.git(&["init", "-q", "-b", "main"]);
        repository.git(&["config", "user.name", "Tracking Test"]);
        repository.git(&["config", "user.email", "tracking@example.invalid"]);
        repository.git(&["config", "commit.gpgSign", "false"]);
        repository.git(&["config", "core.autocrlf", "false"]);
        repository
    }

    fn bare(label: &str) -> Self {
        let repository = Self(temporary_root(label));
        fs::create_dir_all(&repository.0).unwrap();
        repository.git(&["init", "-q", "--bare"]);
        repository
    }

    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .args(arguments)
            .current_dir(&self.0)
            .output()
            .expect("git should run");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn commit(&self, path: &str, text: &str, message: &str) {
        fs::write(self.0.join(path), text).unwrap();
        self.git(&["add", "--all"]);
        self.git(&["commit", "-qm", message]);
    }

    fn call(&self, command: &str, mut payload: Value) -> Value {
        payload["root"] = json!(self.0);
        let request = json!({"id": command, "command": command, "payload": payload});
        serde_json::from_str(&execute_json(&request.to_string())).unwrap()
    }

    fn write(&self, operation: &str, mut payload: Value) -> Value {
        payload["operation"] = json!(operation);
        let response = self.call("git.write", payload);
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["data"]["exitCode"], 0, "{response}");
        response
    }
}

fn branch<'a>(overview: &'a Value, name: &str) -> &'a Value {
    overview["branches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|branch| branch["name"] == name)
        .unwrap_or_else(|| panic!("{name} missing from {overview}"))
}

#[test]
fn tracking_overview_reports_upstreams_push_remotes_and_stale_tracking() {
    let repository = Repository::new("git-tracking-overview");
    repository.commit("a.txt", "a\n", "base");
    repository.git(&["remote", "add", "origin", "https://example.invalid/a.git"]);
    repository.git(&["remote", "add", "fork", "https://example.invalid/b.git"]);
    let head = repository.git(&["rev-parse", "HEAD"]);
    for reference in ["origin/main", "fork/main", "origin/topic"] {
        repository.git(&["update-ref", &format!("refs/remotes/{reference}"), &head]);
    }
    repository.git(&["branch", "--set-upstream-to=origin/main", "main"]);
    repository.git(&["branch", "topic"]);
    repository.git(&["branch", "--set-upstream-to=origin/topic", "topic"]);
    repository.git(&["branch", "lonely"]);
    repository.git(&["branch", "orphaned"]);
    repository.git(&["config", "branch.orphaned.remote", "gone-remote"]);
    repository.git(&["config", "branch.orphaned.merge", "refs/heads/main"]);
    repository.commit("a.txt", "b\n", "ahead");
    // The remote deleted `topic` and a fetch pruned it.
    repository.git(&["update-ref", "-d", "refs/remotes/origin/topic"]);

    let overview = repository.call("git.trackingOverview", json!({}));
    assert_eq!(overview["ok"], true, "{overview}");
    let overview = &overview["data"];
    assert_eq!(overview["remotes"], json!(["fork", "origin"]));
    assert!(overview.get("pushDefault").is_none());

    let main = branch(overview, "main");
    assert_eq!(main["current"], true);
    assert_eq!(main["state"], "tracking");
    assert_eq!(main["upstream"], "origin/main");
    assert_eq!(main["upstreamRef"], "refs/remotes/origin/main");
    assert_eq!(main["ahead"], 1);
    assert_eq!(main["effectivePushRemote"], "origin");
    assert_eq!(main["pushSource"], "upstream");
    assert_eq!(main["candidates"], json!(["fork", "origin"]));

    let topic = branch(overview, "topic");
    assert_eq!(topic["state"], "gone");
    assert_eq!(topic["upstream"], "origin/topic");
    assert_eq!(topic["upstreamRef"], "refs/remotes/origin/topic");
    assert_eq!(topic["candidates"], json!([]));

    let orphaned = branch(overview, "orphaned");
    assert_eq!(orphaned["state"], "remoteMissing");
    assert_eq!(orphaned["upstream"], "gone-remote/main");
    assert_eq!(orphaned["candidates"], json!(["fork", "origin"]));

    let lonely = branch(overview, "lonely");
    assert_eq!(lonely["state"], "none");
    assert!(lonely.get("upstream").is_none());
    assert!(lonely.get("upstreamRef").is_none());
    assert_eq!(lonely["pushSource"], "fallback");
    assert_eq!(lonely["effectivePushRemote"], "origin");

    repository.write("setPushDefault", json!({"remote": "fork"}));
    repository.write("setPushRemote", json!({"name": "main", "remote": "origin"}));
    let overview = repository.call("git.trackingOverview", json!({}))["data"].clone();
    assert_eq!(overview["pushDefault"], "fork");
    assert_eq!(branch(&overview, "main")["pushSource"], "branch");
    assert_eq!(branch(&overview, "topic")["effectivePushRemote"], "fork");
    assert_eq!(branch(&overview, "topic")["pushSource"], "default");
    assert_eq!(
        repository.git(&["config", "branch.main.pushRemote"]),
        "origin"
    );

    // Clearing works, and clearing an unset key is not an error.
    repository.write("setPushRemote", json!({"name": "main"}));
    repository.write("setPushRemote", json!({"name": "main"}));
    repository.write("setPushDefault", json!({}));
    let overview = repository.call("git.trackingOverview", json!({}))["data"].clone();
    assert!(overview.get("pushDefault").is_none());
    assert_eq!(branch(&overview, "main")["pushSource"], "upstream");

    for (operation, payload) in [
        ("setPushDefault", json!({"remote": "missing"})),
        (
            "setPushRemote",
            json!({"name": "main", "remote": "missing"}),
        ),
        (
            "setPushRemote",
            json!({"name": "absent", "remote": "origin"}),
        ),
        ("setPushRemote", json!({"name": "-x", "remote": "origin"})),
    ] {
        let mut request = payload;
        request["operation"] = json!(operation);
        let response = repository.call("git.write", request);
        // Once a validating Git process ran, the refusal travels as the
        // command's `operationError` so its diagnostics are kept.
        let code = if response["ok"] == true {
            &response["data"]["operationError"]["code"]
        } else {
            &response["error"]["code"]
        };
        assert_eq!(code, "invalid_request", "{operation}: {response}");
    }
}

#[test]
fn conflict_versions_feed_the_merge_layout() {
    let repository = Repository::new("git-conflict-versions");
    repository.commit("f [1].txt", "one\nbase\nthree\n", "base");
    repository.git(&["checkout", "-qb", "feature"]);
    repository.commit("f [1].txt", "one\ntheirs\nthree\n", "theirs");
    repository.git(&["checkout", "-q", "main"]);
    repository.commit("f [1].txt", "one\nours\nthree\n", "ours");
    repository.git(&["merge", "-q", "feature"]);

    let versions = repository.call("git.conflictVersions", json!({"path": "f [1].txt"}));
    assert_eq!(versions["ok"], true, "{versions}");
    let versions = &versions["data"];
    assert_eq!(versions["base"], "one\nbase\nthree\n");
    assert_eq!(versions["ours"], "one\nours\nthree\n");
    assert_eq!(versions["theirs"], "one\ntheirs\nthree\n");

    let result = fs::read_to_string(repository.0.join("f [1].txt")).unwrap();
    let request = json!({
        "id": "layout", "command": "diff.mergeLayout",
        "payload": {
            "ours": versions["ours"], "theirs": versions["theirs"],
            "base": versions["base"], "result": result,
        },
    });
    let layout: Value = serde_json::from_str(&execute_json(&request.to_string())).unwrap();
    assert_eq!(layout["ok"], true, "{layout}");
    let layout = &layout["data"];
    assert_eq!(layout["blocks"][0]["oursLabel"], "HEAD");
    assert_eq!(layout["blocks"][0]["theirsLabel"], "feature");
    assert!(layout["blocks"][0].get("resolution").is_none());
    assert_eq!(layout["ours"]["fragments"][0]["side"], json!([1, 2]));
    assert_eq!(layout["ours"]["changes"][0]["kind"], "modified");

    let clean = repository.call("git.conflictVersions", json!({"path": "missing.txt"}));
    assert_eq!(clean["ok"], false);
    assert_eq!(clean["error"]["code"], "invalid_request");
    let escape = repository.call("git.conflictVersions", json!({"path": "../x"}));
    assert_eq!(escape["error"]["code"], "invalid_request");
}

#[test]
fn tracking_overview_handles_remote_only_multi_merge_and_narrowed_refspec() {
    let origin = Repository::bare("origin-edge");
    let fork = Repository::bare("fork-edge");
    let repository = Repository::new("git-tracking-edge");
    repository.commit("a.txt", "1\n", "init");
    repository.git(&["remote", "add", "origin", &origin.path()]);
    repository.git(&["remote", "add", "fork", &fork.path()]);
    repository.git(&["push", "-q", "-u", "origin", "main"]);
    repository.git(&["push", "-q", "fork", "main"]);

    // 1. Branch with only branch.<name>.remote (no merge) still uses upstream push source.
    repository.git(&["checkout", "-qb", "remote-only"]);
    repository.git(&["config", "branch.remote-only.remote", "fork"]);

    // 2. Multi-value branch.<name>.merge uses the first value (matching Git's %(upstream)).
    repository.git(&["checkout", "-qb", "multi-merge", "main"]);
    repository.git(&["config", "branch.multi-merge.remote", "origin"]);
    repository.git(&[
        "config",
        "--add",
        "branch.multi-merge.merge",
        "refs/heads/main",
    ]);
    repository.git(&[
        "config",
        "--add",
        "branch.multi-merge.merge",
        "refs/heads/other",
    ]);

    // 3. Narrowed fetch refspec does not mark an existing refs/remotes/origin/main as gone.
    repository.git(&["checkout", "-q", "main"]);
    repository.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/release:refs/remotes/origin/release",
    ]);

    let response = repository.call("git.trackingOverview", json!({}));
    assert_eq!(response["ok"], true, "{response}");
    let branches = response["data"]["branches"].as_array().unwrap();
    let find = |name: &str| branches.iter().find(|b| b["name"] == name).unwrap();

    let remote_only = find("remote-only");
    assert_eq!(remote_only["effectivePushRemote"], "fork");
    assert_eq!(remote_only["pushSource"], "upstream");

    let multi = find("multi-merge");
    assert_eq!(multi["upstreamBranch"], "main");

    let main = find("main");
    assert_eq!(main["state"], "tracking");
    assert_eq!(main["upstream"], "origin/main");
    // A display fallback is not a fetch mapping for Update.
    assert!(main.get("upstreamRef").is_none());
}

#[test]
fn set_push_remote_preserves_exact_branch_name_with_unicode_whitespace() {
    let origin = Repository::bare("origin-ws");
    let fork = Repository::bare("fork-ws");
    let repository = Repository::new("git-tracking-ws");
    repository.commit("a.txt", "1\n", "init");
    repository.git(&["remote", "add", "origin", &origin.path()]);
    repository.git(&["remote", "add", "fork", &fork.path()]);
    repository.git(&["branch", "topic"]);
    let spaced = "\u{00A0}topic\u{00A0}";
    repository.git(&["branch", spaced]);

    let res = repository.call(
        "git.write",
        json!({"operation": "setPushRemote", "name": spaced, "remote": "fork"}),
    );
    assert_eq!(res["ok"], true, "{res}");

    let overview = repository.call("git.trackingOverview", json!({}));
    let branches = overview["data"]["branches"].as_array().unwrap();
    let plain = branches.iter().find(|b| b["name"] == "topic").unwrap();
    let nbsp = branches.iter().find(|b| b["name"] == spaced).unwrap();
    assert!(
        plain.get("pushRemote").is_none(),
        "plain topic must not be modified: {plain}"
    );
    assert_eq!(nbsp["pushRemote"], "fork");
}

#[test]
fn remote_url_lists_are_read_replaced_and_refused_outside_the_repository() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../fixtures/git/remote-urls-v1.json")).unwrap();
    let repository = Repository::new("git-remote-urls");
    let before = &fixture["before"];
    let remote = before["remote"].as_str().unwrap();
    for (index, url) in before["urls"].as_array().unwrap().iter().enumerate() {
        let url = url.as_str().unwrap();
        if index == 0 {
            repository.git(&["remote", "add", remote, url]);
        } else {
            repository.git(&["config", "--add", &format!("remote.{remote}.url"), url]);
        }
    }
    for url in before["pushUrls"].as_array().unwrap() {
        repository.git(&[
            "config",
            "--add",
            &format!("remote.{remote}.pushurl"),
            url.as_str().unwrap(),
        ]);
    }
    let remotes = || repository.call("git.remotes", json!({}))["data"].clone();
    assert_eq!(remotes()["remotes"][0]["urls"], before["urls"]);
    assert_eq!(remotes()["remotes"][0]["pushUrls"], before["pushUrls"]);

    repository.write("setRemoteUrls", fixture["request"].clone());
    assert_eq!(remotes(), fixture["remotes"]);

    repository.write("setRemoteUrls", fixture["clearPushUrls"].clone());
    let cleared = remotes();
    assert_eq!(
        cleared["remotes"][0]["urls"],
        fixture["clearPushUrls"]["urls"]
    );
    assert_eq!(cleared["remotes"][0]["pushUrls"], json!([]));

    // A repeated URL, an empty list or an unknown remote never reaches Git.
    for payload in [
        json!({"operation": "setRemoteUrls", "remote": remote, "urls": ["u", "u"]}),
        json!({"operation": "setRemoteUrls", "remote": remote, "urls": []}),
        json!({"operation": "setRemoteUrls", "remote": "missing", "urls": ["u"]}),
    ] {
        let refused = repository.call("git.write", payload);
        assert_eq!(refused["error"]["code"], "invalid_request", "{refused}");
    }

    // An included URL cannot be removed by rewriting the repository's own file.
    let included = repository.0.join("included.config");
    fs::write(
        &included,
        format!("[remote \"{remote}\"]\n\tpushurl = ssh://example.invalid/included\n"),
    )
    .unwrap();
    repository.git(&["config", "include.path", included.to_str().unwrap()]);
    let listed = remotes();
    assert_eq!(listed["remotes"][0]["editable"], false, "{listed}");
    assert_eq!(
        listed["remotes"][0]["pushUrls"],
        json!(["ssh://example.invalid/included"])
    );
    let refused = repository.call("git.write", fixture["request"].clone());
    assert_eq!(refused["error"]["code"], "invalid_request", "{refused}");
    assert_eq!(
        remotes(),
        listed,
        "a refused write must not change the URLs"
    );
}

#[test]
fn test_remote_reports_reachable_and_unreachable_urls() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../fixtures/git/remote-urls-v1.json")).unwrap();
    let repository = Repository::new("git-test-remote");
    repository.commit("a.txt", "a\n", "base");
    let server = Repository::bare("git-test-remote-server");
    repository.git(&["push", "-q", &server.path(), "main"]);

    let reachable = repository.call("git.testRemote", json!({"url": server.path()}));
    assert_eq!(
        reachable["data"], fixture["testRemote"]["reachable"],
        "{reachable}"
    );

    let missing = server.0.with_file_name("git-test-remote-missing.git");
    let unreachable = repository.call("git.testRemote", json!({"url": missing.to_string_lossy()}))
        ["data"]
        .clone();
    let expected = &fixture["testRemote"]["unreachable"];
    assert_eq!(unreachable["reachable"], expected["reachable"]);
    assert_eq!(unreachable["branches"], expected["branches"]);
    assert_eq!(
        unreachable["authenticationFailed"],
        expected["authenticationFailed"]
    );
    let message = unreachable["message"].as_str().unwrap();
    assert!(
        message.starts_with("fatal:") && message.contains("does not appear to be a git repository"),
        "{unreachable}"
    );

    let option = repository.call("git.testRemote", json!({"url": "--upload-pack=touch"}));
    assert_eq!(option["error"]["code"], "invalid_request", "{option}");
}
