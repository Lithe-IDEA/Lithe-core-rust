use crate::session::{clean, run, Channel, Stop, MAX_TOOLS};
use crate::{Budgets, Outcome, Step};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The messages a channel answers one request with.
type Reply = Box<dyn FnOnce(&Value) -> Result<Vec<Value>, Stop>>;

/// A channel that answers each request with the next of its replies, as a
/// function of the request.
struct Scripted {
    replies: VecDeque<Reply>,
    sent: Vec<Value>,
    pending: VecDeque<Value>,
    opened: Option<String>,
}

impl Scripted {
    fn new(replies: Vec<Reply>) -> Self {
        Self {
            replies: replies.into(),
            sent: Vec::new(),
            pending: VecDeque::new(),
            opened: None,
        }
    }
}

impl Channel for Scripted {
    fn send(&mut self, message: &Value, _until: Instant) -> Result<(), Stop> {
        self.sent.push(message.clone());
        if message.get("method").is_some() && message.get("id").is_some() {
            let reply = self.replies.pop_front().ok_or(Stop::TimedOut)?;
            self.pending.extend(reply(message)?);
        }
        Ok(())
    }

    fn receive(&mut self, _until: Instant) -> Result<Value, Stop> {
        self.pending.pop_front().ok_or(Stop::TimedOut)
    }

    fn opened(&mut self, protocol_version: &str) {
        self.opened = Some(protocol_version.to_string());
    }
}

fn result(value: Value) -> Reply {
    Box::new(move |request| {
        Ok(vec![
            json!({ "jsonrpc": "2.0", "id": request["id"], "result": value }),
        ])
    })
}

fn error(code: i64) -> Reply {
    Box::new(move |request| {
        Ok(vec![json!({
            "jsonrpc": "2.0",
            "id": request["id"],
            "error": { "code": code, "message": "no" },
        })])
    })
}

fn initialized() -> Reply {
    result(json!({
        "protocolVersion": "2025-03-26",
        "capabilities": {},
        "serverInfo": { "name": " demo\nserver ", "version": "2.1" },
    }))
}

fn budgets() -> Budgets {
    Budgets {
        startup: Duration::from_secs(5),
        call: Duration::from_secs(5),
    }
}

#[test]
fn the_handshake_reads_the_server_and_every_page_of_its_tools() {
    let mut channel = Scripted::new(vec![
        initialized(),
        result(json!({
            "tools": [
                { "name": "read", "description": "Reads a file.\n\nLong details." },
                { "name": "write", "title": "Write a file" },
            ],
            "nextCursor": "page-2",
        })),
        result(json!({ "tools": [ { "name": "list", "annotations": { "title": "List" } } ] })),
    ]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(found.outcome, Some(Outcome::Ok));
    assert_eq!(found.protocol_version.as_deref(), Some("2025-03-26"));
    assert_eq!(channel.opened.as_deref(), Some("2025-03-26"));
    let info = found.server_info.unwrap();
    assert_eq!(info.name.as_deref(), Some("demo server"));
    assert_eq!(info.version.as_deref(), Some("2.1"));
    assert_eq!(found.tools.count, 3);
    assert!(!found.tools.truncated);
    let listed: Vec<(&str, Option<&str>)> = found
        .tools
        .listed
        .iter()
        .map(|tool| (tool.name.as_str(), tool.description.as_deref()))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("read", Some("Reads a file.")),
            ("write", Some("Write a file")),
            ("list", Some("List")),
        ]
    );
    let methods: Vec<&str> = channel
        .sent
        .iter()
        .filter_map(|message| message["method"].as_str())
        .collect();
    assert_eq!(
        methods,
        vec![
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/list"
        ]
    );
    assert_eq!(channel.sent[3]["params"]["cursor"], "page-2");
}

#[test]
fn a_server_without_tools_list_has_no_tools() {
    let mut channel = Scripted::new(vec![initialized(), error(-32601)]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(found.outcome, Some(Outcome::Ok));
    assert_eq!(found.tools.count, 0);
}

#[test]
fn a_refused_first_page_is_a_protocol_error_and_a_later_one_truncates() {
    let mut channel = Scripted::new(vec![initialized(), error(-32603)]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(
        found.outcome,
        Some(Outcome::ProtocolError {
            step: Step::ToolsList,
            rpc_code: Some(-32603),
            http_status: None,
        })
    );
    let mut channel = Scripted::new(vec![
        initialized(),
        result(json!({ "tools": [ { "name": "a" } ], "nextCursor": "2" })),
        error(-32603),
    ]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(found.outcome, Some(Outcome::Ok));
    assert_eq!(found.tools.listed.len(), 1);
    assert!(found.tools.truncated);
}

#[test]
fn a_refused_initialize_is_a_failed_handshake() {
    let mut channel = Scripted::new(vec![error(-32000)]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(
        found.outcome,
        Some(Outcome::HandshakeFailed {
            step: Step::Initialize,
            rpc_code: Some(-32000),
            http_status: None,
        })
    );
}

#[test]
fn an_initialize_result_without_a_protocol_version_is_a_protocol_error() {
    let mut channel = Scripted::new(vec![result(json!({ "capabilities": {} }))]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(
        found.outcome,
        Some(Outcome::ProtocolError {
            step: Step::Initialize,
            rpc_code: None,
            http_status: None,
        })
    );
}

#[test]
fn requests_from_the_server_are_answered_and_notifications_passed_over() {
    let mut channel = Scripted::new(vec![
        Box::new(|request: &Value| {
            Ok(vec![
                json!({ "jsonrpc": "2.0", "method": "notifications/message", "params": {} }),
                json!({ "jsonrpc": "2.0", "id": 7, "method": "ping" }),
                json!({ "jsonrpc": "2.0", "id": 8, "method": "roots/list" }),
                json!({ "jsonrpc": "2.0", "id": 99, "result": {} }),
                json!({
                    "jsonrpc": "2.0",
                    "id": request["id"],
                    "result": { "protocolVersion": "2025-06-18" },
                }),
            ])
        }),
        result(json!({ "tools": [] })),
    ]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(found.outcome, Some(Outcome::Ok));
    assert!(found.server_info.is_none());
    assert!(channel
        .sent
        .iter()
        .any(|message| message["id"] == 7 && message["result"] == json!({})));
    assert!(channel
        .sent
        .iter()
        .any(|message| message["id"] == 8 && message["error"]["code"] == -32601));
}

#[test]
fn a_stop_reads_as_the_outcome_of_its_step() {
    let mut channel = Scripted::new(vec![Box::new(|_: &Value| Err(Stop::Status(401)))]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(
        found.outcome,
        Some(Outcome::HandshakeFailed {
            step: Step::Initialize,
            rpc_code: None,
            http_status: Some(401),
        })
    );
    let mut channel = Scripted::new(vec![initialized()]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(
        found.outcome,
        Some(Outcome::TimedOut {
            step: Step::ToolsList
        })
    );
}

#[test]
fn listed_tools_are_bounded_and_invalid_names_counted_only() {
    let many: Vec<Value> = (0..MAX_TOOLS + 2)
        .map(|index| json!({ "name": format!("tool{index}") }))
        .collect();
    let mut tools = many;
    tools.push(json!({ "name": " padded" }));
    tools.push(json!({ "description": "no name" }));
    let mut channel = Scripted::new(vec![initialized(), result(json!({ "tools": tools }))]);
    let found = run(&mut channel, budgets(), Instant::now());
    assert_eq!(found.tools.count, MAX_TOOLS + 4);
    assert_eq!(found.tools.listed.len(), MAX_TOOLS);
    assert!(found.tools.truncated);
}

#[test]
fn clean_collapses_whitespace_and_cuts_long_text() {
    assert_eq!(clean("  a\t\u{7}b\n\nc ", 10), "a b c");
    assert_eq!(clean("abcdefghij", 5), "abcd…");
}
