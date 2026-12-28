//! Live agent sessions: the agent CLI processes Core runs for native
//! sessions, and the requests their plugin backends make about them.
//!
//! Each session has three I/O threads, an ordered interaction worker
//! and one shutdown worker reserved before launch.
//! The output thread reads the CLI's stdout
//! line by line and hands the lines to the backend in `didOutput` batches; the
//! error thread keeps the last bytes of stderr for the user to see when the
//! CLI fails; the input thread writes what the backend sends with
//! `lithe/host/agents/write`, so a CLI that stops reading its input never
//! blocks the backend or the engine. When stdout ends, the output thread waits
//! for the process, ends its process tree and tells the backend and the host.
//!
//! Lithe never logs what flows through a session: logs carry the opaque
//! session ID, the plugin and agent IDs and stable codes only.

use crate::events::{EventQueue, ReportRefusal, SessionEvent, TurnState, MAX_EVENTS_PER_REPORT};
use crate::{log, log_fields, refusal, require_user, Runtime};
use lithe_lsp_engine::agent_host::{AgentBackend, AgentHostFailure};
use lithe_lsp_transport::process::{LspProcessHandle, LspProcessSpec};
use lithe_plugin_rpc::{
    codes, AGENTS_DID_CANCEL, AGENTS_DID_DECIDE_PERMISSION, AGENTS_DID_EXIT, AGENTS_DID_OUTPUT,
    AGENTS_DID_PROMPT, AGENTS_DID_SET_CONFIG_OPTION, AGENTS_DID_START, MAX_AGENT_WRITE_BYTES,
};
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Most sessions of one agent that run at once.
pub(crate) const MAX_SESSIONS_PER_AGENT: usize = 4;

/// Most lines one `lithe/host/agents/write` carries.
const MAX_LINES_PER_WRITE: usize = 256;

/// Writes the input thread holds before `lithe/host/agents/write` answers
/// that the CLI is not keeping up.
const WRITE_QUEUE: usize = 64;

/// Longest stdout line handed to the backend. A longer line is dropped and
/// the host is told.
const MAX_OUTPUT_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Most lines of one `didOutput`.
const MAX_OUTPUT_BATCH_LINES: usize = 64;

/// Most bytes of one `didOutput`; a single longer line still goes alone.
const MAX_OUTPUT_BATCH_BYTES: usize = 4 * 1024 * 1024;

/// Bytes of stderr kept for the user.
const STDERR_TAIL_BYTES: usize = 8 * 1024;

/// Bound the final drain even when a descendant inherited stderr.
// Give scripted readers more scheduling headroom on busy test hosts.
const STDERR_FLUSH_GRACE: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 50 });

/// How long a closed session has to exit by itself before Core ends it.
const CLOSE_GRACE: Duration = Duration::from_secs(3);

/// How long Core waits for the exit status once stdout has ended.
const EXIT_WAIT: Duration = Duration::from_secs(3);

/// How long Core waits for the process tree to be gone.
const DISPOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Longest prompt, in bytes.
const MAX_PROMPT_BYTES: usize = 1024 * 1024;

/// Most attachments one prompt carries. Core sets no limit on their sizes:
/// the CLI reads each file the way it reads a file the user names.
const MAX_PROMPT_ATTACHMENTS: usize = 64;

/// Bytes Core reads from the start of an attached file to tell whether it is
/// an image.
const IMAGE_SIGNATURE_BYTES: u64 = 12;

/// Most environment variables the host adds for a CLI.
const MAX_ENVIRONMENT_VARIABLES: usize = 256;

/// Longest environment value the host adds for a CLI.
const MAX_ENVIRONMENT_VALUE_BYTES: usize = 32 * 1024;

/// Why a session ended. The first reason recorded wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndReason {
    /// The CLI exited by itself.
    Exited,
    /// The user closed the session.
    Closed,
    /// The host ended it because nobody used it ([`crate::idle`]).
    Idle,
    /// The plugin backend stopped.
    BackendEnded,
    /// Core could not reach the backend or the CLI.
    Failed,
}

impl EndReason {
    fn token(self) -> &'static str {
        match self {
            EndReason::Exited => "exited",
            EndReason::Closed => "closed",
            EndReason::Idle => "idle",
            EndReason::BackendEnded => "backendEnded",
            EndReason::Failed => "failed",
        }
    }
}

/// One running agent CLI.
pub(crate) struct LiveSession {
    pub id: String,
    pub plugin_id: String,
    pub agent_id: String,
    /// The engine session of the backend that translates this CLI.
    pub backend: String,
    /// The image types the agent declared when the session started.
    image_types: Vec<String>,
    /// Whether the session goes on with one the agent recorded.
    pub resumed: bool,
    pub activity: crate::idle::Activity,
    started: Instant,
    handle: Arc<dyn LspProcessHandle>,
    input: SyncSender<Vec<String>>,
    pub turns: Mutex<TurnState>,
    pub interaction_sender: SyncSender<crate::interaction::Delivery>,
    end: Mutex<Option<EndReason>>,
    /// A single-use signal independent of the CLI and backend I/O queues.
    shutdown: Mutex<Option<SyncSender<Arc<LiveSession>>>>,
    force_shutdown: AtomicBool,
    terminated: Once,
    outputs_closed: Once,
    errors_done: Mutex<Receiver<()>>,
    stderr_tail: Mutex<VecDeque<u8>>,
}

impl LiveSession {
    fn mark_end(&self, reason: EndReason, queue: &EventQueue) {
        let mut end = self.end.lock().unwrap_or_else(PoisonError::into_inner);
        let reason = *end.get_or_insert(reason);
        drop(end);
        let mut state = self.lock_turns();
        state.interaction.closed = true;
        state.interaction.paused = true;
        // Closing and recovering are one transition. A report or delivery
        // worker cannot claim the same input after it has been returned.
        if let Some(input) = state.interaction.steering.take() {
            let cancelled = reason == EndReason::Closed || state.interaction.stopping;
            let mut event = json!({"kind":"inputResolved", "turn":input.turn,"input":input.id,"accepted":false,"content":&*input});
            if cancelled {
                event["code"] = json!("cancelled");
            } else {
                crate::interaction::failed(self, AGENTS_DID_PROMPT, "agents.sessionEnded");
            }
            queue.push(&self.id, event);
        }
    }

    fn end_reason(&self) -> EndReason {
        self.end
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .unwrap_or(EndReason::Exited)
    }

    /// Manual close allows a final response. Losing the backend or the
    /// grant can shorten this grace period, even after close has started.
    fn request_stop(self: &Arc<Self>, force: bool) {
        if force {
            self.force_shutdown.store(true, Ordering::Release);
        }
        let signal = self
            .shutdown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(signal) = signal {
            // One sender, one message. Never wait under the engine lock.
            // log-exempt: expected absence: disposal may already have ended the worker.
            let _ = signal.try_send(self.clone());
        }
    }

    fn terminate(&self) {
        self.terminated.call_once(|| self.handle.terminate());
    }

    /// Runs only on the reserved thread. Even an already exited CLI can
    /// leave a descendant holding stdout and prevent the session finishing.
    fn stop(&self) {
        let deadline = Instant::now() + CLOSE_GRACE;
        while !self.force_shutdown.load(Ordering::Acquire) && Instant::now() < deadline {
            if self.handle.exit_status().is_some() {
                // Local readers drain queued bytes even when shutdown
                // races with delivery of a previous batch.
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        if self.handle.exit_status().is_none() {
            self.terminate();
        }
        self.close_outputs();
    }

    /// A process can exit while its last diagnostic is still in the pipe.
    /// Give the reader a bounded chance to drain, then interrupt inherited
    /// pipes. Both the output worker and a simultaneous stop share this step.
    fn close_outputs(&self) {
        self.outputs_closed.call_once(|| {
            let done = self
                .errors_done
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let pending = matches!(
                done.recv_timeout(STDERR_FLUSH_GRACE),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            if let Err(error) = self.handle.close_output() {
                log_cleanup_failed(&self.plugin_id, &self.agent_id, &self.id, &error);
            }
            if pending {
                // A read may already have completed when cancellation won.
                // log-exempt: expected absence: a disconnected sender finished reading; a timeout seals the tail.
                let _ = done.recv_timeout(STDERR_FLUSH_GRACE);
            }
        });
    }

    fn owned_by(&self, backend: &AgentBackend<'_>) -> bool {
        self.plugin_id == backend.plugin_id && self.backend == backend.session_id
    }

    pub(crate) fn lock_turns(&self) -> std::sync::MutexGuard<'_, TurnState> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn cli_process_id(&self) -> Option<u32> {
        self.handle.process_id()
    }

    /// Whether ending the CLI would end the process too.
    pub(crate) fn owns_process(&self, process_id: u32) -> bool {
        self.handle.owns_process(process_id)
    }

    fn stderr_tail(&self) -> String {
        let tail = self
            .stderr_tail
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let bytes: Vec<u8> = tail.iter().copied().collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// The CLI process of a running session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionProcess {
    pub process_id: u32,
    pub plugin_id: String,
    pub agent_id: String,
    pub session: String,
}

/// Every running session and the events the host reads.
#[derive(Default)]
pub(crate) struct Live {
    sessions: Mutex<BTreeMap<String, Arc<LiveSession>>>,
    next_id: AtomicU64,
    pub queue: EventQueue,
}

impl Live {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Arc<LiveSession>>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, session: &str) -> Option<Arc<LiveSession>> {
        self.lock().get(session).cloned()
    }

    pub(crate) fn session(&self, session: &str) -> Result<Arc<LiveSession>, CoreError> {
        self.get(session).ok_or_else(|| {
            CoreError::new(
                ErrorCode::EntryNotFound,
                "The agent session is not running.",
            )
            .with_details("agents.unknownSession")
        })
    }

    fn running(&self, plugin_id: &str, agent_id: &str) -> usize {
        self.lock()
            .values()
            .filter(|session| session.plugin_id == plugin_id && session.agent_id == agent_id)
            .count()
    }

    /// The CLI process of each running session whose system gives its ID,
    /// for the library's process list to tell which agent started a server.
    pub(crate) fn processes(&self) -> Vec<SessionProcess> {
        self.lock()
            .values()
            .filter_map(|session| {
                Some(SessionProcess {
                    process_id: session.handle.process_id()?,
                    plugin_id: session.plugin_id.clone(),
                    agent_id: session.agent_id.clone(),
                    session: session.id.clone(),
                })
            })
            .collect()
    }

    /// The running sessions, for a host that opens its agent view again.
    pub fn list(&self) -> Value {
        let sessions: Vec<Value> = self
            .lock()
            .values()
            .map(|session| {
                let turns = session.lock_turns();
                let mut entry = json!({
                    "session": session.id,
                    "pluginID": session.plugin_id,
                    "agentID": session.agent_id,
                    "pendingPermissions": turns.pending.keys().collect::<Vec<_>>(),
                });
                if let Some(turn) = turns.active_turn {
                    entry["activeTurn"] = json!(turn);
                }
                if let Some(id) = &turns.agent_session_id {
                    entry["agentSessionID"] = json!(id);
                }
                entry["interaction"] = turns.interaction.projection(turns.active_turn);
                if let Some(items) = &turns.composer_items {
                    entry["composerItems"] = json!(&**items);
                }
                entry
            })
            .collect();
        json!({ "sessions": sessions })
    }

    /// Ends the sessions of the agents `ending` selects, for example when the
    /// user withdraws `agents.run` or removes the plugin.
    pub fn end_where(&self, ending: impl Fn(&str, &str) -> bool) {
        let ending: Vec<Arc<LiveSession>> = self
            .lock()
            .values()
            .filter(|session| ending(&session.plugin_id, &session.agent_id))
            .cloned()
            .collect();
        for session in ending {
            session.mark_end(EndReason::Closed, &self.queue);
            session.request_stop(true);
        }
    }

    /// The backend ended: its CLIs end too. Runs with the backend's session
    /// lock held, so it only signals; the output threads clean up.
    pub fn backend_ended(&self, backend: &str) {
        let ending: Vec<Arc<LiveSession>> = self
            .lock()
            .values()
            .filter(|session| session.backend == backend)
            .cloned()
            .collect();
        for session in ending {
            session.mark_end(EndReason::BackendEnded, &self.queue);
            session.request_stop(true);
        }
    }

    /// Answers `lithe/host/agents/write`.
    pub fn write(
        &self,
        backend: AgentBackend<'_>,
        params: &Value,
    ) -> Result<Value, AgentHostFailure> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct WriteParams {
            session: String,
            lines: Vec<String>,
        }
        let params: WriteParams = serde_json::from_value(params.clone()).map_err(|error| {
            AgentHostFailure::new(
                codes::HOST_INVALID_PARAMS,
                format!("Invalid write: {error}"),
            )
        })?;
        let session = self.owned(&backend, &params.session)?;
        if params.lines.is_empty()
            || params.lines.len() > MAX_LINES_PER_WRITE
            || params.lines.iter().map(String::len).sum::<usize>() > MAX_AGENT_WRITE_BYTES
            || params.lines.iter().any(|line| line.contains(['\n', '\r']))
        {
            return Err(AgentHostFailure::new(
                codes::HOST_INVALID_PARAMS,
                "A write carries 1 to 256 lines of at most 16 MiB in total, without line breaks.",
            ));
        }
        session.activity.touch();
        match session.input.try_send(params.lines) {
            Ok(()) => Ok(json!({})),
            Err(TrySendError::Full(_)) => Err(AgentHostFailure::new(
                codes::HOST_LIMIT_EXCEEDED,
                "The agent CLI is not reading its input; try again later.",
            )),
            Err(TrySendError::Disconnected(_)) => Err(AgentHostFailure::new(
                codes::HOST_NOT_FOUND,
                "The agent session has ended.",
            )),
        }
    }

    /// Answers `lithe/host/agents/report`: checks the events against the
    /// session's turns and queues them for the host.
    pub fn report(
        &self,
        runtime: &Arc<Runtime>,
        backend: AgentBackend<'_>,
        params: &Value,
    ) -> Result<Value, AgentHostFailure> {
        let refuse = |code: &'static str, message: String| {
            log(
                "agent.report.rejected",
                [("plugin", json!(backend.plugin_id)), ("code", json!(code))],
            );
            AgentHostFailure::new(code, message)
        };
        let session_id = params
            .get("session")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let session = self.owned(&backend, session_id)?;
        let Some(raw) = params.get("events").and_then(Value::as_array) else {
            return Err(refuse(
                codes::HOST_INVALID_PARAMS,
                "A report carries an events array.".to_string(),
            ));
        };
        if params.as_object().is_some_and(|object| object.len() != 2)
            || raw.is_empty()
            || raw.len() > MAX_EVENTS_PER_REPORT
        {
            return Err(refuse(
                codes::HOST_INVALID_PARAMS,
                "A report carries session and 1 to 256 events.".to_string(),
            ));
        }
        let mut events = Vec::with_capacity(raw.len());
        for (index, event) in raw.iter().enumerate() {
            let event: SessionEvent = serde_json::from_value(event.clone()).map_err(|_| {
                refuse(
                    codes::HOST_INVALID_PARAMS,
                    format!("Event {index} of the report is malformed."),
                )
            })?;
            events.push(event);
        }
        let mut state = session.lock_turns();
        let steering = state.interaction.steering.clone();
        let cancelled = state.interaction.stopping
            || events.iter().any(|event| {
                matches!(event, SessionEvent::TurnEnded(ended) if ended.reason == crate::events::StopReason::Cancelled)
            });
        let changed = events.iter().any(|event| {
            matches!(
                event,
                SessionEvent::InteractionCapabilities(_)
                    | SessionEvent::QuestionRequested(_)
                    | SessionEvent::QuestionClosed(_)
                    | SessionEvent::QuestionAnswered(_)
                    | SessionEvent::InputResolved(_)
                    | SessionEvent::TurnEnded(_)
            )
        });
        let events = state
            .apply(&events)
            .map_err(|ReportRefusal { code, message }| refuse(code, message))?;
        for event in &events {
            if let SessionEvent::InputResolved(input) = event {
                if !input.accepted && input.code.as_deref() != Some("cancelled") {
                    crate::interaction::failed(
                        &session,
                        AGENTS_DID_PROMPT,
                        input.code.as_deref().unwrap_or("agents.inputRejected"),
                    );
                }
            }
            if matches!(event, SessionEvent::ToolCall(_)) {
                session.activity.used_tool(crate::now_ms());
            }
            if let SessionEvent::RateLimits(limits) = event {
                runtime.records.note_rate_limits(
                    &crate::catalog::record_key(&session.plugin_id, &session.agent_id),
                    limits.clone(),
                    crate::now_ms(),
                );
            }
            let mut value = serde_json::to_value(event).expect("session events serialize to JSON");
            if matches!(event, SessionEvent::InputResolved(_)) {
                value["content"] = json!(steering);
            }
            self.queue.push(&session.id, value);
        }
        if changed {
            // A steer with no CLI acknowledgement must remain recoverable when its
            // target turn ends; do not carry it into the next turn.
            if state.active_turn.is_none() {
                if let Some(input) = state.interaction.steering.take() {
                    let mut event = json!({"kind":"inputResolved", "turn":input.turn,"input":input.id,"accepted":false,"content":&*input});
                    if cancelled {
                        event["code"] = json!("cancelled");
                    } else {
                        crate::interaction::failed(
                            &session,
                            AGENTS_DID_PROMPT,
                            "agents.turnChanged",
                        );
                    }
                    self.queue.push(&session.id, event);
                }
            }
            crate::interaction::advance(runtime, &session, &mut state);
            crate::interaction::publish(runtime, &session, &state);
        }
        Ok(json!({}))
    }

    fn owned(
        &self,
        backend: &AgentBackend<'_>,
        session: &str,
    ) -> Result<Arc<LiveSession>, AgentHostFailure> {
        self.get(session)
            .filter(|live| live.owned_by(backend))
            .ok_or_else(|| {
                AgentHostFailure::new(
                    codes::HOST_NOT_FOUND,
                    "The backend runs no agent session with this ID.",
                )
            })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartRequest {
    #[serde(rename = "pluginID")]
    plugin_id: String,
    #[serde(rename = "agentID")]
    agent_id: String,
    /// The directory the agent works in.
    cwd: String,
    /// The agent's tool as the host resolved it from the plugin's
    /// `requiresTools`.
    tool_path: String,
    /// The workspace root the session belongs to, so the backend of that
    /// workspace translates it.
    #[serde(rename = "rootURI", default)]
    root_uri: Option<String>,
    /// The agent CLI's own ID of a session to resume.
    #[serde(default)]
    resume: Option<String>,
    #[serde(default)]
    projection: bool,
    /// View whose retained rows precede this resumed process.
    previous_view: Option<String>,
    /// Whether the user trusts the workspace.
    #[serde(default)]
    workspace_trusted: bool,
    /// Variables the host adds to the CLI's environment, for example the
    /// login shell's `PATH`.
    #[serde(default)]
    environment: BTreeMap<String, String>,
}

/// The refusal of `action` on a session by anyone but the user, for
/// [`require_user`].
pub(crate) fn user_action_required(action: &str) -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agents.userActionRequired",
        &format!("Only the user can {action} an agent session."),
    )
}

/// `agents.start`: starts a native session of an agent.
pub(crate) fn start(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    let request: StartRequest = crate::decode(payload)?;
    let plugin_id = request.plugin_id.clone();
    let agent_id = request.agent_id.clone();
    let outcome = start_checked(runtime, request);
    if let Err(error) = &outcome {
        log(
            "agent.session.start_failed",
            [
                ("plugin", json!(plugin_id)),
                ("agent", json!(agent_id)),
                (
                    "reason",
                    json!(error.details.as_deref().unwrap_or("agents.startFailed")),
                ),
            ],
        );
    }
    outcome
}

fn start_checked(runtime: &Arc<Runtime>, request: StartRequest) -> Result<Value, CoreError> {
    require_user(|| user_action_required("start"))?;
    if lithe_workspace::is_remote() {
        return Err(refusal(
            ErrorCode::NotSupported,
            "agents.remoteWorkspace",
            "Agent sessions run only in local workspaces.",
        ));
    }
    if !request.workspace_trusted {
        return Err(refusal(
            ErrorCode::PermissionDenied,
            "agents.untrustedWorkspace",
            "Agent sessions run only in trusted workspaces.",
        ));
    }
    let Some(agent) = runtime.catalog.find(&request.plugin_id, &request.agent_id) else {
        return Err(refusal(
            ErrorCode::EntryNotFound,
            "agents.unknownAgent",
            "No installed plugin declares this agent.",
        ));
    };
    if !agent.may_run {
        return Err(refusal(
            ErrorCode::PermissionDenied,
            "agents.runNotGranted",
            "The user has not allowed this plugin to run its agents.",
        ));
    }
    let Some(native) = agent.agent.native.clone() else {
        return Err(refusal(
            ErrorCode::NotSupported,
            "agents.noNativeMode",
            "The agent has no native session mode.",
        ));
    };
    if runtime.live.running(&request.plugin_id, &request.agent_id) >= MAX_SESSIONS_PER_AGENT {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.tooManySessions",
            "This agent already runs as many sessions as Lithe allows.",
        ));
    }
    let cwd = PathBuf::from(&request.cwd);
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.invalidDirectory",
            "The agent's working directory is not an existing absolute directory.",
        ));
    }
    let tool = PathBuf::from(&request.tool_path);
    if !tool.is_absolute() || !tool.is_file() {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.toolNotFound",
            "The agent's tool is not an existing absolute file.",
        ));
    }
    check_environment(&request.environment)?;
    if request
        .resume
        .as_deref()
        .is_some_and(|resume| resume.is_empty() || resume.len() > 1024)
    {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.invalidResume",
            "The session to resume has an empty or overlong ID.",
        ));
    }

    let link = &runtime.link;
    let Some(backend) = link.session_for(
        &request.plugin_id,
        &native.function,
        request.root_uri.as_deref(),
    ) else {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.backendUnavailable",
            "The agent plugin's backend is not running.",
        ));
    };
    let answer = link
        .call(
            &backend,
            &request.plugin_id,
            &native.function,
            lithe_plugin_agents::launch_params(
                &request.agent_id,
                &request.cwd,
                request.resume.as_deref(),
            ),
            Duration::from_millis(native.timeout_milliseconds()),
        )
        .map_err(|failure| {
            CoreError::new(
                ErrorCode::ProcessFailed,
                "The agent plugin could not prepare the session.",
            )
            .with_details(launch_failure_code(&failure.code))
        })?;
    let launch =
        lithe_plugin_agents::decode_native_launch(&agent.agent, answer).map_err(|rejection| {
            CoreError::new(ErrorCode::InvalidRequest, rejection.message)
                .with_details(rejection.code)
        })?;

    // No engine callback may wait for delivery, stdin, or a process-tree
    // walk. Reserve a worker before launching: thread exhaustion later
    // cannot leave a live CLI without an independent shutdown path.
    let (signal, shutdown) = mpsc::sync_channel::<Arc<LiveSession>>(1);
    if !spawn("agent-backend-end", move || {
        if let Ok(session) = shutdown.recv() {
            session.stop();
        }
    }) {
        return Err(refusal(
            ErrorCode::ProcessStartFailed,
            "agents.processStartFailed",
            "Could not reserve cleanup for the agent CLI.",
        ));
    }
    let (errors_finished, errors_done) = mpsc::sync_channel(1);

    let streams = link
        .launcher()
        .launch(LspProcessSpec {
            remote_commands: Vec::new(),
            remote_executable: None,
            remote_path_prepend: Vec::new(),
            executable: tool,
            arguments: launch.arguments,
            working_directory: cwd,
            environment: request.environment,
        })
        .map_err(|_| {
            refusal(
                ErrorCode::ProcessStartFailed,
                "agents.processStartFailed",
                "Could not start the agent CLI.",
            )
        })?;

    let id = format!(
        "agent-{}",
        runtime.live.next_id.fetch_add(1, Ordering::Relaxed) + 1
    );
    let (input, input_queue) = mpsc::sync_channel(WRITE_QUEUE);
    let (interaction_sender, interaction_receiver) = mpsc::sync_channel(64);
    let session = Arc::new(LiveSession {
        id: id.clone(),
        plugin_id: request.plugin_id.clone(),
        agent_id: request.agent_id.clone(),
        backend: backend.clone(),
        image_types: native.image_types.clone(),
        resumed: request.resume.is_some(),
        activity: crate::idle::Activity::new(),
        started: Instant::now(),
        handle: streams.handle.clone(),
        input,
        turns: Mutex::new(TurnState::default()),
        interaction_sender,
        end: Mutex::new(None),
        shutdown: Mutex::new(Some(signal)),
        force_shutdown: AtomicBool::new(false),
        terminated: Once::new(),
        outputs_closed: Once::new(),
        errors_done: Mutex::new(errors_done),
        stderr_tail: Mutex::new(VecDeque::new()),
    });
    if request.projection {
        runtime.live.queue.views.open_live(
            &id,
            crate::catalog::record_key(&request.plugin_id, &request.agent_id),
            &request.cwd,
            request
                .resume
                .as_ref()
                .and(request.previous_view.as_deref()),
            &runtime.catalog,
        );
    }
    runtime.live.lock().insert(id.clone(), session.clone());

    let mut started = lithe_plugin_agents::launch_params(
        &request.agent_id,
        &request.cwd,
        request.resume.as_deref(),
    );
    started["session"] = json!(id);
    // Older hosts reject unknown `toolCall` fields, so a backend sends a
    // tool call's `command` only after Core says here that it takes one.
    started["toolCommands"] = true.into();
    started["composerItems"] = true.into();
    if link.notify(&backend, AGENTS_DID_START, started).is_err() {
        runtime.live.queue.views.release(&id);
        runtime.live.lock().remove(&id);
        session.terminate();
        if let Err(error) = streams.handle.dispose(DISPOSE_TIMEOUT) {
            // The refusal below says why the start failed; this says what it
            // left: a CLI that may still be running.
            log_cleanup_failed(&request.plugin_id, &request.agent_id, &id, &error);
        }
        return Err(refusal(
            ErrorCode::ProcessFailed,
            "agents.backendUnavailable",
            "The agent plugin's backend stopped while the session started.",
        ));
    }

    let mut event = json!({
        "kind": "started",
        "pluginID": request.plugin_id,
        "agentID": request.agent_id,
        "mode": "native",
    });
    if let Some(resume) = &request.resume {
        event["resume"] = json!(resume);
    }
    runtime.live.queue.push(&id, event);
    log(
        "agent.session.started",
        [
            ("plugin", json!(session.plugin_id)),
            ("agent", json!(session.agent_id)),
            ("session", json!(id)),
            ("mode", json!("native")),
        ],
    );

    {
        let owner = Arc::downgrade(runtime);
        let target = Arc::downgrade(&session);
        if !spawn("agent-interaction", move || {
            crate::interaction::worker(owner, target, interaction_receiver)
        }) {
            session.mark_end(EndReason::Failed, &runtime.live.queue);
            session.request_stop(true);
        }
    }
    crate::interaction::publish(runtime, &session, &session.lock_turns());
    // A stream thread that cannot start ends the session as failed: without
    // its input the CLI never gets the backend's writes, and without a stderr
    // reader the CLI can block on a full pipe. The session already started,
    // so the host still gets its `exited` event.
    let handle = streams.handle.clone();
    let input_started = spawn("agent-input", move || write_input(handle, input_queue));
    let errors_session = session.clone();
    let errors = streams.errors;
    let errors_started = spawn("agent-errors", move || {
        read_errors(&errors_session, errors);
        // Disconnect on EOF, failure, or if the thread never starts.
        drop(errors_finished);
    });
    if !(input_started && errors_started) {
        session.mark_end(EndReason::Failed, &runtime.live.queue);
        session.request_stop(true);
    }
    let output_runtime = runtime.clone();
    let output_session = session.clone();
    let output = streams.output;
    let output_started = spawn("agent-output", move || {
        read_output(&output_runtime, &output_session, output);
        finish(&output_runtime, &output_session);
    });
    if !output_started {
        // Only the output thread ends a session, so end this one here.
        session.mark_end(EndReason::Failed, &runtime.live.queue);
        session.terminate();
        finish(runtime, &session);
    }
    Ok(json!({ "session": id, "mode": "native" }))
}

fn launch_failure_code(code: &str) -> &'static str {
    if code == "requestTimeout" || code.ends_with(".timeout") {
        "agents.launchTimeout"
    } else {
        "agents.launchFailed"
    }
}

fn check_environment(environment: &BTreeMap<String, String>) -> Result<(), CoreError> {
    if is_valid_environment(environment) {
        return Ok(());
    }
    Err(refusal(
        ErrorCode::InvalidRequest,
        "agents.invalidEnvironment",
        "The environment for the agent CLI is invalid.",
    ))
}

/// Whether `environment`, variables the host adds to a process Core starts,
/// is within the bounds Core takes: at most 256 variables, each name 1–256
/// bytes without `=` or NUL and each value at most 32 KiB without NUL.
pub(crate) fn is_valid_environment(environment: &BTreeMap<String, String>) -> bool {
    environment.len() <= MAX_ENVIRONMENT_VARIABLES
        && environment.iter().all(|(name, value)| {
            !name.is_empty()
                && name.len() <= 256
                && !name.contains(['=', '\0'])
                && value.len() <= MAX_ENVIRONMENT_VALUE_BYTES
                && !value.contains('\0')
        })
}

#[cfg(test)]
thread_local! {
    /// Thread names [`spawn`] refuses on this thread, standing in for a
    /// thread the system cannot start.
    pub(crate) static REFUSED_THREADS: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Starts a named thread; false when the system could not start it.
fn spawn(name: &'static str, work: impl FnOnce() + Send + 'static) -> bool {
    #[cfg(test)]
    if REFUSED_THREADS.with(|refused| refused.borrow().contains(&name)) {
        return false;
    }
    thread::Builder::new()
        .name(name.to_string())
        .spawn(work)
        .is_ok()
}

fn write_input(handle: Arc<dyn LspProcessHandle>, queue: Receiver<Vec<String>>) {
    for lines in queue {
        for line in lines {
            let mut frame = line.into_bytes();
            frame.push(b'\n');
            if handle.write_input(&frame).is_err() {
                return;
            }
        }
    }
}

fn read_errors(session: &LiveSession, mut errors: Box<dyn Read + Send>) {
    let mut buffer = [0u8; 4096];
    loop {
        match errors.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) => {
                let mut tail = session
                    .stderr_tail
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                tail.extend(&buffer[..count]);
                let excess = tail.len().saturating_sub(STDERR_TAIL_BYTES);
                tail.drain(..excess);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

enum Line {
    Text(String),
    TooLong,
    End,
}

/// Reads one line of at most `limit` bytes, without its line break. A longer
/// line is consumed and reported as [`Line::TooLong`].
fn read_line(reader: &mut impl BufRead, limit: usize) -> io::Result<Line> {
    let mut bytes = Vec::new();
    let mut too_long = false;
    let mut read_any = false;
    loop {
        let available = match reader.fill_buf() {
            Ok(available) => available,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            if !read_any {
                return Ok(Line::End);
            }
            break;
        }
        read_any = true;
        let (used, found) = match available.iter().position(|byte| *byte == b'\n') {
            Some(index) => (index + 1, true),
            None => (available.len(), false),
        };
        let content = &available[..if found { used - 1 } else { used }];
        if !too_long {
            if bytes.len() + content.len() > limit {
                too_long = true;
                bytes = Vec::new();
            } else {
                bytes.extend_from_slice(content);
            }
        }
        reader.consume(used);
        if found {
            break;
        }
    }
    if too_long {
        return Ok(Line::TooLong);
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    Ok(Line::Text(String::from_utf8(bytes).unwrap_or_else(
        |error| String::from_utf8_lossy(error.as_bytes()).into_owned(),
    )))
}

fn read_output(runtime: &Arc<Runtime>, session: &Arc<LiveSession>, output: Box<dyn Read + Send>) {
    let mut reader = BufReader::with_capacity(64 * 1024, output);
    let mut batch: Vec<String> = Vec::new();
    let mut batch_bytes = 0usize;
    loop {
        let line = read_line(&mut reader, MAX_OUTPUT_LINE_BYTES);
        let ended = match line {
            Ok(Line::Text(line)) => {
                batch_bytes += line.len();
                batch.push(line);
                false
            }
            Ok(Line::TooLong) => {
                runtime
                    .live
                    .queue
                    .push(&session.id, json!({ "kind": "outputLineDropped" }));
                false
            }
            Ok(Line::End) | Err(_) => true,
        };
        let flush = ended
            || batch.len() >= MAX_OUTPUT_BATCH_LINES
            || batch_bytes >= MAX_OUTPUT_BATCH_BYTES
            || reader.buffer().is_empty();
        if flush && !batch.is_empty() {
            session.activity.touch();
            let lines = std::mem::take(&mut batch);
            batch_bytes = 0;
            let params = json!({ "session": session.id, "lines": lines });
            if runtime
                .link
                .notify(&session.backend, AGENTS_DID_OUTPUT, params)
                .is_err()
            {
                // The backend can no longer translate the CLI: end it rather
                // than let it act without anyone seeing what it does.
                session.mark_end(EndReason::Failed, &runtime.live.queue);
                session.terminate();
                return;
            }
        }
        if ended {
            return;
        }
    }
}

/// Logs that Core could not reap the CLI of a session, which may still be
/// running. The error is redacted and carries Core's code, never the CLI's
/// arguments or output.
fn log_cleanup_failed(plugin: &str, agent: &str, session: &str, error: &CoreError) {
    log(
        "agent.session.cleanup_failed",
        [
            ("plugin", json!(plugin)),
            ("agent", json!(agent)),
            ("session", json!(session)),
            (
                "error",
                json!(lithe_request_context::events::redact(&error.message)),
            ),
            (
                "error_code",
                serde_json::to_value(&error.code).expect("Core error codes encode"),
            ),
            ("error_domain", json!("core")),
        ],
    );
}

fn finish(runtime: &Arc<Runtime>, session: &Arc<LiveSession>) {
    let handle = &session.handle;
    let deadline = Instant::now() + EXIT_WAIT;
    let mut status = handle.exit_status();
    while status.is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
        status = handle.exit_status();
    }
    if status.is_none() {
        session.terminate();
    }
    // `agent.session.finished` says only that the session failed; this says
    // what it left: a CLI that may still be running.
    let disposed = match handle.dispose(DISPOSE_TIMEOUT) {
        Ok(()) => true,
        Err(error) => {
            log_cleanup_failed(&session.plugin_id, &session.agent_id, &session.id, &error);
            false
        }
    };
    session
        .shutdown
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    session.close_outputs();
    let exit_code = status.or_else(|| handle.exit_status()).flatten();
    session.mark_end(EndReason::Exited, &runtime.live.queue);
    let reason = if disposed {
        session.end_reason()
    } else {
        EndReason::Failed
    };

    // log-exempt: expected absence: The interaction worker may already have ended.
    let _ = session
        .interaction_sender
        .try_send(crate::interaction::Delivery::Shutdown);
    runtime.live.lock().remove(&session.id);
    if reason != EndReason::BackendEnded {
        let mut params = json!({ "session": session.id });
        if let Some(code) = exit_code {
            params["exitCode"] = json!(code);
        }
        // A backend that missed the exit keeps the session as running until it
        // stops. One that is already stopping, as when the host closes a
        // project and then stops the plugin servers, holds no session to fix.
        if runtime
            .link
            .notify(&session.backend, AGENTS_DID_EXIT, params)
            .is_err()
            && runtime.link.backend_ready(&session.backend)
        {
            crate::interaction::failed(session, AGENTS_DID_EXIT, "agents.backendUnavailable");
        }
    }
    let mut event = json!({ "kind": "exited", "reason": reason.token() });
    if let Some(code) = exit_code {
        event["exitCode"] = json!(code);
    }
    let tail = session.stderr_tail();
    if !tail.trim().is_empty() {
        event["stderrTail"] = json!(tail);
    }
    runtime.live.queue.push(&session.id, event);

    let mut fields = vec![
        ("session", json!(session.id)),
        ("reason", json!(reason.token())),
        (
            "duration_ms",
            json!(u64::try_from(session.started.elapsed().as_millis()).unwrap_or(u64::MAX)),
        ),
    ];
    if let Some(code) = exit_code {
        fields.push(("exit_code", json!(code)));
    }
    log_fields("agent.session.finished", fields.into_iter());
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionRequest {
    session: String,
}

/// Describes one prompt attachment for the backend the way an ACP client
/// sends content blocks: a file whose first bytes name an image type the
/// agent declared is an `image`; anything else, another file or a directory,
/// is a `file` link, like ACP's `resource_link`, that the backend names in
/// the prompt text. Core reads only the first bytes and sets no size limit.
/// The path never reaches logs or refusals.
fn attachment(path: &str, image_types: &[String]) -> Result<Value, CoreError> {
    let invalid = || {
        refusal(
            ErrorCode::InvalidRequest,
            "agents.invalidAttachment",
            "An attachment is an absolute path to an existing file or directory.",
        )
    };
    let file = Path::new(path);
    if !file.is_absolute() {
        return Err(invalid());
    }
    let metadata = std::fs::metadata(file).map_err(|_| invalid())?;
    let uri = if metadata.is_dir() {
        url::Url::from_directory_path(file)
    } else {
        url::Url::from_file_path(file)
    }
    .map_err(|()| invalid())?;
    let name = file.file_name().map_or_else(
        || path.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut described = json!({ "type": "file", "path": path, "name": name, "uri": uri.as_str() });
    if let Some(mime_type) = metadata
        .is_file()
        .then(|| sniffed_image_type(file))
        .flatten()
        .filter(|kind| image_types.iter().any(|declared| declared == kind))
    {
        described["type"] = json!("image");
        described["mimeType"] = json!(mime_type);
    }
    Ok(described)
}

/// The image type a file's first bytes name, if Core can read them and knows
/// the type. A file Core cannot read stays a link; the CLI reports it.
fn sniffed_image_type(path: &Path) -> Option<&'static str> {
    let file = std::fs::File::open(path).ok()?;
    let mut head = Vec::with_capacity(IMAGE_SIGNATURE_BYTES as usize);
    file.take(IMAGE_SIGNATURE_BYTES)
        .read_to_end(&mut head)
        .ok()?;
    image_type(&head)
}

/// The type an image's first bytes name, if Core knows it.
pub(crate) fn image_type(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// `agents.prompt`: sends the user's prompt, with any attached files and
/// images, as the next turn.
pub(crate) fn prompt(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PromptRequest {
        session: String,
        text: String,
        #[serde(default)]
        attachments: Vec<AttachmentRequest>,
        #[serde(default)]
        references: Vec<crate::composer::Reference>,
        #[serde(default = "default_input_mode")]
        mode: String,
        #[serde(rename = "expectedTurn", default)]
        expected_turn: Option<u64>,
        #[serde(rename = "retrySerial", default)]
        retry_serial: Option<u64>,
    }
    fn default_input_mode() -> String {
        "send".into()
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct AttachmentRequest {
        path: String,
    }
    let request: PromptRequest = crate::composer::decode(payload)?;
    require_user(|| user_action_required("prompt"))?;
    crate::composer::check_references(&request.references)?;
    let references = crate::composer::reconcile(&request.text, request.references);
    if request.text.len() > MAX_PROMPT_BYTES
        || (request.text.trim().is_empty() && request.attachments.is_empty())
    {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.invalidPrompt",
            "A prompt has text of at most 1 MiB, or attachments.",
        ));
    }
    if request.attachments.len() > MAX_PROMPT_ATTACHMENTS {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.tooManyAttachments",
            "A prompt carries at most 64 attachments.",
        ));
    }
    let session = runtime.live.session(&request.session)?;
    let attachments = request
        .attachments
        .iter()
        .map(|attached| attachment(&attached.path, &session.image_types))
        .collect::<Result<Vec<_>, _>>()?;
    let mut state = session.lock_turns();
    if state.interaction.closed {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.unknownSession",
            "The agent session is closing.",
        ));
    }
    let mode = request.mode.as_str();
    if !matches!(mode, "send" | "queue" | "steer") {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.invalidInputMode",
            "Input mode must be send, queue or steer.",
        ));
    }
    if let Some(serial) = request.retry_serial {
        if mode != "send" {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agents.invalidInputMode",
                "Retrying a prompt requires send mode.",
            ));
        }
        let paths = request
            .attachments
            .iter()
            .map(|a| a.path.as_str())
            .collect::<Vec<_>>();
        let eligible = runtime.live.queue.views.get(&session.id).is_some_and(|v| {
            v.lock().unwrap_or_else(PoisonError::into_inner).can_retry(
                serial,
                &request.text,
                &paths,
            )
        });
        if !eligible {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agents.retryUnavailable",
                "The original prompt is no longer available.",
            ));
        }
    }
    if mode == "steer" {
        crate::interaction::check_steer(&state, request.expected_turn)?;
    }
    if mode == "send" && (state.active_turn.is_some() || !state.interaction.queue.is_empty()) {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.turnInProgress",
            "Send a running-turn input or queue this prompt.",
        ));
    }
    let bytes = crate::composer::reference_bytes(&references)
        + request.text.len()
        + attachments
            .iter()
            .map(|v| v.to_string().len())
            .sum::<usize>();
    if mode == "queue"
        && (state.interaction.queued_count() >= crate::interaction::MAX_QUEUED_INPUTS
            || state.interaction.queued_bytes() + bytes > crate::interaction::MAX_QUEUE_BYTES)
    {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.queueFull",
            "The queue holds at most eight prompts and four MiB; remove or send an entry first.",
        ));
    }
    state.interaction.next_input += 1;
    let turn = if mode == "steer" {
        state.active_turn.unwrap_or(0)
    } else {
        state.last_turn + 1
    };
    let input = Arc::new(crate::interaction::Input {
        id: if mode == "send" {
            String::new()
        } else {
            format!("input-{}", state.interaction.next_input)
        },
        text: request.text,
        attachments,
        references,
        turn,
    });
    let (ack, receiver) = mpsc::sync_channel(1);
    if mode == "queue" {
        state.interaction.queue.push_back(input.clone());
        crate::interaction::advance(runtime, &session, &mut state);
    } else if mode == "steer" {
        crate::interaction::steer(runtime, &session, &mut state, input.clone())?;
    } else {
        crate::interaction::send_prompt(&session, &input, mode, Some(ack))?;
        state.interaction.paused = false;
        state.start_turn();
        runtime.live.queue.project_input(
            &session.id,
            || json!({"kind":"promptDispatched","turn":turn,"content":&*input}),
        );
        runtime
            .live
            .queue
            .push(&session.id, json!({"kind":"turnStarted", "turn":turn}));
    }
    crate::interaction::publish(runtime, &session, &state);
    drop(state);
    if mode == "send" {
        crate::interaction::delivered(receiver)?;
    }
    if mode == "send" {
        Ok(json!({"turn":turn}))
    } else {
        Ok(json!({"turn":turn,"input":input.id}))
    }
}

/// `agents.cancel`: pauses the queue and waits for the CLI's turn end.
pub(crate) fn cancel(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    let request: SessionRequest = crate::decode(payload)?;
    require_user(|| user_action_required("stop"))?;
    let session = runtime.live.session(&request.session)?;
    let mut state = session.lock_turns();
    let Some(turn) = state.active_turn else {
        return Err(refusal(
            ErrorCode::InvalidRequest,
            "agents.noTurnInProgress",
            "The agent is not working on a prompt.",
        ));
    };
    let (ack, receiver) = mpsc::sync_channel(1);
    let wait = !state.interaction.stopping;
    if wait {
        crate::interaction::send(
            &session,
            crate::interaction::Delivery::Notify {
                method: AGENTS_DID_CANCEL,
                params: json!({"session":session.id,"turn":turn}),
                input: None,
                question: None,
                ack: Some(ack),
            },
        )?;
        state.interaction.stopping = true;
        state.interaction.paused = true;
        crate::interaction::publish(runtime, &session, &state);
    }
    drop(state);
    if wait {
        crate::interaction::delivered(receiver)?;
    }
    Ok(json!({"turn":turn}))
}

/// `agents.respondPermission`: the user's answer to a permission request.
pub(crate) fn respond_permission(
    runtime: &Arc<Runtime>,
    payload: Value,
) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PermissionAnswer {
        session: String,
        permission: String,
        option: String,
    }
    let request: PermissionAnswer = crate::decode(payload)?;
    require_user(|| user_action_required("answer a permission request of"))?;
    let session = runtime.live.session(&request.session)?;
    let turn = session
        .lock_turns()
        .decide(&request.permission, &request.option)
        .map_err(|code| {
            refusal(
                ErrorCode::InvalidRequest,
                code,
                "The agent is not waiting for this answer.",
            )
        })?;
    runtime.live.queue.push(
        &session.id,
        json!({
            "kind": "permissionDecided",
            "turn": turn,
            "permission": request.permission,
            "option": request.option,
        }),
    );
    runtime
        .link
        .notify(
            &session.backend,
            AGENTS_DID_DECIDE_PERMISSION,
            json!({
                "session": session.id,
                "turn": turn,
                "permission": request.permission,
                "option": request.option,
            }),
        )
        .map_err(|_| {
            refusal(
                ErrorCode::ProcessFailed,
                "agents.backendUnavailable",
                "The agent plugin's backend did not take the answer.",
            )
        })?;
    Ok(json!({ "turn": turn }))
}

/// `agents.setConfigOption`: the value the user picked for one of the
/// session's settings. The backend applies it when the agent can take it,
/// which may be the next turn, and reports the settings again.
pub(crate) fn set_config_option(
    runtime: &Arc<Runtime>,
    payload: Value,
) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ConfigAnswer {
        session: String,
        option: String,
        value: String,
    }
    let request: ConfigAnswer = crate::decode(payload)?;
    require_user(|| user_action_required("change a setting of"))?;
    let session = runtime.live.session(&request.session)?;
    session
        .lock_turns()
        .check_config(&request.option, &request.value)
        .map_err(|code| {
            refusal(
                ErrorCode::InvalidRequest,
                code,
                "The agent did not offer this setting or value.",
            )
        })?;
    runtime
        .link
        .notify(
            &session.backend,
            AGENTS_DID_SET_CONFIG_OPTION,
            json!({
                "session": session.id,
                "option": request.option,
                "value": request.value,
            }),
        )
        .map_err(|_| {
            refusal(
                ErrorCode::ProcessFailed,
                "agents.backendUnavailable",
                "The agent plugin's backend did not take the setting.",
            )
        })?;
    Ok(json!({}))
}

/// `agents.close`: closes the CLI's input, then ends it if it does not exit.
/// With `idleMilliseconds` it ends only a session nobody has used for that
/// long and that loses nothing by it ([`crate::idle`]), and answers whether
/// it did.
pub(crate) fn close(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct CloseRequest {
        session: String,
        #[serde(default)]
        idle_milliseconds: Option<u64>,
    }
    let request: CloseRequest = crate::decode(payload)?;
    let session = runtime.live.session(&request.session)?;
    let Some(idle) = request.idle_milliseconds else {
        end(runtime, &session, EndReason::Closed);
        return Ok(json!({}));
    };
    match crate::idle::reserve(runtime, &session, Duration::from_millis(idle)) {
        Ok(()) => {
            end(runtime, &session, EndReason::Idle);
            Ok(json!({ "closed": true }))
        }
        Err(kept) => Ok(kept.answer()),
    }
}

fn end(runtime: &Runtime, session: &Arc<LiveSession>, reason: EndReason) {
    session.mark_end(reason, &runtime.live.queue);
    session.handle.close_input();
    session.request_stop(false);
}

/// `agents.waitEvents`: the next session events for the host.
pub(crate) fn wait_events(runtime: &Arc<Runtime>, payload: Value) -> Result<Value, CoreError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct WaitRequest {
        #[serde(default)]
        after: u64,
        #[serde(default)]
        timeout_milliseconds: u64,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        acknowledge: Vec<u64>,
        #[serde(default)]
        compact: bool,
        #[serde(default)]
        views: Option<BTreeMap<String, u64>>,
    }
    let request: WaitRequest = crate::decode(payload)?;
    if request.acknowledge.len() > 512 {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "At most 512 recovery sequences may be acknowledged.",
        ));
    }
    runtime.live.queue.acknowledge(&request.acknowledge);
    let mut batch = runtime.live.queue.wait_mode(
        request.after,
        Duration::from_millis(request.timeout_milliseconds),
        request.limit.unwrap_or(256),
        request.compact,
        request.views.as_ref(),
    );
    if let Some(views) = request.views.filter(|_| request.compact) {
        let mut inline = serde_json::Map::new();
        for (id, after) in views {
            if let Some(view) = runtime.live.queue.views.get(&id) {
                if let Some(change) = view
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .inline_text(after)
                {
                    inline.insert(id, change);
                }
            }
        }
        if !inline.is_empty() {
            if let Some(events) = batch["events"].as_array_mut() {
                events.retain(|e| {
                    e["event"]["kind"] != "message"
                        || !inline.contains_key(e["session"].as_str().unwrap_or_default())
                });
            }
            batch["inline"] = Value::Object(inline);
        }
    }
    Ok(batch)
}
