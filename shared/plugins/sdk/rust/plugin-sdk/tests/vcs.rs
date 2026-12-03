//! Exercises VCS-provider requests over the SDK's actual framed transport.

mod common;

use common::Host;
use lithe_plugin_sdk::{
    vcs_codes, Backend, PluginError, RunOptions, VcsContext, VcsOperation, VcsProvider,
};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn initialize(host: &mut Host, vcs: Option<Value>) -> (Value, Vec<Value>) {
    let mut experimental = json!({ "litheLogging": { "versions": [0] } });
    if let Some(versions) = vcs {
        experimental["litheVcs"] = json!({ "versions": versions });
    }
    host.request(
        0,
        "initialize",
        json!({ "rootUri": "file:///tmp/workspace", "capabilities": { "experimental": experimental } }),
    );
    let answer = host.answer(0).0["result"]["capabilities"]["experimental"].clone();
    let mut facts = Vec::new();
    while let Some(frame) = host.next_within(Duration::from_millis(200)) {
        facts.push(frame);
    }
    (answer, facts)
}

fn ok(_: Value, _: &VcsContext) -> Result<Value, lithe_plugin_sdk::FunctionError> {
    Ok(Value::Null)
}

fn provider() -> VcsProvider {
    VcsProvider::new("svn")
        .on(VcsOperation::Status, |params, context| {
            context.suppress_success_diagnostics();
            Ok(json!({ "root": params["root"], "changes": [] }))
        })
        .on(VcsOperation::BaseContent, ok)
        .on(VcsOperation::Checkin, |_, _| {
            Err(PluginError::new(vcs_codes::OUT_OF_DATE, "Update the working copy first.").into())
        })
        .on(VcsOperation::Rollback, |_, _| Ok(json!([1, 2])))
        .on(VcsOperation::Resolve, ok)
}

fn backend_with(provider: VcsProvider) -> Backend {
    let mut backend = Backend::new("test-vcs");
    backend.vcs(provider).unwrap();
    backend
}

fn finish(mut host: Host) {
    host.request("shutdown", "shutdown", Value::Null);
    assert_eq!(host.answer("shutdown").0["result"], Value::Null);
    host.notify("exit", Value::Null);
    assert_eq!(host.exit_code(), 0);
}

fn executions(frames: &[Value]) -> Vec<&Value> {
    frames
        .iter()
        .filter(|frame| frame["method"] == "lithe/vcs/execution")
        .map(|frame| &frame["params"])
        .collect()
}

#[cfg(unix)]
fn shell(script: &str) -> (&'static str, Vec<String>) {
    ("/bin/sh", vec!["-c".into(), script.into()])
}

#[cfg(windows)]
fn shell(script: &str) -> (&'static str, Vec<String>) {
    ("cmd.exe", vec!["/d".into(), "/c".into(), script.into()])
}

#[test]
fn negotiates_the_provider_and_its_sorted_capabilities() {
    let mut host = Host::start(backend_with(provider().push(true)));
    let (experimental, facts) = initialize(&mut host, Some(json!([0])));
    assert_eq!(
        experimental["litheVcs"],
        json!({
            "version": 0,
            "vcs": "svn",
            "capabilities": {
                "baseContent": 0, "checkin": 0, "conflicts": 0, "push": 0,
                "rollback": 0, "status": 0,
            },
        })
    );
    assert!(experimental["litheVcs"]["capabilities"]
        .as_object()
        .unwrap()
        .keys()
        .is_sorted());
    assert!(facts.is_empty(), "{facts:?}");
    finish(host);
}

#[test]
fn without_an_offer_the_provider_degrades_and_is_not_routed() {
    let mut host = Host::start(backend_with(provider()));
    let (experimental, facts) = initialize(&mut host, None);
    assert!(experimental.get("litheVcs").is_none());
    assert!(
        facts.iter().any(|fact| fact["params"]
            == json!({ "kind": "degraded", "operation": "initialize", "code": "vcs_unavailable" })),
        "{facts:?}"
    );
    host.request(1, "lithe/vcs/status", json!({ "root": { "path": "/w" } }));
    assert_eq!(host.answer(1).0["error"]["code"], -32601);
    finish(host);
}

#[test]
fn routes_requests_and_maps_results_and_errors() {
    let mut host = Host::start(backend_with(provider()));
    initialize(&mut host, Some(json!([0])));

    host.request(
        1,
        "lithe/vcs/status",
        json!({ "root": { "path": "/w" }, "tool": null }),
    );
    let (answer, facts) = host.answer(1);
    assert_eq!(
        answer["result"],
        json!({ "root": { "path": "/w" }, "changes": [] })
    );
    assert!(facts.is_empty(), "a quiet status writes no fact: {facts:?}");

    host.request(2, "lithe/vcs/baseContent", json!({ "path": "a.txt" }));
    let (answer, facts) = host.answer(2);
    assert_eq!(answer["result"], json!({}));
    assert!(facts
        .iter()
        .any(|fact| fact["params"]["kind"] == "operationFinished"
            && fact["params"]["operation"] == "lithe/vcs/baseContent"));

    host.request(
        3,
        "lithe/vcs/checkin",
        json!({ "paths": [], "message": "m" }),
    );
    let error = host.answer(3).0["error"].clone();
    assert_eq!(error["code"], -32000);
    assert_eq!(error["data"]["code"], "vcs.outOfDate");

    host.request(4, "lithe/vcs/rollback", json!({ "paths": [] }));
    let (answer, facts) = host.answer(4);
    assert_eq!(answer["error"]["code"], -32603);
    assert!(facts
        .iter()
        .any(|fact| fact["params"]["code"] == "internal_error"));

    host.request(5, "lithe/vcs/history", json!({}));
    assert_eq!(host.answer(5).0["error"]["code"], -32601);

    host.request(6, "lithe/vcs/status", json!([]));
    assert_eq!(host.answer(6).0["error"]["code"], -32602);
    finish(host);
}

#[test]
fn run_reports_each_finished_command() {
    let provider = provider().on(VcsOperation::Cleanup, |_, context| {
        let (command, arguments) = shell("echo out && echo oops 1>&2 && exit 2");
        let output = context.run(command, &arguments, RunOptions::new())?;
        context.run(command, &arguments, RunOptions::new().report(false))?;
        let missing = context.run("lithe-sdk-no-such-program", ["x"], RunOptions::new());
        assert!(missing.is_err());
        Ok(json!({ "exitCode": output.exit_code, "stdout": output.stdout_text().trim() }))
    });
    let mut host = Host::start(backend_with(provider));
    initialize(&mut host, Some(json!([0])));
    host.request(1, "lithe/vcs/cleanup", json!({ "root": { "path": "/w" } }));
    let (answer, frames) = host.answer(1);
    assert_eq!(answer["result"], json!({ "exitCode": 2, "stdout": "out" }));
    let reports = executions(&frames);
    assert_eq!(reports.len(), 2, "{frames:?}");
    let (command, arguments) = shell("echo out && echo oops 1>&2 && exit 2");
    let mut shown = vec![command.to_string()];
    shown.extend(arguments);
    assert_eq!(reports[0]["command"], json!(shown));
    assert_eq!(reports[0]["exitCode"], 2);
    assert_eq!(reports[0]["stderr"].as_str().unwrap().trim(), "oops");
    assert!(reports[0]["durationMilliseconds"].is_u64());
    assert_eq!(
        reports[1]["command"],
        json!(["lithe-sdk-no-such-program", "x"])
    );
    assert_eq!(reports[1]["exitCode"], Value::Null);
    assert!(!reports[1]["stderr"].as_str().unwrap().is_empty());
    finish(host);
}

#[test]
fn cancelling_a_request_stops_its_command_without_a_report() {
    let (started, running) = mpsc::channel();
    let provider = provider().on(VcsOperation::Update, move |_, context| {
        let _ = started.send(());
        #[cfg(unix)]
        let (command, arguments) = shell("sleep 30 & sleep 30");
        #[cfg(windows)]
        let (command, arguments) = shell("ping -n 30 127.0.0.1 >NUL");
        let output = context.run(
            command,
            &arguments,
            RunOptions::new().kill_grace(Duration::from_millis(200)),
        )?;
        Ok(json!({ "revision": output.exit_code }))
    });
    let mut host = Host::start(backend_with(provider));
    initialize(&mut host, Some(json!([0])));
    host.request(7, "lithe/vcs/update", json!({ "root": { "path": "/w" } }));
    running.recv_timeout(Duration::from_secs(10)).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let cancelled = Instant::now();
    host.notify("$/cancelRequest", json!({ "id": 7 }));
    let (answer, frames) = host.answer(7);
    assert_eq!(answer["error"]["code"], -32800);
    assert!(cancelled.elapsed() < Duration::from_secs(10));
    assert!(executions(&frames).is_empty(), "{frames:?}");
    finish(host);
}

#[test]
fn declaration_is_checked() {
    let mut backend = Backend::new("test-vcs");
    let missing = backend
        .vcs(VcsProvider::new("svn").on(VcsOperation::Status, ok))
        .err()
        .unwrap();
    assert_eq!(missing.code(), "sdk.vcs.missingOperation");
    assert!(backend.vcs(provider().on(VcsOperation::Status, ok)).is_ok());
    assert_eq!(
        backend.vcs(provider()).err().unwrap().code(),
        "sdk.vcs.duplicate"
    );
    assert_eq!(
        Backend::new("x")
            .vcs(VcsProvider::new("git"))
            .err()
            .unwrap()
            .code(),
        "sdk.vcs.reserved"
    );
}
