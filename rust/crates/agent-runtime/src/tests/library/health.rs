//! `agentLibrary.checkServer`: only for the user, only a library server
//! with all its values, one at a time per server, against the scripted MCP
//! server and loopback-only web servers, with logs that name no server.

use super::*;
use lithe_mcp_probe::scripted::{Reply, Script, ScriptedLauncher};

/// Synthetic values; a test fails if one shows up where values never go.
const SECRET: &str = "check-value-not-real-7f3a";
const HOST_SECRET: &str = "host-value-not-real-21c0";

/// A library with a `stdio` server that runs the harness's tool file, so a
/// `PATH` lookup is not needed, and two web servers.
fn checked_library(test: &LibraryTest) -> Value {
    json!({
        "mcpServers": [
            {
                "name": "local-tools",
                "transport": "stdio",
                "command": path_text(&test.harness.tool),
                "args": ["--stdio"],
                "environment": [{ "name": "TOKEN", "value": SECRET }],
                "disabledTools": ["write", "gone"],
                "startupTimeoutSeconds": 5,
            },
            {
                "name": "remote",
                "transport": "http",
                "url": "https://mcp.example.com/mcp",
                "headers": [{ "name": "Authorization", "value": SECRET }],
            },
            { "name": "secure-local", "transport": "sse", "url": "https://localhost:8443/sse" },
        ]
    })
}

fn use_script(test: &LibraryTest, script: Script) -> Arc<ScriptedLauncher> {
    let launcher = Arc::new(ScriptedLauncher::new(script));
    *test.harness.link.check_launcher.lock().unwrap() = launcher.clone();
    launcher
}

fn check(test: &LibraryTest, request: Value) -> Value {
    test.harness.run("agentLibrary.checkServer", request)
}

#[test]
fn a_stdio_check_lists_tools_marks_disabled_ones_and_ends_the_server() {
    let test = LibraryTest::new("library check stdio", CONFIGURATION_GRANTS);
    test.save(checked_library(&test));
    let mut script = Script::serving(vec![
        json!({ "name": "read", "description": "Reads." }),
        json!({ "name": "write" }),
    ]);
    script.stderr = format!("token {SECRET} and {HOST_SECRET}\n");
    let launcher = use_script(&test, script);
    let (answer, logs) = capture::run(false, || {
        check(
            &test,
            json!({
                "server": "local-tools",
                "environment": { "PATH": "/usr/bin", "HOST_TOKEN": HOST_SECRET, "TOKEN": "host" },
            }),
        )
    });
    assert_eq!(answer["result"], "ok");
    assert_eq!(answer["transport"], "stdio");
    assert_eq!(
        answer["serverInfo"],
        json!({ "name": "scripted", "version": "1.0.0" })
    );
    assert_eq!(answer["toolCount"], 2);
    assert_eq!(
        answer["tools"],
        json!([
            { "name": "read", "description": "Reads." },
            { "name": "write", "disabled": true },
        ])
    );
    assert_eq!(answer["unlistedDisabledTools"], json!(["gone"]));
    assert!(
        answer.get("stderr").is_none(),
        "standard error only on request"
    );
    assert!(launcher.disposed(), "the server's tree is ended");

    let spec = &launcher.launched()[0];
    assert_eq!(spec.arguments, vec!["--stdio".to_string()]);
    assert_eq!(spec.working_directory, test.home);
    assert_eq!(
        spec.environment["TOKEN"], SECRET,
        "the library's value wins"
    );
    assert_eq!(spec.environment["PATH"], "/usr/bin");

    let check_log = logs
        .iter()
        .find(|log| log.event == "agent.library.server_check_finished")
        .expect("the check is logged");
    assert_eq!(check_log.fields["server"], 0);
    assert_eq!(check_log.fields["result"], "ok");
    assert_eq!(check_log.fields["tools"], 2);
    let logged =
        serde_json::to_string(&logs.iter().map(|log| &log.fields).collect::<Vec<_>>()).unwrap();
    for never in [SECRET, HOST_SECRET, "local-tools", "--stdio", "sample-cli"] {
        assert!(!logged.contains(never), "logs never carry {never}");
    }

    let answer = check(&test, json!({ "server": "local-tools", "stderr": true }));
    assert_eq!(
        answer["stderr"],
        json!({ "text": format!("token [redacted] and {HOST_SECRET}"), "truncated": false }),
        "values the check did not pass are not known"
    );
    let answer = check(
        &test,
        json!({ "server": "local-tools", "stderr": true, "environment": { "HOST_TOKEN": HOST_SECRET } }),
    );
    assert_eq!(answer["stderr"]["text"], "token [redacted] and [redacted]");
}

#[test]
fn a_failed_check_answers_its_category_and_step() {
    let test = LibraryTest::new("library check failure", CONFIGURATION_GRANTS);
    test.save(checked_library(&test));
    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Exit(7);
    let launcher = use_script(&test, script);
    let (answer, logs) = capture::run(false, || check(&test, json!({ "server": "local-tools" })));
    assert_eq!(answer["result"], "exited");
    assert_eq!(answer["step"], "initialize");
    assert_eq!(answer["exitCode"], 7);
    assert!(launcher.disposed());
    let failed = logs
        .iter()
        .find(|log| log.event == "agent.library.server_check_failed")
        .expect("the failure is logged");
    assert_eq!(failed.fields["result"], "exited");
    assert_eq!(failed.fields["step"], "initialize");

    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Error(-32603);
    use_script(&test, script);
    let answer = check(&test, json!({ "server": "local-tools" }));
    assert_eq!(answer["result"], "handshakeFailed");
    assert_eq!(answer["rpcCode"], -32603);

    let mut script = Script::serving(Vec::new());
    script.refuse_launch = true;
    use_script(&test, script);
    let answer = check(&test, json!({ "server": "local-tools" }));
    assert_eq!(answer["result"], "startFailed");
    assert_eq!(answer["reason"], "refused");
    assert_eq!(answer["step"], "start");
}

#[test]
fn web_servers_off_this_machine_or_on_https_are_not_reached() {
    let test = LibraryTest::new("library check web", CONFIGURATION_GRANTS);
    test.save(checked_library(&test));
    let (answer, logs) = capture::run(false, || check(&test, json!({ "server": "remote" })));
    assert_eq!(answer["result"], "unsupported");
    assert_eq!(answer["reason"], "remoteAddress");
    assert_eq!(answer["toolCount"], 0);
    let logged =
        serde_json::to_string(&logs.iter().map(|log| &log.fields).collect::<Vec<_>>()).unwrap();
    assert!(!logged.contains("example.com") && !logged.contains(SECRET));
    let answer = check(&test, json!({ "server": "secure-local" }));
    assert_eq!(answer["result"], "unsupported");
    assert_eq!(answer["reason"], "secureConnection");
}

#[test]
fn a_check_runs_only_for_the_user_and_a_complete_library_server() {
    let test = LibraryTest::new("library check refusals", CONFIGURATION_GRANTS);
    let mut library = checked_library(&test);
    library["mcpServers"][0]["environment"] = json!([{ "name": "TOKEN" }]);
    test.save(library);
    let launcher = use_script(&test, Script::serving(Vec::new()));
    let refused = |request: Value| test.harness.refused("agentLibrary.checkServer", request);
    assert_eq!(
        refused(json!({ "server": "local-tools" })),
        "agentLibrary.valueMissing"
    );
    assert_eq!(
        refused(json!({ "server": "missing" })),
        "agentLibrary.unknownItem"
    );
    assert_eq!(
        refused(json!({ "server": "remote", "environment": { "A=B": "x" } })),
        "agentLibrary.invalidServerEnvironment"
    );
    assert_eq!(
        refused(json!({ "name": "remote" })),
        "agents.invalidPayload"
    );
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let background = refused(json!({ "server": "remote" }));
    trace::replace(previous);
    assert_eq!(background, "agentLibrary.userActionRequired");
    assert!(launcher.launched().is_empty());
}

#[test]
fn a_server_is_checked_once_at_a_time() {
    let test = LibraryTest::new("library check busy", CONFIGURATION_GRANTS);
    // The first check must still be waiting when the second asks, however
    // slow the machine: its server never answers within the test.
    let mut library = checked_library(&test);
    library["mcpServers"][0]["startupTimeoutSeconds"] = json!(120);
    test.save(library);
    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Silent;
    let launcher = use_script(&test, script);
    let runtime = test.harness.runtime.clone();
    // The first check starts the server and waits for its answer.
    let first = std::thread::spawn(move || {
        let previous = trace::replace(trace::Context {
            op: None,
            source: Source::User,
        });
        let answer = runtime.execute(
            "agentLibrary.checkServer",
            json!({ "server": "local-tools" }),
        );
        trace::replace(previous);
        answer
    });
    assert!(
        launcher.wait_launched(WAIT),
        "the first check starts the server"
    );
    // A second check of the same server is refused while the first runs.
    assert_eq!(
        test.harness.refused(
            "agentLibrary.checkServer",
            json!({ "server": "local-tools" })
        ),
        "agentLibrary.checkBusy"
    );
    // Another server is not held up.
    assert_eq!(
        check(&test, json!({ "server": "remote" }))["result"],
        "unsupported"
    );
    // The server goes away; the first check ends and frees the server.
    launcher.hang_up();
    let answer = first.join().expect("the first check ends").unwrap();
    assert_eq!(answer["result"], "exited");
    assert!(launcher.disposed());
    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Error(-1);
    use_script(&test, script);
    assert_eq!(
        check(&test, json!({ "server": "local-tools" }))["result"],
        "handshakeFailed"
    );
}
