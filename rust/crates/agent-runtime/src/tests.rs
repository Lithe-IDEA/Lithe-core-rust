//! Tests of the agent runtime with a scripted backend and agent CLI.
//!
//! A fake [`BackendLink`] stands in for the engine: it answers plugin
//! functions as a synthetic agent's backend would and records every
//! notification Core sends. Every agent CLI is a [`ScriptedServer`], so no
//! process starts. Every wait has its own deadline, and a harness that is
//! dropped ends its sessions and waits, bounded, for them to finish.

use crate::backend::{BackendLink, ProcessTable};
use crate::{Host, Runtime};
use lithe_diagnostics::core_events::capture;
use lithe_lsp_engine::agent_host::{AgentBackend, AgentCallFailure, AgentHost, AgentHostFailure};
use lithe_lsp_transport::process::{
    LspProcessHandle, LspProcessLauncher, LspProcessSpec, LspProcessStreams,
};
use lithe_lsp_transport::scripted::ScriptedServer;
use lithe_plugin_rpc::{
    codes, AGENTS_DID_ANSWER_QUESTION, AGENTS_DID_CANCEL, AGENTS_DID_DECIDE_PERMISSION,
    AGENTS_DID_EXIT, AGENTS_DID_OUTPUT, AGENTS_DID_PROMPT, AGENTS_DID_SET_CONFIG_OPTION,
    AGENTS_DID_START, AGENTS_REPORT, AGENTS_USAGE, AGENTS_WRITE,
};
use lithe_protocol::{CoreError, ErrorCode};
use lithe_request_context::{trace, Source};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

const PLUGIN: &str = "dev.lithe.test.agents";
const AGENT: &str = "sample";
const AGENT_KEY: &str = "dev.lithe.test.agents/sample";
const BACKEND: &str = "backend-1";
const WAIT: Duration = Duration::from_secs(5);
thread_local! {
    static ON_RECORD_STORE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static BACKUP_FAULT: std::cell::Cell<Option<(&'static str, usize)>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn check_backup_fault(stage: &str) -> std::io::Result<()> {
    if stage == "record" {
        if let Some(edit) = ON_RECORD_STORE.take() {
            edit();
        }
    }
    if let Some((expected, remaining)) = BACKUP_FAULT.get() {
        if expected == stage {
            if remaining == 0 {
                BACKUP_FAULT.set(None);
                return Err(std::io::Error::other("injected backup write failure"));
            }
            BACKUP_FAULT.set(Some((expected, remaining - 1)));
        }
    }
    Ok(())
}
const ALL_GRANTS: &[&str] = &[
    "agents.native",
    "agents.run",
    "agents.sessions.read",
    "backend.launch",
];

/// A directory under the system temporary directory, removed on drop.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "lithe-agent-runtime {prefix} {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // A crashed earlier run with the same process ID may have left it.
        if path.exists() {
            fs::remove_dir_all(&path).expect("remove a stale temporary directory");
        }
        fs::create_dir_all(&path).expect("create a temporary directory");
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("could not remove {}: {error}", self.0.display());
        }
    }
}

/// A synthetic agent plugin: one agent with a native mode, a terminal form,
/// an update command and one session source.
fn manifest() -> Value {
    json!({
        "schemaVersion": 0,
        "id": PLUGIN,
        "displayName": "Agent runtime test plugin",
        "version": "1.0.0",
        "pluginAPIVersion": 0,
        "requires": { "agents": 0, "backend": 0 },
        "requiresTools": ["sample-cli"],
        "vendor": {
            "id": "dev.lithe.test",
            "displayName": "Lithe tests",
            "signatureRequirement": "publisherPackage"
        },
        "permissions": ALL_GRANTS,
        "activationEvents": ["onAgent:sample"],
        "agents": [{
            "id": AGENT,
            "displayName": "Sample Agent",
            "tool": "sample-cli",
            "native": { "function": "agent.launch", "imageTypes": ["image/png", "image/jpeg"] },
            "terminal": { "arguments": [] },
            "update": { "arguments": ["update"] },
            "sessionSources": [{
                "id": "projects",
                "roots": ["${env:SAMPLE_HOME}/sessions", "${userHome}/.sample/sessions"],
                "include": ["**/*.jsonl"],
                "format": "jsonLines",
                "scan": "sessions.scan",
                "read": "sessions.read"
            }]
        }],
        "backend": { "launch": { "kind": "packaged", "path": "bin/backend" }, "arguments": ["--stdio"] }
    })
}

fn path_text(path: &Path) -> String {
    path.to_str().expect("test paths are UTF-8").to_string()
}

fn failure(code: &str) -> AgentCallFailure {
    AgentCallFailure {
        code: code.to_string(),
        message: "The test backend failed.".to_string(),
        plugin_error_code: None,
    }
}

/// How the synthetic agent's backend answers its functions.
fn sample_backend(function: &str, params: &Value) -> Result<Value, AgentCallFailure> {
    match function {
        "agent.launch" => Ok(json!({
            "executable": { "kind": "tool", "tool": "sample-cli" },
            "arguments": ["--stream"]
        })),
        "sessions.scan" => Ok(scan(params)),
        "sessions.read" => Ok(read(params)),
        _ => Err(failure("plugin.function.unknown")),
    }
}

/// Parses the synthetic session format: one JSON object per line, with a
/// `type` of `session`, `user`, `call` or `limits`.
fn scan(params: &Value) -> Value {
    let mut sessions = Vec::new();
    let mut calls = Vec::new();
    let mut spans = Vec::new();
    let mut rate_limits = None;
    for line in params["lines"].as_array().expect("scan lines") {
        let offset = line["offset"].as_u64().expect("line offset");
        let length = line["length"].as_u64().expect("line length");
        let range = json!({ "start": offset, "end": offset + length });
        let Ok(record) = serde_json::from_str::<Value>(line["text"].as_str().unwrap_or_default())
        else {
            continue;
        };
        match record["type"].as_str() {
            Some("session") => sessions.push(json!({
                "sessionID": record["id"],
                "cwd": record["cwd"],
                "startedAtMs": record["at"],
                "updatedAtMs": record["at"],
            })),
            Some("user") => {
                sessions.push(json!({
                    "sessionID": record["session"],
                    "updatedAtMs": record["at"],
                    "titleRange": range,
                }));
                spans.push(json!({
                    "sessionID": record["session"],
                    "atMs": record["at"],
                    "range": range,
                    "text": record["text"],
                }));
            }
            Some("call") => calls.push(json!({
                "key": record["key"],
                "sessionID": record["session"],
                "startedAtMs": record["at"],
                "model": record["model"],
                "tokens": {
                    "input": record["input"],
                    "output": record["output"],
                    "cacheRead": record["cacheRead"],
                },
                "firstTokenMs": record["first"],
                "durationMs": record["duration"],
                "range": range,
            })),
            Some("limits") => {
                rate_limits = Some(json!({
                    "atMs": record["at"],
                    "windows": [{ "id": "5h", "usedPercent": record["used"], "windowMinutes": 300 }],
                    "plan": "pro",
                }));
            }
            _ => {}
        }
    }
    let mut answer = json!({ "sessions": sessions, "calls": calls, "spans": spans });
    if let Some(limits) = rate_limits {
        answer["rateLimits"] = limits;
    }
    answer
}

/// Reads items of the synthetic format: the first user text as the title, or
/// every user text as a message.
fn read(params: &Value) -> Value {
    let titles = params["mode"] == "titles";
    let items: Vec<Value> = params["items"]
        .as_array()
        .expect("read items")
        .iter()
        .map(|item| {
            let texts: Vec<String> = item["lines"]
                .as_array()
                .expect("item lines")
                .iter()
                .filter_map(|line| serde_json::from_str::<Value>(line.as_str()?).ok())
                .filter(|record| record["type"] == "user")
                .filter_map(|record| record["text"].as_str().map(str::to_string))
                .collect();
            if titles {
                json!({ "title": texts.first() })
            } else {
                let messages: Vec<Value> = texts
                    .iter()
                    .map(|text| json!({ "role": "user", "text": text }))
                    .collect();
                json!({ "messages": messages })
            }
        })
        .collect();
    json!({ "items": items })
}

/// One CLI the runtime started.
struct Launch {
    executable: PathBuf,
    arguments: Vec<String>,
    working_directory: PathBuf,
    environment: BTreeMap<String, String>,
    server: Arc<ScriptedServer>,
}

/// A final diagnostic is readable as soon as the CLI is killed. The
/// inherited pipe stays open until the runtime interrupts its readers.
struct TrailingError {
    started: Option<std::sync::mpsc::SyncSender<()>>,
    events: std::sync::mpsc::Receiver<()>,
    closed: Arc<AtomicBool>,
}

impl std::io::Read for TrailingError {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(started) = self.started.take() {
            started.send(()).unwrap();
        }
        self.events.recv_timeout(WAIT).unwrap();
        if self.closed.load(Ordering::Acquire) {
            return Ok(0);
        }
        let message = b"final diagnostic";
        buf[..message.len()].copy_from_slice(message);
        Ok(message.len())
    }
}

/// Makes a potentially slow native process-tree kill observable.
struct HeldTermination {
    // Some roots exit after EOF without closing an inherited pipe.
    exited_on_eof: Option<Arc<ScriptedServer>>,
    diagnostic: Option<(std::sync::mpsc::Sender<()>, Arc<AtomicBool>)>,
    handle: Arc<dyn LspProcessHandle>,
    entered: std::sync::mpsc::SyncSender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
}

impl LspProcessHandle for HeldTermination {
    fn write_input(&self, frame: &[u8]) -> Result<(), CoreError> {
        self.handle.write_input(frame)
    }
    fn close_input(&self) {
        self.handle.close_input();
    }
    fn exit_status(&self) -> Option<Option<i32>> {
        if self
            .exited_on_eof
            .as_ref()
            .is_some_and(|server| server.input_was_closed())
        {
            return Some(Some(0));
        }
        self.handle.exit_status()
    }
    fn terminate(&self) {
        self.entered.try_send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(WAIT * 3).unwrap();
        if let Some((ready, _)) = &self.diagnostic {
            ready.send(()).unwrap();
        }
        // Model an inherited output writer: killing the root alone
        // cannot wake the reader that finishes the CLI session.
    }
    fn close_output(&self) -> Result<(), CoreError> {
        if let Some((ready, closed)) = &self.diagnostic {
            closed.store(true, Ordering::Release);
            ready.send(()).unwrap();
        }
        self.handle.terminate();
        Ok(())
    }
    fn dispose(&self, timeout: Duration) -> Result<(), CoreError> {
        self.handle.dispose(timeout)
    }
}

type TestGate = (
    std::sync::mpsc::SyncSender<()>,
    std::sync::mpsc::Receiver<()>,
);

/// Starts a new scripted CLI for every launch and keeps what it was given.
#[derive(Default)]
struct RecordingLauncher {
    exited_on_eof: AtomicBool,
    diagnostic: Mutex<Option<std::sync::mpsc::SyncSender<()>>>,
    terminate_gate: Mutex<Option<TestGate>>,
    launches: Mutex<Vec<Launch>>,
    /// Whether the CLIs it starts refuse to be cleaned up, as a CLI that
    /// does not exit when stopped.
    cleanup_blocked: AtomicBool,
}

impl LspProcessLauncher for RecordingLauncher {
    fn launch(&self, spec: LspProcessSpec) -> Result<LspProcessStreams, CoreError> {
        let server = Arc::new(ScriptedServer::new());
        server.block_cleanup(self.cleanup_blocked.load(Ordering::Acquire));
        let launch = Launch {
            executable: spec.executable.clone(),
            arguments: spec.arguments.clone(),
            working_directory: spec.working_directory.clone(),
            environment: spec.environment.clone(),
            server: server.clone(),
        };
        let mut streams = server.launcher().launch(spec)?;
        if let Some((entered, release)) = self.terminate_gate.lock().unwrap().take() {
            let diagnostic = self.diagnostic.lock().unwrap().take().map(|started| {
                let (ready, events) = std::sync::mpsc::channel();
                let closed = Arc::new(AtomicBool::new(false));
                streams.errors = Box::new(TrailingError {
                    started: Some(started),
                    events,
                    closed: closed.clone(),
                });
                (ready, closed)
            });
            streams.handle = Arc::new(HeldTermination {
                exited_on_eof: self.exited_on_eof.load(Ordering::Acquire).then_some(server),
                diagnostic,
                handle: streams.handle,
                entered,
                release: Mutex::new(release),
            });
        }
        self.launches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(launch);
        Ok(streams)
    }
}

type Answer = Box<dyn Fn(&str, &Value) -> Result<Value, AgentCallFailure> + Send + Sync>;

/// A notification Core sent to a backend.
struct Notice {
    backend: String,
    method: String,
    params: Value,
}

/// The engine as the runtime sees it, with one backend of [`PLUGIN`].
struct FakeLink {
    notify_gate: Mutex<Option<TestGate>>,
    backend: Mutex<Option<String>>,
    unavailable_functions: Mutex<BTreeSet<String>>,
    answer: Mutex<Answer>,
    calls: Mutex<Vec<(String, Value)>>,
    notices: Mutex<Vec<Notice>>,
    notices_changed: Condvar,
    /// A notification method the backend refuses, as a backend that stopped.
    refused: Mutex<Option<&'static str>>,
    /// Whether the backend has begun to stop: it still serves the session
    /// that is starting but is no longer ready.
    stopping: AtomicBool,
    launcher: Arc<RecordingLauncher>,
    /// What starts the servers library checks run.
    check_launcher: Mutex<Arc<dyn LspProcessLauncher>>,
    processes: Arc<FakeProcesses>,
}

/// A process table a test writes, and the processes it was asked to end.
#[derive(Default)]
struct FakeProcesses {
    table: Mutex<Vec<lithe_platform::processes::ProcessRecord>>,
    /// The process IDs of each `end`, in the order given.
    ended: Mutex<Vec<Vec<u32>>>,
    /// How `snapshot` fails, when it does.
    unreadable: Mutex<Option<std::io::ErrorKind>>,
    /// How `end` fails, when it does: refused, or timed out.
    end_failure: Mutex<Option<bool>>,
}

impl ProcessTable for FakeProcesses {
    fn snapshot(&self) -> std::io::Result<Vec<lithe_platform::processes::ProcessRecord>> {
        if let Some(kind) = *self.unreadable.lock().unwrap() {
            return Err(kind.into());
        }
        Ok(self.table.lock().unwrap().clone())
    }

    fn end(
        &self,
        processes: &[&lithe_platform::processes::ProcessRecord],
        _grace: Duration,
        _timeout: Duration,
    ) -> Result<usize, lithe_platform::processes::EndFailure> {
        use lithe_platform::processes::EndFailure;
        match *self.end_failure.lock().unwrap() {
            Some(true) => {
                return Err(EndFailure::Refused(
                    std::io::ErrorKind::PermissionDenied.into(),
                ))
            }
            Some(false) => return Err(EndFailure::TimedOut),
            None => {}
        }
        let ids: Vec<u32> = processes.iter().map(|record| record.process_id).collect();
        self.table
            .lock()
            .unwrap()
            .retain(|record| !ids.contains(&record.process_id));
        self.ended.lock().unwrap().push(ids);
        Ok(processes.len())
    }
}

impl FakeLink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            backend: Mutex::new(Some(BACKEND.to_string())),
            unavailable_functions: Mutex::new(BTreeSet::new()),
            answer: Mutex::new(Box::new(sample_backend)),
            calls: Mutex::new(Vec::new()),
            notices: Mutex::new(Vec::new()),
            notices_changed: Condvar::new(),
            refused: Mutex::new(None),
            notify_gate: Mutex::new(None),
            stopping: AtomicBool::new(false),
            launcher: Arc::new(RecordingLauncher::default()),
            check_launcher: Mutex::new(Arc::new(lithe_mcp_probe::scripted::ScriptedLauncher::new(
                lithe_mcp_probe::scripted::Script::serving(Vec::new()),
            ))),
            processes: Arc::new(FakeProcesses::default()),
        })
    }

    fn set_backend(&self, backend: Option<&str>) {
        *self.backend.lock().unwrap() = backend.map(str::to_string);
    }

    fn set_answer(
        &self,
        answer: impl Fn(&str, &Value) -> Result<Value, AgentCallFailure> + Send + Sync + 'static,
    ) {
        *self.answer.lock().unwrap() = Box::new(answer);
    }

    fn refuse(&self, method: Option<&'static str>) {
        *self.refused.lock().unwrap() = method;
    }

    fn launch_count(&self) -> usize {
        self.launcher.launches.lock().unwrap().len()
    }

    fn server(&self, index: usize) -> Arc<ScriptedServer> {
        self.launcher.launches.lock().unwrap()[index].server.clone()
    }

    fn calls_of(&self, function: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(called, _)| called == function)
            .map(|(_, params)| params.clone())
            .collect()
    }

    fn notices_of(&self, method: &str) -> Vec<Value> {
        self.notices
            .lock()
            .unwrap()
            .iter()
            .filter(|notice| notice.method == method)
            .map(|notice| notice.params.clone())
            .collect()
    }

    /// Waits for a notification of `method` whose params `matches` accepts.
    fn await_notice(&self, method: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        let mut notices = self.notices.lock().unwrap();
        loop {
            if let Some(notice) = notices
                .iter()
                .find(|notice| notice.method == method && matches(&notice.params))
            {
                assert_eq!(notice.backend, BACKEND);
                return notice.params.clone();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                drop(notices);
                panic!("no {method} notification arrived in time");
            }
            notices = self
                .notices_changed
                .wait_timeout(notices, remaining)
                .unwrap()
                .0;
        }
    }

    /// Waits until the `didOutput` notifications of `session` carry `count`
    /// lines, and returns them in order.
    fn await_output(&self, session: &str, count: usize) -> Vec<String> {
        let deadline = Instant::now() + WAIT;
        let mut notices = self.notices.lock().unwrap();
        loop {
            let lines: Vec<String> = notices
                .iter()
                .filter(|notice| {
                    notice.method == AGENTS_DID_OUTPUT && notice.params["session"] == session
                })
                .flat_map(|notice| {
                    notice.params["lines"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                })
                .filter_map(|line| line.as_str().map(str::to_string))
                .collect();
            if lines.len() >= count {
                return lines;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                drop(notices);
                panic!("{count} output lines of {session} did not arrive in time");
            }
            notices = self
                .notices_changed
                .wait_timeout(notices, remaining)
                .unwrap()
                .0;
        }
    }
}

impl BackendLink for FakeLink {
    fn session_for(
        &self,
        plugin_id: &str,
        function_id: &str,
        _root_uri: Option<&str>,
    ) -> Option<String> {
        if plugin_id != PLUGIN {
            return None;
        }
        if self
            .unavailable_functions
            .lock()
            .unwrap()
            .contains(function_id)
        {
            return None;
        }
        self.backend.lock().unwrap().clone()
    }

    fn call(
        &self,
        session_id: &str,
        plugin_id: &str,
        function_id: &str,
        params: Value,
        _timeout: Duration,
    ) -> Result<Value, AgentCallFailure> {
        assert_eq!(session_id, BACKEND);
        assert_eq!(plugin_id, PLUGIN);
        self.calls
            .lock()
            .unwrap()
            .push((function_id.to_string(), params.clone()));
        let answer = self.answer.lock().unwrap();
        answer(function_id, &params)
    }

    fn notify(&self, session_id: &str, method: &str, params: Value) -> Result<(), CoreError> {
        if let Some((entered, release)) = self.notify_gate.lock().unwrap().take() {
            entered.send(()).unwrap();
            release.recv_timeout(WAIT * 3).unwrap();
        }
        if self
            .refused
            .lock()
            .unwrap()
            .is_some_and(|refused| refused == method)
        {
            return Err(CoreError::new(
                ErrorCode::ProcessFailed,
                "The test backend refused the notification.",
            ));
        }
        self.notices.lock().unwrap().push(Notice {
            backend: session_id.to_string(),
            method: method.to_string(),
            params,
        });
        self.notices_changed.notify_all();
        Ok(())
    }

    fn backend_ready(&self, session_id: &str) -> bool {
        !self.stopping.load(Ordering::Acquire)
            && self.backend.lock().unwrap().as_deref() == Some(session_id)
    }

    fn launcher(&self) -> Arc<dyn LspProcessLauncher> {
        self.launcher.clone()
    }

    fn local_launcher(&self) -> Arc<dyn LspProcessLauncher> {
        self.check_launcher.lock().unwrap().clone()
    }

    fn processes(&self) -> Arc<dyn ProcessTable> {
        self.processes.clone()
    }
}

/// A runtime with the synthetic plugin configured, a tool file, a working
/// directory and a session cache, driven as a user request.
struct Harness {
    runtime: Arc<Runtime>,
    link: Arc<FakeLink>,
    host: Host,
    tool: PathBuf,
    work: PathBuf,
    /// The last event sequence [`Harness::next_event`] looked at.
    cursor: u64,
    trace: Option<trace::Context>,
    // Drop the runtime and its SQLite handles before removing the test directory on Windows.
    dir: TempDir,
}

impl Harness {
    fn new(name: &str, grants: &[&str]) -> Self {
        let dir = TempDir::new(name);
        let tool = dir.path().join("bin").join("sample-cli");
        fs::create_dir_all(tool.parent().unwrap()).unwrap();
        fs::write(&tool, b"").unwrap();
        let work = dir.path().join("work");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(dir.path().join("cache")).unwrap();
        fs::create_dir_all(dir.path().join("home")).unwrap();
        let link = FakeLink::new();
        let runtime = Runtime::new(link.clone());
        let host = Host(runtime.clone());
        let previous = trace::replace(trace::Context {
            op: None,
            source: Source::User,
        });
        let harness = Self {
            dir,
            runtime,
            link,
            host,
            tool,
            work,
            cursor: 0,
            trace: Some(previous),
        };
        harness.grant(grants);
        harness.configure_records();
        harness
    }

    fn grant(&self, grants: &[&str]) -> Value {
        self.run(
            "agents.configure",
            json!({ "plugins": [{ "manifest": manifest(), "grantedPermissions": grants }] }),
        )
    }

    fn configure_records(&self) -> Value {
        self.run(
            "agentSessions.configure",
            json!({
                "cacheDirectory": path_text(&self.dir.path().join("cache")),
                "userHome": path_text(&self.dir.path().join("home")),
            }),
        )
    }

    fn run(&self, command: &str, payload: Value) -> Value {
        self.runtime
            .execute(command, payload)
            .unwrap_or_else(|error| panic!("{command} failed: {error:?}"))
    }

    /// The `details` code of a refused command.
    fn refused(&self, command: &str, payload: Value) -> String {
        match self.runtime.execute(command, payload) {
            Ok(answer) => panic!("{command} was not refused: {answer}"),
            Err(error) => error.details.unwrap_or_default(),
        }
    }

    fn start_payload(&self) -> Value {
        json!({
            "pluginID": PLUGIN,
            "agentID": AGENT,
            "cwd": path_text(&self.work),
            "toolPath": path_text(&self.tool),
            "workspaceTrusted": true,
            "environment": { "PATH": "/usr/bin" },
        })
    }

    fn start(&self) -> String {
        let answer = self.run("agents.start", self.start_payload());
        assert_eq!(answer["mode"], "native");
        answer["session"].as_str().expect("session ID").to_string()
    }

    fn answer(&self, method: &str, params: Value) -> Result<Value, AgentHostFailure> {
        self.answer_as(BACKEND, PLUGIN, method, params)
    }

    fn answer_as(
        &self,
        backend: &str,
        plugin: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, AgentHostFailure> {
        self.host.answer(
            AgentBackend {
                session_id: backend,
                plugin_id: plugin,
            },
            method,
            &params,
        )
    }

    fn report(&self, session: &str, events: Value) -> Result<Value, AgentHostFailure> {
        self.answer(
            AGENTS_REPORT,
            json!({ "session": session, "events": events }),
        )
    }

    /// The next event of `kind` for `session` after the ones already looked
    /// at. Events of other kinds are passed over.
    fn next_event(&mut self, session: &str, kind: &str) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "no {kind} event of {session} arrived in time"
            );
            let batch = self.run(
                "agents.waitEvents",
                json!({
                    "after": self.cursor,
                    "timeoutMilliseconds": u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
                }),
            );
            for entry in batch["events"].as_array().expect("events") {
                self.cursor = entry["sequence"].as_u64().expect("sequence");
                if entry["session"] == session && entry["event"]["kind"] == kind {
                    return entry["event"].clone();
                }
            }
        }
    }

    fn sessions(&self) -> Vec<Value> {
        self.run("agents.sessions", json!({}))["sessions"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// Waits until no session runs.
    fn settle(&self) -> bool {
        let deadline = Instant::now() + WAIT;
        let mut after = 0;
        loop {
            if self.runtime.live.list()["sessions"]
                .as_array()
                .is_some_and(Vec::is_empty)
            {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            // A session leaves the list before its `exited` event is queued,
            // so waiting for the next event cannot miss the change.
            let batch = self.runtime.live.queue.wait(after, remaining, 512);
            after = batch["next"].as_u64().unwrap_or(after);
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let servers: Vec<Arc<ScriptedServer>> = self
            .link
            .launcher
            .launches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|launch| launch.server.clone())
            .collect();
        for server in servers {
            if server.was_launched() {
                server.exit(Some(0));
            }
        }
        let settled = self.settle();
        trace::replace(self.trace.take().unwrap_or_default());
        if !std::thread::panicking() {
            assert!(settled, "agent sessions still ran after the test");
        }
    }
}

#[test]
fn configure_lists_agents_with_their_grants_and_reports_invalid_manifests() {
    let harness = Harness::new("configure", ALL_GRANTS);
    let mut broken = manifest();
    broken["id"] = json!("dev.lithe.test.broken");
    // Agents need agents.run declared.
    broken["permissions"] = json!(["agents.native", "agents.sessions.read", "backend.launch"]);
    let answer = harness.run(
        "agents.configure",
        json!({ "plugins": [
            {
                "manifest": manifest(),
                // A grant the manifest does not declare is ignored.
                "grantedPermissions": ["agents.sessions.read", "agents.usage.read"],
            },
            { "manifest": broken },
        ]}),
    );
    let agents = answer["agents"].as_array().expect("agents");
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0]["pluginID"], PLUGIN);
    assert_eq!(agents[0]["agentID"], AGENT);
    assert_eq!(agents[0]["mayRun"], false);
    assert_eq!(agents[0]["mayReadSessions"], true);
    assert_eq!(agents[0]["sessionRootVariables"], json!(["SAMPLE_HOME"]));
    let rejected = answer["rejected"].as_array().expect("rejected");
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0]["pluginID"], "dev.lithe.test.broken");
    assert!(rejected[0]["code"]
        .as_str()
        .is_some_and(|code| code.starts_with("plugin.")));
    assert_eq!(
        harness.run("agents.catalog", json!({}))["agents"],
        answer["agents"]
    );

    assert_eq!(
        harness.refused(
            "agents.configure",
            json!({ "plugins": [], "unknown": true })
        ),
        "agents.invalidPayload"
    );
    assert_eq!(
        harness.refused("agents.unknown", json!({})),
        "agents.unknownCommand"
    );
}

#[test]
fn start_refuses_before_anything_runs() {
    let harness = Harness::new("refusals", ALL_GRANTS);
    let refused_with = |change: &dyn Fn(&mut Value)| {
        let mut payload = harness.start_payload();
        change(&mut payload);
        harness.refused("agents.start", payload)
    };

    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    assert_eq!(refused_with(&|_| {}), "agents.userActionRequired");
    trace::replace(previous);

    assert_eq!(
        refused_with(&|payload| payload["workspaceTrusted"] = json!(false)),
        "agents.untrustedWorkspace"
    );
    assert_eq!(
        refused_with(&|payload| payload["agentID"] = json!("missing")),
        "agents.unknownAgent"
    );
    assert_eq!(
        refused_with(&|payload| payload["cwd"] = json!("work")),
        "agents.invalidDirectory"
    );
    assert_eq!(
        refused_with(&|payload| payload["toolPath"] = json!(path_text(&harness.work))),
        "agents.toolNotFound"
    );
    assert_eq!(
        refused_with(&|payload| payload["environment"] = json!({ "A=B": "value" })),
        "agents.invalidEnvironment"
    );
    assert_eq!(
        refused_with(&|payload| payload["resume"] = json!("")),
        "agents.invalidResume"
    );

    harness.link.set_backend(None);
    assert_eq!(refused_with(&|_| {}), "agents.backendUnavailable");
    harness.link.set_backend(Some(BACKEND));

    harness.link.set_answer(|_, _| {
        Ok(json!({
            "executable": { "kind": "tool", "tool": "sample-cli" },
            "arguments": [],
            "environment": { "SAMPLE_TOKEN": "value" }
        }))
    });
    assert_eq!(refused_with(&|_| {}), "plugin.agents.launchEnvironment");
    harness.link.set_answer(|_, _| {
        Ok(json!({ "executable": { "kind": "tool", "tool": "other-cli" }, "arguments": [] }))
    });
    assert_eq!(refused_with(&|_| {}), "plugin.agents.undeclaredTool");
    harness
        .link
        .set_answer(|_, _| Ok(json!({ "arguments": "--stream" })));
    assert_eq!(refused_with(&|_| {}), "plugin.agents.invalidLaunch");
    harness
        .link
        .set_answer(|_, _| Err(failure("requestTimeout")));
    assert_eq!(refused_with(&|_| {}), "agents.launchTimeout");
    harness
        .link
        .set_answer(|_, _| Err(failure("plugin.function.failed")));
    assert_eq!(refused_with(&|_| {}), "agents.launchFailed");

    harness.grant(&["agents.sessions.read", "backend.launch"]);
    assert_eq!(refused_with(&|_| {}), "agents.runNotGranted");

    assert_eq!(harness.link.launch_count(), 0);
    assert!(harness.link.notices_of(AGENTS_DID_START).is_empty());
}

#[test]
fn compact_wait_scopes_events_to_the_requesting_window() {
    let h = Harness::new("scoped-wait", ALL_GRANTS);
    for id in ["shown", "other"] {
        h.runtime
            .live
            .queue
            .push(id, json!({"kind":"notice","text":id}));
    }
    let reply = h.run(
        "agents.waitEvents",
        json!({"compact":true,"views":{"shown":0}}),
    );
    assert_eq!(reply["next"], 2);
    assert_eq!(reply["events"].as_array().unwrap().len(), 1);
    assert_eq!(reply["events"][0]["event"]["text"], "shown");
    let q = &h.runtime.live.queue;
    q.views
        .open_live("shown", AGENT_KEY.into(), "", None, &h.runtime.catalog);
    q.push("shown", json!({"kind":"notice","text":"projected"}));
    let all = h.run("agents.waitEvents", json!({"compact":true}));
    assert_eq!(all["events"][1]["event"]["text"], "other");
    assert_eq!(all["events"][2]["event"], json!({"kind":"notice"}));
    q.views.release("shown");
    let released = h.run("agents.waitEvents", json!({"compact":true,"after":2}));
    assert_eq!(released["events"][0]["event"]["text"], "projected");
    assert!(
        h.run("agents.waitEvents", json!({"compact":true,"views":{}}))["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn projected_session_reads_accepted_rows_before_replay_and_validates_retries() {
    let mut h = Harness::new("projection", ALL_GRANTS);
    let mut start = h.start_payload();
    start["projection"] = true.into();
    let session = h.run("agents.start", start)["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = |after| json!({"op":"read","session":session,"after":after});
    h.run("agents.prompt", json!({"session":session,"text":"Inspect"}));
    h.report(&session,json!([
        {"kind":"message","role":"assistant","messageID":"r","turn":1,"text":"A"},
        {"kind":"permissionRequested","turn":1,"permission":"p","title":"Read?","options":[{"id":"yes","label":"Yes","optionKind":"allowOnce"}]}
    ])).unwrap();
    for mode in ["queue", "steer", "invalid"] {
        assert_eq!(
            h.refused(
                "agents.prompt",
                json!({"session":session,"retrySerial":1,"text":"Inspect","mode":mode})
            ),
            "agents.invalidInputMode"
        );
    }
    let initial = h.run("agents.projection", read(0));
    let serial = &initial["rows"][0]["serial"];
    assert_eq!(initial["rows"][0]["text"], "Inspect");
    assert_eq!(initial["rows"][1]["text"], "A");
    assert_eq!(initial["header"]["pending"][0]["permission"], "p");
    h.report(
        &session,
        json!([
            {"kind":"message","role":"assistant","messageID":"r","turn":1,"text":"B","delta":true},
            {"kind":"turnEnded","turn":1,"reason":"completed"}
        ]),
    )
    .unwrap();
    let next = h.run(
        "agents.projection",
        read(initial["revision"].as_u64().unwrap()),
    );
    assert_eq!(next["edits"][0]["append"], "B");
    assert_eq!(next["header"]["pending"], json!([]));
    assert_eq!(next["header"]["canPrompt"], true);
    assert_eq!(
        h.refused(
            "agents.prompt",
            json!({"session":session,"retrySerial":serial,"text":"Changed"})
        ),
        "agents.retryUnavailable"
    );
    assert_eq!(
        h.run(
            "agents.prompt",
            json!({"session":session,"retrySerial":serial,"text":"Inspect"})
        )["turn"],
        2
    );
    h.run("agents.close", json!({"session":session}));
    h.next_event(&session, "exited");
    let ended = h.run("agents.projection", read(0));
    assert!(ended["header"]["exitSequence"].as_u64().unwrap() > 0);
    assert_eq!(ended["header"]["canPrompt"], false);
    assert_eq!(ended["header"]["pending"], Value::Null);
    h.run(
        "agents.projection",
        json!({"op":"release","session":session}),
    );
    assert_eq!(
        h.refused("agents.projection", read(0)),
        "agents.unknownSession"
    );
}

#[test]
fn native_session_relays_the_cli_and_checks_reports_against_turns() {
    let mut harness = Harness::new("native", ALL_GRANTS);
    let (session, logs) = capture::run(false, || harness.start());
    assert_eq!(session, "agent-1");
    let started_log = logs
        .iter()
        .find(|log| log.event == "agent.session.started")
        .expect("the start is logged");
    assert_eq!(started_log.fields["session"], json!(session));

    let launches = harness.link.launcher.launches.lock().unwrap();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].executable, harness.tool);
    assert_eq!(launches[0].arguments, ["--stream"]);
    assert_eq!(launches[0].working_directory, harness.work);
    assert_eq!(
        launches[0].environment,
        BTreeMap::from([("PATH".to_string(), "/usr/bin".to_string())])
    );
    drop(launches);
    let server = harness.link.server(0);
    assert_eq!(
        harness.link.calls_of("agent.launch"),
        [json!({ "agentID": AGENT, "cwd": path_text(&harness.work) })]
    );
    assert_eq!(
        harness.link.await_notice(AGENTS_DID_START, |_| true),
        json!({
            "agentID": AGENT,
            "cwd": path_text(&harness.work),
            "session": session,
            "toolCommands": true,
            "composerItems": true
        })
    );
    let started = harness.next_event(&session, "started");
    assert_eq!(started["pluginID"], PLUGIN);
    assert_eq!(started["agentID"], AGENT);
    assert_eq!(started["mode"], "native");

    // The CLI's stdout reaches the backend line by line.
    server.send_raw(b"{\"a\":1}\r\n{\"b\":2}\n");
    assert_eq!(
        harness.link.await_output(&session, 2),
        ["{\"a\":1}", "{\"b\":2}"]
    );

    // What the backend writes reaches the CLI's stdin, one line each.
    harness
        .answer(
            AGENTS_WRITE,
            json!({ "session": session, "lines": ["{\"x\":1}", "{\"y\":2}"] }),
        )
        .expect("write");
    assert!(server.await_written_bytes(|bytes| bytes == b"{\"x\":1}\n{\"y\":2}\n"));
    let refusal = harness
        .answer(
            AGENTS_WRITE,
            json!({ "session": session, "lines": ["a\nb"] }),
        )
        .expect_err("a line break is refused");
    assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS);
    for (backend, plugin) in [("backend-2", PLUGIN), (BACKEND, "dev.lithe.test.other")] {
        let refusal = harness
            .answer_as(
                backend,
                plugin,
                AGENTS_WRITE,
                json!({ "session": session, "lines": ["x"] }),
            )
            .expect_err("only the session's backend writes");
        assert_eq!(refusal.code, codes::HOST_NOT_FOUND);
    }

    // A prompt starts a turn.
    let prompt = "Explain the private build script";
    assert_eq!(
        harness.run(
            "agents.prompt",
            json!({ "session": session, "text": prompt })
        ),
        json!({ "turn": 1 })
    );
    assert_eq!(
        harness.link.await_notice(AGENTS_DID_PROMPT, |_| true),
        json!({ "session": session, "turn": 1, "text": prompt })
    );
    assert_eq!(harness.next_event(&session, "turnStarted")["turn"], 1);
    assert_eq!(
        harness.refused(
            "agents.prompt",
            json!({ "session": session, "text": "again" })
        ),
        "agents.turnInProgress"
    );
    assert_eq!(
        harness.refused("agents.prompt", json!({ "session": session, "text": "  " })),
        "agents.invalidPrompt"
    );

    // Reports must fit the turn in progress.
    harness
        .report(
            &session,
            json!([
                { "kind": "session", "agentSessionID": "cli-123", "model": "sample-model" },
                { "kind": "message", "turn": 1, "role": "assistant", "messageID": "m1", "text": "Hi", "delta": true },
                {
                    "kind": "permissionRequested",
                    "turn": 1,
                    "permission": "p1",
                    "title": "Run ls",
                    "options": [
                        { "id": "allow", "label": "Allow", "optionKind": "allowOnce" },
                        { "id": "deny", "label": "Deny", "optionKind": "rejectOnce" }
                    ]
                }
            ]),
        )
        .expect("report");
    assert_eq!(harness.next_event(&session, "message")["text"], "Hi");
    assert_eq!(
        harness.next_event(&session, "permissionRequested")["permission"],
        "p1"
    );

    // An `execute` call carries its command line apart from its title.
    harness
        .report(
            &session,
            json!([{
                "kind": "toolCall", "turn": 1, "toolCallID": "c1", "status": "completed",
                "toolKind": "execute", "title": "List the files", "command": "ls -la"
            }]),
        )
        .expect("a tool call with a command");
    let call = harness.next_event(&session, "toolCall");
    assert_eq!(call["title"], "List the files");
    assert_eq!(call["command"], "ls -la");
    let refusal = harness
        .report(
            &session,
            json!([{
                "kind": "toolCall", "turn": 1, "toolCallID": "c2", "status": "completed",
                "toolKind": "execute", "command": ""
            }]),
        )
        .expect_err("an empty command is refused");
    assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS);
    let sessions = harness.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["pendingPermissions"], json!(["p1"]));
    assert_eq!(sessions[0]["activeTurn"], 1);
    assert_eq!(sessions[0]["agentSessionID"], "cli-123");

    let (refusal, logs) = capture::run(false, || {
        harness
            .report(
                &session,
                json!([{ "kind": "message", "turn": 2, "role": "assistant", "messageID": "m2", "text": "x" }]),
            )
            .expect_err("a later turn is refused")
    });
    assert_eq!(refusal.code, codes::HOST_PRECONDITION_FAILED);
    let rejected = logs
        .iter()
        .find(|log| log.event == "agent.report.rejected")
        .expect("the rejection is logged");
    assert_eq!(
        rejected.fields["code"],
        json!(codes::HOST_PRECONDITION_FAILED)
    );
    let refusal = harness
        .answer(
            AGENTS_REPORT,
            json!({ "session": session, "events": [{ "kind": "notice", "level": "info", "text": "x" }], "extra": 1 }),
        )
        .expect_err("an unknown field is refused");
    assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS);
    let refusal = harness
        .report(&session, json!([{ "kind": "unknown" }]))
        .expect_err("an unknown event is refused");
    assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS);
    let refusal = harness
        .answer_as(
            "backend-2",
            PLUGIN,
            AGENTS_REPORT,
            json!({ "session": session, "events": [{ "kind": "notice", "level": "info", "text": "x" }] }),
        )
        .expect_err("only the session's backend reports");
    assert_eq!(refusal.code, codes::HOST_NOT_FOUND);
    // Nothing of a refused report was applied.
    assert_eq!(harness.sessions()[0]["activeTurn"], 1);

    // The user answers the permission request with one of its options.
    let answer = |option: &str| json!({ "session": session, "permission": "p1", "option": option });
    assert_eq!(
        harness.refused("agents.respondPermission", answer("maybe")),
        "agents.unknownPermissionOption"
    );
    assert_eq!(
        harness.run("agents.respondPermission", answer("allow")),
        json!({ "turn": 1 })
    );
    assert_eq!(
        harness
            .link
            .await_notice(AGENTS_DID_DECIDE_PERMISSION, |_| true),
        json!({ "session": session, "turn": 1, "permission": "p1", "option": "allow" })
    );
    assert_eq!(
        harness.next_event(&session, "permissionDecided")["option"],
        "allow"
    );
    assert_eq!(
        harness.refused("agents.respondPermission", answer("allow")),
        "agents.permissionNotPending"
    );

    // Cancelling asks the backend; the backend ends the turn.
    assert_eq!(
        harness.run("agents.cancel", json!({ "session": session })),
        json!({ "turn": 1 })
    );
    assert_eq!(
        harness.link.await_notice(AGENTS_DID_CANCEL, |_| true),
        json!({ "session": session, "turn": 1 })
    );
    harness
        .report(
            &session,
            json!([
                { "kind": "usage", "turn": 1, "model": "sample-model", "tokens": { "input": 10, "output": 2 } },
                { "kind": "rateLimits", "windows": [{ "id": "5h", "usedPercent": 25.0 }], "plan": "pro" },
                { "kind": "turnEnded", "turn": 1, "reason": "cancelled" }
            ]),
        )
        .expect("the turn ends");
    assert_eq!(
        harness.next_event(&session, "turnEnded")["reason"],
        "cancelled"
    );
    assert_eq!(
        harness.refused("agents.cancel", json!({ "session": session })),
        "agents.noTurnInProgress"
    );
    assert_eq!(
        harness.run(
            "agents.prompt",
            json!({ "session": session, "text": "Next" })
        ),
        json!({ "turn": 2 })
    );

    // The latest rate limits are kept for the usage views.
    let stats = harness.run("agentSessions.stats", json!({ "groupBy": "agent" }));
    let limits = stats["rateLimits"].as_array().expect("rate limits");
    assert_eq!(limits.len(), 1);
    assert_eq!(limits[0]["pluginID"], PLUGIN);
    assert_eq!(limits[0]["windows"][0]["usedPercent"], 25.0);
    assert!(harness
        .dir
        .path()
        .join("cache")
        .join("rate-limits.json")
        .is_file());

    // The CLI exits by itself.
    server.exit(Some(0));
    assert_eq!(
        harness.link.await_notice(AGENTS_DID_EXIT, |_| true),
        json!({ "session": session, "exitCode": 0 })
    );
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "exited");
    assert_eq!(exited["exitCode"], 0);
    assert!(harness.sessions().is_empty());
    assert_eq!(
        harness.refused(
            "agents.prompt",
            json!({ "session": session, "text": "Late" })
        ),
        "agents.unknownSession"
    );
    let refusal = harness
        .answer(AGENTS_WRITE, json!({ "session": session, "lines": ["x"] }))
        .expect_err("an ended session takes no input");
    assert_eq!(refusal.code, codes::HOST_NOT_FOUND);

    // Lithe's logs carry IDs and codes, never what flowed through the session.
    for log in &logs {
        let text = serde_json::to_string(&log.fields).unwrap();
        assert!(!text.contains("cli-123") && !text.contains("private build"));
    }
}

#[test]
fn a_prompt_the_backend_does_not_take_ends_its_turn() {
    let mut harness = Harness::new("prompt-refused", ALL_GRANTS);
    let session = harness.start();
    harness.link.refuse(Some(AGENTS_DID_PROMPT));
    assert_eq!(
        harness.refused(
            "agents.prompt",
            json!({ "session": session, "text": "Hello" })
        ),
        "agents.backendUnavailable"
    );
    let ended = harness.next_event(&session, "turnEnded");
    assert_eq!(
        ended,
        json!({ "kind": "turnEnded", "turn": 1, "reason": "failed" })
    );
    assert!(harness.sessions()[0].get("activeTurn").is_none());
    harness.link.refuse(None);
    assert_eq!(
        harness.run(
            "agents.prompt",
            json!({ "session": session, "text": "Hello" })
        ),
        json!({ "turn": 2 })
    );
}

#[test]
fn a_prompt_carries_attachments_as_images_or_file_links() {
    let harness = Harness::new("prompt-attachments", ALL_GRANTS);
    let session = harness.start();
    let write = |name: &str, bytes: &[u8]| {
        let path = harness.dir.path().join(name);
        fs::write(&path, bytes).expect("write an attachment");
        path
    };
    let png = write("my shot.png", b"\x89PNG\r\n\x1a\nrest");
    let jpeg = write("photo.jpg", &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10]);
    // The agent declares PNG and JPEG only, so a GIF goes as a link; a name
    // says nothing, the first bytes decide.
    let gif = write("loop.gif", b"GIF89a....");
    let named = write("notes.png", b"plain text");
    let empty = write("empty.png", b"");
    // No size limit: a large image is still an image.
    let large = write("large.png", b"\x89PNG\r\n\x1a\n");
    fs::OpenOptions::new()
        .write(true)
        .open(&large)
        .and_then(|file| file.set_len(64 * 1024 * 1024))
        .expect("grow the large image");
    let folder = harness.dir.path().join("src");
    fs::create_dir(&folder).expect("create a folder");
    let prompt = |text: &str, paths: &[&Path]| {
        let attachments: Vec<Value> = paths
            .iter()
            .map(|path| json!({ "path": path_text(path) }))
            .collect();
        json!({ "session": session, "text": text, "attachments": attachments })
    };

    let relative =
        json!({ "session": session, "text": "Look", "attachments": [{ "path": "shot.png" }] });
    assert_eq!(
        harness.refused("agents.prompt", relative),
        "agents.invalidAttachment"
    );
    let missing = harness.dir.path().join("missing.png");
    assert_eq!(
        harness.refused("agents.prompt", prompt("Look", &[&missing])),
        "agents.invalidAttachment"
    );
    assert_eq!(
        harness.refused("agents.prompt", prompt("Look", &[png.as_path(); 65])),
        "agents.tooManyAttachments"
    );
    assert_eq!(
        harness.refused("agents.prompt", prompt(" ", &[])),
        "agents.invalidPrompt"
    );
    // No refusal started a turn.
    assert!(harness.sessions()[0].get("activeTurn").is_none());

    // Attachments may go without text, in the user's order.
    assert_eq!(
        harness.run(
            "agents.prompt",
            prompt("", &[&png, &jpeg, &gif, &named, &empty, &large, &folder])
        ),
        json!({ "turn": 1 })
    );
    let file = |path: &Path, name: &str| {
        json!({
            "type": "file",
            "path": path_text(path),
            "name": name,
            "uri": url::Url::from_file_path(path).expect("a file URI").as_str(),
        })
    };
    let image = |path: &Path, name: &str, mime_type: &str| {
        let mut described = file(path, name);
        described["type"] = json!("image");
        described["mimeType"] = json!(mime_type);
        described
    };
    let notice = harness.link.await_notice(AGENTS_DID_PROMPT, |_| true);
    assert_eq!(
        notice,
        json!({
            "session": session,
            "turn": 1,
            "text": "",
            "attachments": [
                image(&png, "my shot.png", "image/png"),
                image(&jpeg, "photo.jpg", "image/jpeg"),
                file(&gif, "loop.gif"),
                file(&named, "notes.png"),
                file(&empty, "empty.png"),
                image(&large, "large.png", "image/png"),
                {
                    "type": "file",
                    "path": path_text(&folder),
                    "name": "src",
                    "uri": url::Url::from_directory_path(&folder).expect("a folder URI").as_str(),
                },
            ]
        })
    );
    // The URI escapes the name the way a file link needs; a folder ends in a slash.
    let attachments = notice["attachments"].as_array().expect("attachments");
    assert!(attachments[0]["uri"]
        .as_str()
        .is_some_and(|uri| uri.starts_with("file:///") && uri.ends_with("/my%20shot.png")));
    assert!(attachments[6]["uri"]
        .as_str()
        .is_some_and(|uri| uri.ends_with("/src/")));
}

#[test]
fn session_settings_are_checked_and_reach_the_backend() {
    let mut harness = Harness::new("settings", ALL_GRANTS);
    let session = harness.start();
    let set =
        |option: &str, value: &str| json!({ "session": session, "option": option, "value": value });
    // Nothing is offered before the backend reports its settings.
    assert_eq!(
        harness.refused("agents.setConfigOption", set("model", "fast")),
        "agents.unknownConfigOption"
    );

    let settings = json!({
        "kind": "configOptions",
        "configOptions": [
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "currentValue": "fast",
                "options": [
                    { "value": "fast", "name": "Fast" },
                    { "value": "deep", "name": "Deep", "description": "Slower, more careful" }
                ]
            },
            {
                "id": "effort",
                "name": "Reasoning",
                "category": "thoughtLevel",
                "currentValue": "medium",
                "options": [
                    { "value": "low", "name": "Low" },
                    { "value": "medium", "name": "Medium" },
                    { "value": "high", "name": "High" }
                ]
            }
        ]
    });
    harness
        .report(&session, json!([settings.clone()]))
        .expect("settings are not bound to a turn");
    assert_eq!(harness.next_event(&session, "configOptions"), settings);

    assert_eq!(
        harness.refused("agents.setConfigOption", set("mode", "plan")),
        "agents.unknownConfigOption"
    );
    assert_eq!(
        harness.refused("agents.setConfigOption", set("effort", "max")),
        "agents.unknownConfigValue"
    );
    assert_eq!(
        harness.run("agents.setConfigOption", set("effort", "high")),
        json!({})
    );
    assert_eq!(
        harness
            .link
            .await_notice(AGENTS_DID_SET_CONFIG_OPTION, |_| true),
        json!({ "session": session, "option": "effort", "value": "high" })
    );

    // A setting may change while a turn runs; the backend decides when the
    // agent takes it.
    assert_eq!(
        harness.run("agents.prompt", json!({ "session": session, "text": "Hi" })),
        json!({ "turn": 1 })
    );
    assert_eq!(
        harness.run("agents.setConfigOption", set("model", "deep")),
        json!({})
    );

    // Each report replaces the settings; an empty list withdraws them.
    harness
        .report(
            &session,
            json!([{ "kind": "configOptions", "configOptions": [] }]),
        )
        .expect("no settings");
    assert_eq!(
        harness.refused("agents.setConfigOption", set("model", "fast")),
        "agents.unknownConfigOption"
    );

    // Malformed settings are refused and leave the last ones in place.
    let option = |current: &str, values: Value| {
        json!([{
            "kind": "configOptions",
            "configOptions": [{ "id": "model", "name": "Model", "currentValue": current, "options": values }]
        }])
    };
    for bad in [
        option("other", json!([{ "value": "fast", "name": "Fast" }])),
        option("fast", json!([])),
        option(
            "fast",
            json!([{ "value": "fast", "name": "Fast" }, { "value": "fast", "name": "Again" }]),
        ),
        option("fast", json!([{ "value": "fast", "name": "" }])),
        json!([{
            "kind": "configOptions",
            "configOptions": [
                { "id": "model", "name": "Model", "currentValue": "fast", "options": [{ "value": "fast", "name": "Fast" }] },
                { "id": "model", "name": "Model", "currentValue": "fast", "options": [{ "value": "fast", "name": "Fast" }] }
            ]
        }]),
        json!([{
            "kind": "configOptions",
            "configOptions": [{ "id": "model", "name": "Model", "type": "select", "currentValue": "fast", "options": [{ "value": "fast", "name": "Fast" }] }]
        }]),
    ] {
        let refusal = harness
            .report(&session, bad)
            .expect_err("malformed settings");
        assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS);
    }
    assert_eq!(
        harness.refused("agents.setConfigOption", set("model", "fast")),
        "agents.unknownConfigOption"
    );

    // A backend that does not take the setting is reported.
    harness
        .report(
            &session,
            option("fast", json!([{ "value": "fast", "name": "Fast" }])),
        )
        .expect("settings again");
    harness.link.refuse(Some(AGENTS_DID_SET_CONFIG_OPTION));
    assert_eq!(
        harness.refused("agents.setConfigOption", set("model", "fast")),
        "agents.backendUnavailable"
    );
}

#[test]
fn only_a_user_request_prompts_or_answers_permissions() {
    let harness = Harness::new("background", ALL_GRANTS);
    let session = harness.start();
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    let prompt = harness.refused("agents.prompt", json!({ "session": session, "text": "Hi" }));
    let permission = harness.refused(
        "agents.respondPermission",
        json!({ "session": session, "permission": "p1", "option": "allow" }),
    );
    let setting = harness.refused(
        "agents.setConfigOption",
        json!({ "session": session, "option": "model", "value": "fast" }),
    );
    trace::replace(previous);
    assert_eq!(prompt, "agents.userActionRequired");
    assert_eq!(permission, "agents.userActionRequired");
    assert_eq!(setting, "agents.userActionRequired");
    assert!(harness.link.notices_of(AGENTS_DID_PROMPT).is_empty());
}

#[test]
fn an_agent_runs_at_most_four_sessions() {
    let harness = Harness::new("limit", ALL_GRANTS);
    let sessions: Vec<String> = (0..4).map(|_| harness.start()).collect();
    assert_eq!(sessions, ["agent-1", "agent-2", "agent-3", "agent-4"]);
    assert_eq!(
        harness.refused("agents.start", harness.start_payload()),
        "agents.tooManySessions"
    );
    assert_eq!(harness.link.launch_count(), 4);
}

#[test]
fn ending_a_backend_never_waits_for_its_agent_process() {
    use std::sync::mpsc::sync_channel;
    let mut harness = Harness::new("backend-stop-receipt", ALL_GRANTS);
    let (entered, killing) = sync_channel(1);
    let (release, gate) = sync_channel(1);
    *harness.link.launcher.terminate_gate.lock().unwrap() = Some((entered, gate));
    let session = harness.start();
    let host = Host(harness.runtime.clone());
    let (returned, done) = sync_channel(1);
    let worker = std::thread::spawn(move || {
        host.backend_ended(BACKEND);
        returned.send(()).unwrap();
    });
    killing.recv_timeout(WAIT).unwrap();
    let completed = done.recv_timeout(WAIT);
    release.send(()).unwrap();
    worker.join().unwrap();
    let event = harness.next_event(&session, "exited");
    assert_eq!(event["reason"], "backendEnded");
    completed.expect("the engine lock cannot wait for a CLI to terminate");
}

#[test]
fn backend_cleanup_is_independent_of_a_blocked_interaction() {
    use std::sync::mpsc::sync_channel;
    let mut harness = Harness::new("backend-held-interaction", ALL_GRANTS);
    let (entered, killing) = sync_channel(1);
    let (release, gate) = sync_channel(1);
    *harness.link.launcher.terminate_gate.lock().unwrap() = Some((entered, gate));
    let session = harness.start();
    let (writing, blocked) = sync_channel(1);
    let (resume, wait) = sync_channel(1);
    *harness.link.notify_gate.lock().unwrap() = Some((writing, wait));
    let owner = harness.runtime.live.session(&session).unwrap();
    let (ack, delivered) = sync_channel(1);
    crate::interaction::send(
        &owner,
        crate::interaction::Delivery::Notify {
            method: AGENTS_DID_CANCEL,
            params: json!({"session":session}),
            input: None,
            question: None,
            ack: Some(ack),
        },
    )
    .unwrap();
    blocked
        .recv_timeout(WAIT)
        .expect("the interaction worker entered a write");
    // Shutdown may occur when no new thread can be created.
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-backend-end"));
    harness.host.backend_ended(BACKEND);
    harness.host.backend_ended(BACKEND);
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    let terminated = killing.recv_timeout(WAIT);
    release.send(()).unwrap();
    resume.send(()).unwrap();
    assert!(delivered.recv_timeout(WAIT).unwrap());
    assert_eq!(
        harness.next_event(&session, "exited")["reason"],
        "backendEnded"
    );
    terminated.expect("the interaction did not delay the CLI kill");
}

#[test]
fn backend_cleanup_still_runs_when_shutdown_cannot_start_threads() {
    let mut harness = Harness::new("backend-worker-refused", ALL_GRANTS);
    let session = harness.start();
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-backend-end"));
    harness.host.backend_ended(BACKEND);
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    assert_eq!(
        harness.next_event(&session, "exited")["reason"],
        "backendEnded"
    );
}

#[test]
fn backend_cleanup_is_reserved_before_the_cli_can_start() {
    let harness = Harness::new("backend-reservation", ALL_GRANTS);
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-backend-end"));
    let result = crate::live::start(&harness.runtime, harness.start_payload());
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    assert_eq!(
        result.unwrap_err().details.as_deref(),
        Some("agents.processStartFailed")
    );
    assert_eq!(harness.link.launch_count(), 0);
    assert!(harness.sessions().is_empty());
    assert_eq!(harness.start(), "agent-1");
}

#[test]
fn backend_cleanup_drains_the_last_diagnostic_despite_an_inherited_writer() {
    use std::sync::mpsc::sync_channel;
    let mut harness = Harness::new("backend-diagnostic", ALL_GRANTS);
    let (entered, killing) = sync_channel(1);
    let (release, gate) = sync_channel(1);
    *harness.link.launcher.terminate_gate.lock().unwrap() = Some((entered, gate));
    let (started, reading) = sync_channel(1);
    *harness.link.launcher.diagnostic.lock().unwrap() = Some(started);
    let session = harness.start();
    reading.recv_timeout(WAIT).unwrap();
    harness.host.backend_ended(BACKEND);
    killing.recv_timeout(WAIT).unwrap();
    release.send(()).unwrap();
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "backendEnded");
    assert_eq!(exited["stderrTail"], "final diagnostic");
}

#[test]
fn graceful_close_delivers_queued_output_before_notifying_exit() {
    use std::sync::mpsc::sync_channel;
    let mut harness = Harness::new("close-queued", ALL_GRANTS);
    let session = harness.start();
    let server = harness.link.server(0);
    let (writing, blocked) = sync_channel(1);
    let (resume, wait) = sync_channel(1);
    *harness.link.notify_gate.lock().unwrap() = Some((writing, wait));
    server.send_raw(b"first\n");
    blocked.recv_timeout(WAIT).unwrap();
    harness.run("agents.close", json!({"session":session}));
    assert!(server.input_was_closed());
    server.send_raw(b"final\n");
    server.exit(Some(0));
    resume.send(()).unwrap();
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["exitCode"], 0);
    assert_eq!(harness.link.await_output(&session, 2), ["first", "final"]);
    let notices = harness.link.notices.lock().unwrap();
    assert_eq!(notices.last().unwrap().method, AGENTS_DID_EXIT);
}

#[test]
fn inherited_output_is_interrupted_after_a_graceful_close() {
    use std::sync::mpsc::sync_channel;
    let mut harness = Harness::new("inherited-close", ALL_GRANTS);
    let (entered, killing) = sync_channel(1);
    let (_release, gate) = sync_channel(1);
    harness
        .link
        .launcher
        .exited_on_eof
        .store(true, Ordering::Release);
    *harness.link.launcher.terminate_gate.lock().unwrap() = Some((entered, gate));
    let session = harness.start();
    harness.run("agents.close", json!({ "session": session }));
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "closed");
    assert_eq!(exited["exitCode"], 0);
    assert!(killing.try_recv().is_err(), "the root already exited");
    assert!(harness.sessions().is_empty());
}

#[test]
fn inherited_output_is_interrupted_when_the_grant_is_withdrawn() {
    use std::sync::mpsc::sync_channel;
    let mut harness = Harness::new("inherited-revoke", ALL_GRANTS);
    let (entered, killing) = sync_channel(1);
    let (release, gate) = sync_channel(1);
    *harness.link.launcher.terminate_gate.lock().unwrap() = Some((entered, gate));
    let session = harness.start();
    release.send(()).unwrap();
    harness.grant(&["agents.sessions.read", "backend.launch"]);
    killing.recv_timeout(WAIT).unwrap();
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "closed");
    assert!(harness.sessions().is_empty());
}

#[test]
fn inherited_output_close_and_backend_shutdown_share_one_kill() {
    use std::sync::mpsc::sync_channel;
    let mut harness = Harness::new("inherited-double", ALL_GRANTS);
    let (entered, killing) = sync_channel(1);
    let (release, gate) = sync_channel(1);
    *harness.link.launcher.terminate_gate.lock().unwrap() = Some((entered, gate));
    let session = harness.start();
    harness.run("agents.close", json!({ "session": session }));
    harness.host.backend_ended(BACKEND);
    killing.recv_timeout(WAIT).unwrap();
    harness.host.backend_ended(BACKEND);
    release.send(()).unwrap();
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "closed");
    assert!(killing.try_recv().is_err());
    assert!(harness.sessions().is_empty());
}

#[test]
fn a_backend_that_ends_takes_its_sessions_with_it() {
    let mut harness = Harness::new("backend-ended", ALL_GRANTS);
    let session = harness.start();
    harness.host.backend_ended("backend-2");
    assert_eq!(harness.sessions().len(), 1);
    harness.host.backend_ended(BACKEND);
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "backendEnded");
    // The backend is gone, so it is not told.
    assert!(harness.link.notices_of(AGENTS_DID_EXIT).is_empty());
    assert!(harness.sessions().is_empty());
}

#[test]
fn closing_ends_input_and_withdrawing_the_grant_ends_sessions() {
    let mut harness = Harness::new("close", ALL_GRANTS);
    let first = harness.start();
    let second = harness.start();

    assert_eq!(
        harness.run("agents.close", json!({ "session": first })),
        json!({})
    );
    let server = harness.link.server(0);
    assert!(server.input_was_closed());
    server.exit(Some(0));
    let exited = harness.next_event(&first, "exited");
    assert_eq!(exited["reason"], "closed");
    assert_eq!(exited["exitCode"], 0);

    harness.grant(&["agents.sessions.read", "backend.launch"]);
    let exited = harness.next_event(&second, "exited");
    assert_eq!(exited["reason"], "closed");
    assert_eq!(
        harness
            .link
            .await_notice(AGENTS_DID_EXIT, |params| params["session"] == second)["session"],
        json!(second)
    );
    assert!(harness.sessions().is_empty());
    assert_eq!(
        harness.refused("agents.close", json!({ "session": first })),
        "agents.unknownSession"
    );
}

#[test]
fn output_the_backend_cannot_take_ends_the_session() {
    let mut harness = Harness::new("output-refused", ALL_GRANTS);
    let session = harness.start();
    harness.link.refuse(Some(AGENTS_DID_OUTPUT));
    harness.link.server(0).send_raw(b"{\"a\":1}\n");
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "failed");
    assert_eq!(
        harness.link.await_notice(AGENTS_DID_EXIT, |_| true)["session"],
        json!(session)
    );
}

#[test]
fn a_session_whose_output_thread_cannot_start_ends_as_failed() {
    let mut harness = Harness::new("output-thread-refused", ALL_GRANTS);
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-output"));
    let session = harness.start();
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    harness.next_event(&session, "started");
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "failed");
    assert!(harness.sessions().is_empty());
    assert_eq!(
        harness.link.await_notice(AGENTS_DID_EXIT, |_| true)["session"],
        json!(session)
    );
}

#[test]
fn a_session_whose_error_reader_cannot_start_ends_as_failed() {
    let mut harness = Harness::new("errors-thread-refused", ALL_GRANTS);
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-errors"));
    let session = harness.start();
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    let exited = harness.next_event(&session, "exited");
    assert_eq!(exited["reason"], "failed");
    assert!(harness.sessions().is_empty());
}

#[test]
fn a_backend_that_stops_while_the_session_starts_ends_the_cli() {
    let harness = Harness::new("start-refused", ALL_GRANTS);
    harness.link.refuse(Some(AGENTS_DID_START));
    let (refused, logs) = capture::run(false, || {
        harness.refused("agents.start", harness.start_payload())
    });
    assert_eq!(refused, "agents.backendUnavailable");
    assert_eq!(harness.link.launch_count(), 1);
    assert!(harness.link.server(0).input_was_closed());
    assert!(harness.sessions().is_empty());
    // The CLI exited, so nothing is left to report.
    assert!(!logs
        .iter()
        .any(|log| log.event == "agent.session.cleanup_failed"));
}

#[test]
fn a_cli_a_refused_start_cannot_stop_is_logged() {
    let harness = Harness::new("start-cleanup", ALL_GRANTS);
    harness.link.refuse(Some(AGENTS_DID_START));
    harness
        .link
        .launcher
        .cleanup_blocked
        .store(true, Ordering::Release);
    let (refused, logs) = capture::run(false, || {
        harness.refused("agents.start", harness.start_payload())
    });
    assert_eq!(refused, "agents.backendUnavailable");
    let cleanup = logs
        .iter()
        .find(|log| log.event == "agent.session.cleanup_failed")
        .expect("the CLI left running is logged");
    assert_eq!(cleanup.fields["plugin"], PLUGIN);
    assert_eq!(cleanup.fields["agent"], AGENT);
    assert_eq!(cleanup.fields["session"], "agent-1");
    assert_eq!(cleanup.fields["error_code"], "process_failed");
    assert_eq!(cleanup.fields["error_domain"], "core");
    // The start's own failure is still logged once, with its reason.
    let failed: Vec<_> = logs
        .iter()
        .filter(|log| log.event == "agent.session.start_failed")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].fields["reason"], "agents.backendUnavailable");
}

#[test]
fn a_cli_an_ended_session_cannot_stop_is_logged() {
    let harness = Harness::new("exit-cleanup", ALL_GRANTS);
    harness
        .link
        .launcher
        .cleanup_blocked
        .store(true, Ordering::Release);
    // Without its output thread the session ends while it starts, on this
    // thread, where its logs can be captured.
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-output"));
    let (session, logs) = capture::run(false, || harness.start());
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    assert!(harness.sessions().is_empty());
    let cleanup = logs
        .iter()
        .find(|log| log.event == "agent.session.cleanup_failed")
        .expect("the CLI left running is logged");
    assert_eq!(cleanup.fields["plugin"], PLUGIN);
    assert_eq!(cleanup.fields["agent"], AGENT);
    assert_eq!(cleanup.fields["session"], json!(session));
    assert_eq!(cleanup.fields["error_code"], "process_failed");
    let finished = logs
        .iter()
        .find(|log| log.event == "agent.session.finished")
        .expect("the session's end is logged");
    assert_eq!(finished.fields["reason"], "failed");
}

#[test]
fn an_exit_the_backend_cannot_take_is_logged() {
    let harness = Harness::new("exit-refused", ALL_GRANTS);
    harness.link.refuse(Some(AGENTS_DID_EXIT));
    // Without its output thread the session ends while it starts, on this
    // thread, where its logs can be captured.
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-output"));
    let (session, logs) = capture::run(false, || harness.start());
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    assert!(harness.sessions().is_empty());
    let failure = logs
        .iter()
        .find(|log| log.event == "agent.interaction.failed")
        .expect("the exit the backend missed is logged");
    assert_eq!(failure.fields["session"], json!(session));
    assert_eq!(failure.fields["method"], AGENTS_DID_EXIT);
    assert_eq!(failure.fields["code"], "agents.backendUnavailable");
}

#[test]
fn an_exit_a_stopping_backend_cannot_take_is_not_a_failure() {
    let harness = Harness::new("exit-backend-stopping", ALL_GRANTS);
    // The host closes a project's sessions and then stops its plugin
    // servers, so the backend may stop before the exit reaches it.
    harness.link.refuse(Some(AGENTS_DID_EXIT));
    harness.link.stopping.store(true, Ordering::Release);
    // Without its output thread the session ends while it starts, on this
    // thread, where its logs can be captured.
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().push("agent-output"));
    let (session, logs) = capture::run(false, || harness.start());
    crate::live::REFUSED_THREADS.with(|refused| refused.borrow_mut().clear());
    assert!(harness.sessions().is_empty());
    assert!(
        !logs
            .iter()
            .any(|log| log.event == "agent.interaction.failed"),
        "a stopping backend holds no session to fix"
    );
    let finished = logs
        .iter()
        .find(|log| log.event == "agent.session.finished")
        .expect("the session's end is logged");
    assert_eq!(finished.fields["session"], json!(session));
}

#[test]
fn rate_limits_that_cannot_be_saved_are_logged_and_still_served() {
    let harness = Harness::new("rate-unsaved", ALL_GRANTS);
    let session = harness.start();
    // A directory where the file goes makes putting the new file in place fail.
    let taken = harness.dir.path().join("cache").join("rate-limits.json");
    fs::create_dir_all(taken.join("taken")).unwrap();
    let (reported, logs) = capture::run(false, || {
        harness.report(
            &session,
            json!([{ "kind": "rateLimits", "windows": [{ "id": "5h", "usedPercent": 25.0 }] }]),
        )
    });
    reported.expect("the report is taken");
    let failure = logs
        .iter()
        .find(|log| log.event == "agent.records.rate_limits_save_failed")
        .expect("the lost save is logged");
    assert_eq!(failure.fields["stage"], "rename");
    assert_eq!(failure.fields["error_domain"], "io");
    let stats = harness.run("agentSessions.stats", json!({ "groupBy": "agent" }));
    assert_eq!(stats["rateLimits"][0]["windows"][0]["usedPercent"], 25.0);
}

fn write_session_file(harness: &Harness, now: i64) -> PathBuf {
    let directory = harness
        .dir
        .path()
        .join("home")
        .join(".sample")
        .join("sessions")
        .join("project");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("s1.jsonl");
    let lines = [
        json!({ "type": "session", "id": "s1", "cwd": "/work/project", "at": now }),
        json!({ "type": "user", "session": "s1", "text": "hello from the user", "at": now }),
        json!({ "type": "call", "session": "s1", "key": "c1", "model": "sample-model", "input": 100, "output": 300, "first": 500, "duration": 2500, "at": now }),
        json!({ "type": "limits", "at": now, "used": 40.0 }),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn records_list_filters_under_directories_counts_and_describes_activity() {
    let harness = Harness::new("records-list", ALL_GRANTS);
    let now = crate::now_ms();
    write_session_file(&harness, now);
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );

    let answer = harness.run(
        "agentSessions.list",
        json!({ "cwdUnder": ["/work/"], "order": "started", "counts": true, "limit": 1 }),
    );
    assert_eq!(answer["total"], 1, "{answer}");
    assert_eq!(answer["groupsTruncated"], false, "{answer}");
    assert_eq!(
        answer["groups"],
        json!([{ "cwd": "/work/project", "count": 1, "updatedAtMs": now }])
    );
    let session = &answer["sessions"][0];
    assert_eq!(session["messageCount"], 1, "{answer}");
    assert_eq!(session["subagentCount"], 0, "{answer}");
    assert_eq!(session["model"], "sample-model", "{answer}");
    // The last message's range reads back the message itself.
    let read = harness.run(
        "agentSessions.read",
        json!({ "agent": AGENT_KEY, "path": session["path"], "range": session["lastMessageRange"] }),
    );
    assert_eq!(read["messages"][0]["text"], "hello from the user", "{read}");

    // Without `counts` the answer keeps its old shape; a directory that holds
    // none of the sessions lists none and counts none.
    let plain = harness.run("agentSessions.list", json!({}));
    assert!(plain.get("total").is_none(), "{plain}");
    let elsewhere = harness.run(
        "agentSessions.list",
        json!({ "cwdUnder": ["/work/project-two"], "counts": true }),
    );
    assert_eq!(
        (elsewhere["sessions"].clone(), elsewhere["total"].clone()),
        (json!([]), json!(0))
    );

    for payload in [
        json!({ "cwdUnder": [""] }),
        json!({ "cwdUnder": ["/work\nproject"] }),
        json!({ "cwdUnder": ["/w".repeat(2_049)] }),
        json!({ "cwdUnder": vec!["/work"; 65] }),
        json!({ "order": "title" }),
    ] {
        assert_eq!(
            harness.refused("agentSessions.list", payload),
            "agents.invalidPayload"
        );
    }
}

#[test]
fn records_sync_list_search_read_and_sum_through_the_plugin() {
    let harness = Harness::new("records", ALL_GRANTS);
    let now = crate::now_ms();
    let file = write_session_file(&harness, now);

    let report = harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    assert_eq!(report["filesRead"], 1, "{report}");
    assert_eq!(report["filesFailed"], 0, "{report}");
    let scans = harness.link.calls_of("sessions.scan");
    assert_eq!(scans.len(), 1);
    assert_eq!(scans[0]["agentID"], AGENT);
    assert_eq!(scans[0]["sourceID"], "projects");
    assert_eq!(scans[0]["path"], path_text(&file));
    assert_eq!(scans[0]["lines"].as_array().map(Vec::len), Some(4));
    assert_eq!(scans[0]["lines"][0]["offset"], 0);
    let again = harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    assert_eq!(again["filesUnchanged"], 1, "{again}");

    let sessions = harness.run("agentSessions.list", json!({ "titles": true }))["sessions"].clone();
    assert_eq!(sessions.as_array().map(Vec::len), Some(1), "{sessions}");
    assert_eq!(sessions[0]["sessionID"], "s1");
    assert_eq!(sessions[0]["pluginID"], PLUGIN);
    assert_eq!(sessions[0]["agentID"], AGENT);
    assert_eq!(sessions[0]["cwd"], "/work/project");
    assert_eq!(sessions[0]["title"], "hello from the user");
    let reads = harness.link.calls_of("sessions.read");
    assert_eq!(reads[0]["mode"], "titles");

    let hits = harness.run("agentSessions.search", json!({ "text": "hello" }))["hits"].clone();
    assert_eq!(hits.as_array().map(Vec::len), Some(1), "{hits}");
    assert_eq!(hits[0]["sessionID"], "s1");
    let read = harness.run(
        "agentSessions.read",
        json!({ "agent": AGENT_KEY, "path": hits[0]["path"], "range": hits[0]["range"] }),
    );
    assert_eq!(
        read,
        json!({
            "changed": false,
            "messages": [{ "role": "user", "text": "hello from the user" }],
            "end": hits[0]["range"]["end"],
        })
    );

    // The list gives how much of the file the cache has read and finds one
    // session by its ID, so a viewer can page through a whole record.
    let size = fs::metadata(&file).unwrap().len();
    assert_eq!(sessions[0]["readBytes"], size, "{sessions}");
    let found = harness.run("agentSessions.list", json!({ "sessionID": "s1" }))["sessions"].clone();
    assert_eq!(found.as_array().map(Vec::len), Some(1), "{found}");
    let none = harness.run("agentSessions.list", json!({ "sessionID": "s9" }))["sessions"].clone();
    assert_eq!(none.as_array().map(Vec::len), Some(0), "{none}");
    let whole = harness.run(
        "agentSessions.read",
        json!({ "agent": AGENT_KEY, "path": path_text(&file), "range": { "start": 0, "end": size } }),
    );
    assert_eq!(whole["end"], size, "{whole}");
    assert_eq!(
        whole["messages"].as_array().map(Vec::len),
        Some(1),
        "{whole}"
    );
    // A page that ends inside a line stops at the line before it, and the
    // plugin never sees the cut line.
    let text = fs::read_to_string(&file).unwrap();
    let second = text.find('\n').unwrap() as u64 + 1;
    let third = second + text[second as usize..].find('\n').unwrap() as u64 + 1;
    let page = harness.run(
        "agentSessions.read",
        json!({ "agent": AGENT_KEY, "path": path_text(&file), "range": { "start": 0, "end": third + 5 } }),
    );
    assert_eq!(page["end"], third, "{page}");
    assert_eq!(page["messages"].as_array().map(Vec::len), Some(1), "{page}");
    let last = harness
        .link
        .calls_of("sessions.read")
        .last()
        .cloned()
        .unwrap();
    let sent = last["items"][0]["lines"].as_array().map(Vec::len);
    assert_eq!(sent, Some(2), "{last}");
    let calls = harness.link.calls_of("sessions.read").len();
    let inside = harness.run(
        "agentSessions.read",
        json!({ "agent": AGENT_KEY, "path": path_text(&file), "range": { "start": second + 1, "end": second + 5 } }),
    );
    let expected = json!({ "changed": false, "messages": [], "end": second + 1 });
    assert_eq!(inside, expected);
    assert_eq!(harness.link.calls_of("sessions.read").len(), calls);
    assert_eq!(
        harness.refused(
            "agentSessions.read",
            json!({ "agent": AGENT_KEY, "path": "/etc/hosts", "range": { "start": 0, "end": 1 } }),
        ),
        "agentSessions.outsideSources"
    );

    let stats = harness.run("agentSessions.stats", json!({ "groupBy": "model" }));
    assert_eq!(stats["summaries"][0]["calls"], 1, "{stats}");
    assert_eq!(stats["summaries"][0]["tokens"]["input"], 100, "{stats}");
    // 300 output tokens in the 2 seconds after the first token.
    let speed = json!([{ "model": "sample-model", "calls": 1, "medianTokensPerSecond": 150.0, "lowerBound": false }]);
    assert_eq!(stats["speeds"], speed, "{stats}");
    assert_eq!(
        stats["rateLimits"][0]["windows"][0]["usedPercent"], 40.0,
        "{stats}"
    );
    assert_eq!(stats["rateLimits"][0]["plan"], "pro");

    // The request table lists the same call with what Core derives from it.
    let calls = harness.run("agentSessions.calls", json!({ "limit": 50 }));
    assert_eq!(calls["total"], 1, "{calls}");
    let row = &calls["calls"][0];
    assert_eq!(row["agent"], AGENT_KEY, "{calls}");
    assert_eq!(row["agentID"], "sample", "{calls}");
    assert_eq!(row["call"]["tokens"]["input"], 100, "{calls}");
    assert_eq!(row["speed"]["kind"], "measured", "{calls}");
    assert_eq!(row["speed"]["tokensPerSecond"], 150.0, "{calls}");
    for (filter, total) in [
        (json!({ "limit": 1, "model": "sample-model" }), 1),
        (json!({ "limit": 1, "model": "other-model" }), 0),
        (json!({ "limit": 1, "failed": true }), 0),
        (json!({ "limit": 1, "failed": false }), 1),
        (json!({ "limit": 1, "offset": 1 }), 1),
    ] {
        let page = harness.run("agentSessions.calls", filter.clone());
        assert_eq!(page["total"], total, "{filter} {page}");
    }
    assert_eq!(
        harness.run("agentSessions.calls", json!({ "limit": 1, "offset": 1 }))["calls"],
        json!([])
    );
    for page in [
        json!({ "limit": 0 }),
        json!({ "limit": 501 }),
        json!({ "limit": 1, "offset": 50_001 }),
    ] {
        assert_eq!(
            harness.refused("agentSessions.calls", page),
            "agentSessions.invalidPage"
        );
    }

    // A plugin granted agents.usage.read sees totals, never what the
    // sessions hold.
    let usage = harness
        .answer(AGENTS_USAGE, json!({ "groupBy": "agent" }))
        .expect("usage");
    assert_eq!(usage["summaries"][0]["calls"], 1, "{usage}");
    assert_eq!(usage["speeds"], speed, "{usage}");
    let text = usage.to_string();
    for private in ["\"s1\"", "/work/project", "hello", "s1.jsonl"] {
        assert!(!text.contains(private), "usage carries {private}: {text}");
    }
    let refusal = harness
        .answer(AGENTS_USAGE, json!({ "groupBy": "session" }))
        .expect_err("plugins cannot sum by session");
    assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS);

    assert_eq!(
        harness.run(
            "agentSessions.forget",
            json!({ "pluginID": PLUGIN, "agentID": AGENT })
        ),
        json!({ "files": 1 })
    );
    assert_eq!(
        harness.run("agentSessions.list", json!({}))["sessions"],
        json!([])
    );
}

#[test]
fn hourly_stats_match_the_shared_desktop_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/ai/agent-usage-hours-v1.json"
    ))
    .expect("hourly stats fixture");
    let harness = Harness::new("hourly-stats", ALL_GRANTS);
    let at = fixture["callStartMs"].as_i64().expect("fixture call start");
    write_session_file(&harness, at);
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    for case in fixture["cases"].as_array().expect("hourly stats cases") {
        let mut query = case["query"].clone();
        let host = harness.run("agentSessions.stats", query.clone());
        let plugin = harness
            .answer(AGENTS_USAGE, query.clone())
            .expect("hourly usage");
        assert_eq!(host["summaries"], plugin["summaries"]);
        assert_eq!(host["summaries"][0]["key"], case["key"]);
        assert_eq!(host["summaries"][0]["tokens"]["input"], 100);
        query["sinceMs"] = json!(at - 1);
        query["untilMs"] = json!(at);
        assert_eq!(
            harness.run("agentSessions.stats", query)["summaries"],
            json!([])
        );
    }
    let bad = json!({"groupBy": "day", "hourAnchorMs": at});
    assert_eq!(
        harness.refused("agentSessions.stats", bad.clone()),
        "agentSessions.invalidGroup"
    );
    assert_eq!(
        harness
            .answer(AGENTS_USAGE, bad)
            .expect_err("anchor without hour")
            .code,
        codes::HOST_INVALID_PARAMS
    );
}

#[test]
fn stats_split_filter_and_detail_the_calls() {
    let harness = Harness::new("stats-split", ALL_GRANTS);
    write_session_file(&harness, crate::now_ms());
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );

    // A day split by model carries the split key and, on request, the group's
    // median speed and first-token average.
    let detailed = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "day", "splitBy": "model", "detail": true }),
    );
    let summary = &detailed["summaries"][0];
    assert_eq!(summary["calls"], 1, "{detailed}");
    assert_eq!(
        summary["split"],
        json!({ "kind": "model", "model": "sample-model" }),
        "{detailed}"
    );
    assert_eq!(
        summary["speed"],
        json!({ "calls": 1, "medianTokensPerSecond": 150.0, "lowerBound": false }),
        "{detailed}"
    );
    assert_eq!(
        summary["firstToken"],
        json!({ "calls": 1, "averageMs": 500.0 }),
        "{detailed}"
    );
    let plain = harness.run("agentSessions.stats", json!({ "groupBy": "day" }));
    assert!(plain["summaries"][0].get("split").is_none(), "{plain}");
    assert!(plain["summaries"][0].get("speed").is_none(), "{plain}");
    assert!(plain["summaries"][0].get("firstToken").is_none(), "{plain}");

    for (group, key) in [
        ("all", json!({ "kind": "all" })),
        ("provider", json!({ "kind": "provider" })),
        (
            "modelProvider",
            json!({ "kind": "modelProvider", "model": "sample-model" }),
        ),
    ] {
        let stats = harness.run("agentSessions.stats", json!({ "groupBy": group }));
        assert_eq!(stats["summaries"][0]["key"], key, "{stats}");
    }

    // Filters narrow what is summed and what the request table lists.
    for (filter, kept) in [
        (json!({ "models": ["sample-model"] }), 1),
        (json!({ "models": ["other-model"] }), 0),
        (json!({ "providers": [""] }), 1),
        (json!({ "providers": ["p1"] }), 0),
        (json!({ "failed": false }), 1),
        (json!({ "failed": true }), 0),
        (json!({ "search": "SAMPLE" }), 1),
        (json!({ "search": "sample nothing" }), 0),
        (json!({ "search": "/work/project" }), 1),
    ] {
        let mut stats_query = filter.clone();
        stats_query["groupBy"] = json!("all");
        let stats = harness.run("agentSessions.stats", stats_query);
        let counted = stats["summaries"][0]["calls"].as_u64().unwrap_or(0);
        assert_eq!(counted, kept, "stats {filter} {stats}");
        let mut calls_query = filter.clone();
        calls_query["limit"] = json!(10);
        let calls = harness.run("agentSessions.calls", calls_query);
        assert_eq!(calls["total"], kept, "calls {filter} {calls}");
    }
    let narrowed = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "model", "models": ["other-model"], "detail": true }),
    );
    assert_eq!(narrowed["summaries"], json!([]), "{narrowed}");
    assert_eq!(narrowed["speeds"], json!([]), "{narrowed}");

    for (query, code) in [
        (
            json!({ "groupBy": "day", "splitBy": "day" }),
            "agentSessions.invalidSplit",
        ),
        (
            json!({ "groupBy": "day", "search": "x".repeat(257) }),
            "agentSessions.invalidFilter",
        ),
        (
            json!({ "groupBy": "day", "models": vec!["m"; 65] }),
            "agentSessions.invalidFilter",
        ),
    ] {
        assert_eq!(harness.refused("agentSessions.stats", query.clone()), code);
    }
    assert_eq!(
        harness.refused(
            "agentSessions.calls",
            json!({ "limit": 1, "providers": vec!["p"; 65] })
        ),
        "agentSessions.invalidFilter"
    );

    // Plugins keep the grouping and the answer they had.
    for group in ["provider", "modelProvider", "all"] {
        let refusal = harness
            .answer(AGENTS_USAGE, json!({ "groupBy": group }))
            .expect_err("plugins cannot group by this");
        assert_eq!(refusal.code, codes::HOST_INVALID_PARAMS);
    }
    let usage = harness
        .answer(AGENTS_USAGE, json!({ "groupBy": "model" }))
        .expect("usage");
    assert!(usage["summaries"][0].get("speed").is_none(), "{usage}");
}

#[test]
fn rate_limits_survive_a_restart() {
    let dir;
    {
        let harness = Harness::new("rates", ALL_GRANTS);
        write_session_file(&harness, crate::now_ms());
        harness.run(
            "agentSessions.sync",
            json!({ "pluginID": PLUGIN, "agentID": AGENT }),
        );
        dir = harness.dir.path().join("cache");
        let restarted = Runtime::new(FakeLink::new());
        restarted
            .execute(
                "agents.configure",
                json!({ "plugins": [{ "manifest": manifest(), "grantedPermissions": ALL_GRANTS }] }),
            )
            .unwrap();
        restarted
            .execute(
                "agentSessions.configure",
                json!({
                    "cacheDirectory": path_text(&dir),
                    "userHome": path_text(&harness.dir.path().join("home")),
                }),
            )
            .unwrap();
        let stats = restarted
            .execute("agentSessions.stats", json!({ "groupBy": "day" }))
            .unwrap();
        assert_eq!(stats["rateLimits"][0]["windows"][0]["id"], "5h", "{stats}");
    }
    assert!(!dir.exists());
}

#[test]
fn records_stay_closed_without_the_read_grant() {
    let harness = Harness::new(
        "no-read",
        &["agents.native", "agents.run", "backend.launch"],
    );
    write_session_file(&harness, crate::now_ms());
    assert_eq!(
        harness.refused(
            "agentSessions.sync",
            json!({ "pluginID": PLUGIN, "agentID": AGENT })
        ),
        "agentSessions.readNotGranted"
    );
    assert_eq!(
        harness.run("agentSessions.list", json!({}))["sessions"],
        json!([])
    );
    assert_eq!(
        harness.run("agentSessions.search", json!({ "text": "hello" }))["hits"],
        json!([])
    );
    assert_eq!(
        harness.run("agentSessions.stats", json!({ "groupBy": "day" }))["summaries"],
        json!([])
    );
    assert_eq!(
        harness
            .answer(AGENTS_USAGE, json!({ "groupBy": "day" }))
            .expect("usage")["summaries"],
        json!([])
    );
    assert_eq!(
        harness.refused(
            "agentSessions.read",
            json!({ "agent": AGENT_KEY, "path": "/tmp/x", "range": { "start": 0, "end": 1 } }),
        ),
        "agentSessions.readNotGranted"
    );
    assert!(harness.link.calls_of("sessions.scan").is_empty());
}

#[test]
fn wait_events_says_when_events_were_dropped() {
    let harness = Harness::new("missed", ALL_GRANTS);
    for _ in 0..8200 {
        harness
            .runtime
            .live
            .queue
            .push("agent-0", json!({ "kind": "notice" }));
    }
    let batch = harness.run("agents.waitEvents", json!({ "after": 0, "limit": 10 }));
    assert_eq!(batch["missed"], true);
    assert_eq!(batch["events"].as_array().map(Vec::len), Some(10));
    let next = batch["next"].as_u64().unwrap();
    let batch = harness.run("agents.waitEvents", json!({ "after": next, "limit": 10 }));
    assert_eq!(batch["missed"], false);
    let caught_up = harness.run(
        "agents.waitEvents",
        json!({ "after": 8200, "timeoutMilliseconds": 0 }),
    );
    assert_eq!(caught_up["events"], json!([]));
    assert_eq!(caught_up["next"], 8200);
}

#[test]
fn event_replay_is_bounded_by_bytes_and_reports_an_oversized_gap() {
    let queue = crate::events::EventQueue::default();
    for _ in 0..20 {
        queue.push(
            "agent-0",
            json!({"kind":"notice", "text":"x".repeat(1024 * 1024)}),
        );
    }
    let batch = queue.wait(0, Duration::ZERO, 512);
    let bytes = serde_json::to_vec(&batch["events"]).unwrap().len();
    eprintln!("retained replay JSON: {bytes} bytes");
    assert!(bytes <= 16 * 1024 * 1024, "replay retained {bytes} bytes");
    assert_eq!(batch["missed"], true);
    queue.push(
        "agent-0",
        json!({"kind":"notice", "text":"x".repeat(17 * 1024 * 1024)}),
    );
    let gap = queue.wait(20, Duration::ZERO, 512);
    assert_eq!(gap["missed"], true);
    assert_eq!(gap["next"], 21);
}

#[test]
fn interaction_replay_keeps_one_current_snapshot_without_losing_queued_content() {
    let harness = Harness::new("snapshot-memory", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    for _ in 0..3 {
        harness.run(
            "agents.prompt",
            json!({"session":session,"mode":"queue","text":"x".repeat(128 * 1024)}),
        );
    }
    for _ in 0..64 {
        harness
            .report(
                &session,
                json!([{"kind":"interactionCapabilities","questions":true}]),
            )
            .unwrap();
    }
    let batch = harness.run("agents.waitEvents", json!({"limit":512}));
    let snapshots: Vec<_> = batch["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["event"]["kind"] == "interactionState")
        .collect();
    let bytes = serde_json::to_vec(&snapshots).unwrap().len();
    eprintln!(
        "retained interaction JSON: {bytes} bytes in {} snapshots",
        snapshots.len()
    );
    assert_eq!(
        snapshots.len(),
        1,
        "only the latest interaction is replayable"
    );
    assert_eq!(
        snapshots[0]["event"]["queue"],
        harness.sessions()[0]["interaction"]["queue"]
    );
    assert_eq!(
        batch["missed"], false,
        "superseding a snapshot loses no current state"
    );
}

#[test]
fn stopping_suppresses_late_questions_but_validates_the_report_and_allows_resume() {
    let harness = Harness::new("stop-question", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    harness.run(
        "agents.prompt",
        json!({"session":session,"mode":"queue","text":"next"}),
    );
    harness
        .report(
            &session,
            json!([{"kind":"interactionCapabilities","questions":true}]),
        )
        .unwrap();
    harness.run("agents.cancel", json!({"session":session}));
    let question = json!({"kind":"questionRequested","turn":1,"request":"late","questions":[
        {"id":"scope","title":"Scope","text":"Which scope?","allowText":true}
    ]});
    let ended = json!({"kind":"turnEnded","turn":1,"reason":"cancelled"});
    let mut foreign = question.clone();
    foreign["turn"] = json!(2);
    assert_eq!(
        harness
            .report(&session, json!([foreign, ended]))
            .unwrap_err()
            .code,
        codes::HOST_PRECONDITION_FAILED
    );
    let mut malformed = question.clone();
    malformed["questions"] = json!([]);
    assert_eq!(
        harness
            .report(&session, json!([malformed, ended]))
            .unwrap_err()
            .code,
        codes::HOST_INVALID_PARAMS
    );
    harness.report(&session, json!([question])).unwrap();
    assert_eq!(harness.sessions()[0]["interaction"]["questions"], json!([]));
    assert_eq!(
        harness.refused(
            "agents.respondQuestion",
            json!({"session":session,"request":"late","cancelled":true})
        ),
        "agents.questionNotPending"
    );
    harness
        .report(
            &session,
            json!([question, {"kind":"questionClosed","turn":1,"request":"late"}, ended]),
        )
        .unwrap();
    let state = &harness.sessions()[0]["interaction"];
    assert_eq!(state["activeTurn"], 0);
    assert_eq!(state["stopping"], false);
    assert_eq!(state["paused"], true);
    assert_eq!(state["questions"], json!([]));
    assert_eq!(state["answering"], json!([]));
    let batch = harness.run("agents.waitEvents", json!({}));
    assert!(!batch["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["event"]["kind"] == "questionRequested"));
    harness.run(
        "agents.updateQueue",
        json!({"session":session,"resume":true}),
    );
    harness
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["turn"] == 2 && p["text"] == "next");
}

#[test]
fn rejected_input_recovery_survives_eviction_lost_reads_exit_and_explicit_acknowledgement() {
    let harness = Harness::new("recovery-replay", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    harness
        .report(
            &session,
            json!([{"kind":"interactionCapabilities","steering":true}]),
        )
        .unwrap();
    let sent = harness.run("agents.prompt", json!({"session":session,"mode":"steer","expectedTurn":1,"text":"keep this original input"}));
    harness
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["input"] == sent["input"]);
    harness.report(&session, json!([{"kind":"inputResolved","turn":1,"input":sent["input"],"accepted":false,"code":"cancelled"}])).unwrap();
    let first = harness.run("agents.waitEvents", json!({}));
    let recovery = first["recoveries"][0].clone();
    let sequence = recovery["sequence"].as_u64().unwrap();
    assert_eq!(
        recovery["event"]["content"]["text"],
        "keep this original input"
    );
    // Another window's future probe neither consumes nor receives the draft.
    let probe = harness.run("agents.waitEvents", json!({"after":1_u64 << 53}));
    assert_eq!(probe["recoveries"], json!([]));
    harness.run("agents.close", json!({"session":session}));
    harness.link.server(0).exit(Some(0));
    assert!(harness.settle(), "closed synthetic CLI must end");
    for _ in 0..8200 {
        harness
            .runtime
            .live
            .queue
            .push("other-window", json!({"kind":"notice"}));
    }
    let batch = harness.run("agents.waitEvents", json!({"after":first["next"]}));
    assert_eq!(batch["missed"], true);
    assert!(!batch["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["sequence"] == sequence));
    assert_eq!(batch["recoveries"], json!([recovery]));
    // Losing an entire response cannot consume its one-shot recovery.
    assert_eq!(
        harness.run("agents.waitEvents", json!({"after":batch["next"]}))["recoveries"],
        batch["recoveries"]
    );
    let acknowledged = harness.run(
        "agents.waitEvents",
        json!({"after":batch["next"],"acknowledge":[sequence]}),
    );
    assert_eq!(acknowledged["recoveries"], json!([]));
}

#[test]
fn recovery_capacity_refuses_new_steering_before_delivery_until_a_draft_is_acknowledged() {
    let harness = Harness::new("recovery-limit", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    harness
        .report(
            &session,
            json!([{"kind":"interactionCapabilities","steering":true}]),
        )
        .unwrap();
    let queue = &harness.runtime.live.queue;
    for index in 0..64 {
        let input = crate::interaction::Input {
            id: format!("reserved-{index}"),
            references: vec![],
            text: "retained".into(),
            attachments: vec![],
            turn: 1,
        };
        assert!(queue.reserve_input("closed-session", &input));
        queue.push("closed-session", json!({"kind":"inputResolved","turn":1,"input":input.id,"accepted":false,"content":input}));
    }
    let request =
        json!({"session":session,"mode":"steer","expectedTurn":1,"text":"must remain in draft"});
    assert_eq!(
        harness.refused("agents.prompt", request.clone()),
        "agents.interactionBusy"
    );
    assert!(!harness
        .link
        .notices_of(AGENTS_DID_PROMPT)
        .iter()
        .any(|p| p["mode"] == "steer"));
    let batch = queue.wait(0, Duration::ZERO, 512);
    let sequence = batch["recoveries"][0]["sequence"].as_u64().unwrap();
    queue.acknowledge(&[sequence]);
    let sent = harness.run("agents.prompt", request);
    harness
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["input"] == sent["input"]);
    harness
        .report(
            &session,
            json!([{"kind":"inputResolved","turn":1,"input":sent["input"],"accepted":true}]),
        )
        .unwrap();
    // Successful input consumes no recovery capacity, even without host ack.
    assert!(queue.reserve_input(
        "closed-session",
        &crate::interaction::Input {
            id: "next".into(),
            references: vec![],
            text: "retained".into(),
            attachments: vec![],
            turn: 1
        }
    ));
    let invalid = harness
        .runtime
        .execute("agents.waitEvents", json!({"acknowledge":vec![0;513]}))
        .unwrap_err();
    assert!(matches!(invalid.code, ErrorCode::InvalidRequest));
}

#[test]
fn chunk_lines_keep_byte_offsets_and_text_lines_drop_line_breaks() {
    assert_eq!(
        crate::records::chunk_lines_for_test(10, b"a\r\nbb\nccc"),
        [
            json!({ "offset": 10, "length": 3, "text": "a" }),
            json!({ "offset": 13, "length": 3, "text": "bb" }),
            json!({ "offset": 16, "length": 3, "text": "ccc" }),
        ]
    );
    assert_eq!(crate::records::text_lines_for_test(b"a\r\nb\n"), ["a", "b"]);
    assert!(crate::records::text_lines_for_test(b"").is_empty());
}

mod composer;
mod files;
mod idle;
mod library;
mod providers;
mod sessions;
mod usage;
mod versions;

#[test]
fn turn_interaction_follows_the_shared_application_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/agents/turn-interaction-v1.json"
    ))
    .unwrap();
    let harness = Harness::new("interaction-fixture", ALL_GRANTS);
    let session = harness.start();
    let mut cursor = 0;
    for phase in fixture["phases"].as_array().unwrap() {
        for action in phase["actions"].as_array().unwrap() {
            if let Some(command) = action["command"].as_str() {
                let mut payload = action["payload"].clone();
                payload["session"] = json!(session);
                let result = harness.run(command, payload);
                if command == "agents.prompt" && action["payload"]["mode"] == "steer" {
                    harness
                        .link
                        .await_notice(AGENTS_DID_PROMPT, |p| p["input"] == result["input"]);
                }
            } else {
                harness.report(&session, action["report"].clone()).unwrap();
            }
        }
        let active = &phase["interaction"]["activeTurn"];
        if active.as_u64().unwrap() > 1 {
            harness
                .link
                .await_notice(AGENTS_DID_PROMPT, |p| &p["turn"] == active);
        }
        assert_eq!(harness.sessions()[0]["interaction"], phase["interaction"]);
        let batch = harness.run("agents.waitEvents", json!({"after":cursor}));
        cursor = batch["next"].as_u64().unwrap();
        let events: Vec<_> = batch["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| &entry["event"])
            .filter(|event| {
                matches!(
                    event["kind"].as_str(),
                    Some(
                        "turnStarted"
                            | "turnEnded"
                            | "promptDispatched"
                            | "promptRetracted"
                            | "inputResolved"
                            | "questionRequested"
                            | "questionAnswered"
                    )
                )
            })
            .cloned()
            .collect();
        assert_eq!(json!(events), phase["events"]);
    }
    assert_eq!(harness.link.notices_of(AGENTS_DID_PROMPT).len(), 3);
}

#[test]
fn queued_inputs_follow_fifo_and_stop_pauses_even_a_completed_turn() {
    let harness = Harness::new("queue-stop", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    let second = harness.run(
        "agents.prompt",
        json!({"session":session,"text":"second","mode":"queue"}),
    );
    let third = harness.run(
        "agents.prompt",
        json!({"session":session,"text":"third","mode":"queue"}),
    );
    assert_eq!(harness.link.notices_of(AGENTS_DID_PROMPT).len(), 1);
    harness
        .report(
            &session,
            json!([{"kind":"turnEnded","turn":1,"reason":"completed"}]),
        )
        .unwrap();
    harness.link.await_notice(AGENTS_DID_PROMPT, |p| {
        p["turn"] == 2 && p["text"] == "second"
    });
    harness.run("agents.cancel", json!({"session":session}));
    assert_eq!(harness.sessions()[0]["interaction"]["stopping"], true);
    // A result racing the stop cannot silently restart the queue.
    harness
        .report(
            &session,
            json!([{"kind":"turnEnded","turn":2,"reason":"completed"}]),
        )
        .unwrap();
    let state = &harness.sessions()[0]["interaction"];
    assert_eq!(state["paused"], true);
    assert_eq!(state["queue"][0]["id"], third["input"]);
    assert_eq!(harness.link.notices_of(AGENTS_DID_PROMPT).len(), 2);
    harness.run(
        "agents.updateQueue",
        json!({"session":session,"remove":third["input"]}),
    );
    assert_eq!(harness.sessions()[0]["interaction"]["queue"], json!([]));
    harness.run(
        "agents.prompt",
        json!({"session":session,"mode":"queue","text":"fourth"}),
    );
    harness.run(
        "agents.updateQueue",
        json!({"session":session,"resume":true}),
    );
    harness.link.await_notice(AGENTS_DID_PROMPT, |p| {
        p["turn"] == 3 && p["text"] == "fourth"
    });
    assert_ne!(second["input"], third["input"]);
}

#[test]
fn queued_inputs_reorder_and_promote_to_steering_under_core_order() {
    let harness = Harness::new("queue-reorder", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    let queue = |text: &str| {
        harness.run(
            "agents.prompt",
            json!({"session":session,"text":text,"mode":"queue"}),
        )["input"]
            .clone()
    };
    let (a, b, c) = (queue("a"), queue("b"), queue("c"));
    let order = || {
        harness.sessions()[0]["interaction"]["queue"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].clone())
            .collect::<Vec<_>>()
    };
    harness.run(
        "agents.updateQueue",
        json!({"session":session,"move":{"input":c,"to":0}}),
    );
    assert_eq!(order(), [c.clone(), a.clone(), b.clone()]);
    // A position past the end means last, so a drop below the list needs no count.
    harness.run(
        "agents.updateQueue",
        json!({"session":session,"move":{"input":a,"to":99}}),
    );
    assert_eq!(order(), [c.clone(), b.clone(), a.clone()]);
    assert_eq!(
        harness.refused(
            "agents.updateQueue",
            json!({"session":session,"move":{"input":"input-404","to":0}})
        ),
        "agents.inputNotQueued"
    );
    for invalid in [
        json!({"session":session,"remove":a,"move":{"input":b,"to":0}}),
        json!({"session":session,"steer":b,"expectedTurn":1,"resume":true}),
        json!({"session":session,"remove":a,"expectedTurn":1}),
    ] {
        assert_eq!(
            harness.refused("agents.updateQueue", invalid),
            "agents.invalidQueueUpdate"
        );
    }
    let promote = json!({"session":session,"steer":b,"expectedTurn":1});
    assert_eq!(
        harness.refused("agents.updateQueue", promote.clone()),
        "agents.steeringUnavailable"
    );
    harness
        .report(
            &session,
            json!([{"kind":"interactionCapabilities","steering":true}]),
        )
        .unwrap();
    let mut stale = promote.clone();
    stale["expectedTurn"] = json!(2);
    assert_eq!(
        harness.refused("agents.updateQueue", stale),
        "agents.turnChanged"
    );
    assert_eq!(order(), [c.clone(), b.clone(), a.clone()]);
    harness.run("agents.updateQueue", promote.clone());
    let notice = harness
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["mode"] == "steer");
    assert_eq!(
        (&notice["turn"], &notice["input"], &notice["text"]),
        (&json!(1), &b, &json!("b"))
    );
    let state = &harness.sessions()[0]["interaction"];
    assert_eq!(state["steering"]["id"], b);
    assert_eq!(order(), [c.clone(), a.clone()]);
    assert_eq!(
        harness.refused(
            "agents.updateQueue",
            json!({"session":session,"steer":a,"expectedTurn":1})
        ),
        "agents.steeringUnavailable"
    );
    harness
        .report(
            &session,
            json!([
                {"kind":"inputResolved","turn":1,"input":b,"accepted":true},
                {"kind":"turnEnded","turn":1,"reason":"completed"}
            ]),
        )
        .unwrap();
    harness
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["turn"] == 2 && p["text"] == "c");
    assert_eq!(order(), [a]);
}

#[test]
fn steering_requires_capability_and_expected_turn_and_retains_rejected_content() {
    let mut harness = Harness::new("steering", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    let input =
        json!({"session":session,"mode":"steer","expectedTurn":1,"text":"also keep comments"});
    assert_eq!(
        harness.refused("agents.prompt", input.clone()),
        "agents.steeringUnavailable"
    );
    harness
        .report(
            &session,
            json!([{"kind":"interactionCapabilities","steering":true}]),
        )
        .unwrap();
    let mut stale = input.clone();
    stale["expectedTurn"] = json!(2);
    assert_eq!(
        harness.refused("agents.prompt", stale),
        "agents.turnChanged"
    );
    let sent = harness.run("agents.prompt", input.clone());
    let notice = harness
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["mode"] == "steer");
    assert_eq!(notice["turn"], 1);
    assert_eq!(notice["input"], sent["input"]);
    assert_eq!(
        harness.refused("agents.prompt", input),
        "agents.steeringUnavailable"
    );
    let invalid = harness
        .report(
            &session,
            json!([{
                "kind":"inputResolved", "turn":1, "input":sent["input"],
                "accepted":false, "code":"private details"
            }]),
        )
        .expect_err("failure categories are closed");
    assert_eq!(invalid.code, codes::HOST_INVALID_PARAMS);
    assert_eq!(
        harness.sessions()[0]["interaction"]["steering"]["id"],
        sent["input"]
    );
    let (result, logs) =
        capture::run(false, || {
            harness.report(&session, json!([{
        "kind":"inputResolved", "turn":1, "input":sent["input"],
        "accepted":false, "code":"internal_error", "message":"private failure explanation"
    }]))
        });
    result.unwrap();
    let failures: Vec<_> = logs
        .iter()
        .filter(|log| log.event == "agent.interaction.failed")
        .collect();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].fields["code"], "internal_error");
    let fields = serde_json::to_string(&failures[0].fields).unwrap();
    assert!(
        !fields.contains("private failure explanation") && !fields.contains("also keep comments")
    );
    let event = harness.next_event(&session, "inputResolved");
    assert_eq!(event["content"]["text"], "also keep comments");
    assert_eq!(harness.sessions()[0]["activeTurn"], 1);
    assert_eq!(harness.sessions()[0]["interaction"]["canSteer"], true);

    let cancelled = harness.run(
        "agents.prompt",
        json!({
            "session":session, "mode":"steer", "expectedTurn":1, "text":"cancel this input"
        }),
    );
    let (result, logs) = capture::run(false, || {
        harness.report(&session, json!([{
        "kind":"inputResolved", "turn":1, "input":cancelled["input"], "accepted":false, "code":"cancelled"
    }]))
    });
    result.unwrap();
    assert!(!logs
        .iter()
        .any(|log| log.event == "agent.interaction.failed"));
}

#[test]
fn questions_validate_every_answer_and_retry_failed_delivery_without_losing_the_request() {
    let harness = Harness::new("questions", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    harness.report(&session, json!([
        {"kind":"interactionCapabilities","questions":true},
        {"kind":"questionRequested","turn":1,"request":"q1","questions":[
            {"id":"one","title":"Choice","text":"Choose one","options":[{"id":"a","label":"A"},{"id":"b","label":"B"}]},
            {"id":"two","title":"Details","text":"Why?","allowText":true}
        ]}
    ])).unwrap();
    let mut answer = json!({"session":session,"request":"q1","answers":[{"question":"one","options":["a","b"]},{"question":"two","text":"reason"}]});
    assert_eq!(
        harness.refused("agents.respondQuestion", answer.clone()),
        "agents.invalidQuestionAnswer"
    );
    answer["answers"][0]["options"] = json!(["a"]);
    harness.run("agents.respondQuestion", answer.clone());
    assert_eq!(
        harness.sessions()[0]["interaction"]["answering"],
        json!(["q1"])
    );
    assert_eq!(
        harness.refused("agents.respondQuestion", answer.clone()),
        "agents.questionNotPending"
    );
    harness
        .link
        .await_notice(AGENTS_DID_ANSWER_QUESTION, |p| p["request"] == "q1");
    // The SDK reports failure and the same card becomes answerable again.
    harness
        .report(
            &session,
            json!([{"kind":"questionAnswered","turn":1,"request":"q1","accepted":false}]),
        )
        .unwrap();
    assert_eq!(
        harness.sessions()[0]["interaction"]["questions"][0]["request"],
        "q1"
    );
    harness.run("agents.respondQuestion", answer);
    harness
        .report(
            &session,
            json!([{"kind":"questionAnswered","turn":1,"request":"q1","accepted":true}]),
        )
        .unwrap();
    assert_eq!(harness.sessions()[0]["interaction"]["questions"], json!([]));
    let previous = trace::replace(trace::Context {
        op: None,
        source: Source::Background,
    });
    for (command, payload) in [
        ("agents.cancel", json!({"session":session})),
        (
            "agents.updateQueue",
            json!({"session":session,"resume":true}),
        ),
        (
            "agents.respondQuestion",
            json!({"session":session,"request":"q1","cancelled":true}),
        ),
    ] {
        assert_eq!(
            harness.refused(command, payload),
            "agents.userActionRequired"
        );
    }
    trace::replace(previous);
}

#[test]
fn user_cancellation_restores_unconfirmed_input_without_a_failure() {
    for action in ["stop", "close"] {
        let mut harness = Harness::new("steer-cancelled", ALL_GRANTS);
        let session = harness.start();
        harness.run("agents.prompt", json!({"session":session,"text":"first"}));
        harness
            .report(
                &session,
                json!([{"kind":"interactionCapabilities","steering":true}]),
            )
            .unwrap();
        let sent = harness.run(
            "agents.prompt",
            json!({"session":session,"mode":"steer","expectedTurn":1,"text":"keep this input"}),
        );
        harness
            .link
            .await_notice(AGENTS_DID_PROMPT, |p| p["input"] == sent["input"]);
        let (_, logs) = capture::run(false, || {
            if action == "stop" {
                harness.run("agents.cancel", json!({"session":session}));
                // A completed report racing Stop is still a user cancellation.
                harness
                    .report(
                        &session,
                        json!([{"kind":"turnEnded","turn":1,"reason":"completed"}]),
                    )
                    .unwrap();
            } else {
                harness.run("agents.close", json!({"session":session}));
            }
        });
        assert!(
            !logs
                .iter()
                .any(|log| log.event == "agent.interaction.failed"),
            "{action} must not record a rejected input"
        );
        let restored = harness.next_event(&session, "inputResolved");
        assert_eq!(restored["code"], "cancelled");
        assert_eq!(restored["accepted"], false);
        assert_eq!(restored["content"]["text"], "keep this input");
    }
}

#[test]
fn exiting_before_steering_acknowledgement_returns_the_original_input() {
    let mut harness = Harness::new("steer-exit", ALL_GRANTS);
    let session = harness.start();
    harness.run("agents.prompt", json!({"session":session,"text":"first"}));
    harness
        .report(
            &session,
            json!([{"kind":"interactionCapabilities","steering":true}]),
        )
        .unwrap();
    let sent = harness.run(
        "agents.prompt",
        json!({"session":session,"mode":"steer","expectedTurn":1,"text":"keep this input"}),
    );
    harness
        .link
        .await_notice(AGENTS_DID_PROMPT, |p| p["input"] == sent["input"]);
    harness.link.server(0).exit(Some(1));
    let restored = harness.next_event(&session, "inputResolved");
    assert_eq!(restored["accepted"], false);
    assert_eq!(restored["content"]["text"], "keep this input");
    assert_eq!(harness.next_event(&session, "exited")["exitCode"], 1);
}

#[test]
fn projected_pages_acknowledge_only_complete_source_lines_that_fit_the_view() {
    let h = Harness::new("project-page-capacity", ALL_GRANTS);
    let file = write_session_file(&h, 1_795_824_000_000);
    h.run(
        "agentSessions.sync",
        json!({"pluginID":PLUGIN,"agentID":AGENT}),
    );
    let size = fs::metadata(&file).unwrap().len();
    let generation = generation_of(&h);
    let source = fs::read_to_string(&file).unwrap();
    let page = |view: &Value, direction: &str, cursor: u64, ticket: u64| {
        h.run("agentSessions.page", json!({"agent":AGENT_KEY,"path":path_text(&file),"size":size,
            "generation":generation,"direction":direction,"cursor":cursor,"projection":{"session":view,"ticket":ticket}}))
    };
    for (direction, start, finish, edge) in
        [("after", 0, size, "end"), ("before", size, 0, "start")]
    {
        let view =
            h.run("agents.projection", json!({"op":"open","agent":AGENT_KEY}))["session"].clone();
        h.link.set_answer(|_, params| {
            let messages: Vec<_> = params["items"][0]["lines"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|line| {
                    let kind = serde_json::from_str::<Value>(line.as_str().unwrap()).unwrap()
                        ["type"]
                        .clone();
                    (0..510).map(move |n| json!({"role":"assistant","text":format!("{kind} {n}")}))
                })
                .collect();
            Ok(json!({"items":[{"messages":messages}]}))
        });
        let first = page(&view, direction, start, 1);
        let middle = first[edge].as_u64().unwrap();
        assert!(middle > 0 && middle < size);
        assert_eq!(source.as_bytes()[middle as usize - 1], b'\n');
        let second = page(&view, direction, middle, 2);
        assert_eq!(second[edge], finish);
        assert_eq!(
            second[if direction == "after" { "start" } else { "end" }],
            middle
        );
        assert_eq!(second["restarted"], true);
        let rows = h.run("agents.projection", json!({"op":"read","session":view}));
        let expected = if direction == "after" {
            &source[middle as usize..]
        } else {
            &source[..middle as usize]
        };
        let first_line: Value = serde_json::from_str(expected.lines().next().unwrap()).unwrap();
        assert_eq!(rows["rows"][0]["text"], format!("{} 0", first_line["type"]));

        h.link.set_answer(|_, _| {
            Ok(json!({"items":[{"messages":vec![json!({"role":"assistant","text":"x"});2048]}]}))
        });
        let huge = page(&view, direction, start, 3);
        assert_eq!(
            (
                huge["tooLong"].as_bool(),
                huge["start"].as_u64(),
                huge["end"].as_u64()
            ),
            (Some(true), Some(start), Some(start))
        );
    }
}

#[test]
fn detached_pages_measure_partial_tool_calls_after_their_edits_are_folded() {
    let h = Harness::new("folded-page-budget", ALL_GRANTS);
    let file = write_session_file(&h, 1_795_824_000_000);
    h.run(
        "agentSessions.sync",
        json!({"pluginID":PLUGIN,"agentID":AGENT}),
    );
    let generation = generation_of(&h);
    let size = fs::metadata(&file).unwrap().len();
    let cwd = h.work.join("d".repeat(230));
    let view = h.run(
        "agents.projection",
        json!({"op":"open","agent":AGENT_KEY,"cwd":path_text(&cwd)}),
    )["session"]
        .clone();
    let locations: Vec<_> = (0..64)
        .map(|n| json!({"path":format!("{}{n}", "p".repeat(250))}))
        .collect();
    let mut messages = Vec::new();
    for n in 0..40 {
        messages
            .push(json!({"role":"tool","text":"","toolCallID":n.to_string(),"toolKind":"edit"}));
        messages.push(
            json!({"role":"tool","text":"done","toolCallID":n.to_string(),"locations":locations}),
        );
    }
    let submit = |messages: &[Value]| json!({"op":"page","session":view,"ticket":1,"start":0,"end":size,"messages":messages,"before":false});
    assert_eq!(
        h.refused("agents.projection", submit(&messages)),
        "agentSessions.invalidPage"
    );
    h.link
        .set_answer(move |_, _| Ok(json!({"items":[{"messages":messages}]})));
    let page=h.run("agentSessions.page",json!({"agent":AGENT_KEY,"path":path_text(&file),"size":size,"generation":generation,"direction":"after","cursor":0,"projection":{"session":view,"ticket":1}}));
    assert_eq!(
        (page["tooLong"].as_bool(), page["end"].as_u64()),
        (Some(true), Some(0))
    );
    let mirrors = vec![json!({"role":"tool","text":"done","toolCallID":"same"}); 2048];
    h.run("agents.projection", submit(&mirrors));
    let installed = h.run("agents.projection", json!({"op":"read","session":view}));
    assert_eq!(installed["rows"].as_array().unwrap().len(), 1);
}

#[test]
fn revoking_records_discards_snapshots_and_frames_after_live_rows_evict_history() {
    let h = Harness::new("purge-evicted-records", ALL_GRANTS);
    let session = h.run("agents.projection", json!({"op":"open","agent":AGENT_KEY}))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let view = h.runtime.live.queue.views.get(&session).unwrap();
    let history = vec![json!({"role":"assistant","text":"\u{1}".repeat(1024)}); 130];
    let revision = {
        let mut p = view.lock().unwrap();
        p.page(1, (0, 1, false), &history, true, false);
        let first = p.read(0, 0, None);
        assert_eq!(first["nextOffset"], 128);
        first["revision"].clone()
    };
    let frame = h.run("agents.projection", json!({"op":"read","session":session}));
    assert!(frame["nextByte"].as_u64().unwrap() > 0);
    {
        let mut p = view.lock().unwrap();
        for _ in 0..2100 {
            p.event(&json!({"kind":"notice","text":"live"}));
        }
    }
    h.grant(&[]);
    assert_eq!(h.refused("agents.projection",json!({"op":"chunk","session":session,"frame":frame["frame"],"offset":frame["nextByte"]})),"agentSessions.invalidPage");
    let page = view
        .lock()
        .unwrap()
        .read(0, 128, Some(revision.as_u64().unwrap()));
    assert!(page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["recorded"] != true));
}

#[test]
fn projected_disk_pages_survive_retry_and_are_purged_when_access_is_revoked() {
    let h = Harness::new("project-record", ALL_GRANTS);
    let file = write_session_file(&h, 1_795_824_000_000);
    h.run(
        "agentSessions.sync",
        json!({"pluginID":PLUGIN,"agentID":AGENT}),
    );
    let view =
        h.run("agents.projection", json!({"op":"open","agent":AGENT_KEY}))["session"].clone();
    let query = |ticket| json!({"agent":AGENT_KEY,"path":path_text(&file),"size":fs::metadata(&file).unwrap().len(),"generation":generation_of(&h),"direction":"after","cursor":0,"projection":{"session":view,"ticket":ticket}});
    let read = || h.run("agents.projection", json!({"op":"read","session":view}));
    let req = query(1);
    assert!(h
        .run("agentSessions.page", req.clone())
        .get("messages")
        .is_none());
    let rows = read()["rows"].clone();
    assert!(!rows.as_array().unwrap().is_empty());
    h.run("agentSessions.page", query(2));
    assert_eq!(read()["rows"], rows);
    h.grant(&[]);
    assert_eq!(read()["rows"], json!([]));
    assert_eq!(
        h.refused("agentSessions.page", req),
        "agentSessions.readNotGranted"
    );
    h.run("agents.projection", json!({"op":"release","session":view}));
}

#[test]
fn records_pages_walk_both_directions_without_cutting_or_dropping_lines() {
    let harness = Harness::new("record-pages", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    let mut text = fs::read_to_string(&file).unwrap();
    for n in 0..12 {
        text.push_str(&json!({ "type": "user", "session": "s1", "at": 1_795_824_000_000_i64, "text": format!("{n}:{}", "x".repeat(40_000)) }).to_string());
        text.push('\n');
    }
    fs::write(&file, &text).unwrap();
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let generation = generation_of(&harness);
    let size = text.len() as u64;
    let page = |direction: &str, cursor: u64| {
        harness.run(
            "agentSessions.page",
            json!({
                "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation,
                "direction": direction, "cursor": cursor
            }),
        )
    };
    let last = page("before", size);
    assert_eq!(last["end"], size, "{last}");
    assert!(last["start"].as_u64().unwrap() > 0);
    assert!(last["messages"].as_array().unwrap().last().unwrap()["text"]
        .as_str()
        .unwrap()
        .starts_with("11:"));
    let mut cursor = 0;
    let mut texts = Vec::new();
    while cursor < size {
        let next = page("after", cursor);
        assert_eq!(next["start"], cursor);
        let end = next["end"].as_u64().unwrap();
        assert!(end > cursor, "a page must advance");
        texts.extend(
            next["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["text"].as_str().unwrap().to_string()),
        );
        cursor = end;
    }
    assert_eq!(texts.len(), 13);
    for (n, value) in texts.iter().skip(1).enumerate() {
        assert!(value.starts_with(&format!("{n}:")));
    }
    let previous = page("before", last["start"].as_u64().unwrap());
    assert_eq!(previous["end"], last["start"]);
    assert_eq!(harness.refused("agentSessions.page", json!({ "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation, "direction": "sideways", "cursor": 0 })), "agentSessions.invalidPage");
}

#[test]
fn records_pages_grow_for_a_long_line_and_reject_stale_or_unreadable_sources() {
    let harness = Harness::new("record-long-page", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    let mut text = fs::read_to_string(&file).unwrap();
    let start = text.len() as u64;
    text.push_str(
        &json!({ "type": "user", "session": "s1", "text": "x".repeat(600_000) }).to_string(),
    );
    text.push('\n');
    fs::write(&file, &text).unwrap();
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let generation = generation_of(&harness);
    let size = text.len() as u64;
    let request = |direction: &str, cursor: u64| {
        json!({
            "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation,
            "direction": direction, "cursor": cursor
        })
    };
    for (direction, cursor) in [("after", start), ("before", size)] {
        let page = harness.run("agentSessions.page", request(direction, cursor));
        assert_eq!(page["end"], size, "{page}");
        assert_eq!(
            page["messages"].as_array().unwrap().last().unwrap()["text"]
                .as_str()
                .unwrap()
                .len(),
            600_000
        );
    }
    let exhausted = harness.run("agentSessions.page", request("after", size));
    assert_eq!(exhausted["start"], exhausted["end"]);
    assert_eq!(exhausted["tooLong"], false);
    assert_eq!(
        harness.refused("agentSessions.page", request("after", start + 1)),
        "agentSessions.invalidPage"
    );
    let mut empty = request("after", 0);
    empty["size"] = 0.into();
    assert_eq!(
        harness.refused("agentSessions.page", empty),
        "agentSessions.invalidPage"
    );
    fs::write(&file, b"replaced\n").unwrap();
    let changed = harness.run("agentSessions.page", request("before", size));
    assert_eq!(changed["changed"], true);
    assert_eq!(changed["messages"], json!([]));
    harness.grant(&["backend.launch", "agents.native", "agents.run"]);
    assert_eq!(
        harness.refused("agentSessions.page", request("before", size)),
        "agentSessions.readNotGranted"
    );
}

#[test]
fn records_page_message_ids_are_opt_in_and_validated() {
    let harness = Harness::new("record-message-ids", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let generation = generation_of(&harness);
    harness.link.set_answer(|function, params| {
        if function == "sessions.read" && params["mode"] == "messages" {
            assert_eq!(params["messageIDs"], true);
            assert_eq!(params["toolCalls"], true);
            assert_eq!(params["toolCommands"], true);
            let mut answer = read(params);
            for message in answer["items"][0]["messages"].as_array_mut().unwrap() {
                message["id"] = "source-message-1".into();
            }
            Ok(answer)
        } else {
            sample_backend(function, params)
        }
    });
    let request = json!({ "agent": AGENT_KEY, "path": path_text(&file), "size": fs::metadata(&file).unwrap().len(), "generation": generation, "cursor": 0, "direction": "after" });
    let page = harness.run("agentSessions.page", request.clone());
    assert_eq!(page["messages"][0]["id"], "source-message-1");
    for id in ["", "bad id", "\n", &"x".repeat(257)] {
        let id = id.to_string();
        harness.link.set_answer(move |_, _| {
            Ok(json!({ "items": [{ "messages": [{ "role": "user", "text": "text", "id": id }] }] }))
        });
        assert_eq!(
            harness.refused("agentSessions.page", request.clone()),
            "agentSessions.invalidRead"
        );
    }
}

#[test]
fn records_page_tool_call_details_follow_the_live_bounds() {
    let harness = Harness::new("record-tool-calls", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let generation = generation_of(&harness);
    let request = json!({ "agent": AGENT_KEY, "path": path_text(&file), "size": fs::metadata(&file).unwrap().len(), "generation": generation, "cursor": 0, "direction": "after" });
    let call = json!({ "role": "tool", "text": "", "toolName": "Read", "toolCallID": "call-1",
        "status": "inProgress", "toolKind": "read", "title": "Read main.go",
        "locations": [{ "path": "/work/main.go", "line": 3 }] });
    let result = json!({ "role": "tool", "text": "package main", "toolCallID": "call-1", "status": "completed" });
    let command = json!({ "role": "tool", "text": "", "toolCallID": "call-2", "status": "completed",
        "toolKind": "execute", "title": "List the files", "command": "ls -la" });
    let answer = json!({ "items": [{ "messages": [call, result, command] }] });
    harness.link.set_answer(move |_, _| Ok(answer.clone()));
    let page = harness.run("agentSessions.page", request.clone());
    assert_eq!(page["messages"][0]["locations"][0]["line"], 3);
    assert_eq!(page["messages"][1]["status"], "completed");
    assert_eq!(page["messages"][2]["title"], "List the files");
    assert_eq!(page["messages"][2]["command"], "ls -la");
    let refused = [
        json!({ "role": "assistant", "text": "x", "toolCallID": "call-1" }),
        json!({ "role": "tool", "text": "x", "status": "completed" }),
        json!({ "role": "tool", "text": "x", "toolCallID": "call-1", "status": "done" }),
        json!({ "role": "tool", "text": "x", "toolCallID": "call-1", "toolKind": "shell" }),
        json!({ "role": "tool", "text": "x", "toolCallID": "", "title": "t" }),
        json!({ "role": "tool", "text": "x", "toolCallID": "c", "locations": [{ "path": "" }] }),
        json!({ "role": "tool", "text": "x", "toolCallID": "c", "command": "" }),
        json!({ "role": "assistant", "text": "x", "command": "ls" }),
    ];
    for message in refused {
        harness
            .link
            .set_answer(move |_, _| Ok(json!({ "items": [{ "messages": [message.clone()] }] })));
        assert_eq!(
            harness.refused("agentSessions.page", request.clone()),
            "agentSessions.invalidRead"
        );
    }
}

#[test]
fn legacy_reads_refuse_tool_details_they_did_not_ask_for() {
    let harness = Harness::new("record-legacy-details", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let generation = generation_of(&harness);
    let size = fs::metadata(&file).unwrap().len();
    let legacy = json!({ "agent": AGENT_KEY, "path": path_text(&file), "range": { "start": 0, "end": size } });
    let page = json!({ "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation, "cursor": 0, "direction": "after" });
    let detailed =
        json!({ "role": "tool", "text": "x", "toolCallID": "call-1", "status": "completed" });
    let answer = json!({ "items": [{ "messages": [detailed] }] });
    harness.link.set_answer(move |_, params| {
        assert_eq!(
            params.get("toolCalls").is_some(),
            params["messageIDs"] == true
        );
        Ok(answer.clone())
    });
    assert_eq!(
        harness.run("agentSessions.page", page)["messages"][0]["toolCallID"],
        "call-1"
    );
    assert_eq!(
        harness.refused("agentSessions.read", legacy.clone()),
        "agentSessions.invalidRead"
    );
    let command =
        json!({ "items": [{ "messages": [{ "role": "tool", "text": "x", "command": "ls" }] }] });
    harness.link.set_answer(move |_, _| Ok(command.clone()));
    assert_eq!(
        harness.refused("agentSessions.read", legacy.clone()),
        "agentSessions.invalidRead"
    );
    // An explicit null is still a field the legacy shape does not have.
    let null =
        json!({ "items": [{ "messages": [{ "role": "tool", "text": "x", "status": null }] }] });
    harness.link.set_answer(move |_, _| Ok(null.clone()));
    assert_eq!(
        harness.refused("agentSessions.read", legacy),
        "agentSessions.invalidRead"
    );
}

#[test]
fn records_page_keeps_a_long_line_out_of_a_batch_of_short_ones() {
    let harness = Harness::new("record-long-line", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    let short = json!({ "type": "note", "text": "a".repeat(40 * 1024) });
    let long =
        json!({ "type": "note", "text": "b".repeat(1000 * 1024), "pad": "c".repeat(100 * 1024) });
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str(&format!("{short}\n{long}\n"));
    fs::write(&file, text).unwrap();
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let generation = generation_of(&harness);
    harness.link.set_answer(|_, params| {
        let lines = params["items"][0]["lines"].as_array().unwrap();
        let oversized = lines
            .iter()
            .any(|line| line.as_str().unwrap().len() > super::records::RECORD_BATCH_BYTES);
        assert!(
            !oversized || lines.len() == 1,
            "a long line was batched with others"
        );
        let messages: Vec<Value> = lines
            .iter()
            .filter_map(|line| serde_json::from_str::<Value>(line.as_str().unwrap()).ok())
            .filter_map(|line| {
                line["text"]
                    .as_str()
                    .map(|text| json!({ "role": "user", "text": text }))
            })
            .collect();
        Ok(json!({ "items": [{ "messages": messages }] }))
    });
    let size = fs::metadata(&file).unwrap().len();
    let page = harness.run(
        "agentSessions.page",
        json!({ "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation, "cursor": size, "direction": "before" }),
    );
    assert_eq!(page["messages"].as_array().unwrap().len(), 1);
    assert!(page["messages"][0]["text"]
        .as_str()
        .unwrap()
        .starts_with('b'));
    let earlier = harness.run(
        "agentSessions.page",
        json!({ "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation, "cursor": page["start"], "direction": "before" }),
    );
    assert!(earlier["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["text"].as_str().unwrap().starts_with('a')));
}

/// The generation the list gives the sample session's file.
fn generation_of(harness: &Harness) -> i64 {
    let sessions =
        harness.run("agentSessions.list", json!({ "sessionID": "s1" }))["sessions"].clone();
    sessions[0]["generation"]
        .as_i64()
        .expect("a listed generation")
}

#[test]
fn records_page_refuses_offsets_of_an_earlier_reading() {
    let harness = Harness::new("record-generation", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let old = generation_of(&harness);
    let size = fs::metadata(&file).unwrap().len();
    let request = |generation: i64| json!({ "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation, "cursor": size, "direction": "before" });
    assert_eq!(
        harness.run("agentSessions.page", request(old))["changed"],
        false
    );
    // Same length, other content: only the generation tells the readings apart.
    let text = fs::read_to_string(&file)
        .unwrap()
        .replace("hello from the user", "HELLO FROM THE USER");
    fs::write(&file, text).unwrap();
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let new = generation_of(&harness);
    assert_ne!(new, old);
    let stale = harness.run("agentSessions.page", request(old));
    assert_eq!(stale["changed"], true);
    assert_eq!(stale["messages"], json!([]));
    assert_eq!(
        harness.run("agentSessions.page", request(new))["changed"],
        false
    );
}

#[test]
fn records_page_contract_examples_match_the_runtime() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/agents/record-page-v1.json")).unwrap();
    let read_fixture: Value = serde_json::from_str(include_str!(
        "../../../../shared/plugins/contract/v1/fixtures/agents/record-read.json"
    ))
    .unwrap();
    let harness = Harness::new("record-contract", ALL_GRANTS);
    let file = write_session_file(&harness, 1_795_824_000_000);
    harness.run(
        "agentSessions.sync",
        json!({"pluginID": PLUGIN, "agentID": AGENT}),
    );
    let generation = generation_of(&harness);
    let size = fs::metadata(&file).unwrap().len();
    for case in fixture["cases"].as_array().unwrap() {
        let cursor = if case["cursor"] == 0 { 0 } else { size };
        let page = harness.run(
            "agentSessions.page",
            json!({
                "agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation,
                "cursor": cursor, "direction": case["direction"]
            }),
        );
        for field in ["start", "end"] {
            let expected = if case[field] == 0 { 0 } else { size };
            assert_eq!(page[field], expected);
        }
        for field in fixture["responseFields"].as_array().unwrap() {
            assert!(page.get(field.as_str().unwrap()).is_some());
        }
    }
    for mode in ["legacy", "withIDs"] {
        let answer = read_fixture[mode]["result"].clone();
        let expects_ids = read_fixture[mode]["request"]["messageIDs"] == true;
        harness.link.set_answer(move |_, params| {
            assert_eq!(params["messageIDs"] == true, expects_ids);
            Ok(answer.clone())
        });
        let command = if expects_ids {
            "agentSessions.page"
        } else {
            "agentSessions.read"
        };
        let request = if expects_ids {
            json!({"agent": AGENT_KEY, "path": path_text(&file), "size": size, "generation": generation, "cursor": 0, "direction": "after"})
        } else {
            json!({"agent": AGENT_KEY, "path": path_text(&file), "range": {"start": 0, "end": size}})
        };
        let result = harness.run(command, request);
        assert_eq!(
            result["messages"],
            read_fixture[mode]["result"]["items"][0]["messages"]
        );
    }
}

#[test]
fn overview_matches_the_shared_calendar_and_legacy_totals() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/ai/agent-usage-overview-v1.json"
    ))
    .expect("overview fixture");
    let harness = Harness::new("overview-calendar", ALL_GRANTS);
    write_session_file(
        &harness,
        fixture["callStartMs"].as_i64().expect("call time"),
    );
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );
    let query = &fixture["query"];
    let total = harness.run(
        "agentSessions.stats",
        json!({"groupBy":"all","detail":true}),
    );
    let groups = harness.run(
        "agentSessions.stats",
        json!({"groupBy":"model","detail":true}),
    );
    for _ in 0..2 {
        let result = harness.run("agentSessions.stats", query.clone());
        assert_eq!(result["summaries"], total["summaries"]);
        assert_eq!(result["groups"], groups["summaries"]);
        assert_eq!(result["series"][0]["key"]["date"], fixture["date"]);
        assert_eq!(result["series"][0]["speed"], total["summaries"][0]["speed"]);
        assert_eq!(result["rateLimits"], total["rateLimits"]);
    }
    for (field, value, expected) in [
        ("splitBy", Value::Null, "agentSessions.invalidSplit"),
        (
            "detail",
            json!(false),
            "agentSessions.invalidOverviewDetail",
        ),
        (
            "groupBy",
            json!("all"),
            "agentSessions.invalidOverviewGroup",
        ),
        (
            "overview",
            json!({"todayMs":0,"initialOffset":-86400}),
            "agentSessions.invalidCalendar",
        ),
        (
            "overview",
            json!({"todayMs":0,"initialOffset":0,"offsets":vec![json!({"atMs":0,"seconds":0});4097]}),
            "agentSessions.invalidCalendar",
        ),
        (
            "overview",
            json!({"todayMs":0,"initialOffset":0,"offsets":[{"atMs":1,"seconds":1},{"atMs":1,"seconds":2}]}),
            "agentSessions.invalidCalendar",
        ),
    ] {
        let mut invalid = query.clone();
        invalid[field] = value;
        assert_eq!(harness.refused("agentSessions.stats", invalid), expected);
    }
    let mut denied = query.clone();
    denied["agents"] = json!([]);
    let result = harness.run("agentSessions.stats", denied);
    for key in ["summaries", "groups", "series"] {
        assert_eq!(result[key], json!([]));
    }
}

#[test]
fn records_list_and_stats_support_batch_session_ids_title_cache_and_paging() {
    let harness = Harness::new("paged-stats", ALL_GRANTS);
    let now = crate::now_ms();
    let dir = harness
        .dir
        .path()
        .join("home")
        .join(".sample")
        .join("sessions")
        .join("project");
    fs::create_dir_all(&dir).unwrap();
    // Write three sessions with distinct token totals, timestamps and cwds so
    // ordering, paging and batch sessionIDs filtering are all distinguishable.
    for (name, id, cwd, input, cache_read, at_ms, title) in [
        (
            "s1.jsonl",
            "s1",
            "/work/a",
            100,
            900,
            now - 30_000,
            "first session",
        ),
        (
            "s2.jsonl",
            "s2",
            "/work/b",
            500,
            0,
            now - 10_000,
            "second session",
        ),
        (
            "s3.jsonl",
            "s3",
            "/work/c",
            200,
            100,
            now - 20_000,
            "third session",
        ),
    ] {
        let lines = format!(
            "{}\n{}\n{}\n",
            json!({"type":"session","id":id,"cwd":cwd,"at":at_ms}),
            json!({"type":"user","session":id,"text":title,"at":at_ms}),
            json!({"type":"call","session":id,"key":format!("c-{id}"),"at":at_ms,"model":"sample-model","input":input,"output":50,"cacheRead":cache_read}),
        );
        fs::write(dir.join(name), lines).unwrap();
    }
    harness.run(
        "agentSessions.sync",
        json!({ "pluginID": PLUGIN, "agentID": AGENT }),
    );

    // Batch sessionIDs on agentSessions.list returns only the requested IDs
    // and caches resolved titles across repeated reads.
    let subset = harness.run(
        "agentSessions.list",
        json!({ "sessionIDs": ["s1", "s3"], "titles": true }),
    );
    let ids: Vec<&str> = subset["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["sessionID"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["s3", "s1"], "{subset}");
    let title_reads_first = harness.link.calls_of("sessions.read").len();
    assert_eq!(title_reads_first, 1);

    let cached = harness.run(
        "agentSessions.list",
        json!({ "sessionIDs": ["s1", "s3"], "titles": true }),
    );
    assert_eq!(cached["sessions"][0]["title"], "third session");
    assert_eq!(cached["sessions"][1]["title"], "first session");
    assert_eq!(
        harness.link.calls_of("sessions.read").len(),
        title_reads_first,
        "second titles read should hit the in-memory title cache without calling the plugin"
    );

    // Order by total tokens (s1: 1050, s2: 550, s3: 350) with top-2 limit.
    let by_tokens = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "session", "orderBy": "tokens", "limit": 2 }),
    );
    assert_eq!(by_tokens["totalSummaries"], 3, "{by_tokens}");
    let top_tokens: Vec<&str> = by_tokens["summaries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"]["sessionID"].as_str().unwrap())
        .collect();
    assert_eq!(top_tokens, vec!["s1", "s2"]);

    // Order by uncached tokens (s2: 550, s3: 250, s1: 150) with offset 1, limit 2.
    let by_uncached = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "session", "orderBy": "uncachedTokens", "offset": 1, "limit": 2 }),
    );
    assert_eq!(by_uncached["totalSummaries"], 3, "{by_uncached}");
    let uncached_ids: Vec<&str> = by_uncached["summaries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"]["sessionID"].as_str().unwrap())
        .collect();
    assert_eq!(uncached_ids, vec!["s3", "s1"]);

    // Order by lastStartedAt (s2, s3, s1) and batch sessionIDs filter.
    let by_recent = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "session", "orderBy": "lastStartedAt", "limit": 2 }),
    );
    let recent_ids: Vec<&str> = by_recent["summaries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"]["sessionID"].as_str().unwrap())
        .collect();
    assert_eq!(recent_ids, vec!["s2", "s3"]);

    let filtered = harness.run(
        "agentSessions.stats",
        json!({ "groupBy": "session", "sessionIDs": ["s2", "s3"] }),
    );
    assert_eq!(filtered["summaries"].as_array().map(Vec::len), Some(2));

    // Invalid paging and sessionIDs are refused cleanly.
    assert_eq!(
        harness.refused(
            "agentSessions.stats",
            json!({ "groupBy": "session", "limit": 0 }),
        ),
        "agentSessions.invalidPage"
    );
    assert_eq!(
        harness.refused(
            "agentSessions.stats",
            json!({ "groupBy": "session", "limit": 501 }),
        ),
        "agentSessions.invalidPage"
    );
    assert_eq!(
        harness.refused("agentSessions.list", json!({ "sessionIDs": [""] }),),
        "agents.invalidPayload"
    );
}
