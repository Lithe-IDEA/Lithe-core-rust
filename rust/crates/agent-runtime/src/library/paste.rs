//! `agentLibrary.parseServers`: the MCP servers a text the user pasted
//! describes, in the shape `agentLibrary.save` takes. Nothing is saved, and
//! nothing is read or fetched beyond the text.
//!
//! The text is JSON, with `//` and `/* */` comments and trailing commas
//! allowed. Text that is not JSON on its own is tried once more between
//! `{` and `}`, so one pasted `"name": {…}` member reads too; a syntax error
//! is reported where the text as pasted has it. Servers are found in the
//! first of these shapes the text has:
//!
//! - an object whose `mcpServers`, `servers`, `context_servers` or `mcp`
//!   (or `mcp.servers`) member maps names to servers;
//! - one server object, which has `command`, `url`, `serverUrl` or
//!   `httpUrl`, named by its `name` member when it has one;
//! - an array of server objects, each named by its `name`;
//! - an object mapping names to servers.
//!
//! A server entry may give its command as a string, as an array of the
//! command and its arguments, or as `{path, args, env}`; its URL as `url`,
//! `serverUrl`, `httpUrl` or `uri`; its variables as `env` or `environment`
//! and headers as `headers` or `http_headers`; tools left out as
//! `disabledTools` or `excludeTools`; and switches it off with
//! `disabled: true` or `enabled: false`. `type` or `transport` names the
//! transport (`stdio` or `local`; `http`, `streamable-http`,
//! `streamableHttp` or `remote`; `sse`); without one a command is `stdio`, a
//! URL whose path ends in `/sse` is `sse` and any other URL `http`. Numbers
//! and booleans where text belongs read as text. Other members are ignored.
//!
//! The answer carries the values of the variables the text gave, since the
//! host sent them; nothing here logs them or puts them in an error.

use super::servers::{SecretValue, Server, Transport, Variable};
use super::{check_name, refusal, MAX_SERVERS};
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// Longest text a paste may be, in bytes.
const MAX_TEXT_BYTES: usize = 256 * 1024;

/// Members a server map may be under, in the order they are looked for.
const MAP_MEMBERS: [&str; 4] = ["mcpServers", "servers", "context_servers", "mcp"];

/// Members that make an object one server rather than a map of them.
const URL_MEMBERS: [&str; 4] = ["url", "serverUrl", "httpUrl", "uri"];

/// The text with comments and trailing commas outside strings turned into
/// spaces, one for each character, so every other character keeps its line
/// and column.
fn clean(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut index = 0;
    let mut in_string = false;
    while index < chars.len() {
        let c = chars[index];
        if in_string {
            out.push(c);
            if c == '\\' && index + 1 < chars.len() {
                out.push(chars[index + 1]);
                index += 1;
            } else if c == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        match (c, chars.get(index + 1)) {
            ('"', _) => {
                in_string = true;
                out.push(c);
                index += 1;
            }
            ('/', Some('/')) => {
                while index < chars.len() && chars[index] != '\n' {
                    out.push(if chars[index] == '\r' { '\r' } else { ' ' });
                    index += 1;
                }
            }
            ('/', Some('*')) => {
                out.extend([' ', ' ']);
                index += 2;
                while index < chars.len() {
                    if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                        out.extend([' ', ' ']);
                        index += 2;
                        break;
                    }
                    out.push(if matches!(chars[index], '\n' | '\r') {
                        chars[index]
                    } else {
                        ' '
                    });
                    index += 1;
                }
            }
            _ => {
                out.push(c);
                index += 1;
            }
        }
    }
    // A comma is trailing when only white space comes before a closing
    // bracket or the end of the text; comments are spaces by now.
    let mut in_string = false;
    let mut escaped = false;
    for at in 0..out.len() {
        let c = out[at];
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        if c == '"' {
            in_string = true;
        } else if c == ','
            && out[at + 1..]
                .iter()
                .find(|next| !next.is_whitespace())
                .is_none_or(|next| matches!(next, '}' | ']'))
        {
            out[at] = ' ';
        }
    }
    out.into_iter().collect()
}

/// Where a syntax error is in `text`: serde_json's line, and its column
/// counted in characters rather than bytes.
fn position(text: &str, error: &serde_json::Error) -> Value {
    let line = error.line();
    let bytes = error.column();
    let column = text
        .split('\n')
        .nth(line.saturating_sub(1))
        .map_or(bytes, |row| {
            let mut end = bytes.min(row.len());
            while !row.is_char_boundary(end) {
                end -= 1;
            }
            row[..end].chars().count()
        });
    let reason = match error.classify() {
        serde_json::error::Category::Eof => "end",
        _ => "syntax",
    };
    json!({ "reason": reason, "line": line, "column": column.max(1) })
}

/// A JSON pointer member: `~` and `/` escaped.
fn pointer_member(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

/// Whether `value` is an object that describes one server.
fn is_server(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.contains_key("command") || URL_MEMBERS.iter().any(|key| object.contains_key(*key))
    })
}

/// The servers the parsed text holds: each with its name when the text
/// gives one and its JSON pointer.
fn entries(root: &Value) -> Vec<(Option<String>, String, &Value)> {
    if let Some(object) = root.as_object() {
        for member in MAP_MEMBERS {
            let Some(Value::Object(map)) = object.get(member) else {
                continue;
            };
            // `mcp` may hold the map itself or a `servers` member with it.
            if member == "mcp" {
                if let Some(Value::Object(servers)) = map.get("servers") {
                    return named(servers, "/mcp/servers");
                }
            }
            return named(map, &format!("/{member}"));
        }
        if is_server(root) {
            return vec![(name_member(root), String::new(), root)];
        }
        if object.values().any(is_server) {
            return named(object, "");
        }
        return Vec::new();
    }
    if let Some(items) = root.as_array() {
        if items.iter().any(is_server) {
            return items
                .iter()
                .enumerate()
                .map(|(index, item)| (name_member(item), format!("/{index}"), item))
                .collect();
        }
    }
    Vec::new()
}

fn named<'a>(map: &'a Map<String, Value>, path: &str) -> Vec<(Option<String>, String, &'a Value)> {
    map.iter()
        .map(|(name, value)| {
            (
                Some(name.clone()),
                format!("{path}/{}", pointer_member(name)),
                value,
            )
        })
        .collect()
}

fn name_member(value: &Value) -> Option<String> {
    value
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Why one entry gives no server: the problem's `reason`, and the field
/// that is wrong.
struct Unread {
    reason: &'static str,
    field: Option<String>,
}

impl Unread {
    fn field(field: impl Into<String>) -> Self {
        Self {
            reason: "invalidField",
            field: Some(field.into()),
        }
    }
}

/// Text where text belongs: a string, or a number or boolean as written.
fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn texts(value: &Value, field: &str) -> Result<Vec<String>, Unread> {
    value
        .as_array()
        .ok_or_else(|| Unread::field(field))?
        .iter()
        .enumerate()
        .map(|(index, item)| text(item).ok_or_else(|| Unread::field(format!("{field}[{index}]"))))
        .collect()
}

/// The variables of a `{name: value}` object, values included.
fn variables(value: &Value, field: &str, into: &mut Vec<Variable>) -> Result<(), Unread> {
    let map = value.as_object().ok_or_else(|| Unread::field(field))?;
    for (name, value) in map {
        let value = text(value).ok_or_else(|| Unread::field(field))?;
        into.retain(|variable| variable.name != *name);
        into.push(Variable {
            name: name.clone(),
            value: Some(SecretValue::new(value)),
        });
    }
    Ok(())
}

/// The value of the first of `members` the object has, and which it is.
fn first<'a>(
    object: &'a Map<String, Value>,
    members: &[&'static str],
) -> Option<(&'a Value, &'static str)> {
    members
        .iter()
        .find_map(|member| Some((object.get(*member)?, *member)))
}

fn seconds(value: &Value, field: &str) -> Result<u32, Unread> {
    value
        .as_u64()
        .and_then(|seconds| u32::try_from(seconds).ok())
        .ok_or_else(|| Unread::field(field))
}

/// The library server an entry describes, named `name` (a stand-in when
/// the text names none), checked as the library checks it.
fn server(name: &str, entry: &Value) -> Result<Server, Unread> {
    let object = entry.as_object().ok_or(Unread {
        reason: "noCommandOrUrl",
        field: None,
    })?;
    let mut command = None;
    let mut args = Vec::new();
    let mut environment = Vec::new();
    match object.get("command") {
        None | Some(Value::Null) => {}
        Some(Value::Array(_)) => {
            let mut parts = texts(&object["command"], "command")?.into_iter();
            command = parts.next();
            args.extend(parts);
        }
        Some(Value::Object(zed)) => {
            command = zed.get("path").and_then(text);
            if let Some(more) = zed.get("args") {
                args.extend(texts(more, "args")?);
            }
            if let Some(env) = zed.get("env") {
                variables(env, "environment", &mut environment)?;
            }
        }
        Some(value) => command = Some(text(value).ok_or_else(|| Unread::field("command"))?),
    }
    if let Some(more) = object.get("args") {
        args.extend(texts(more, "args")?);
    }
    for member in ["env", "environment"] {
        if let Some(value) = object.get(member) {
            variables(value, "environment", &mut environment)?;
        }
    }
    let (url, named_http) = match first(object, &URL_MEMBERS) {
        Some((value, member)) => (
            Some(text(value).ok_or_else(|| Unread::field("url"))?),
            member == "httpUrl",
        ),
        None => (None, false),
    };
    let mut headers = Vec::new();
    for member in ["headers", "http_headers"] {
        if let Some(value) = object.get(member) {
            variables(value, "headers", &mut headers)?;
        }
    }
    let kind = first(object, &["type", "transport"]).and_then(|(value, _)| value.as_str());
    let transport = match kind {
        Some("stdio" | "local") => Transport::Stdio,
        Some("sse") => Transport::Sse,
        Some("http" | "streamable-http" | "streamableHttp" | "streamable_http") => Transport::Http,
        Some(_) | None if command.is_some() && url.is_none() => Transport::Stdio,
        _ => match &url {
            Some(url) if !named_http && ends_in_sse(url) => Transport::Sse,
            Some(_) => Transport::Http,
            None => {
                return Err(Unread {
                    reason: "noCommandOrUrl",
                    field: None,
                })
            }
        },
    };
    let enabled = match (object.get("enabled"), object.get("disabled")) {
        (Some(value), _) => value.as_bool().ok_or_else(|| Unread::field("enabled"))?,
        (None, Some(value)) => !value.as_bool().ok_or_else(|| Unread::field("enabled"))?,
        (None, None) => true,
    };
    let disabled_tools = match first(object, &["disabledTools", "excludeTools", "disabled_tools"]) {
        Some((value, _)) => texts(value, "disabledTools")?,
        None => Vec::new(),
    };
    let startup_timeout_seconds =
        match first(object, &["startupTimeoutSeconds", "startup_timeout_sec"]) {
            Some((value, _)) => Some(seconds(value, "startupTimeoutSeconds")?),
            None => None,
        };
    let call_timeout_seconds = match first(object, &["callTimeoutSeconds", "tool_timeout_sec"]) {
        Some((value, _)) => Some(seconds(value, "callTimeoutSeconds")?),
        None => None,
    };
    let note = match first(object, &["note", "description"]) {
        Some((value, _)) => Some(text(value).ok_or_else(|| Unread::field("note"))?),
        None => None,
    };
    let server = Server {
        name: name.to_string(),
        transport,
        command,
        args,
        url,
        environment,
        headers,
        note,
        enabled,
        paused_agents: Vec::new(),
        disabled_tools,
        startup_timeout_seconds,
        call_timeout_seconds,
        icon: None,
        renamed_from: None,
    };
    server.check("server").map_err(|field| {
        let field = field.strip_prefix("server.").unwrap_or(&field).to_string();
        if field == "name" {
            Unread {
                reason: "invalidName",
                field: None,
            }
        } else {
            Unread::field(field)
        }
    })?;
    Ok(server)
}

/// Whether the path of `url` ends in `/sse`, ignoring a query or fragment.
fn ends_in_sse(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.trim_end_matches('/').ends_with("/sse")
}

/// `agentLibrary.parseServers`'s answer for `text`:
/// `{servers, problems}`.
pub(super) fn parse(text: &str) -> Result<Value, CoreError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agentLibrary.textTooLarge",
            "The pasted text is larger than 256 KiB.",
        ));
    }
    // Cleaning keeps every line and column, so an error in the cleaned
    // text is where the pasted text has it.
    let cleaned = clean(text);
    let root = match serde_json::from_str::<Value>(&cleaned) {
        Ok(root) => root,
        Err(error) => match serde_json::from_str::<Value>(&clean(&format!("{{{text}\n}}"))) {
            Ok(root) => root,
            Err(_) => {
                return Ok(json!({ "servers": [], "problems": [position(&cleaned, &error)] }));
            }
        },
    };
    let found = entries(&root);
    if found.is_empty() {
        return Ok(json!({ "servers": [], "problems": [{ "reason": "noServers" }] }));
    }
    let mut servers = Vec::new();
    let mut problems = Vec::new();
    let mut names = BTreeSet::new();
    let count = found.len();
    for (name, path, entry) in found.into_iter().take(MAX_SERVERS) {
        let named = name.is_some();
        let problem = |unread: Unread| {
            let mut problem = json!({ "reason": unread.reason, "path": path });
            if let Some(field) = unread.field {
                problem["field"] = json!(field);
            }
            problem
        };
        if let Some(name) = &name {
            if check_name(name, "name").is_err() {
                problems.push(problem(Unread {
                    reason: "invalidName",
                    field: None,
                }));
                continue;
            }
            if !names.insert(name.clone()) {
                problems.push(problem(Unread {
                    reason: "duplicateName",
                    field: None,
                }));
                continue;
            }
        }
        match server(name.as_deref().unwrap_or("server"), entry) {
            Ok(server) => servers.push(server.pasted(named)),
            Err(unread) => problems.push(problem(unread)),
        }
    }
    if count > MAX_SERVERS {
        problems.push(json!({ "reason": "tooMany" }));
    }
    Ok(json!({ "servers": servers, "problems": problems }))
}
