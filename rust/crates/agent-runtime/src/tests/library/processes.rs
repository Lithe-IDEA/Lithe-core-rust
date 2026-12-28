//! `agentLibrary.serverProcesses` and `agentLibrary.endServerProcess`
//! against a process table the test writes: which processes run a library
//! server, which agent started them, and ending one with its tree.

use super::*;
use lithe_platform::processes::{ProcessRecord, ProcessStart};

fn record(
    process_id: u32,
    parent: Option<u32>,
    start: u64,
    executable: &str,
    arguments: &[&str],
) -> ProcessRecord {
    ProcessRecord {
        process_id,
        parent_process_id: parent,
        start: ProcessStart {
            key: start,
            unix_ms: Some(1_700_000_000_000 + start as i64),
        },
        executable: Some(executable.to_string()),
        arguments: arguments
            .iter()
            .map(|argument| argument.to_string())
            .collect(),
    }
}

/// A command line in the form the host system keeps it: the argument vector
/// on Unix, one string on Windows.
fn command_line(arguments: &[&str]) -> Vec<String> {
    if cfg!(windows) {
        vec![arguments.join(" ")]
    } else {
        arguments
            .iter()
            .map(|argument| argument.to_string())
            .collect()
    }
}

fn with_line(mut record: ProcessRecord, arguments: &[&str]) -> ProcessRecord {
    record.arguments = command_line(arguments);
    record
}

/// The agent tool (100), a server it started (101) with a child (102), an
/// unrelated process with a similar command line (200), and the same server
/// started by something that is no agent (300).
fn table(tool: &str) -> Vec<ProcessRecord> {
    vec![
        with_line(record(100, Some(1), 100, tool, &[]), &[tool, "--resume"]),
        with_line(
            record(101, Some(100), 101, "/usr/bin/npx", &[]),
            &["npx", "-y", "pkg@1"],
        ),
        with_line(
            record(102, Some(101), 102, "/usr/bin/node", &[]),
            &["node", "server.js"],
        ),
        with_line(
            record(200, Some(1), 200, "/usr/bin/npx", &[]),
            &["npx", "-y", "pkg@2"],
        ),
        with_line(
            record(300, Some(1), 300, "/usr/bin/npx", &[]),
            &["npx", "-y", "pkg@1"],
        ),
    ]
}

fn library() -> Value {
    json!({
        "mcpServers": [
            { "name": "pkg-one", "transport": "stdio", "command": "npx", "args": ["-y", "pkg@1"] },
            { "name": "web", "transport": "http", "url": "http://localhost:1/mcp" },
        ]
    })
}

fn tool(test: &LibraryTest) -> String {
    path_text(&test.harness.tool)
}

#[test]
fn processes_running_library_servers_are_listed_with_the_agent_that_started_them() {
    let test = LibraryTest::new("library server processes", CONFIGURATION_GRANTS);
    test.save(library());
    *test.harness.link.processes.table.lock().unwrap() = table(&tool(&test));
    let (answer, logs) = capture::run(true, || {
        test.harness.run(
            "agentLibrary.serverProcesses",
            json!({ "agentTools": [{ "pluginID": PLUGIN, "agentID": AGENT, "path": tool(&test) }] }),
        )
    });
    assert_eq!(answer["truncated"], false);
    let processes = answer["processes"].as_array().unwrap();
    assert_eq!(processes.len(), 2);
    assert_eq!(
        processes[0],
        json!({
            "processID": 101,
            "startKey": "101",
            "startedAtMs": 1_700_000_000_101_i64,
            "servers": ["pkg-one"],
            "descendants": 1,
            "parent": { "processID": 100, "name": "sample-cli" },
            "agent": { "pluginID": PLUGIN, "agentID": AGENT },
        })
    );
    assert_eq!(processes[1]["processID"], 300);
    assert!(processes[1].get("agent").is_none(), "no agent started it");
    assert!(
        processes[1].get("parent").is_none(),
        "its parent is not in the table"
    );
    let listed = logs
        .iter()
        .find(|log| log.event == "agent.library.server_process_scan_finished")
        .expect("the list is logged");
    assert_eq!(listed.fields["processes"], 2);
    let logged =
        serde_json::to_string(&logs.iter().map(|log| &log.fields).collect::<Vec<_>>()).unwrap();
    assert!(!logged.contains("pkg@1") && !logged.contains("pkg-one"));

    let without_tools = test.harness.run("agentLibrary.serverProcesses", json!({}));
    assert!(without_tools["processes"][0].get("agent").is_none());
}

#[test]
fn ending_a_server_process_ends_its_tree_and_only_a_listed_one() {
    let test = LibraryTest::new("library end server process", CONFIGURATION_GRANTS);
    test.save(library());
    let processes = test.harness.link.processes.clone();
    *processes.table.lock().unwrap() = table(&tool(&test));
    let end = |process: u32, start: &str| {
        test.harness.runtime.execute(
            "agentLibrary.endServerProcess",
            json!({ "processID": process, "startKey": start }),
        )
    };
    let details = |result: Result<Value, CoreError>| result.unwrap_err().details.unwrap();

    assert_eq!(details(end(200, "200")), "agentLibrary.notServerProcess");
    assert_eq!(details(end(100, "100")), "agentLibrary.notServerProcess");
    assert_eq!(details(end(101, "999")), "agentLibrary.processGone");
    assert_eq!(details(end(101, "later")), "agents.invalidPayload");
    assert!(processes.ended.lock().unwrap().is_empty());

    let (ended, logs) = capture::run(false, || end(101, "101"));
    assert_eq!(ended.unwrap(), json!({ "ended": 2 }));
    assert_eq!(*processes.ended.lock().unwrap(), vec![vec![101, 102]]);
    let logged = logs
        .iter()
        .find(|log| log.event == "agent.library.server_process_end_finished")
        .expect("the end is logged");
    assert_eq!(logged.fields["servers"], 1);
    assert_eq!(logged.fields["processes"], 2);
    assert_eq!(details(end(101, "101")), "agentLibrary.processGone");

    *processes.end_failure.lock().unwrap() = Some(true);
    let (refused, logs) = capture::run(false, || end(300, "300"));
    assert_eq!(details(refused), "agentLibrary.processEndRefused");
    assert!(logs
        .iter()
        .any(|log| log.event == "agent.library.server_process_end_failed"
            && log.fields["reason"] == "agentLibrary.processEndRefused"));
    *processes.end_failure.lock().unwrap() = Some(false);
    assert_eq!(details(end(300, "300")), "agentLibrary.processEndTimedOut");
}

/// A host that runs Core in its own process, as the desktop client does,
/// starts the agents' CLIs: the servers they start are listed and may be
/// ended, Core's own process never is.
#[test]
fn servers_an_agent_started_under_cores_own_process_are_listed() {
    let test = LibraryTest::new("library server processes under core", CONFIGURATION_GRANTS);
    test.save(library());
    let core = std::process::id();
    let mut rows = table(&tool(&test));
    rows[0].parent_process_id = Some(core);
    rows.push(with_line(
        record(core, Some(1), 50, "/opt/host/bin/host", &[]),
        &["/opt/host/bin/host"],
    ));
    let processes = test.harness.link.processes.clone();
    *processes.table.lock().unwrap() = rows;
    let answer = test.harness.run(
        "agentLibrary.serverProcesses",
        json!({ "agentTools": [{ "pluginID": PLUGIN, "agentID": AGENT, "path": tool(&test) }] }),
    );
    let listed: Vec<&Value> = answer["processes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|process| &process["processID"])
        .collect();
    assert_eq!(listed, [&json!(101), &json!(300)]);
    assert_eq!(answer["processes"][0]["agent"]["agentID"], AGENT);

    let end = |process: u32, start: &str| {
        test.harness.runtime.execute(
            "agentLibrary.endServerProcess",
            json!({ "processID": process, "startKey": start }),
        )
    };
    assert_eq!(
        end(core, "50").unwrap_err().details.unwrap(),
        "agentLibrary.notServerProcess"
    );
    assert_eq!(end(101, "101").unwrap(), json!({ "ended": 2 }));
    assert_eq!(*processes.ended.lock().unwrap(), vec![vec![101, 102]]);
}

#[test]
fn process_commands_run_only_for_the_user_and_a_readable_table() {
    let test = LibraryTest::new("library server process refusals", CONFIGURATION_GRANTS);
    test.save(library());
    let processes = test.harness.link.processes.clone();
    *processes.unreadable.lock().unwrap() = Some(std::io::ErrorKind::Unsupported);
    assert_eq!(
        test.harness
            .refused("agentLibrary.serverProcesses", json!({})),
        "agentLibrary.processesUnsupported"
    );
    *processes.unreadable.lock().unwrap() = Some(std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        test.harness
            .refused("agentLibrary.serverProcesses", json!({})),
        "agentLibrary.processTableUnreadable"
    );
    assert_eq!(
        test.harness.refused(
            "agentLibrary.serverProcesses",
            json!({ "agentTools": [{ "pluginID": PLUGIN, "agentID": AGENT, "path": "" }] })
        ),
        "agents.invalidPayload"
    );
    *processes.unreadable.lock().unwrap() = None;
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let list = test
        .harness
        .refused("agentLibrary.serverProcesses", json!({}));
    let end = test.harness.refused(
        "agentLibrary.endServerProcess",
        json!({ "processID": 1, "startKey": "1" }),
    );
    trace::replace(previous);
    assert_eq!(list, "agentLibrary.userActionRequired");
    assert_eq!(end, "agentLibrary.userActionRequired");
}
