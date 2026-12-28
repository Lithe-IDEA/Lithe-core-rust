//! Checking a `stdio` server: its program started on this machine, MCP
//! messages one JSON text per line on its standard input and output.
//!
//! The process and everything it starts form one process tree (a process
//! group on Unix, a Job Object on Windows, without a console window), and the
//! check always ends the tree, also when it timed out or failed: it closes
//! the server's input, gives it [`EXIT_GRACE`] to exit as MCP asks a client
//! to, then ends the tree and waits at most [`CLEANUP_TIMEOUT`] until no
//! process of it is left.
//!
//! Lines on the server's output that are not JSON, such as a server's own
//! log lines, are passed over as agents pass over them. Its standard error is
//! kept, the last [`STDERR_TAIL_BYTES`] of it, for the caller to summarize.

use crate::command::{find_program, variable};
use crate::session::{self, Channel, Stop};
use crate::{Budgets, Outcome, Report, StartFailure, StderrTail, Step};
use lithe_lsp_transport::process::{LspProcessHandle, LspProcessLauncher, LspProcessSpec};
use lithe_platform::Platform;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How much of the server's standard error a check keeps, from the end.
pub const STDERR_TAIL_BYTES: usize = 8 * 1024;
/// Longest line of the server's output a check reads; a longer one is a
/// protocol error.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
/// How long a server whose input was closed may take to exit before its
/// tree is ended.
pub const EXIT_GRACE: Duration = Duration::from_secs(1);
/// How long the check waits, after ending the tree, for every process of it
/// to be gone.
pub const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a check waits, after the output closed, for the process's exit
/// code.
const EXIT_CODE_WAIT: Duration = Duration::from_millis(500);
/// How long a check waits for the reader of standard error to see its end.
const STDERR_WAIT: Duration = Duration::from_millis(500);
/// How often a check looks whether the process exited.
const EXIT_POLL: Duration = Duration::from_millis(10);
/// Messages read ahead of the check; the reader waits when they are full.
const READ_AHEAD: usize = 64;

/// A `stdio` server as a check starts it.
#[derive(Clone, Debug)]
pub struct Server {
    /// The command as the library keeps it: a program name a `PATH` search
    /// finds, or a path.
    pub command: String,
    /// The arguments after the program.
    pub arguments: Vec<String>,
    /// The directory the server starts in.
    pub directory: PathBuf,
    /// Variables added to the environment Core inherited; their `PATH` and
    /// `PATHEXT`, when given, are also those the program is looked for with.
    pub environment: BTreeMap<String, String>,
}

/// Checks `server`, started through `launcher`. `launched` is told the
/// process ID of the server's process once it runs, when the system gives
/// one, so the caller can tell that process apart from those of agents.
pub fn check(
    launcher: &dyn LspProcessLauncher,
    server: Server,
    budgets: Budgets,
    launched: &mut dyn FnMut(Option<u32>),
) -> Report {
    let started = Instant::now();
    let platform = Platform::HOST;
    let inherited_path = std::env::var("PATH").ok();
    let inherited_pathext = std::env::var("PATHEXT").ok();
    let path = variable(&server.environment, "PATH", platform).or(inherited_path.as_deref());
    let pathext =
        variable(&server.environment, "PATHEXT", platform).or(inherited_pathext.as_deref());
    let directory = server.directory.to_string_lossy().into_owned();
    let Some(program) = find_program(
        &server.command,
        &directory,
        path,
        pathext,
        platform,
        |candidate| std::path::Path::new(candidate).is_file(),
    ) else {
        return Report::stopped(
            Outcome::StartFailed(StartFailure::NotFound),
            started.elapsed(),
        );
    };
    let streams = match launcher.launch(LspProcessSpec {
        executable: program,
        remote_commands: Vec::new(),
        remote_executable: None,
        remote_path_prepend: Vec::new(),
        arguments: server.arguments,
        working_directory: server.directory,
        environment: server.environment,
    }) {
        Ok(streams) => streams,
        Err(_) => {
            return Report::stopped(
                Outcome::StartFailed(StartFailure::Refused),
                started.elapsed(),
            )
        }
    };
    let handle = streams.handle;
    launched(handle.process_id());

    let tail = Arc::new(Mutex::new(Tail::default()));
    let (stderr_done, stderr_ended) = mpsc::channel();
    let stderr_tail = tail.clone();
    let errors = streams.errors;
    let stderr_started = thread::Builder::new()
        .name("mcp-check-stderr".into())
        .spawn(move || {
            read_tail(errors, &stderr_tail);
            let _ = stderr_done.send(());
        })
        .is_ok();
    let (sender, incoming) = mpsc::sync_channel(READ_AHEAD);
    let output = streams.output;
    let output_started = thread::Builder::new()
        .name("mcp-check-output".into())
        .spawn(move || read_messages(output, &sender))
        .is_ok();

    let mut report = Report::stopped(Outcome::Ok, Duration::ZERO);
    if stderr_started && output_started {
        let mut channel = StdioChannel {
            handle: handle.clone(),
            incoming,
        };
        let found = session::run(&mut channel, budgets, started);
        report.outcome = found.outcome.unwrap_or(Outcome::Ok);
        report.protocol_version = found.protocol_version;
        report.server_info = found.server_info;
        report.tools = found.tools;
    } else {
        // Without a reader the server could block on a full pipe, and
        // without one for its output nothing it answers is read.
        report.outcome = Outcome::StartFailed(StartFailure::Refused);
    }
    report.cleanup_failure = end(&*handle);
    if stderr_started {
        let _ = stderr_ended.recv_timeout(STDERR_WAIT);
    }
    let tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
    report.stderr = StderrTail {
        bytes: tail.bytes.iter().copied().collect(),
        cut: tail.cut,
    };
    report.elapsed = started.elapsed();
    report
}

/// Ends the server's tree as the module describes; the error of a tree that
/// would not end.
fn end(handle: &dyn LspProcessHandle) -> Option<String> {
    handle.close_input();
    let grace = Instant::now() + EXIT_GRACE;
    while handle.exit_status().is_none() && Instant::now() < grace {
        thread::sleep(EXIT_POLL);
    }
    // The root may have exited and left processes it started.
    handle.terminate();
    handle.dispose(CLEANUP_TIMEOUT).err().map(|error| {
        let mut text = error.message;
        if let Some(details) = error.details {
            text.push_str(": ");
            text.push_str(&details);
        }
        text
    })
}

/// The end of the server's standard error.
#[derive(Default)]
struct Tail {
    bytes: VecDeque<u8>,
    cut: bool,
}

fn read_tail(mut errors: Box<dyn Read + Send>, tail: &Mutex<Tail>) {
    let mut buffer = [0u8; 4096];
    loop {
        match errors.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) => {
                let mut tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
                tail.bytes.extend(&buffer[..count]);
                let excess = tail.bytes.len().saturating_sub(STDERR_TAIL_BYTES);
                if excess > 0 {
                    tail.bytes.drain(..excess);
                    tail.cut = true;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// What the reader of the server's output hands the check.
enum Incoming {
    Message(Value),
    TooLarge,
    End,
}

/// Reads the server's output line by line until it closes, the check stops
/// listening, or a line is longer than [`MAX_LINE_BYTES`].
fn read_messages(mut output: Box<dyn Read + Send>, sender: &SyncSender<Incoming>) {
    let mut buffer: Vec<u8> = Vec::new();
    let mut scanned = 0;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let count = match output.read(&mut chunk) {
            Ok(0) => {
                let _ = sender.send(Incoming::End);
                return;
            }
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = sender.send(Incoming::End);
                return;
            }
        };
        buffer.extend_from_slice(&chunk[..count]);
        while let Some(offset) = buffer[scanned..].iter().position(|byte| *byte == b'\n') {
            let end = scanned + offset;
            let line: Vec<u8> = buffer.drain(..=end).collect();
            scanned = 0;
            for message in messages(&line) {
                if sender.send(Incoming::Message(message)).is_err() {
                    return;
                }
            }
        }
        scanned = buffer.len();
        if buffer.len() > MAX_LINE_BYTES {
            let _ = sender.send(Incoming::TooLarge);
            return;
        }
    }
}

/// The JSON-RPC messages one line holds: one message, or each of a batch.
/// A line that is not JSON holds none.
fn messages(line: &[u8]) -> Vec<Value> {
    let text = line.trim_ascii();
    if !text.starts_with(b"{") && !text.starts_with(b"[") {
        return Vec::new();
    }
    match serde_json::from_slice::<Value>(text) {
        Ok(Value::Array(batch)) => batch,
        Ok(message) => vec![message],
        Err(_) => Vec::new(),
    }
}

struct StdioChannel {
    handle: Arc<dyn LspProcessHandle>,
    incoming: Receiver<Incoming>,
}

impl Channel for StdioChannel {
    fn send(&mut self, message: &Value, _until: Instant) -> Result<(), Stop> {
        let mut line = serde_json::to_vec(message).map_err(|_| Stop::Invalid)?;
        line.push(b'\n');
        self.handle.write_input(&line).map_err(|_| Stop::Ended)
    }

    fn receive(&mut self, until: Instant) -> Result<Value, Stop> {
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Stop::TimedOut);
        }
        match self.incoming.recv_timeout(remaining) {
            Ok(Incoming::Message(message)) => Ok(message),
            Ok(Incoming::TooLarge) => Err(Stop::Invalid),
            Ok(Incoming::End) | Err(RecvTimeoutError::Disconnected) => Err(Stop::Ended),
            Err(RecvTimeoutError::Timeout) => Err(Stop::TimedOut),
        }
    }

    fn outcome(&mut self, stop: Stop, step: Step) -> Outcome {
        if stop != Stop::Ended {
            return session::outcome(stop, step);
        }
        // The output closes as the process exits; its status follows soon.
        let deadline = Instant::now() + EXIT_CODE_WAIT;
        let mut status = self.handle.exit_status();
        while status.is_none() && Instant::now() < deadline {
            thread::sleep(EXIT_POLL);
            status = self.handle.exit_status();
        }
        Outcome::Exited {
            step,
            exit_code: status.flatten(),
        }
    }
}
