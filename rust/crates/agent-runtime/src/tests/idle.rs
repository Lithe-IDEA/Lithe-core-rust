//! `agents.close` with `idleMilliseconds`: which sessions it ends, which it
//! keeps and why, against a process table the test writes.

use super::*;
use lithe_platform::processes::{ProcessRecord, ProcessStart};

/// The CLI of the session under test in the process table.
const CLI: u32 = 100;
/// A server the CLI started for the session, as an MCP server.
const HELPER: u32 = 101;
/// A command the agent started.
const COMMAND: u32 = 102;

fn process(id: u32, parent: Option<u32>, started_ms: i64) -> ProcessRecord {
    ProcessRecord {
        process_id: id,
        parent_process_id: parent,
        start: ProcessStart {
            key: u64::try_from(started_ms).unwrap(),
            unix_ms: Some(started_ms),
        },
        executable: None,
        arguments: Vec::new(),
    }
}

/// A session whose agent answered one prompt, with its CLI and one helper in
/// the process table.
fn answered(name: &str) -> (Harness, String) {
    let harness = Harness::new(name, ALL_GRANTS);
    let session = harness.start();
    harness
        .link
        .server(0)
        .place_in_process_table(CLI, &[HELPER]);
    let started = crate::now_ms() - 60_000;
    *harness.link.processes.table.lock().unwrap() = vec![
        process(CLI, Some(1), started),
        process(HELPER, Some(CLI), started + 100),
    ];
    harness
        .report(
            &session,
            json!([{ "kind": "session", "agentSessionID": "recorded-1" }]),
        )
        .unwrap();
    harness.run(
        "agents.prompt",
        json!({ "session": session, "text": "Hello" }),
    );
    (harness, session)
}

fn end_turn(harness: &Harness, session: &str, turn: u64) {
    harness
        .report(
            session,
            json!([{ "kind": "turnEnded", "turn": turn, "reason": "completed" }]),
        )
        .unwrap();
}

/// The agent used a tool, whose command is still running.
fn use_tool(harness: &Harness, session: &str) {
    harness
        .report(
            session,
            json!([{
                "kind": "toolCall", "turn": 1, "toolCallID": "t1",
                "title": "Start the server", "toolKind": "execute", "status": "completed",
            }]),
        )
        .unwrap();
}

fn close_idle(harness: &Harness, session: &str, idle: u64) -> Value {
    harness.run(
        "agents.close",
        json!({ "session": session, "idleMilliseconds": idle }),
    )
}

fn kept(reason: &str) -> Value {
    json!({ "closed": false, "reason": reason })
}

#[test]
fn an_idle_session_ends_as_idle_and_takes_no_more_input() {
    let (mut harness, session) = answered("idle-ends");
    end_turn(&harness, &session, 1);
    assert_eq!(close_idle(&harness, &session, 0), json!({ "closed": true }));
    let server = harness.link.server(0);
    assert!(server.input_was_closed());
    assert_eq!(
        harness.refused(
            "agents.prompt",
            json!({ "session": session, "text": "Too late" })
        ),
        "agents.unknownSession"
    );
    server.exit(Some(0));
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "idle");
}

#[test]
fn a_session_with_work_or_a_request_in_progress_goes_on() {
    let (harness, session) = answered("idle-working");
    assert_eq!(close_idle(&harness, &session, 0), kept("working"));
    harness
        .report(
            &session,
            json!([{
                "kind": "permissionRequested", "turn": 1, "permission": "p1", "title": "Run it?",
                "options": [{ "id": "yes", "label": "Yes", "optionKind": "allowOnce" }],
            }]),
        )
        .unwrap();
    assert_eq!(close_idle(&harness, &session, 0), kept("waitingForUser"));
    harness.run(
        "agents.respondPermission",
        json!({ "session": session, "permission": "p1", "option": "yes" }),
    );
    // Stopping pauses the queue, so the queued prompt outlives the turn.
    harness.run(
        "agents.prompt",
        json!({ "session": session, "text": "Then this", "mode": "queue" }),
    );
    harness.run("agents.cancel", json!({ "session": session }));
    harness
        .report(
            &session,
            json!([{ "kind": "turnEnded", "turn": 1, "reason": "cancelled" }]),
        )
        .unwrap();
    assert_eq!(close_idle(&harness, &session, 0), kept("working"));
    assert!(!harness.link.server(0).input_was_closed());
}

#[test]
fn recent_activity_says_how_long_to_wait() {
    let (harness, session) = answered("idle-recent");
    end_turn(&harness, &session, 1);
    let answer = close_idle(&harness, &session, 600_000);
    assert_eq!(answer["closed"], false);
    assert_eq!(answer["reason"], "recentlyActive");
    let wait = answer["retryAfterMilliseconds"].as_u64().unwrap();
    assert!((1..=600_001).contains(&wait), "{wait}");
}

#[test]
fn a_session_the_agent_has_not_recorded_goes_on() {
    let harness = Harness::new("idle-unrecorded", ALL_GRANTS);
    let session = harness.start();
    assert_eq!(close_idle(&harness, &session, 0), kept("notResumable"));
    // The CLI names its session before it records anything.
    harness
        .report(
            &session,
            json!([{ "kind": "session", "agentSessionID": "recorded-1" }]),
        )
        .unwrap();
    assert_eq!(close_idle(&harness, &session, 0), kept("notResumable"));

    // A resumed session was recorded before, so it can go on without a turn.
    let mut payload = harness.start_payload();
    payload["resume"] = json!("recorded-2");
    let resumed = harness.run("agents.start", payload)["session"]
        .as_str()
        .unwrap()
        .to_string();
    harness
        .report(
            &resumed,
            json!([{ "kind": "session", "agentSessionID": "recorded-2" }]),
        )
        .unwrap();
    assert_eq!(close_idle(&harness, &resumed, 0), json!({ "closed": true }));
}

#[test]
fn a_command_the_agent_left_running_keeps_its_session() {
    let (harness, session) = answered("idle-command");
    use_tool(&harness, &session);
    end_turn(&harness, &session, 1);
    let now = crate::now_ms();
    // The command runs under the CLI, then only in its process tree once the
    // shell that started it has ended, as a server started in the background.
    for (parent, owned) in [
        (Some(CLI), &[HELPER][..]),
        (Some(1), &[HELPER, COMMAND][..]),
    ] {
        harness.link.server(0).place_in_process_table(CLI, owned);
        harness
            .link
            .processes
            .table
            .lock()
            .unwrap()
            .push(process(COMMAND, parent, now));
        assert_eq!(close_idle(&harness, &session, 0), kept("commandsRunning"));
        harness.link.processes.table.lock().unwrap().pop();
    }
    // A process of someone else that started meanwhile is not the agent's.
    harness
        .link
        .processes
        .table
        .lock()
        .unwrap()
        .push(process(COMMAND, Some(1), now));
    harness
        .link
        .server(0)
        .place_in_process_table(CLI, &[HELPER]);
    // The helper started before the agent used a tool, so it ends with the CLI.
    assert_eq!(close_idle(&harness, &session, 0), json!({ "closed": true }));
}

#[test]
fn a_session_whose_processes_cannot_be_read_goes_on() {
    let (harness, session) = answered("idle-unreadable");
    use_tool(&harness, &session);
    end_turn(&harness, &session, 1);
    *harness.link.processes.unreadable.lock().unwrap() = Some(std::io::ErrorKind::PermissionDenied);
    assert_eq!(close_idle(&harness, &session, 0), kept("processesUnknown"));
    *harness.link.processes.unreadable.lock().unwrap() = None;
    assert_eq!(close_idle(&harness, &session, 0), json!({ "closed": true }));
}
