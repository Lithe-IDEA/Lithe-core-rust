//! Checks an MCP server the way an agent connects to it, and tells which
//! running processes start one.
//!
//! A check opens the server, asks it to `initialize`, sends
//! `notifications/initialized`, lists its tools with `tools/list`, and ends
//! the connection; nothing else is called and nothing is written anywhere.
//!
//! - A `stdio` server ([`stdio::check`]) is started on this machine, never
//!   on a remote workspace host, as one process tree that the check always
//!   ends, whatever the outcome.
//! - An `http` or `sse` server ([`web::check`]) is checked only at a loopback
//!   address (`localhost`, `127.0.0.0/8`, `::1`): Lithe reaches the network
//!   for nothing else, so any other address answers
//!   [`Unsupported::RemoteAddress`] before a byte is sent, and a loopback
//!   `https` address, which would need a TLS client,
//!   [`Unsupported::SecureConnection`].
//!
//! [`command`] holds the rules shared with the process list: where a `PATH`
//! search finds a server's program, and whether a running process's command
//! line is one that starts a server. [`running`] applies them to a table of
//! the machine's processes. [`stderr`] turns what a server wrote to its
//! standard error into a short summary without the values of its variables.
//!
//! The crate knows no server, agent or CLI by name; everything it starts or
//! reaches comes from its caller.

pub mod command;
pub mod running;
pub mod stderr;
pub mod stdio;
pub mod web;

mod session;

pub use session::{
    MAX_DESCRIPTION_CHARS, MAX_INFO_CHARS, MAX_PAGES, MAX_TOOLS, MAX_TOOL_NAME_CHARS,
    PROTOCOL_VERSION,
};

#[cfg(any(test, feature = "test-support"))]
pub mod scripted;

#[cfg(test)]
mod tests;

use std::time::Duration;

/// How long a check waits, each step against its own budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budgets {
    /// From the start of the check until the server answered `initialize`:
    /// starting or connecting, and the handshake.
    pub startup: Duration,
    /// For every page of `tools/list` together.
    pub call: Duration,
}

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// How the check ended.
    pub outcome: Outcome,
    /// How long the check took, cleanup included.
    pub elapsed: Duration,
    /// The protocol version the server answered `initialize` with.
    pub protocol_version: Option<String>,
    /// The `serverInfo` the server answered `initialize` with.
    pub server_info: Option<ServerInfo>,
    /// The tools `tools/list` listed.
    pub tools: Tools,
    /// The end of what a `stdio` server wrote to its standard error, at most
    /// [`stdio::STDERR_TAIL_BYTES`], raw; empty for the others.
    pub stderr: StderrTail,
    /// Why the server's process tree could not be ended, when it could not:
    /// processes of it may still run.
    pub cleanup_failure: Option<String>,
}

/// The end of a server's standard error.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StderrTail {
    /// The last bytes the server wrote.
    pub bytes: Vec<u8>,
    /// Whether the server wrote more than `bytes` holds, so `bytes` starts
    /// in the middle of what it wrote.
    pub cut: bool,
}

/// How a check ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The server answered `initialize` and `tools/list`.
    Ok,
    /// The server's program was not started.
    StartFailed(StartFailure),
    /// The process ended, or closed its output, before it answered.
    Exited {
        /// What the check was waiting for.
        step: Step,
        /// The process's exit code, when it exited with one.
        exit_code: Option<i32>,
    },
    /// Nothing listens at the server's address, or the connection broke.
    Unreachable {
        /// What the check was doing.
        step: Step,
    },
    /// The server did not answer within its budget.
    TimedOut {
        /// What the check was waiting for.
        step: Step,
    },
    /// The server refused the connection: an `sse` server's stream with an
    /// HTTP error status (step [`Step::Connect`]), or `initialize` with a
    /// JSON-RPC error or an HTTP error status (step [`Step::Initialize`]).
    HandshakeFailed {
        /// [`Step::Connect`] or [`Step::Initialize`].
        step: Step,
        /// The JSON-RPC error code `initialize` was refused with.
        rpc_code: Option<i64>,
        /// The HTTP status the request was refused with.
        http_status: Option<u16>,
    },
    /// The server answered something that is not MCP: no JSON-RPC message,
    /// a result without the fields MCP requires, a refused `tools/list`, an
    /// HTTP error status after the handshake, or an `sse` stream without a
    /// usable endpoint.
    ProtocolError {
        /// What the check was waiting for.
        step: Step,
        /// The JSON-RPC error code of a refused `tools/list`.
        rpc_code: Option<i64>,
        /// The HTTP error status of a request after the handshake.
        http_status: Option<u16>,
    },
    /// Lithe does not check the server; nothing was started or sent.
    Unsupported(Unsupported),
}

/// Why a server's program was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartFailure {
    /// No program of that name is on `PATH`, or none at that path.
    NotFound,
    /// The system refused to start the program.
    Refused,
}

/// Why Lithe does not check a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// The URL's host is not a loopback address.
    RemoteAddress,
    /// The URL is `https` on a loopback address.
    SecureConnection,
}

/// What a check was doing when it stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Starting a `stdio` server's process.
    Start,
    /// Connecting to an `http` or `sse` server.
    Connect,
    /// Waiting for an `sse` server's endpoint.
    Endpoint,
    /// The `initialize` request and `notifications/initialized`.
    Initialize,
    /// `tools/list`.
    ToolsList,
}

impl Step {
    /// The step as the contract names it.
    pub fn token(self) -> &'static str {
        match self {
            Step::Start => "start",
            Step::Connect => "connect",
            Step::Endpoint => "endpoint",
            Step::Initialize => "initialize",
            Step::ToolsList => "toolsList",
        }
    }
}

impl Outcome {
    /// The result as the contract names it.
    pub fn token(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::StartFailed(_) => "startFailed",
            Outcome::Exited { .. } => "exited",
            Outcome::Unreachable { .. } => "unreachable",
            Outcome::TimedOut { .. } => "timedOut",
            Outcome::HandshakeFailed { .. } => "handshakeFailed",
            Outcome::ProtocolError { .. } => "protocolError",
            Outcome::Unsupported(_) => "unsupported",
        }
    }

    /// The step a failure stopped at.
    pub fn step(self) -> Option<Step> {
        match self {
            Outcome::StartFailed(_) => Some(Step::Start),
            Outcome::Exited { step, .. }
            | Outcome::Unreachable { step }
            | Outcome::TimedOut { step }
            | Outcome::HandshakeFailed { step, .. }
            | Outcome::ProtocolError { step, .. } => Some(step),
            Outcome::Ok | Outcome::Unsupported(_) => None,
        }
    }
}

impl StartFailure {
    /// The reason as the contract names it.
    pub fn token(self) -> &'static str {
        match self {
            StartFailure::NotFound => "notFound",
            StartFailure::Refused => "refused",
        }
    }
}

impl Unsupported {
    /// The reason as the contract names it.
    pub fn token(self) -> &'static str {
        match self {
            Unsupported::RemoteAddress => "remoteAddress",
            Unsupported::SecureConnection => "secureConnection",
        }
    }
}

/// The `serverInfo` of a server's `initialize` answer, each text without
/// control characters and cut to [`MAX_INFO_CHARS`] characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    /// The name the server gives itself.
    pub name: Option<String>,
    /// The version the server gives itself.
    pub version: Option<String>,
}

/// The tools a server listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tools {
    /// Every tool the pages read held, listed or not.
    pub count: usize,
    /// The first [`MAX_TOOLS`] tools whose names are valid names of
    /// the library, in the server's order.
    pub listed: Vec<Tool>,
    /// Whether tools were left out of `listed`: more than it holds, a name
    /// that is not a valid name, or more pages than a check reads.
    pub truncated: bool,
}

/// One tool a server listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    /// The name the server gives it: 1–128 characters without control
    /// characters or leading and trailing spaces, as the library's
    /// `disabledTools` takes it.
    pub name: String,
    /// The first paragraph of its description, or its title, with runs of
    /// whitespace as one space and cut to [`MAX_DESCRIPTION_CHARS`]
    /// characters.
    pub description: Option<String>,
}

impl Report {
    /// A report of a check that stopped before reaching the server.
    pub(crate) fn stopped(outcome: Outcome, elapsed: Duration) -> Self {
        Self {
            outcome,
            elapsed,
            protocol_version: None,
            server_info: None,
            tools: Tools::default(),
            stderr: StderrTail::default(),
            cleanup_failure: None,
        }
    }
}
