use crate::scripted::{Reply, Script, ScriptedLauncher};
use crate::stdio::{check, Server};
use crate::{Budgets, Outcome, StartFailure, Step};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;

/// A program that exists on every host: this test binary. The scripted
/// launcher never runs it.
fn existing_program() -> String {
    std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn server(command: String) -> Server {
    Server {
        command,
        arguments: vec!["--stdio".into()],
        directory: std::env::temp_dir(),
        environment: BTreeMap::from([("TOKEN".to_string(), "value".to_string())]),
    }
}

fn budgets(startup_ms: u64) -> Budgets {
    Budgets {
        startup: Duration::from_millis(startup_ms),
        call: Duration::from_secs(5),
    }
}

fn run(script: Script, startup_ms: u64) -> (crate::Report, ScriptedLauncher, Vec<Option<u32>>) {
    let launcher = ScriptedLauncher::new(script);
    let mut launched = Vec::new();
    let report = check(
        &launcher,
        server(existing_program()),
        budgets(startup_ms),
        &mut |process_id| launched.push(process_id),
    );
    (report, launcher, launched)
}

#[test]
fn a_server_that_answers_reports_its_tools_and_is_ended() {
    let mut script = Script::serving(vec![json!({ "name": "search", "description": "Finds." })]);
    script.stderr = "ready\n".into();
    let (report, launcher, launched) = run(script, 5_000);
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(report.protocol_version.as_deref(), Some("2025-06-18"));
    assert_eq!(
        report
            .server_info
            .as_ref()
            .and_then(|info| info.name.as_deref()),
        Some("scripted")
    );
    assert_eq!(report.tools.count, 1);
    assert_eq!(report.tools.listed[0].name, "search");
    assert_eq!(report.stderr.bytes, b"ready\n");
    assert!(!report.stderr.cut);
    assert!(report.cleanup_failure.is_none());
    assert!(launcher.disposed());
    assert_eq!(launched, vec![None]);
    let spec = &launcher.launched()[0];
    assert_eq!(spec.arguments, vec!["--stdio".to_string()]);
    assert_eq!(spec.working_directory, std::env::temp_dir());
    assert_eq!(spec.environment["TOKEN"], "value");
    let methods: Vec<String> = launcher
        .received()
        .iter()
        .filter_map(|message| message["method"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        methods,
        vec!["initialize", "notifications/initialized", "tools/list"]
    );
}

#[test]
fn a_ping_before_the_answer_is_answered() {
    let mut script = Script::serving(Vec::new());
    script.ping_first = true;
    let (report, launcher, _) = run(script, 5_000);
    assert_eq!(report.outcome, Outcome::Ok);
    assert!(launcher
        .received()
        .iter()
        .any(|message| message["id"] == "ping-1" && message["result"] == json!({})));
}

#[test]
fn a_program_that_is_not_there_is_not_started() {
    let launcher = ScriptedLauncher::new(Script::serving(Vec::new()));
    let missing = std::env::temp_dir()
        .join("lithe-mcp-probe-missing")
        .join("server")
        .to_string_lossy()
        .into_owned();
    let report = check(&launcher, server(missing), budgets(5_000), &mut |_| {});
    assert_eq!(report.outcome, Outcome::StartFailed(StartFailure::NotFound));
    assert!(launcher.launched().is_empty());
}

#[test]
fn a_launch_the_system_refuses_is_a_start_failure() {
    let mut script = Script::serving(Vec::new());
    script.refuse_launch = true;
    let (report, launcher, launched) = run(script, 5_000);
    assert_eq!(report.outcome, Outcome::StartFailed(StartFailure::Refused));
    assert_eq!(report.outcome.step(), Some(Step::Start));
    assert_eq!(launcher.launched().len(), 1);
    assert!(launched.is_empty());
}

#[test]
fn a_silent_server_times_out_and_is_still_ended() {
    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Silent;
    let (report, launcher, _) = run(script, 50);
    assert_eq!(
        report.outcome,
        Outcome::TimedOut {
            step: Step::Initialize
        }
    );
    assert!(launcher.disposed());
    assert!(launcher.ended());
}

#[test]
fn a_server_silent_on_tools_list_times_out_at_that_step() {
    let mut script = Script::serving(Vec::new());
    script.tools_list = vec![Reply::Silent];
    let launcher = ScriptedLauncher::new(script);
    let report = check(
        &launcher,
        server(existing_program()),
        Budgets {
            startup: Duration::from_secs(5),
            call: Duration::from_millis(50),
        },
        &mut |_| {},
    );
    assert_eq!(
        report.outcome,
        Outcome::TimedOut {
            step: Step::ToolsList
        }
    );
    assert!(launcher.disposed());
}

#[test]
fn a_server_that_exits_reports_its_exit_code() {
    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Exit(3);
    let (report, launcher, _) = run(script, 5_000);
    assert_eq!(
        report.outcome,
        Outcome::Exited {
            step: Step::Initialize,
            exit_code: Some(3),
        }
    );
    assert!(launcher.disposed());
}

#[test]
fn a_refused_initialize_is_a_failed_handshake() {
    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Error(-32002);
    let (report, launcher, _) = run(script, 5_000);
    assert_eq!(
        report.outcome,
        Outcome::HandshakeFailed {
            step: Step::Initialize,
            rpc_code: Some(-32002),
            http_status: None,
        }
    );
    assert!(launcher.disposed());
}

#[test]
fn log_lines_on_the_output_are_passed_over_and_bad_answers_are_protocol_errors() {
    let mut script = Script::serving(Vec::new());
    script.initialize = Reply::Line(
        "Server listening\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"capabilities\":{}}}".into(),
    );
    let (report, _, _) = run(script, 5_000);
    assert_eq!(
        report.outcome,
        Outcome::ProtocolError {
            step: Step::Initialize,
            rpc_code: None,
            http_status: None,
        }
    );
}

#[test]
fn a_long_standard_error_keeps_its_end() {
    let mut script = Script::serving(Vec::new());
    script.stderr = format!(
        "{}\nlast line\n",
        "x".repeat(crate::stdio::STDERR_TAIL_BYTES)
    );
    let (report, _, _) = run(script, 5_000);
    assert_eq!(report.stderr.bytes.len(), crate::stdio::STDERR_TAIL_BYTES);
    assert!(report.stderr.cut);
    assert!(report.stderr.bytes.ends_with(b"\nlast line\n"));
}
