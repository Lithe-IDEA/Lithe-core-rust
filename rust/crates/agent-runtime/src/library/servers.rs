//! The MCP servers of the agent library: what the library keeps, what an
//! agent plugin reports, how a library server is written into one agent,
//! and the states and imports `agentLibrary.read` answers about them.
//!
//! An agent plugin declares which transports its CLI's servers connect with
//! and which further fields of [`MCP_SERVER_FIELDS`] it keeps
//! (`configuration.mcpServers`). Core writes a server into an agent only in
//! a form the agent keeps whole:
//!
//! - A server whose transport the agent does not take, or whose environment
//!   variables or headers it cannot keep, is not written at all: without
//!   them the server would not start or not authenticate.
//! - A server switched off is written switched off into an agent that keeps
//!   the switch, and not at all into one that does not.
//! - Tools left out and timeouts the agent does not keep are left out of the
//!   agent, and the read reports them as unsupported fields.
//! - A note and an icon are the library's own and never reach an agent.
//!
//! The values of environment variables and headers are secrets. The library
//! keeps them in `library.json`, which Core writes owner-only; a put hands
//! them to the plugin's `edit` in memory, and the plugin's `read` reports
//! them so Core can tell whether an agent holds the library's server and can
//! import one. Answers carry a variable's name and whether it has a value,
//! never the value, and no log, error or debug output shows one.

use super::{
    check_name, check_optional_name, check_optional_text, check_text, is_agent_key,
    is_variable_name, refusal, Check, Origin, Snapshot, MAX_AGENT_ENTRIES, MAX_ARGUMENTS,
    MAX_HOOK_TIMEOUT_SECONDS, MAX_NAME_CHARS, MAX_VARIABLE_NAMES,
};
use base64::Engine as _;
use lithe_plugin_agents::{McpServerSupport, MCP_SERVER_FIELDS};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Longest value of an environment variable or header, in bytes.
const MAX_VALUE_BYTES: usize = 32 * 1024;
/// Longest note, in characters.
const MAX_NOTE_CHARS: usize = 1024;
/// Most tools a server leaves out.
const MAX_DISABLED_TOOLS: usize = 256;
/// Largest icon, decoded, in bytes.
const MAX_ICON_BYTES: usize = 32 * 1024;

const FIELD_ENVIRONMENT: &str = MCP_SERVER_FIELDS[0];
const FIELD_HEADERS: &str = MCP_SERVER_FIELDS[1];
const FIELD_ENABLED: &str = MCP_SERVER_FIELDS[2];
const FIELD_DISABLED_TOOLS: &str = MCP_SERVER_FIELDS[3];
const FIELD_STARTUP_TIMEOUT: &str = MCP_SERVER_FIELDS[4];
const FIELD_CALL_TIMEOUT: &str = MCP_SERVER_FIELDS[5];

/// How a client reaches an MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Transport {
    Stdio,
    Http,
    Sse,
}

impl Transport {
    /// The transport as the manifest's `mcpServers.transports` names it.
    pub(super) fn token(self) -> &'static str {
        match self {
            Transport::Stdio => "stdio",
            Transport::Http => "http",
            Transport::Sse => "sse",
        }
    }
}

// ---------------------------------------------------------------------------
// Variables and their values.

/// The value of an environment variable or header. Its `Debug` output is
/// redacted; only `library.json`, the plugin's `edit` and a paste the host
/// sent receive it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct SecretValue(String);

impl fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretValue(<redacted>)")
    }
}

impl SecretValue {
    pub(super) fn new(value: String) -> Self {
        Self(value)
    }

    /// Whether the value may be an environment variable's: at most
    /// [`MAX_VALUE_BYTES`] without NUL.
    pub(super) fn is_valid_environment(&self) -> bool {
        self.is_valid(Place::Environment)
    }

    /// The value itself, for a check that starts or reaches the server with
    /// it and for the summary of its standard error that leaves it out.
    pub(super) fn reveal(&self) -> &str {
        &self.0
    }

    /// At most [`MAX_VALUE_BYTES`] without NUL; a header value also has no
    /// line break, which would split the header.
    fn is_valid(&self, place: Place) -> bool {
        self.0.len() <= MAX_VALUE_BYTES
            && !self.0.contains('\0')
            && (place == Place::Environment || !self.0.contains(['\r', '\n']))
    }
}

/// Where a variable goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// An environment variable of a `stdio` server.
    Environment,
    /// An HTTP header of an `http` or `sse` server; names compare ignoring
    /// ASCII case, as HTTP does.
    Headers,
}

impl Place {
    fn field(self) -> &'static str {
        match self {
            Place::Environment => FIELD_ENVIRONMENT,
            Place::Headers => FIELD_HEADERS,
        }
    }

    /// The name as two variables of this place are told apart.
    fn key(self, name: &str) -> String {
        match self {
            Place::Environment => name.to_string(),
            Place::Headers => name.to_ascii_lowercase(),
        }
    }
}

/// An environment variable or header of a server: its name and, when known,
/// its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "VariableIn")]
pub(super) struct Variable {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<SecretValue>,
}

/// A variable as a save or a plugin gives it. `valueSet` is what a read
/// answered and is ignored, so the host can send back what it read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VariableIn {
    name: String,
    #[serde(default)]
    value: Option<SecretValue>,
    #[serde(default, rename = "valueSet")]
    _value_set: Option<bool>,
}

impl From<VariableIn> for Variable {
    fn from(variable: VariableIn) -> Self {
        Self {
            name: variable.name,
            value: variable.value,
        }
    }
}

/// Variables as an answer shows them: each name and whether it has a value.
fn names_answer(variables: &[Variable]) -> Value {
    json!(variables
        .iter()
        .map(|variable| json!({ "name": variable.name, "valueSet": variable.value.is_some() }))
        .collect::<Vec<_>>())
}

/// Variables as the plugin's `edit` and a paste receive them, values
/// included.
fn values_answer(variables: &[Variable]) -> Value {
    json!(variables
        .iter()
        .map(|variable| {
            let mut entry = json!({ "name": variable.name });
            if let Some(value) = &variable.value {
                entry["value"] = json!(value.0);
            }
            entry
        })
        .collect::<Vec<_>>())
}

/// Each variable's value by the name `place` tells them apart by; `None`
/// for a variable without a known value.
fn values_of(variables: &[Variable], place: Place) -> BTreeMap<String, Option<&str>> {
    variables
        .iter()
        .map(|variable| {
            (
                place.key(&variable.name),
                variable.value.as_ref().map(|value| value.0.as_str()),
            )
        })
        .collect()
}

fn check_variables(
    variables: &[Variable],
    place: Place,
    transport: Transport,
    field: &str,
) -> Check {
    if variables.is_empty() {
        return Ok(());
    }
    let list = format!("{field}.{}", place.field());
    let belongs = match place {
        Place::Environment => transport == Transport::Stdio,
        Place::Headers => transport != Transport::Stdio,
    };
    if !belongs || variables.len() > MAX_VARIABLE_NAMES {
        return Err(list);
    }
    let mut seen = BTreeSet::new();
    for (index, variable) in variables.iter().enumerate() {
        if !is_variable_name(&variable.name) || !seen.insert(place.key(&variable.name)) {
            return Err(format!("{list}[{index}].name"));
        }
        if variable
            .value
            .as_ref()
            .is_some_and(|value| !value.is_valid(place))
        {
            return Err(format!("{list}[{index}].value"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The library's servers.

/// A picture the user gave a server, kept inline in `library.json`. It is
/// the library's own: no agent receives it and Core never fetches one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Icon {
    /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`, which the
    /// decoded bytes must start as.
    #[serde(rename = "type")]
    kind: String,
    /// The picture's bytes in standard Base64, at most [`MAX_ICON_BYTES`]
    /// decoded.
    data: String,
}

impl Icon {
    fn is_valid(&self) -> bool {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&self.data) else {
            return false;
        };
        !bytes.is_empty()
            && bytes.len() <= MAX_ICON_BYTES
            && crate::live::image_type(&bytes) == Some(self.kind.as_str())
    }
}

fn is_true(value: &bool) -> bool {
    *value
}

fn yes() -> bool {
    true
}

/// An MCP server of the library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Server {
    pub name: String,
    pub transport: Transport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A `stdio` server's environment variables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environment: Vec<Variable>,
    /// An `http` or `sse` server's headers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Variable>,
    /// The user's own word on what the server is for; never written into
    /// an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Off, the server is written switched off into agents that keep the
    /// switch and not into the others.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Agent keys that held the server when it was switched off but cannot
    /// mark one off, so the host gave them none; they get it back when it
    /// is switched on. Only a server that is off has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paused_agents: Vec<String>,
    /// The server's tools, by the names the server gives them, that agents
    /// leave out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_tools: Vec<String>,
    /// Seconds an agent waits for the server to start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_timeout_seconds: Option<u32>,
    /// Seconds one call of a tool of the server may take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_timeout_seconds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    /// The name the server had in the library a save was read at, so the
    /// save keeps the values of a renamed server. Only a save may hold it:
    /// it is never written, and `load` refuses a `library.json` that has it.
    #[serde(default, skip_serializing)]
    pub renamed_from: Option<String>,
}

fn check_tools(tools: &[String], field: &str) -> Check {
    if tools.len() > MAX_DISABLED_TOOLS {
        return Err(field.to_string());
    }
    let mut seen = BTreeSet::new();
    for (index, tool) in tools.iter().enumerate() {
        check_name(tool, &format!("{field}[{index}]"))?;
        if !seen.insert(tool.as_str()) {
            return Err(format!("{field}[{index}]"));
        }
    }
    Ok(())
}

fn check_timeout(seconds: Option<u32>, field: String) -> Check {
    if seconds.is_some_and(|seconds| seconds == 0 || seconds > MAX_HOOK_TIMEOUT_SECONDS) {
        return Err(field);
    }
    Ok(())
}

pub(super) fn check_transport(
    transport: Transport,
    command: Option<&str>,
    args: &[String],
    url: Option<&str>,
    field: &str,
) -> Check {
    check_optional_text(command, &format!("{field}.command"))?;
    check_optional_text(url, &format!("{field}.url"))?;
    if args.len() > MAX_ARGUMENTS {
        return Err(format!("{field}.args"));
    }
    for (index, argument) in args.iter().enumerate() {
        check_text(argument, &format!("{field}.args[{index}]"), false)?;
    }
    match transport {
        Transport::Stdio => {
            if command.is_none_or(|command| command.trim().is_empty()) || url.is_some() {
                return Err(format!("{field}.command"));
            }
        }
        Transport::Http | Transport::Sse => {
            let web =
                url.is_some_and(|url| url.starts_with("http://") || url.starts_with("https://"));
            if !web || command.is_some() || !args.is_empty() {
                return Err(format!("{field}.url"));
            }
        }
    }
    Ok(())
}

impl Server {
    /// Checks the server as the library keeps it; the error names the
    /// field, never a value.
    pub(super) fn check(&self, field: &str) -> Check {
        check_name(&self.name, &format!("{field}.name"))?;
        check_transport(
            self.transport,
            self.command.as_deref(),
            &self.args,
            self.url.as_deref(),
            field,
        )?;
        check_variables(&self.environment, Place::Environment, self.transport, field)?;
        check_variables(&self.headers, Place::Headers, self.transport, field)?;
        if self
            .note
            .as_deref()
            .is_some_and(|note| note.chars().count() > MAX_NOTE_CHARS || note.contains('\0'))
        {
            return Err(format!("{field}.note"));
        }
        let mut paused = BTreeSet::new();
        if (self.enabled && !self.paused_agents.is_empty())
            || self.paused_agents.len() > MAX_AGENT_ENTRIES
            || !self
                .paused_agents
                .iter()
                .all(|key| is_agent_key(key) && paused.insert(key.as_str()))
        {
            return Err(format!("{field}.pausedAgents"));
        }
        check_tools(&self.disabled_tools, &format!("{field}.disabledTools"))?;
        check_timeout(
            self.startup_timeout_seconds,
            format!("{field}.startupTimeoutSeconds"),
        )?;
        check_timeout(
            self.call_timeout_seconds,
            format!("{field}.callTimeoutSeconds"),
        )?;
        if self.icon.as_ref().is_some_and(|icon| !icon.is_valid()) {
            return Err(format!("{field}.icon"));
        }
        Ok(())
    }

    /// The server as `agentLibrary.read` answers it: each variable's name
    /// and whether it has a value, never the value.
    pub(super) fn answer(&self) -> Value {
        let mut row = json!(Server {
            environment: Vec::new(),
            headers: Vec::new(),
            ..self.clone()
        });
        if !self.environment.is_empty() {
            row["environment"] = names_answer(&self.environment);
        }
        if !self.headers.is_empty() {
            row["headers"] = names_answer(&self.headers);
        }
        row
    }

    /// The server as a paste answers it: what the host sent, values
    /// included, and no `name` when the paste gave none.
    pub(super) fn pasted(&self, named: bool) -> Value {
        let mut row = self.answer();
        if !self.environment.is_empty() {
            row["environment"] = values_answer(&self.environment);
        }
        if !self.headers.is_empty() {
            row["headers"] = values_answer(&self.headers);
        }
        if !named {
            if let Some(row) = row.as_object_mut() {
                row.remove("name");
            }
        }
        row
    }

    /// Gives each variable a save left without a value the value `kept`, the
    /// library the save replaces, has for it: in the server of the same
    /// name, or of `renamedFrom`, under the same name. `renamedFrom` goes.
    pub(super) fn keep_values(&mut self, kept: &[Server]) {
        let from = self
            .renamed_from
            .take()
            .unwrap_or_else(|| self.name.clone());
        let Some(old) = kept.iter().find(|server| server.name == from) else {
            return;
        };
        for (variables, old, place) in [
            (&mut self.environment, &old.environment, Place::Environment),
            (&mut self.headers, &old.headers, Place::Headers),
        ] {
            for variable in variables.iter_mut().filter(|v| v.value.is_none()) {
                let key = place.key(&variable.name);
                variable.value = old
                    .iter()
                    .find(|old| place.key(&old.name) == key)
                    .and_then(|old| old.value.clone());
            }
        }
    }

    /// The fields of [`MCP_SERVER_FIELDS`] the server uses that an agent
    /// with `support` does not keep, in the contract's order.
    fn unkept(&self, support: &McpServerSupport) -> Vec<&'static str> {
        [
            (FIELD_ENVIRONMENT, !self.environment.is_empty()),
            (FIELD_HEADERS, !self.headers.is_empty()),
            (FIELD_ENABLED, !self.enabled),
            (FIELD_DISABLED_TOOLS, !self.disabled_tools.is_empty()),
            (
                FIELD_STARTUP_TIMEOUT,
                self.startup_timeout_seconds.is_some(),
            ),
            (FIELD_CALL_TIMEOUT, self.call_timeout_seconds.is_some()),
        ]
        .into_iter()
        .filter(|(field, used)| *used && !support.keeps(field))
        .map(|(field, _)| field)
        .collect()
    }
}

// ---------------------------------------------------------------------------
// What a plugin reports.

/// An MCP server an agent's configuration holds, as the plugin's `read`
/// reports it. Variables are reported with their values, or by name alone
/// (`environmentNames`, `headerNames`), which [`AgentServer::normalize`]
/// turns into variables without a value.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AgentServer {
    pub name: String,
    pub transport: Transport,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub environment: Vec<Variable>,
    #[serde(default)]
    pub headers: Vec<Variable>,
    /// Names of environment variables, for a plugin that reports no values.
    #[serde(default)]
    environment_names: Vec<String>,
    /// Names of headers, for a plugin that reports no values.
    #[serde(default)]
    header_names: Vec<String>,
    /// `false` when the CLI keeps the server switched off; absent is on.
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
    #[serde(default)]
    pub startup_timeout_seconds: Option<u32>,
    #[serde(default)]
    pub call_timeout_seconds: Option<u32>,
    pub origin: Origin,
    /// What installed it when `origin` is `agent`, such as a CLI plugin.
    #[serde(default)]
    pub provider: Option<String>,
}

impl AgentServer {
    /// Checks what bounds Core's memory and what Core compares. Values,
    /// tools and timeouts the library would not take are only shown, and
    /// make the server one the library cannot import.
    pub(super) fn check(&self, field: &str) -> Check {
        check_name(&self.name, &format!("{field}.name"))?;
        check_transport(
            self.transport,
            self.command.as_deref(),
            &self.args,
            self.url.as_deref(),
            field,
        )?;
        for (list, variables, names) in [
            ("environment", &self.environment, &self.environment_names),
            ("headers", &self.headers, &self.header_names),
        ] {
            let count = variables.len() + names.len();
            if (!variables.is_empty() && !names.is_empty())
                || count > MAX_VARIABLE_NAMES
                || !variables
                    .iter()
                    .map(|variable| &variable.name)
                    .chain(names.iter())
                    .all(|name| is_variable_name(name))
            {
                return Err(format!("{field}.{list}"));
            }
        }
        if self.disabled_tools.len() > MAX_DISABLED_TOOLS
            || !self.disabled_tools.iter().all(|tool| {
                !tool.is_empty()
                    && tool.chars().count() <= MAX_NAME_CHARS
                    && !tool.chars().any(char::is_control)
            })
        {
            return Err(format!("{field}.disabledTools"));
        }
        check_optional_name(self.provider.as_deref(), &format!("{field}.provider"))
    }

    /// Turns variables reported by name into variables without a value.
    pub(super) fn normalize(&mut self) {
        for (variables, names) in [
            (&mut self.environment, &mut self.environment_names),
            (&mut self.headers, &mut self.header_names),
        ] {
            variables.extend(names.drain(..).map(|name| Variable { name, value: None }));
        }
    }

    /// The server as `agentLibrary.read` answers it, with `inLibrary`
    /// added by the caller: each variable's name and whether the plugin
    /// reported its value, never the value.
    pub(super) fn answer(&self) -> Value {
        let mut row = json!({
            "name": self.name,
            "transport": self.transport,
            "origin": self.origin,
        });
        if let Some(command) = &self.command {
            row["command"] = json!(command);
        }
        if !self.args.is_empty() {
            row["args"] = json!(self.args);
        }
        if let Some(url) = &self.url {
            row["url"] = json!(url);
        }
        if !self.environment.is_empty() {
            row["environment"] = names_answer(&self.environment);
        }
        if !self.headers.is_empty() {
            row["headers"] = names_answer(&self.headers);
        }
        if let Some(enabled) = self.enabled {
            row["enabled"] = json!(enabled);
        }
        if !self.disabled_tools.is_empty() {
            row["disabledTools"] = json!(self.disabled_tools);
        }
        if let Some(seconds) = self.startup_timeout_seconds {
            row["startupTimeoutSeconds"] = json!(seconds);
        }
        if let Some(seconds) = self.call_timeout_seconds {
            row["callTimeoutSeconds"] = json!(seconds);
        }
        if let Some(provider) = &self.provider {
            row["provider"] = json!(provider);
        }
        row
    }

    /// Whether two agents' copies start the same server the same way:
    /// everything but where each came from, values included.
    pub(super) fn same_as(&self, other: &AgentServer) -> bool {
        self.name == other.name
            && self.transport == other.transport
            && self.command == other.command
            && self.args == other.args
            && self.url == other.url
            && values_of(&self.environment, Place::Environment)
                == values_of(&other.environment, Place::Environment)
            && values_of(&self.headers, Place::Headers) == values_of(&other.headers, Place::Headers)
            && self.enabled.unwrap_or(true) == other.enabled.unwrap_or(true)
            && sorted(&self.disabled_tools) == sorted(&other.disabled_tools)
            && self.startup_timeout_seconds == other.startup_timeout_seconds
            && self.call_timeout_seconds == other.call_timeout_seconds
    }

    /// Whether the plugin reported the value of every variable.
    pub(super) fn values_known(&self) -> bool {
        self.environment
            .iter()
            .chain(&self.headers)
            .all(|variable| variable.value.is_some())
    }

    /// The library server an import of this copy makes.
    pub(super) fn library_server(&self) -> Server {
        Server {
            name: self.name.clone(),
            transport: self.transport,
            command: self.command.clone(),
            args: self.args.clone(),
            url: self.url.clone(),
            environment: self.environment.clone(),
            headers: self.headers.clone(),
            note: None,
            enabled: self.enabled.unwrap_or(true),
            paused_agents: Vec::new(),
            disabled_tools: self.disabled_tools.clone(),
            startup_timeout_seconds: self.startup_timeout_seconds,
            call_timeout_seconds: self.call_timeout_seconds,
            icon: None,
            renamed_from: None,
        }
    }
}

fn sorted(values: &[String]) -> Vec<&str> {
    let mut values: Vec<&str> = values.iter().map(String::as_str).collect();
    values.sort_unstable();
    values
}

// ---------------------------------------------------------------------------
// Writing a library server into one agent.

/// Why a library server cannot be written into an agent; its code is the
/// refusal of a put and the `reason` of the server's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blocked {
    /// The agent's CLI does not connect with the server's transport.
    Transport,
    /// The agent keeps no environment variables, or no headers, and the
    /// server needs them.
    Field,
    /// A variable of the server has no value in the library.
    ValueMissing,
    /// The server is switched off and the agent cannot mark one off.
    ServerOff,
}

impl Blocked {
    pub(super) fn code(self) -> &'static str {
        match self {
            Blocked::Transport => "agentLibrary.transportUnsupported",
            Blocked::Field => "agentLibrary.fieldUnsupported",
            Blocked::ValueMissing => "agentLibrary.valueMissing",
            Blocked::ServerOff => "agentLibrary.serverOff",
        }
    }

    pub(super) fn refusal(self) -> CoreError {
        let (code, message) = match self {
            Blocked::Transport => (
                ErrorCode::NotSupported,
                "The agent does not connect to MCP servers this way.",
            ),
            Blocked::Field => (
                ErrorCode::NotSupported,
                "The agent keeps no environment variables or headers, which the server needs.",
            ),
            Blocked::ValueMissing => (
                ErrorCode::InvalidRequest,
                "An environment variable or header of the server has no value.",
            ),
            Blocked::ServerOff => (
                ErrorCode::NotSupported,
                "The server is switched off and the agent cannot keep a server switched off.",
            ),
        };
        refusal(code, self.code(), message)
    }
}

/// How a library server is written into one agent: the server and which of
/// its optional fields the agent keeps.
pub(super) struct Plan<'a> {
    server: &'a Server,
    enabled: bool,
    disabled_tools: bool,
    startup: bool,
    call: bool,
}

impl<'a> Plan<'a> {
    /// The plan for an agent with `support`, or why there is none.
    pub(super) fn of(server: &'a Server, support: &McpServerSupport) -> Result<Self, Blocked> {
        if !support.takes_transport(server.transport.token()) {
            return Err(Blocked::Transport);
        }
        let unkept = server.unkept(support);
        if unkept.contains(&FIELD_ENVIRONMENT) || unkept.contains(&FIELD_HEADERS) {
            return Err(Blocked::Field);
        }
        if server
            .environment
            .iter()
            .chain(&server.headers)
            .any(|variable| variable.value.is_none())
        {
            return Err(Blocked::ValueMissing);
        }
        if unkept.contains(&FIELD_ENABLED) {
            return Err(Blocked::ServerOff);
        }
        Ok(Self {
            server,
            enabled: support.keeps(FIELD_ENABLED),
            disabled_tools: support.keeps(FIELD_DISABLED_TOOLS),
            startup: support.keeps(FIELD_STARTUP_TIMEOUT),
            call: support.keeps(FIELD_CALL_TIMEOUT),
        })
    }

    /// The `server` of the plugin's `edit` for a put: only fields the agent
    /// keeps, values included. `enabled` goes whenever the agent keeps the
    /// switch, so a put also switches a server back on.
    pub(super) fn change(&self) -> Value {
        let server = self.server;
        let mut change = json!({ "name": server.name, "transport": server.transport });
        if let Some(command) = &server.command {
            change["command"] = json!(command);
        }
        if !server.args.is_empty() {
            change["args"] = json!(server.args);
        }
        if let Some(url) = &server.url {
            change["url"] = json!(url);
        }
        if !server.environment.is_empty() {
            change["environment"] = values_answer(&server.environment);
        }
        if !server.headers.is_empty() {
            change["headers"] = values_answer(&server.headers);
        }
        if self.enabled {
            change["enabled"] = json!(server.enabled);
        }
        if self.disabled_tools && !server.disabled_tools.is_empty() {
            change["disabledTools"] = json!(server.disabled_tools);
        }
        if let Some(seconds) = server.startup_timeout_seconds.filter(|_| self.startup) {
            change["startupTimeoutSeconds"] = json!(seconds);
        }
        if let Some(seconds) = server.call_timeout_seconds.filter(|_| self.call) {
            change["callTimeoutSeconds"] = json!(seconds);
        }
        change
    }

    /// Whether `copy` is what this plan writes: the same server and values,
    /// and the same of every optional field the agent keeps. Fields the
    /// agent does not keep are not compared.
    pub(super) fn holds(&self, copy: &AgentServer) -> bool {
        let server = self.server;
        copy.name == server.name
            && copy.transport == server.transport
            && copy.command == server.command
            && copy.args == server.args
            && copy.url == server.url
            && values_of(&copy.environment, Place::Environment)
                == values_of(&server.environment, Place::Environment)
            && values_of(&copy.headers, Place::Headers)
                == values_of(&server.headers, Place::Headers)
            && (!self.enabled || copy.enabled.unwrap_or(true) == server.enabled)
            && (!self.disabled_tools
                || sorted(&copy.disabled_tools) == sorted(&server.disabled_tools))
            && (!self.startup || copy.startup_timeout_seconds == server.startup_timeout_seconds)
            && (!self.call || copy.call_timeout_seconds == server.call_timeout_seconds)
    }
}

/// Whether the library holds `copy` for an agent with `support`: a library
/// server of its name whose plan writes exactly it.
pub(super) fn in_library(
    copy: &AgentServer,
    library: &[Server],
    support: &McpServerSupport,
) -> bool {
    library.iter().any(|server| {
        server.name == copy.name && Plan::of(server, support).is_ok_and(|plan| plan.holds(copy))
    })
}

/// The state of the library server `server` for one agent whose plugin
/// read `snapshot`, with its details when there is something to say:
/// `{reason?, unsupportedFields?}`.
///
/// - `on`: a copy of the name is what the plan writes.
/// - `conflict`: the agent holds a server of the name that differs; the
///   `reason` says why the library's cannot replace it, when it cannot.
/// - `unsupported`: the agent holds none and the library's cannot be put:
///   no file for servers (`agentLibrary.noTarget`), or [`Blocked`].
/// - `off`: the agent holds none and a put would write it.
pub(super) fn state(
    server: &Server,
    support: &McpServerSupport,
    snapshot: &Snapshot,
) -> (&'static str, Option<Value>) {
    let unkept = server.unkept(support);
    let plan = Plan::of(server, support);
    let copies: Vec<&AgentServer> = snapshot
        .mcp_servers
        .iter()
        .filter(|copy| copy.name == server.name)
        .collect();
    let held = !copies.is_empty();
    let holds = plan
        .as_ref()
        .is_ok_and(|plan| copies.iter().any(|copy| plan.holds(copy)));
    let (state, reason) = match &plan {
        Ok(_) if holds => ("on", None),
        Ok(_) if held => ("conflict", None),
        Err(blocked) if held => ("conflict", Some(blocked.code())),
        _ if snapshot.targets.mcp_servers.is_none() => {
            ("unsupported", Some("agentLibrary.noTarget"))
        }
        Ok(_) => ("off", None),
        Err(blocked) => ("unsupported", Some(blocked.code())),
    };
    let mut details = serde_json::Map::new();
    if let Some(reason) = reason {
        details.insert("reason".into(), json!(reason));
    }
    if !unkept.is_empty() {
        details.insert("unsupportedFields".into(), json!(unkept));
    }
    (state, (!details.is_empty()).then(|| Value::Object(details)))
}

/// How fit a copy is for an import, lowest first: every value known and the
/// user's own configuration, then every value known, then the user's own.
/// An import from an agent takes its fittest copy of the name.
pub(super) fn import_rank(copy: &AgentServer) -> u8 {
    match (copy.values_known(), copy.origin == Origin::User) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}
