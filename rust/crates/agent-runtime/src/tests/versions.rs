//! The versions of the agents' CLIs (`agents.cliVersions`): when Core asks
//! a plugin for the newest version, what it keeps, how it compares, and the
//! update commands it lists. Time comes from a clock the tests set, so no
//! test waits for an answer to grow stale.

use super::*;
use crate::versions::{FRESH_MS, RETRY_MS};
use std::sync::atomic::AtomicI64;
use std::sync::mpsc;

const FIXTURE: &str =
    include_str!("../../../../../shared/plugins/contract/v1/fixtures/agents/cli-versions.json");
const LATEST_FUNCTION: &str = "agent.latestVersion";
/// Where the synthetic clock starts: 2026-12-04, in milliseconds.
const START_MS: i64 = 1_764_806_400_000;

/// The synthetic plugin with a latest-version function and an install page.
fn versions_manifest(version: &str) -> Value {
    let mut manifest = manifest();
    manifest["version"] = json!(version);
    manifest["agents"][0]["latestVersion"] = json!({ "function": LATEST_FUNCTION });
    manifest["agents"][0]["install"] = json!({ "url": "https://example.com/sample/install" });
    manifest
}

fn latest_answer(version: &str) -> Value {
    json!({ "format": "litheAgentLatestVersion", "version": 0, "latest": version })
}

/// A harness whose plugin declares `latestVersion`, answered with `latest`,
/// and whose clock the test moves.
struct Test {
    harness: Harness,
    now: Arc<AtomicI64>,
    latest: Arc<Mutex<Result<Value, AgentCallFailure>>>,
}

impl Test {
    fn new(name: &str) -> Self {
        let harness = Harness::new(name, ALL_GRANTS);
        harness.configure(&versions_manifest("1.0.0"), ALL_GRANTS);
        let now = Arc::new(AtomicI64::new(START_MS));
        let clock = now.clone();
        harness
            .runtime
            .versions
            .set_clock(move || clock.load(Ordering::SeqCst));
        let latest = Arc::new(Mutex::new(Ok(latest_answer("1.5.0"))));
        let answer = latest.clone();
        harness.link.set_answer(move |function, params| {
            if function == LATEST_FUNCTION {
                answer.lock().unwrap().clone()
            } else {
                sample_backend(function, params)
            }
        });
        Self {
            harness,
            now,
            latest,
        }
    }

    fn answer_with(&self, answer: Result<Value, AgentCallFailure>) {
        *self.latest.lock().unwrap() = answer;
    }

    fn advance(&self, milliseconds: i64) {
        self.now.fetch_add(milliseconds, Ordering::SeqCst);
    }

    fn calls(&self) -> usize {
        self.harness.link.calls_of(LATEST_FUNCTION).len()
    }

    fn tool_path(&self) -> String {
        path_text(&self.harness.tool)
    }

    fn query(&self, installed: &str, check: &str) -> Value {
        json!({
            "agents": [{ "agent": AGENT_KEY, "installedVersion": installed, "toolPath": self.tool_path() }],
            "check": check,
        })
    }

    fn versions(&self, installed: &str, check: &str) -> Value {
        let answer = self
            .harness
            .run("agents.cliVersions", self.query(installed, check));
        answer["agents"][0].clone()
    }
}

impl Harness {
    fn configure(&self, manifest: &Value, grants: &[&str]) -> Value {
        self.run(
            "agents.configure",
            json!({ "plugins": [{ "manifest": manifest, "grantedPermissions": grants }] }),
        )
    }
}

/// Runs `body` as a request no user started.
fn in_background<T>(body: impl FnOnce() -> T) -> T {
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let value = body();
    trace::replace(previous);
    value
}

#[test]
fn comparisons_follow_the_contract_fixture() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in fixture["comparisons"].as_array().unwrap() {
        let installed = case["installed"].as_str().unwrap();
        let latest = case["latest"].as_str().unwrap();
        assert_eq!(
            crate::versions::compare_for_test(installed, latest),
            case["comparison"],
            "{installed} against {latest}"
        );
    }
}

#[test]
fn answers_follow_the_contract_fixture() {
    let test = Test::new("versions answers");
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in fixture["answers"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        test.answer_with(Ok(case["answer"].clone()));
        let entry = test.versions("1.0.0", "now");
        match case.get("latest") {
            Some(expected) => {
                let mut latest = entry["latest"].clone();
                assert_eq!(latest["checkedAtMs"], json!(START_MS), "{name}");
                assert_eq!(latest["stale"], json!(false), "{name}");
                let shown = latest.as_object_mut().unwrap();
                shown.remove("checkedAtMs");
                shown.remove("stale");
                assert_eq!(&latest, expected, "{name}");
                assert!(entry.get("checkFailed").is_none(), "{name}");
            }
            None => assert_eq!(
                entry["checkFailed"]["code"], "agents.invalidLatestVersion",
                "{name}: {entry}"
            ),
        }
    }
}

/// `cached` never asks; `ifStale` asks once and again only after the answer
/// is six hours old; `now` asks every time.
#[test]
fn plugins_are_asked_only_when_due_or_when_the_user_asks() {
    let test = Test::new("versions due");
    let cached = test.versions("1.4.0", "cached");
    assert_eq!(test.calls(), 0);
    assert!(cached.get("latest").is_none());
    assert_eq!(cached["checksLatestVersion"], true);
    assert_eq!(cached["updateAvailable"], false);

    let first = test.versions("1.4.0", "ifStale");
    assert_eq!(test.calls(), 1);
    assert_eq!(first["latest"]["version"], "1.5.0");
    assert_eq!(first["comparison"], "older");
    assert_eq!(first["updateAvailable"], true);

    test.advance(FRESH_MS - 1);
    let fresh = test.versions("1.4.0", "ifStale");
    assert_eq!(test.calls(), 1, "a fresh answer is not asked again");
    assert_eq!(fresh["latest"]["stale"], false);
    assert_eq!(
        test.versions("1.4.0", "cached")["latest"]["version"],
        "1.5.0",
        "cached reads what was kept"
    );

    test.advance(1);
    assert_eq!(
        test.versions("1.4.0", "cached")["latest"]["stale"],
        true,
        "six hours later the answer is stale"
    );
    test.answer_with(Ok(latest_answer("1.6.0")));
    let again = test.versions("1.4.0", "ifStale");
    assert_eq!(test.calls(), 2);
    assert_eq!(again["latest"]["version"], "1.6.0");
    assert_eq!(again["latest"]["checkedAtMs"], START_MS + FRESH_MS);

    test.versions("1.4.0", "now");
    test.versions("1.4.0", "now");
    assert_eq!(test.calls(), 4, "the user's check always asks");
}

#[test]
fn checking_now_is_for_the_user_only() {
    let test = Test::new("versions user");
    let refused = in_background(|| {
        test.harness
            .refused("agents.cliVersions", test.query("1.4.0", "now"))
    });
    assert_eq!(refused, "agents.userActionRequired");
    assert_eq!(test.calls(), 0);

    // The host's check when its agents page opens may come from any origin;
    // the answers Core keeps bound it to once per interval.
    let opened = in_background(|| test.versions("1.4.0", "ifStale"));
    assert_eq!(opened["latest"]["version"], "1.5.0");
    in_background(|| test.versions("1.4.0", "ifStale"));
    assert_eq!(test.calls(), 1);
}

/// A failed check keeps the last answer, says why, and is not repeated by
/// `ifStale` for fifteen minutes.
#[test]
fn a_failed_check_keeps_the_last_answer_and_rests() {
    let test = Test::new("versions failure");
    test.versions("1.4.0", "now");
    test.answer_with(Err(failure("plugin.function.timeout")));
    test.advance(FRESH_MS);
    let (failed, logs) = capture::run(false, || test.versions("1.4.0", "ifStale"));
    assert_eq!(test.calls(), 2);
    assert_eq!(
        failed["latest"]["version"], "1.5.0",
        "the last answer stays"
    );
    assert_eq!(failed["latest"]["stale"], true);
    assert_eq!(failed["updateAvailable"], true);
    assert_eq!(
        failed["checkFailed"],
        json!({ "code": "agents.latestVersionFailed", "atMs": START_MS + FRESH_MS })
    );
    let logged = logs
        .iter()
        .find(|log| log.event == "agent.versions.check_failed")
        .expect("the failure is logged");
    assert_eq!(logged.fields["reason"], "agents.latestVersionFailed");
    assert_eq!(logged.fields["call_code"], "plugin.function.timeout");
    assert_eq!(logged.fields["check"], "ifStale");

    test.advance(RETRY_MS - 1);
    test.versions("1.4.0", "ifStale");
    assert_eq!(test.calls(), 2, "a failure rests for fifteen minutes");
    test.advance(1);
    test.answer_with(Ok(latest_answer("1.5.1")));
    let recovered = test.versions("1.4.0", "ifStale");
    assert_eq!(test.calls(), 3);
    assert_eq!(recovered["latest"]["version"], "1.5.1");
    assert!(recovered.get("checkFailed").is_none());

    test.harness.link.set_backend(None);
    let stopped = test.versions("1.4.0", "now");
    assert_eq!(stopped["checkFailed"]["code"], "agents.backendUnavailable");
    assert_eq!(test.calls(), 3, "no backend, no call");
}

/// The plugin receives what the host found, and the answer is the
/// installation's: another tool path or another plugin build is asked anew.
#[test]
fn an_answer_belongs_to_one_installation_and_plugin_build() {
    let test = Test::new("versions identity");
    test.versions("1.4.0", "ifStale");
    let params = &test.harness.link.calls_of(LATEST_FUNCTION)[0];
    assert_eq!(
        params,
        &json!({
            "agentID": AGENT,
            "installedVersion": "1.4.0",
            "toolPath": test.tool_path(),
            "timeoutMilliseconds": 20000,
            "maximumResponseBytes": 1048576,
        })
    );

    let elsewhere = path_text(&test.harness.dir.path().join("other").join("sample-cli"));
    let query = |check: &str| {
        json!({
            "agents": [{ "agent": AGENT_KEY, "installedVersion": "1.4.0", "toolPath": elsewhere }],
            "check": check,
        })
    };
    let other = test.harness.run("agents.cliVersions", query("cached"));
    assert!(
        other["agents"][0].get("latest").is_none(),
        "another installation has no answer yet"
    );
    test.harness.run("agents.cliVersions", query("ifStale"));
    assert_eq!(test.calls(), 2);

    // A new build of the plugin is asked again; an agent the catalog no
    // longer has keeps nothing.
    test.harness
        .configure(&versions_manifest("1.1.0"), ALL_GRANTS);
    assert!(test.versions("1.4.0", "cached").get("latest").is_none());
    test.versions("1.4.0", "ifStale");
    assert_eq!(test.calls(), 3);
    test.harness.configure(&manifest(), ALL_GRANTS);
    test.harness
        .configure(&versions_manifest("1.1.0"), ALL_GRANTS);
    assert!(test.versions("1.4.0", "cached").get("latest").is_none());
}

/// `updates` lists the agents behind the newest version with the update
/// command the host runs, only where the user may run the agent.
#[test]
fn updates_list_the_agents_behind_with_their_commands() {
    let test = Test::new("versions updates");
    let answer = test
        .harness
        .run("agents.cliVersions", test.query("1.4.0", "ifStale"));
    assert_eq!(
        answer["updates"],
        json!([{
            "agent": AGENT_KEY,
            "displayName": "Sample Agent",
            "from": "1.4.0",
            "to": "1.5.0",
            "arguments": ["update"],
        }])
    );
    assert_eq!(
        answer["agents"][0]["update"],
        json!({ "arguments": ["update"] })
    );

    for (installed, comparison) in [
        ("1.5.0", "same"),
        ("v1.5.0", "same"),
        ("1.6.0-alpha.1", "newer"),
        ("nightly", "different"),
    ] {
        let answer = test
            .harness
            .run("agents.cliVersions", test.query(installed, "cached"));
        assert_eq!(answer["agents"][0]["comparison"], comparison, "{installed}");
        assert_eq!(answer["agents"][0]["updateAvailable"], false, "{installed}");
        assert_eq!(answer["updates"], json!([]), "{installed}");
    }

    // Without an installed version there is nothing to compare.
    let unknown = test.harness.run(
        "agents.cliVersions",
        json!({ "agents": [{ "agent": AGENT_KEY, "toolPath": test.tool_path() }] }),
    );
    assert!(unknown["agents"][0].get("comparison").is_none());
    assert_eq!(unknown["updates"], json!([]));

    // An agent without an update command is behind, but has no command.
    let mut no_update = versions_manifest("1.0.0");
    no_update["agents"][0]
        .as_object_mut()
        .unwrap()
        .remove("update");
    test.harness.configure(&no_update, ALL_GRANTS);
    let behind = test
        .harness
        .run("agents.cliVersions", test.query("1.4.0", "cached"));
    assert_eq!(behind["agents"][0]["updateAvailable"], true);
    assert!(behind["agents"][0].get("update").is_none());
    assert_eq!(behind["updates"], json!([]));

    // A plugin not granted agents.run is neither asked nor offered.
    test.harness.configure(
        &versions_manifest("1.0.0"),
        &["agents.native", "backend.launch"],
    );
    let denied = test
        .harness
        .run("agents.cliVersions", test.query("1.4.0", "now"));
    assert_eq!(denied["agents"][0]["mayRun"], false);
    assert_eq!(
        denied["agents"][0]["checkFailed"]["code"],
        "agents.runNotGranted"
    );
    assert_eq!(denied["updates"], json!([]));
    assert_eq!(test.calls(), 1);
}

/// An agent that declares no `latestVersion` is listed, never asked.
#[test]
fn an_agent_without_the_function_is_never_asked() {
    let test = Test::new("versions undeclared");
    test.harness.configure(&manifest(), ALL_GRANTS);
    let entry = test.versions("1.4.0", "now");
    assert_eq!(entry["checksLatestVersion"], false);
    assert!(entry.get("latest").is_none());
    assert!(entry.get("checkFailed").is_none());
    assert_eq!(test.calls(), 0);
}

#[test]
fn malformed_requests_are_refused_before_any_check() {
    let test = Test::new("versions requests");
    let tool = test.tool_path();
    let refused = |payload: Value| {
        capture::run(false, || {
            test.harness.refused("agents.cliVersions", payload)
        })
    };
    for (payload, code) in [
        (json!({ "agents": [] }), "agents.invalidVersionQuery"),
        (
            json!({ "agents": vec![json!({ "agent": AGENT_KEY }); 2] }),
            "agents.invalidVersionQuery",
        ),
        (
            json!({ "agents": (0..65).map(|n| json!({ "agent": format!("{PLUGIN}/a{n}") })).collect::<Vec<_>>() }),
            "agents.invalidVersionQuery",
        ),
        (
            json!({ "agents": [{ "agent": AGENT_KEY, "installedVersion": "1.4.0 (stable)" }] }),
            "agents.invalidVersionQuery",
        ),
        (
            json!({ "agents": [{ "agent": AGENT_KEY, "installedVersion": "" }] }),
            "agents.invalidVersionQuery",
        ),
        (
            json!({ "agents": [{ "agent": AGENT_KEY, "toolPath": "bin/sample-cli" }] }),
            "agents.invalidVersionQuery",
        ),
        (
            json!({ "agents": [{ "agent": AGENT_KEY, "toolPath": format!("{tool}\u{0}") }] }),
            "agents.invalidVersionQuery",
        ),
        (
            json!({ "agents": [{ "agent": format!("{PLUGIN}/missing") }] }),
            "agents.unknownAgent",
        ),
        (
            json!({ "agents": [{ "agent": AGENT_KEY }], "check": "always" }),
            "agents.invalidPayload",
        ),
        (
            json!({ "agents": [{ "agent": AGENT_KEY, "path": tool }] }),
            "agents.invalidPayload",
        ),
    ] {
        let (code_seen, logs) = refused(payload.clone());
        assert_eq!(code_seen, code, "{payload}");
        assert!(
            logs.iter().any(
                |log| log.event == "agent.versions.read_failed" && log.fields["reason"] == code
            ),
            "{payload}"
        );
    }
    assert_eq!(test.calls(), 0);
}

/// Logs carry IDs, the check, the comparison, counts and durations; never
/// a version, a path or a URL.
#[test]
fn logs_carry_no_version_path_or_url() {
    let test = Test::new("versions logs");
    test.answer_with(Ok(json!({
        "format": "litheAgentLatestVersion",
        "version": 0,
        "latest": "1.5.0",
        "releaseNotesUrl": "https://example.com/sample/1.5.0",
    })));
    let (_, logs) = capture::run(true, || test.versions("1.4.0", "ifStale"));
    let finished = logs
        .iter()
        .find(|log| log.event == "agent.versions.check_finished")
        .expect("the check is logged");
    assert_eq!(finished.fields["comparison"], "older");
    assert_eq!(finished.fields["plugin"], PLUGIN);
    assert_eq!(finished.fields["agent"], AGENT);
    let read = logs
        .iter()
        .find(|log| log.event == "agent.versions.read_finished")
        .expect("the read is logged");
    assert_eq!(read.fields["checked"], 1);
    assert_eq!(read.fields["updates"], 1);
    let text =
        serde_json::to_string(&logs.iter().map(|log| &log.fields).collect::<Vec<_>>()).unwrap();
    for secret in ["1.4.0", "1.5.0", "example.com", &test.tool_path()] {
        assert!(!text.contains(secret), "{secret} is not logged: {text}");
    }
}

/// Two requests for the same agent never ask the plugin twice: the second
/// waits for the first check or reads its answer.
#[test]
fn one_check_of_an_agent_runs_at_a_time() {
    let test = Arc::new(Test::new("versions one at a time"));
    let (started, started_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    test.harness.link.set_answer(move |function, params| {
        if function != LATEST_FUNCTION {
            return sample_backend(function, params);
        }
        started.send(()).unwrap();
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(WAIT)
            .expect("the test releases the check");
        Ok(latest_answer("1.5.0"))
    });
    let first = {
        let test = test.clone();
        std::thread::spawn(move || in_background(|| test.versions("1.4.0", "ifStale")))
    };
    started_rx
        .recv_timeout(WAIT)
        .expect("the first check starts");
    let second = {
        let test = test.clone();
        std::thread::spawn(move || in_background(|| test.versions("1.4.0", "ifStale")))
    };
    release.send(()).unwrap();
    let first = first.join().unwrap();
    let second = second.join().unwrap();
    assert_eq!(first["latest"]["version"], "1.5.0");
    assert_eq!(second["latest"]["version"], "1.5.0");
    assert_eq!(test.calls(), 1);
}

/// The catalog says which agents check versions and how a missing CLI is
/// installed: the page the plugin declares and the installers of its tool.
#[test]
fn the_catalog_lists_version_checks_and_install_pages() {
    let test = Test::new("versions catalog");
    let catalog = test.harness.run("agents.catalog", json!({}));
    let entry = &catalog["agents"][0];
    assert_eq!(entry["checksLatestVersion"], true);
    assert_eq!(
        entry["install"],
        json!({ "installers": [], "url": "https://example.com/sample/install" })
    );
}
