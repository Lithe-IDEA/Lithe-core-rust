//! A scripted `stdio` MCP server for tests: a launcher whose "process" is a
//! thread that answers what a [`Script`] says, over real pipes, so a check
//! runs exactly as it runs against a program.

use lithe_lsp_transport::process::{
    LspProcessHandle, LspProcessLauncher, LspProcessSpec, LspProcessStreams,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, PipeWriter, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How the scripted server answers one request.
#[derive(Clone, Debug)]
pub enum Reply {
    /// Answers with this result.
    Result(Value),
    /// Answers with a JSON-RPC error of this code.
    Error(i64),
    /// Writes this line instead of an answer.
    Line(String),
    /// Never answers, and keeps running.
    Silent,
    /// Exits with this code instead of answering.
    Exit(i32),
}

/// What the scripted server does.
#[derive(Clone, Debug)]
pub struct Script {
    /// The answer to `initialize`.
    pub initialize: Reply,
    /// The answers to the pages of `tools/list`, in order; the last one
    /// answers every later page.
    pub tools_list: Vec<Reply>,
    /// Written to standard error once started.
    pub stderr: String,
    /// The launcher refuses to start the server.
    pub refuse_launch: bool,
    /// A `ping` the server sends before it answers `initialize`.
    pub ping_first: bool,
}

impl Script {
    /// A server named `scripted` that lists `tools`.
    pub fn serving(tools: Vec<Value>) -> Self {
        Self {
            initialize: Reply::Result(json!({
                "protocolVersion": "2025-06-18",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "scripted", "version": "1.0.0" },
            })),
            tools_list: vec![Reply::Result(json!({ "tools": tools }))],
            stderr: String::new(),
            refuse_launch: false,
            ping_first: false,
        }
    }
}

/// The launcher of a scripted server, and what happened to it.
pub struct ScriptedLauncher {
    script: Script,
    state: Arc<Shared>,
}

/// The state of the launches, and the signal that it changed.
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits at most `timeout` until `done` holds; whether it does.
    fn wait(&self, timeout: Duration, done: impl Fn(&State) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        while !done(&state) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            state = self
                .changed
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }
}

#[derive(Default)]
struct State {
    launched: Vec<LspProcessSpec>,
    received: Vec<Value>,
    exit: Option<Option<i32>>,
    input: Option<PipeWriter>,
    terminated: bool,
    disposed: bool,
}

impl ScriptedLauncher {
    pub fn new(script: Script) -> Self {
        Self {
            script,
            state: Arc::new(Shared::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock()
    }

    /// Waits at most `timeout` for the server to read a message with this method.
    pub fn wait_received(&self, method: &str, timeout: Duration) -> bool {
        self.state.wait(timeout, |state| {
            state
                .received
                .iter()
                .any(|message| message["method"] == method)
        })
    }

    /// Closes the server's input, as a client that went away: a server that
    /// reads it ends.
    pub fn hang_up(&self) {
        self.state.change(|state| state.input = None);
    }

    /// What each launch was asked to start.
    pub fn launched(&self) -> Vec<LspProcessSpec> {
        self.state().launched.clone()
    }

    /// The messages the server read, in order.
    pub fn received(&self) -> Vec<Value> {
        self.state().received.clone()
    }

    /// Whether the server has ended: it exited or was ended.
    pub fn ended(&self) -> bool {
        self.state().exit.is_some()
    }

    /// Whether the check ended the server's tree and confirmed it gone.
    pub fn disposed(&self) -> bool {
        let state = self.state();
        state.terminated && state.disposed
    }
}

impl LspProcessLauncher for ScriptedLauncher {
    fn launch(&self, spec: LspProcessSpec) -> Result<LspProcessStreams, CoreError> {
        self.state.change(|state| state.launched.push(spec));
        if self.script.refuse_launch {
            return Err(CoreError::new(ErrorCode::ProcessFailed, "refused"));
        }
        let pipes = (|| -> io::Result<_> { Ok((io::pipe()?, io::pipe()?, io::pipe()?)) })()
            .map_err(|_| CoreError::new(ErrorCode::ProcessFailed, "no pipe"))?;
        let (
            (input_reader, input_writer),
            (output_reader, output_writer),
            (errors_reader, errors_writer),
        ) = pipes;
        self.state.change(|state| state.input = Some(input_writer));
        let script = self.script.clone();
        let state = self.state.clone();
        thread::Builder::new()
            .name("scripted-mcp".into())
            .spawn(move || {
                let code = serve(&script, &state, input_reader, output_writer, errors_writer);
                state.change(|state| {
                    state.exit.get_or_insert(code);
                });
            })
            .map_err(|_| CoreError::new(ErrorCode::ProcessFailed, "no thread"))?;
        Ok(LspProcessStreams {
            handle: Arc::new(ScriptedHandle {
                state: self.state.clone(),
            }),
            output: Box::new(output_reader),
            errors: Box::new(errors_reader),
        })
    }
}

/// Runs the script until the input closes or the script exits; the exit
/// code. The writers drop, closing the server's output, after the exit is
/// recorded by the caller.
fn serve(
    script: &Script,
    state: &Shared,
    input: io::PipeReader,
    mut output: PipeWriter,
    mut errors: PipeWriter,
) -> Option<i32> {
    let _ = errors.write_all(script.stderr.as_bytes());
    drop(errors);
    let mut pages = 0;
    for line in BufReader::new(input).lines() {
        let Ok(line) = line else { return Some(0) };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        state.change(|state| state.received.push(message.clone()));
        let reply = match message["method"].as_str() {
            Some("initialize") => {
                if script.ping_first {
                    let ping = json!({ "jsonrpc": "2.0", "id": "ping-1", "method": "ping" });
                    let _ = writeln!(output, "{ping}");
                }
                script.initialize.clone()
            }
            Some("tools/list") => {
                let reply = script
                    .tools_list
                    .get(pages)
                    .or(script.tools_list.last())
                    .cloned()
                    .unwrap_or(Reply::Error(-32601));
                pages += 1;
                reply
            }
            _ => continue,
        };
        let id = message["id"].clone();
        let text = match reply {
            Reply::Result(result) => {
                json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
            }
            Reply::Error(code) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": "refused" },
            })
            .to_string(),
            Reply::Line(line) => line,
            Reply::Silent => continue,
            Reply::Exit(code) => {
                // The exit is recorded before the output closes, as a
                // process's status is there once its pipes close.
                state.change(|state| {
                    state.exit.get_or_insert(Some(code));
                });
                return Some(code);
            }
        };
        if writeln!(output, "{text}").is_err() {
            return Some(0);
        }
    }
    Some(0)
}

struct ScriptedHandle {
    state: Arc<Shared>,
}

impl ScriptedHandle {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock()
    }
}

impl LspProcessHandle for ScriptedHandle {
    fn write_input(&self, frame: &[u8]) -> Result<(), CoreError> {
        let mut state = self.state();
        let Some(input) = state.input.as_mut() else {
            return Err(CoreError::new(ErrorCode::ProcessFailed, "input closed"));
        };
        input
            .write_all(frame)
            .map_err(|_| CoreError::new(ErrorCode::ProcessFailed, "input broken"))
    }

    fn close_input(&self) {
        self.state.change(|state| state.input = None);
    }

    fn exit_status(&self) -> Option<Option<i32>> {
        self.state().exit
    }

    fn terminate(&self) {
        // Closing the input ends the thread of a server that reads it.
        self.state.change(|state| {
            state.terminated = true;
            state.input = None;
        });
    }

    fn dispose(&self, timeout: Duration) -> Result<(), CoreError> {
        if !self.state.wait(timeout, |state| state.exit.is_some()) {
            return Err(CoreError::new(ErrorCode::ProcessFailed, "still running"));
        }
        self.state.change(|state| state.disposed = true);
        Ok(())
    }
}
