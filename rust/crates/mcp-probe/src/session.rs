//! The MCP handshake a check runs over any transport: `initialize`,
//! `notifications/initialized` and the pages of `tools/list`, with what the
//! answers must hold and how much of them a report keeps.

use crate::{Budgets, Outcome, ServerInfo, Step, Tool, Tools};
use serde_json::{json, Value};
use std::time::Instant;

/// The protocol version a check asks for. A server may answer another one;
/// the check reads only what every version since has in common.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Most tools a report lists.
pub const MAX_TOOLS: usize = 500;
/// Most pages of `tools/list` a check reads.
pub const MAX_PAGES: usize = 10;
/// Longest tool name, in characters, as the library's names.
pub const MAX_TOOL_NAME_CHARS: usize = 128;
/// Longest description a report keeps, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 500;
/// Longest server name or version a report keeps, in characters.
pub const MAX_INFO_CHARS: usize = 128;
/// Longest protocol version a report keeps, in characters.
const MAX_VERSION_CHARS: usize = 64;

/// The JSON-RPC code of a method the server does not have.
const METHOD_NOT_FOUND: i64 = -32601;

/// Why a transport did not deliver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// Nothing arrived before the deadline.
    TimedOut,
    /// The server closed its output, or its process ended.
    Ended,
    /// The connection could not be made or broke.
    Unreachable,
    /// The server answered an HTTP request with this status, not success.
    Status(u16),
    /// What arrived is not a JSON-RPC message, or is larger than a check
    /// reads.
    Invalid,
}

/// A connection to a server that carries JSON-RPC messages.
pub(crate) trait Channel {
    /// Sends `message`, a request or a notification, waiting at most until
    /// `until` for it to be taken.
    fn send(&mut self, message: &Value, until: Instant) -> Result<(), Stop>;

    /// The next message from the server, waiting at most until `until`.
    fn receive(&mut self, until: Instant) -> Result<Value, Stop>;

    /// Tells the channel the protocol version the server answered, which an
    /// HTTP channel sends with every later request.
    fn opened(&mut self, _protocol_version: &str) {}

    /// How a stop at `step` reads as an outcome. A `stdio` channel adds the
    /// exit code of a process that ended.
    fn outcome(&mut self, stop: Stop, step: Step) -> Outcome {
        outcome(stop, step)
    }
}

/// The outcome of a stop at `step`, for a channel without anything to add.
pub(crate) fn outcome(stop: Stop, step: Step) -> Outcome {
    match stop {
        Stop::TimedOut => Outcome::TimedOut { step },
        Stop::Ended => Outcome::Exited {
            step,
            exit_code: None,
        },
        Stop::Unreachable => Outcome::Unreachable { step },
        Stop::Status(status) if matches!(step, Step::Connect | Step::Initialize) => {
            Outcome::HandshakeFailed {
                step,
                rpc_code: None,
                http_status: Some(status),
            }
        }
        Stop::Status(status) => Outcome::ProtocolError {
            step,
            rpc_code: None,
            http_status: Some(status),
        },
        Stop::Invalid => Outcome::ProtocolError {
            step,
            rpc_code: None,
            http_status: None,
        },
    }
}

/// What the handshake found.
#[derive(Debug, Default)]
pub(crate) struct Handshake {
    pub outcome: Option<Outcome>,
    pub protocol_version: Option<String>,
    pub server_info: Option<ServerInfo>,
    pub tools: Tools,
}

/// Runs the handshake over `channel`, the `initialize` budget counted from
/// `started`.
pub(crate) fn run(channel: &mut dyn Channel, budgets: Budgets, started: Instant) -> Handshake {
    let mut found = Handshake::default();
    let until = started + budgets.startup;
    let initialize = request(
        1,
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "lithe", "version": env!("CARGO_PKG_VERSION") },
        }),
    );
    let answer = match exchange(channel, &initialize, 1, until) {
        Ok(answer) => answer,
        Err(stop) => {
            found.outcome = Some(channel.outcome(stop, Step::Initialize));
            return found;
        }
    };
    if let Some(code) = error_code(&answer) {
        found.outcome = Some(Outcome::HandshakeFailed {
            step: Step::Initialize,
            rpc_code: Some(code),
            http_status: None,
        });
        return found;
    }
    let result = &answer["result"];
    let Some(version) = result["protocolVersion"].as_str() else {
        found.outcome = Some(invalid(Step::Initialize));
        return found;
    };
    let version = clean(version, MAX_VERSION_CHARS);
    channel.opened(&version);
    found.protocol_version = Some(version);
    let info = &result["serverInfo"];
    if info.is_object() {
        found.server_info = Some(ServerInfo {
            name: info["name"]
                .as_str()
                .map(|name| clean(name, MAX_INFO_CHARS)),
            version: info["version"]
                .as_str()
                .map(|version| clean(version, MAX_INFO_CHARS)),
        });
    }
    let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    if let Err(stop) = channel.send(&initialized, until) {
        found.outcome = Some(channel.outcome(stop, Step::Initialize));
        return found;
    }
    found.outcome = Some(list_tools(channel, budgets, &mut found.tools));
    found
}

/// Reads the pages of `tools/list` into `tools`, against one budget for all
/// of them.
fn list_tools(channel: &mut dyn Channel, budgets: Budgets, tools: &mut Tools) -> Outcome {
    let until = Instant::now() + budgets.call;
    let mut cursor: Option<String> = None;
    for page in 0..MAX_PAGES {
        let id = 2 + page as u64;
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |cursor| json!({ "cursor": cursor }));
        let answer = match exchange(channel, &request(id, "tools/list", params), id, until) {
            Ok(answer) => answer,
            Err(stop) => return channel.outcome(stop, Step::ToolsList),
        };
        if let Some(code) = error_code(&answer) {
            // A server without tools need not know the method at all.
            if page == 0 && code == METHOD_NOT_FOUND {
                return Outcome::Ok;
            }
            if page == 0 {
                return Outcome::ProtocolError {
                    step: Step::ToolsList,
                    rpc_code: Some(code),
                    http_status: None,
                };
            }
            // A later page refused keeps the pages before it.
            tools.truncated = true;
            return Outcome::Ok;
        }
        let Some(listed) = answer["result"]["tools"].as_array() else {
            return invalid(Step::ToolsList);
        };
        for tool in listed {
            tools.count += 1;
            let name = tool["name"].as_str().filter(|name| is_tool_name(name));
            match name {
                Some(name) if tools.listed.len() < MAX_TOOLS => tools.listed.push(Tool {
                    name: name.to_string(),
                    description: description(tool),
                }),
                _ => tools.truncated = true,
            }
        }
        let next = answer["result"]["nextCursor"]
            .as_str()
            .filter(|next| !next.is_empty())
            .map(str::to_string);
        if next.is_none() || next == cursor {
            return Outcome::Ok;
        }
        cursor = next;
    }
    tools.truncated = true;
    Outcome::Ok
}

/// Sends `message` and waits for the answer to `id`. A request the server
/// makes meanwhile is answered so it does not wait on the check: `ping`
/// with an empty result, anything else as a method the check does not have.
/// Notifications are passed over.
fn exchange(
    channel: &mut dyn Channel,
    message: &Value,
    id: u64,
    until: Instant,
) -> Result<Value, Stop> {
    channel.send(message, until)?;
    loop {
        let received = channel.receive(until)?;
        if !received.is_object() {
            return Err(Stop::Invalid);
        }
        let method = received["method"].as_str();
        match (method, received.get("id")) {
            (Some(method), Some(request_id)) => {
                let reply = if method == "ping" {
                    json!({ "jsonrpc": "2.0", "id": request_id, "result": {} })
                } else {
                    json!({
                        "jsonrpc": "2.0",
                        "id": request_id,
                        "error": { "code": METHOD_NOT_FOUND, "message": "Method not found" },
                    })
                };
                channel.send(&reply, until)?;
            }
            (Some(_), None) => {}
            (None, Some(answer_id)) if answer_id.as_u64() == Some(id) => {
                if received.get("result").is_none() && received.get("error").is_none() {
                    return Err(Stop::Invalid);
                }
                return Ok(received);
            }
            // An answer to something the check did not ask is passed over.
            (None, _) => {}
        }
    }
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn error_code(answer: &Value) -> Option<i64> {
    let error = answer.get("error")?;
    Some(error["code"].as_i64().unwrap_or(0))
}

fn invalid(step: Step) -> Outcome {
    Outcome::ProtocolError {
        step,
        rpc_code: None,
        http_status: None,
    }
}

/// Whether `name` is a name the library's `disabledTools` takes.
fn is_tool_name(name: &str) -> bool {
    let count = name.chars().count();
    count > 0
        && count <= MAX_TOOL_NAME_CHARS
        && name.trim() == name
        && !name.chars().any(char::is_control)
}

/// The first paragraph of a tool's description, or its title, one line.
fn description(tool: &Value) -> Option<String> {
    let text = tool["description"]
        .as_str()
        .map(|text| {
            let text = text.replace("\r\n", "\n");
            let text = text.trim();
            text.split("\n\n").next().unwrap_or_default().to_string()
        })
        .filter(|text| !text.trim().is_empty())
        .or_else(|| tool["title"].as_str().map(str::to_string))
        .or_else(|| tool["annotations"]["title"].as_str().map(str::to_string))?;
    let text = clean(&text, MAX_DESCRIPTION_CHARS);
    (!text.is_empty()).then_some(text)
}

/// `text` with every run of whitespace and control characters as one space,
/// trimmed, and cut to `limit` characters with `…` when longer.
pub(crate) fn clean(text: &str, limit: usize) -> String {
    let words: Vec<&str> = text
        .split(|character: char| character.is_whitespace() || character.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let joined = words.join(" ");
    if joined.chars().count() <= limit {
        return joined;
    }
    let mut cut: String = joined.chars().take(limit.saturating_sub(1)).collect();
    cut = cut.trim_end().to_string();
    cut.push('…');
    cut
}
