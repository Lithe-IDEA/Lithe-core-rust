//! MCP server checks against the fixture program, and the process table
//! that lists and ends the processes of a server.

use crate::support::{fixture, OutputWatch, TempDir, DEADLINE, FIXTURE};
use lithe_lsp_transport::process::LocalProcessLauncher;
use lithe_mcp_probe::command::Launch;
use lithe_mcp_probe::running::find;
use lithe_mcp_probe::stderr::summarize;
use lithe_mcp_probe::stdio::{check, Server};
use lithe_mcp_probe::{Budgets, Outcome, Report, StartFailure, Step};
use lithe_platform::processes::{self, descendants, is_running, ProcessRecord};
use lithe_platform::Platform;
use lithe_platform_tests::{
    parse_process_mark, McpBehavior, Mode, MCP_EXIT_CODE, MCP_SECRET_ENV, MCP_TOOL,
};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;

const SECRET: &str = "fixture-value-not-real-4e1d";

fn budgets(call: Duration) -> Budgets {
    Budgets {
        startup: DEADLINE,
        call,
    }
}

fn check_fixture(behavior: McpBehavior, directory: &TempDir, call: Duration) -> Report {
    let mut launched = Vec::new();
    let report = check(
        &LocalProcessLauncher,
        Server {
            command: FIXTURE.to_string(),
            arguments: vec![Mode::McpServer.name().into(), behavior.name().into()],
            directory: directory.path().to_path_buf(),
            environment: BTreeMap::from([(MCP_SECRET_ENV.to_string(), SECRET.to_string())]),
        },
        budgets(call),
        &mut |process_id| launched.push(process_id),
    );
    assert_eq!(launched.len(), 1, "the server was started once");
    assert!(
        launched[0].is_some(),
        "the system gives the server's process ID"
    );
    report
}

/// The server and its lingering child, as the tree fixture names them.
fn tree_marks(report: &Report) -> [(u32, u64); 2] {
    let info = report
        .server_info
        .as_ref()
        .expect("the server named itself");
    let own = parse_process_mark(info.name.as_deref().unwrap()).expect("its own mark");
    let child = parse_process_mark(info.version.as_deref().unwrap()).expect("the child's mark");
    [own, child]
}

#[test]
fn a_stdio_server_is_checked_and_its_secret_kept_out_of_the_summary() {
    let directory = TempDir::new("lithe mcp check");
    let report = check_fixture(McpBehavior::Serve, &directory, DEADLINE);
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(report.protocol_version.as_deref(), Some("2025-06-18"));
    assert_eq!(report.tools.count, 1);
    assert_eq!(report.tools.listed[0].name, MCP_TOOL);
    assert!(report.cleanup_failure.is_none());
    let summary = summarize(&report.stderr.bytes, report.stderr.cut, &[SECRET])
        .expect("the server wrote to its standard error");
    assert_eq!(summary.text, "starting with secret [redacted]");
}

#[test]
fn a_checked_server_s_whole_tree_is_ended() {
    let directory = TempDir::new("lithe mcp tree");
    let report = check_fixture(McpBehavior::Tree, &directory, DEADLINE);
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(report.cleanup_failure.is_none());
    for (process_id, start_key) in tree_marks(&report) {
        assert!(
            !is_running(process_id, start_key).unwrap(),
            "process {process_id} of the server's tree still runs"
        );
    }
}

#[test]
fn a_timed_out_check_still_ends_the_server_s_tree() {
    let directory = TempDir::new("lithe mcp timeout");
    // The server never answers `tools/list`, so no wait is cut short.
    let report = check_fixture(
        McpBehavior::TreeSilent,
        &directory,
        Duration::from_millis(200),
    );
    assert_eq!(
        report.outcome,
        Outcome::TimedOut {
            step: Step::ToolsList
        }
    );
    assert!(report.cleanup_failure.is_none());
    for (process_id, start_key) in tree_marks(&report) {
        assert!(
            !is_running(process_id, start_key).unwrap(),
            "process {process_id} of the server's tree still runs"
        );
    }
}

#[test]
fn a_server_that_exits_reports_its_code() {
    let directory = TempDir::new("lithe mcp exit");
    let report = check_fixture(McpBehavior::Exit, &directory, DEADLINE);
    assert_eq!(
        report.outcome,
        Outcome::Exited {
            step: Step::Initialize,
            exit_code: Some(MCP_EXIT_CODE),
        }
    );
}

#[test]
fn a_file_that_is_no_program_is_refused_and_a_missing_one_not_found() {
    let directory = TempDir::new("lithe mcp start");
    let not_a_program = directory.path().join("not-a-program.exe");
    std::fs::write(&not_a_program, b"plain text").unwrap();
    let start = |command: String| {
        check(
            &LocalProcessLauncher,
            Server {
                command,
                arguments: Vec::new(),
                directory: directory.path().to_path_buf(),
                environment: BTreeMap::new(),
            },
            budgets(DEADLINE),
            &mut |_| {},
        )
        .outcome
    };
    assert_eq!(
        start(not_a_program.to_string_lossy().into_owned()),
        Outcome::StartFailed(StartFailure::Refused)
    );
    assert_eq!(
        start(
            directory
                .path()
                .join("missing")
                .to_string_lossy()
                .into_owned()
        ),
        Outcome::StartFailed(StartFailure::NotFound)
    );
}

/// A fixture tree started outside Lithe, as an agent starts a server: a
/// [`Mode::Parent`] process and its [`Mode::Hold`] child. Ended when the test
/// ends, also when an assertion fails first.
struct Started {
    root: std::process::Child,
    output: OutputWatch,
    child_id: u32,
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.root.kill();
        // Closing the input ends the child, which holds until it closes.
        drop(self.root.stdin.take());
        let _ = self.root.wait();
    }
}

fn start_tree() -> Started {
    let mut root = fixture(Mode::Parent)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the fixture tree");
    let output = OutputWatch::new(root.stdout.take().unwrap());
    let child_id = output.ready();
    Started {
        root,
        output,
        child_id,
    }
}

fn record(table: &[ProcessRecord], process_id: u32) -> &ProcessRecord {
    table
        .iter()
        .find(|record| record.process_id == process_id)
        .unwrap_or_else(|| panic!("process {process_id} is in the table"))
}

#[test]
fn the_process_table_shows_a_server_tree_and_ends_it_whole() {
    let started = start_tree();
    let table = processes::snapshot().expect("the process table is readable");
    let root = record(&table, started.root.id());
    let child = record(&table, started.child_id);
    assert_eq!(child.parent_process_id, Some(root.process_id));
    assert!(
        root.start.key <= child.start.key,
        "a child starts no earlier than its parent"
    );
    assert!(root.start.unix_ms.is_some_and(|ms| ms > 0));
    assert!(!record(&table, std::process::id()).arguments.is_empty());
    assert_eq!(
        processes::ancestors(&table, root)
            .first()
            .map(|parent| parent.process_id),
        Some(std::process::id()),
        "this test started the tree"
    );
    assert_eq!(
        descendants(&table, root)
            .iter()
            .map(|record| record.process_id)
            .collect::<Vec<_>>(),
        vec![started.child_id]
    );

    // The library server whose command line the root's is. Other tests may
    // run the same fixture meanwhile, so only this tree is looked at.
    let launch = Launch::new(FIXTURE, &[Mode::Parent.name().into()], Platform::HOST).unwrap();
    let found = find(&table, std::slice::from_ref(&launch), &[], Platform::HOST);
    let ours: Vec<_> = found
        .iter()
        .filter(|running| {
            running.process.process_id == root.process_id
                || running.process.process_id == child.process_id
        })
        .collect();
    assert_eq!(ours.len(), 1, "only the topmost process is reported");
    assert_eq!(ours[0].process.process_id, root.process_id);
    assert_eq!(ours[0].servers, vec![0]);
    assert_eq!(ours[0].descendants.len(), 1);
    assert!(
        find(&table, &[launch], &[root], Platform::HOST)
            .iter()
            .all(|running| running.process.process_id != root.process_id),
        "an excluded tree is never reported"
    );

    let ended =
        processes::end(&[root, child], Duration::from_secs(2), DEADLINE).expect("the tree ends");
    assert_eq!(ended, 2);
    started
        .output
        .wait_closed("ending the tree should end every process of it");
    assert!(!is_running(root.process_id, root.start.key).unwrap());
    assert!(!is_running(child.process_id, child.start.key).unwrap());
    // A process that is gone is no failure, and nothing else is ended.
    assert_eq!(
        processes::end(&[root, child], Duration::ZERO, DEADLINE).expect("nothing to end"),
        0
    );
}
