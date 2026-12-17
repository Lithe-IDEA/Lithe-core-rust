//! Native agent sessions and the `agents` host service (plan API-45), driven
//! by a scripted host and `fixtures/agents/native-session.json`.

mod common;

use common::{Host, WAIT};
use lithe_plugin_sdk::{
    AgentAttachment, AgentComposerItem, AgentQuestionAnswer, AgentReference, AgentSession,
    AgentSessionHandle, AgentSessionStart, Backend, FunctionError,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;

#[test]
fn paged_conversion_uses_ordinary_functions() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../contract/v1/fixtures/agents/record-convert.json"
    ))
    .unwrap();
    let function = fixture["functionID"].as_str().unwrap();
    let pages = fixture["pages"].as_array().unwrap();
    let replies = pages.clone();
    let mut backend = Backend::new("agents-test");
    backend
        .function(function, move |params, _| {
            let page = replies.iter().find(|p| p["params"] == params).unwrap();
            Ok(page["result"].clone())
        })
        .unwrap();
    let mut host = Host::start(backend);
    host.initialize(json!([0]));
    for (id, page) in (1..).zip(pages) {
        host.invoke(id, function, page["params"].clone());
        assert_eq!(host.answer(id).0["result"], page["result"]);
    }
    host.close();
}

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../contract/v1/fixtures/agents/native-session.json");
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).expect("the fixture is JSON")
}

/// Opens once agent-2 exited. agent-1's first output waits for it, so
/// sessions sharing one worker never get past it.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    fn open(&self) {
        *self.0 .0.lock().unwrap() = true;
        self.0 .1.notify_all();
    }

    fn wait(&self) {
        let (open, ready) = &*self.0;
        let (open, timeout) = ready
            .wait_timeout_while(open.lock().unwrap(), WAIT, |open| !*open)
            .unwrap();
        assert!(*open && !timeout.timed_out(), "agent-2 to exit in time");
    }
}

/// Records every call as `[session, call, args...]`, as the fixture lists
/// them; fails sessions in `/work/broken` and prompts that say `fail`.
struct Recorder {
    session: String,
    calls: mpsc::Sender<Value>,
    other_exited: Gate,
}

impl Recorder {
    fn record(&self, call: Value) {
        let mut entry = vec![json!(self.session)];
        entry.extend(call.as_array().unwrap().iter().cloned());
        self.calls.send(Value::Array(entry)).unwrap();
    }
}

impl AgentSession for Recorder {
    fn prompt_references(
        &mut self,
        turn: u64,
        text: String,
        attachments: Vec<AgentAttachment>,
        references: Vec<AgentReference>,
    ) -> Result<(), FunctionError> {
        if !references.is_empty() {
            self.record(json!([
                "promptReferences",
                turn,
                text,
                attachments.iter().map(shown).collect::<Vec<_>>(),
                references
            ]));
            Ok(())
        } else if attachments.is_empty() {
            self.prompt(turn, text)
        } else {
            self.prompt_attachments(turn, text, attachments)
        }
    }

    fn steer_references(
        &mut self,
        turn: u64,
        input: String,
        text: String,
        attachments: Vec<AgentAttachment>,
        references: Vec<AgentReference>,
    ) -> Result<(), FunctionError> {
        if !references.is_empty() {
            self.record(json!([
                "steerReferences",
                turn,
                input,
                text,
                attachments.iter().map(shown).collect::<Vec<_>>(),
                references
            ]));
            Ok(())
        } else {
            self.steer(turn, input, text, attachments)
        }
    }
    fn output(&mut self, lines: Vec<String>) -> Result<(), FunctionError> {
        if self.session == "agent-1" && lines.iter().any(|line| line == "one") {
            self.other_exited.wait();
        }
        self.record(json!(["output", lines]));
        Ok(())
    }

    fn prompt(&mut self, turn: u64, text: String) -> Result<(), FunctionError> {
        self.record(json!(["prompt", turn, text]));
        if text == "fail" {
            return Err(FunctionError::internal("prompt_failed"));
        }
        Ok(())
    }

    fn prompt_attachments(
        &mut self,
        turn: u64,
        text: String,
        attachments: Vec<AgentAttachment>,
    ) -> Result<(), FunctionError> {
        let attachments: Vec<Value> = attachments.iter().map(shown).collect();
        self.record(json!(["prompt", turn, text, attachments]));
        Ok(())
    }

    fn steer(
        &mut self,
        turn: u64,
        input: String,
        text: String,
        attachments: Vec<AgentAttachment>,
    ) -> Result<(), FunctionError> {
        self.record(json!([
            "steer",
            turn,
            input,
            text,
            attachments.iter().map(shown).collect::<Vec<_>>()
        ]));
        if text == "fail" {
            return Err(FunctionError::internal("steer_failed"));
        }
        Ok(())
    }

    fn answer_question(
        &mut self,
        turn: u64,
        request: String,
        answers: Vec<AgentQuestionAnswer>,
        cancelled: bool,
    ) -> Result<(), FunctionError> {
        self.record(json!(["answerQuestion", turn, request, answers, cancelled]));
        Ok(())
    }

    fn cancel(&mut self, turn: u64) -> Result<(), FunctionError> {
        self.record(json!(["cancel", turn]));
        Ok(())
    }

    fn decide_permission(
        &mut self,
        turn: u64,
        permission: String,
        option: String,
    ) -> Result<(), FunctionError> {
        self.record(json!(["decidePermission", turn, permission, option]));
        Ok(())
    }

    fn set_config_option(&mut self, option: String, value: String) -> Result<(), FunctionError> {
        self.record(json!(["setConfigOption", option, value]));
        Ok(())
    }

    fn exited(&mut self, exit_code: Option<i64>) {
        self.record(json!(["exited", exit_code]));
        if self.session == "agent-2" {
            self.other_exited.open();
        }
    }
}

/// An attachment as the fixture lists it, the shape Core sent.
fn shown(attachment: &AgentAttachment) -> Value {
    let mut shown = json!({
        "type": if attachment.is_image() { "image" } else { "file" },
        "path": attachment.path,
        "name": attachment.name,
        "uri": attachment.uri,
    });
    if let Some(mime_type) = &attachment.mime_type {
        shown["mimeType"] = json!(mime_type);
    }
    shown
}

/// A recorder without its own attachment handling, which agent `plain`
/// gets: the SDK's default turns file links into prompt text.
struct Plain(Recorder);

impl AgentSession for Plain {
    fn output(&mut self, lines: Vec<String>) -> Result<(), FunctionError> {
        self.0.output(lines)
    }

    fn prompt(&mut self, turn: u64, text: String) -> Result<(), FunctionError> {
        self.0.prompt(turn, text)
    }

    fn decide_permission(
        &mut self,
        turn: u64,
        permission: String,
        option: String,
    ) -> Result<(), FunctionError> {
        self.0.decide_permission(turn, permission, option)
    }

    fn exited(&mut self, exit_code: Option<i64>) {
        self.0.exited(exit_code);
    }
}

fn recording_backend(calls: mpsc::Sender<Value>) -> Backend {
    let mut backend = Backend::new("agents-test");
    let other_exited = Gate::default();
    backend.on_agent_sessions(
        move |start: AgentSessionStart, session: AgentSessionHandle| {
            assert_eq!(session.id(), start.session);
            if start.cwd == "/work/broken" {
                return Err(FunctionError::internal("start_failed"));
            }
            let recorder = Recorder {
                session: start.session.clone(),
                calls: calls.clone(),
                other_exited: other_exited.clone(),
            };
            recorder.record(json!([
                "start",
                {
                    "session": start.session,
                    "agentID": start.agent_id,
                    "cwd": start.cwd,
                    "resume": start.resume,
                    "toolCommands": start.tool_commands,
                    "composerItems": start.composer_items,
                }
            ]));
            if start.agent_id == "composer" {
                let case = fixture();
                let items: Vec<AgentComposerItem> = serde_json::from_value(
                    case["composer"]["reports"][0]["events"][0]["items"].clone(),
                )
                .unwrap();
                session.report_composer_items(&items).unwrap();
                session.report_composer_items(&[]).unwrap();
            }
            if start.agent_id == "plain" {
                return Ok(Box::new(Plain(recorder)));
            }
            Ok(Box::new(recorder))
        },
    );
    backend
}

#[test]
fn composer_reports_preserve_reused_host_error_codes_and_numbers() {
    let refusals = fixture()["composer"]["refusals"]
        .as_array()
        .unwrap()
        .clone();
    let attempts = refusals.len();
    let (received, errors) = mpsc::channel();
    let (calls, _) = mpsc::channel();
    let mut backend = Backend::new("agents-test");
    backend.on_agent_sessions(move |_: AgentSessionStart, session: AgentSessionHandle| {
        for _ in 0..attempts {
            received
                .send(session.report_composer_items(&[]).unwrap_err())
                .unwrap();
        }
        Ok(Box::new(Recorder {
            session: session.id().into(),
            calls: calls.clone(),
            other_exited: Gate::default(),
        }))
    });
    let mut host = started(backend);
    host.notify(
        "lithe/host/agents/didStart",
        fixture()["composer"]["notifications"][0]["params"].clone(),
    );
    for wire in refusals {
        let report = loop {
            let frame = host.next();
            if frame["method"] == "lithe/host/agents/report" {
                break frame;
            }
        };
        assert_eq!(
            report["params"]["events"],
            json!([{"kind":"composerItems","items":[]}])
        );
        host.send(json!({"jsonrpc":"2.0", "id":report["id"], "error":wire}));
        let error = errors.recv_timeout(WAIT).unwrap();
        assert_eq!(error.code(), wire["data"]["code"].as_str().unwrap());
        assert_eq!(error.rpc_code(), wire["code"].as_i64());
    }
    host.close();
}

fn started(backend: Backend) -> Host {
    let mut host = Host::start(backend);
    host.initialize(json!([0]));
    host
}

fn send_all(host: &mut Host, notifications: &Value) {
    for notification in notifications.as_array().unwrap() {
        host.notify(
            notification["method"].as_str().unwrap(),
            notification["params"].clone(),
        );
    }
}

/// The calls of every session, in the order each session received them.
/// Every session's last call is its exit, so nothing follows the count.
fn calls_by_session(calls: &mpsc::Receiver<Value>, count: usize) -> BTreeMap<String, Vec<Value>> {
    let mut sessions: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for _ in 0..count {
        let call = calls.recv_timeout(WAIT).expect("a session call in time");
        let mut call = call.as_array().unwrap().clone();
        let session = call.remove(0).as_str().unwrap().to_string();
        sessions
            .entry(session)
            .or_default()
            .push(Value::Array(call));
    }
    sessions
}

fn expected_calls(calls: &Value) -> BTreeMap<String, Vec<Value>> {
    calls
        .as_object()
        .unwrap()
        .iter()
        .map(|(session, calls)| (session.clone(), calls.as_array().unwrap().clone()))
        .collect()
}

fn count(calls: &BTreeMap<String, Vec<Value>>) -> usize {
    calls.values().map(Vec::len).sum()
}

/// Every `operationFailed` code among `frames`.
fn failure_codes(frames: &[Value]) -> Vec<String> {
    frames
        .iter()
        .filter(|frame| {
            frame["method"] == "lithe/log" && frame["params"]["kind"] == "operationFailed"
        })
        .map(|frame| frame["params"]["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn each_session_gets_its_notifications_in_order_from_start_to_exit() {
    let fixture = fixture();
    let expected = expected_calls(&fixture["sessions"]["calls"]);
    let (sender, calls) = mpsc::channel();
    let mut host = started(recording_backend(sender));
    send_all(&mut host, &fixture["sessions"]["notifications"]);
    assert_eq!(calls_by_session(&calls, count(&expected)), expected);
    let (code, frames) = host.finish();
    assert_eq!(code, 1);
    // agent-9 never started, so its output reaches no handler.
    assert_eq!(failure_codes(&frames), ["agent_session_unknown"]);
}

#[test]
fn a_session_that_fails_to_start_or_a_failed_prompt_ends_the_turn_as_failed() {
    let fixture = fixture();
    let failures = &fixture["failures"];
    let expected = expected_calls(&failures["calls"]);
    let (sender, calls) = mpsc::channel();
    let mut host = started(recording_backend(sender));
    send_all(&mut host, &failures["notifications"]);

    let mut reports = BTreeSet::new();
    let wanted = failures["reports"].as_array().unwrap().len();
    while reports.len() < wanted {
        let frame = host.next();
        if frame["method"] == "lithe/host/agents/report" {
            reports.insert(frame["params"].to_string());
            host.send(json!({ "jsonrpc": "2.0", "id": frame["id"], "result": {} }));
        }
    }
    let expected_reports: BTreeSet<String> = failures["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(Value::to_string)
        .collect();
    assert_eq!(reports, expected_reports);
    assert_eq!(calls_by_session(&calls, count(&expected)), expected);
    assert_eq!(host.close(), 1);
}

#[test]
fn agent_host_methods_send_the_fixture_requests() {
    let fixture = fixture();
    let backend = Backend::new("agents-test");
    let handle = backend.handle();
    let mut host = started(backend);
    for case in fixture["methods"].as_array().unwrap() {
        let agents = handle.host().agents();
        let case_clone = case.clone();
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let session = case_clone["session"].as_str().unwrap_or_default();
            let outcome = match case_clone["call"].as_str().unwrap() {
                "write" => {
                    let lines: Vec<String> =
                        serde_json::from_value(case_clone["lines"].clone()).unwrap();
                    agents.write(session, &lines).map(|()| json!({}))
                }
                "report" => agents
                    .report(session, case_clone["events"].as_array().unwrap())
                    .map(|()| json!({})),
                _ => agents.usage(case_clone["params"].clone()),
            };
            done.send(outcome.map_err(|error| error.code().to_string()))
                .unwrap();
        });
        let request = host.next();
        assert_eq!(request["method"], case["request"]["method"]);
        assert_eq!(request["params"], case["request"]["params"]);
        let answer = if case["call"] == "usage" {
            case["result"].clone()
        } else {
            json!({})
        };
        host.send(json!({ "jsonrpc": "2.0", "id": request["id"], "result": answer }));
        let outcome = result.recv_timeout(WAIT).expect("the request to finish");
        assert_eq!(outcome, Ok(answer));
    }
    assert_eq!(host.close(), 1);
}

#[test]
fn agent_notifications_are_routed_only_through_agent_sessions() {
    let mut backend = Backend::new("agents-test");
    for method in [
        "lithe/host/agents/didStart",
        "lithe/host/agents/didOutput",
        "lithe/host/agents/didExit",
    ] {
        let refused = backend.on_host_notification(method, |_| Ok(()));
        assert_eq!(refused.err().unwrap().code(), "sdk.method.reserved");
    }
    // Without a registration a started session is only logged.
    let mut host = started(backend);
    host.notify(
        "lithe/host/agents/didStart",
        json!({ "session": "agent-1", "agentID": "example", "cwd": "/work/orders" }),
    );
    host.notify(
        "lithe/host/agents/didOutput",
        json!({ "session": "agent-1", "lines": ["one"] }),
    );
    // The reader logs both before it reads the end of the input.
    let (code, frames) = host.finish();
    assert_eq!(code, 1);
    assert_eq!(failure_codes(&frames), ["agent_unhandled"]);
}

#[test]
fn collaboration_routes_steering_and_confirms_question_delivery() {
    let f = fixture();
    let case = &f["collaboration"];
    let (sender, receiver) = mpsc::channel();
    let mut host = started(recording_backend(sender));
    send_all(&mut host, &case["notifications"]);
    let mut frames = Vec::new();
    for expected_report in case["reports"].as_array().unwrap() {
        let report = loop {
            let frame = host.next();
            if frame["method"] == "lithe/host/agents/report" {
                break frame;
            }
            frames.push(frame);
        };
        assert_eq!(&report["params"], expected_report);
        host.send(json!({ "jsonrpc": "2.0", "id": report["id"], "result": {} }));
    }
    let expected = expected_calls(&case["calls"]);
    assert_eq!(calls_by_session(&receiver, count(&expected)), expected);
    let (code, remaining) = host.finish();
    frames.extend(remaining);
    assert_eq!(code, 1);
    assert!(
        failure_codes(&frames).is_empty(),
        "steering failure belongs to Core's inputResolved handler"
    );
}

#[test]
fn composer_capability_references_and_typed_reports_match_the_contract() {
    let f = fixture();
    let case = &f["composer"];
    let (sender, receiver) = mpsc::channel();
    let mut host = started(recording_backend(sender));
    send_all(&mut host, &case["notifications"]);
    for expected in case["reports"].as_array().unwrap() {
        let report = loop {
            let frame = host.next();
            if frame["method"] == "lithe/host/agents/report" {
                break frame;
            }
        };
        assert_eq!(&report["params"], expected);
        host.send(json!({"jsonrpc":"2.0","id":report["id"],"result":{}}));
    }
    let expected = expected_calls(&case["calls"]);
    assert_eq!(calls_by_session(&receiver, count(&expected)), expected);
    let (_, frames) = host.finish();
    assert!(failure_codes(&frames).is_empty());
}
