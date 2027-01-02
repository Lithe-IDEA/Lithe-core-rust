//! Session lifecycle: reader, monitor and maintenance threads, deadlines, process exit,
//! failure, shutdown and ordered writes.

use super::*;

/// Caps each condvar wait inside `wait_events` so cooperative cancellation
/// wakes a blocked caller promptly instead of waiting out a multi-second timeout.
const WAIT_EVENTS_CANCEL_POLL_SLICE: Duration = Duration::from_millis(100);

pub(crate) const STDERR_FLUSH_GRACE: Duration = Duration::from_millis(50);

/// Keep the partial line reachable at the end of the grace period even if
/// a child inherited the write end of the pipe and no EOF will arrive.
#[derive(Default)]
pub(super) struct SessionStderr {
    capture: Mutex<Option<(Instant, StderrLines)>>,
    finished: Condvar,
}

impl RuntimeSession {
    #[cfg(test)]
    pub(crate) fn stop(self: &Arc<Self>) -> Result<StopServerResponse, CoreError> {
        self.stop_and_wait(None)
    }

    pub(crate) fn stop_and_wait(
        self: &Arc<Self>,
        wait_milliseconds: Option<u64>,
    ) -> Result<StopServerResponse, CoreError> {
        // The bound starts at entry: queueing the shutdown frame never waits on the
        // outbound writer, so the whole call stays within waitMilliseconds.
        let wait_ms = wait_milliseconds.unwrap_or(0).min(MAX_STOP_WAIT_MS);
        let deadline = Instant::now().checked_add(Duration::from_millis(wait_ms));
        self.initiate_stop()?;
        let mut state = self.lock_state()?;
        if wait_ms == 0 || state.lifecycle.is_disposable() {
            return Ok(StopServerResponse {
                state: state.lifecycle,
                disposable: state.lifecycle.is_disposable(),
            });
        }
        loop {
            lithe_protocol::cancellation::check()?;
            if state.lifecycle.is_disposable() {
                return Ok(StopServerResponse {
                    state: state.lifecycle,
                    disposable: true,
                });
            }
            let Some(remaining) = deadline.map(|d| d.saturating_duration_since(Instant::now()))
            else {
                return Ok(StopServerResponse {
                    state: state.lifecycle,
                    disposable: false,
                });
            };
            if remaining.is_zero() {
                return Ok(StopServerResponse {
                    state: state.lifecycle,
                    disposable: false,
                });
            }
            let slice = remaining.min(WAIT_EVENTS_CANCEL_POLL_SLICE);
            state = self
                .event_signal
                .wait_timeout(state, slice)
                .map_err(|_| {
                    CoreError::new(
                        ErrorCode::Unknown,
                        "Language-server stop wait lock was poisoned.",
                    )
                })?
                .0;
        }
    }

    /// Queues the shutdown frame for the session's outbound maintenance writer. Stop never
    /// writes on the caller's thread: a stdin write can block until the process drains it, and
    /// that must not hold a bounded `stopServer` past its wait. The monitor's shutdown and
    /// maintenance-write deadlines terminate a process that cannot drain its queue.
    ///
    /// A session that has not initialized yet is terminated instead of shut down, and that
    /// termination runs on a session-owned thread as well: terminating a remote process is a
    /// bounded but blocking round trip, and the stop receipt must not wait for it.
    fn initiate_stop(self: &Arc<Self>) -> Result<(), CoreError> {
        let force_kill = {
            let mut state = self.lock_state()?;
            self.prepare_stop_locked(&mut state)?
        };
        if force_kill {
            let session = Arc::clone(self);
            thread::spawn(move || session.kill_process());
        }
        Ok(())
    }

    fn prepare_stop_locked(&self, state: &mut SessionState) -> Result<bool, CoreError> {
        if state.lifecycle.is_disposable() || state.lifecycle == LspLifecycleState::Stopping {
            return Ok(false);
        }
        let shutdown = if state.client.initialized {
            Some(client_shutdown(ClientShutdownRequest {
                state: state.client.clone(),
            })?)
        } else {
            None
        };
        let mut messages = Vec::new();
        let shutdown_messages = if let Some(response) = shutdown {
            let request_id = (response.state.next_request_id - 1).to_string();
            let now = Instant::now();
            let shutdown_timeout = state.shutdown_timeout;
            state.client = response.state;
            state.pending.insert(
                request_id,
                PendingRequest {
                    kind: PendingKind::Shutdown,
                    operation_id: None,
                    method: "shutdown".to_string(),
                    document_uri: None,
                    document_version: None,
                    hover: None,
                    created_at: now,
                    deadline: Some(now + shutdown_timeout),
                },
            );
            Some(response.messages)
        } else {
            None
        };
        fail_feature_requests(
            self,
            state,
            "requestCancelled",
            "stop",
            "Language-server session is stopping.",
            None,
        );
        clear_function_registry(self, state);
        abandon_apply_edits(self, state, Some(&mut messages));
        clear_runtime_diagnostics(self, state);
        transition_locked(self, state, LspLifecycleState::Stopping, None);
        plugin_operations::abandon(&self.startup_attempt);
        state.initialize_deadline = None;
        state.shutdown_deadline = Some(Instant::now() + state.shutdown_timeout);
        if let Some(shutdown_messages) = shutdown_messages {
            messages.extend(shutdown_messages);
            state.deadline_messages.extend(messages);
            self.maintenance_wakeup.wake();
            self.monitor_wakeup.wake();
            Ok(false)
        } else {
            state.client.pending_requests.clear();
            state.pending.clear();
            Ok(true)
        }
    }

    fn emit_stderr(&self, fact: StderrFact) {
        match fact {
            StderrFact::Line {
                diagnostic,
                truncated,
            } => self.log(
                "debug",
                EngineLog::StderrReceived
                    .with_fields(json!({"diagnostic": diagnostic, "truncated": truncated})),
                "Language-server stderr",
                Some(diagnostic),
            ),
            StderrFact::Dropped(count) => self.log(
                "warning",
                EngineLog::Dropped.with_fields(json!({"count": count})),
                "Engine stderr lines dropped",
                Some(format!("count={count}")),
            ),
        }
    }

    /// Take and flush the capture exactly once, on EOF or after the grace
    /// period. Framing and emission use the same lock as this final drain.
    fn finish_stderr(&self, capture: &mut Option<(Instant, StderrLines)>) {
        if let Some((started, mut lines)) = capture.take() {
            lines.finish(started.elapsed().as_millis() as u64, |fact| {
                self.emit_stderr(fact)
            });
            self.stderr.finished.notify_all();
        }
    }

    pub(crate) fn wait_stderr_reader(&self, timeout: Duration) {
        let capture = self
            .stderr
            .capture
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (mut capture, _) = self
            .stderr
            .finished
            .wait_timeout_while(capture, timeout, |capture| capture.is_some())
            .unwrap_or_else(|error| error.into_inner());
        self.finish_stderr(&mut capture);
    }

    pub(crate) fn poll_events(&self) -> Result<Vec<LspRuntimeEvent>, CoreError> {
        let mut state = self.lock_state()?;
        Ok(state.events.drain(..).collect())
    }

    pub(crate) fn wait_events(&self, timeout: Duration) -> Result<Vec<LspRuntimeEvent>, CoreError> {
        self.wait_events_before_wait(timeout, || {})
    }

    pub(crate) fn wait_events_before_wait(
        &self,
        timeout: Duration,
        mut on_wait: impl FnMut(),
    ) -> Result<Vec<LspRuntimeEvent>, CoreError> {
        let mut state = self.lock_state()?;
        let deadline = Instant::now() + timeout;
        loop {
            lithe_protocol::cancellation::check()?;
            if !state.events.is_empty() {
                return Ok(state.events.drain(..).collect());
            }
            if matches!(
                state.lifecycle,
                LspLifecycleState::Stopped | LspLifecycleState::Failed
            ) {
                // Returning Ok([]) here would let frontend pumps spin on Core IPC
                // forever after the terminal stateChanged event was drained.
                let details = match state.lifecycle {
                    LspLifecycleState::Failed => "sessionFailed",
                    _ => "sessionStopped",
                };
                return Err(CoreError::new(
                    ErrorCode::ProcessFailed,
                    "Language-server session is no longer running.",
                )
                .with_details(details));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(Vec::new());
            }
            on_wait();
            // Sleep in bounded slices rather than the full remaining timeout so
            // cooperative cancellation is checked on each wake. A timed-out slice
            // must loop back to check `remaining` rather than returning early.
            let slice = remaining.min(WAIT_EVENTS_CANCEL_POLL_SLICE);
            state = self
                .event_signal
                .wait_timeout(state, slice)
                .map_err(|_| {
                    CoreError::new(
                        ErrorCode::Unknown,
                        "Language-server event wait lock was poisoned.",
                    )
                })?
                .0;
        }
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Result<EngineSnapshot, CoreError> {
        let state = self.lock_state()?;
        Ok(EngineSnapshot {
            session_id: self.id.clone(),
            provider_id: self.provider_id.clone(),
            root_uri: self.root_uri.clone(),
            state: state.lifecycle,
            initialized: state.client.initialized,
            open_documents: state.client.open_documents.clone(),
            pending_operation_ids: {
                let mut ids: Vec<String> = state.request_by_operation.keys().cloned().collect();
                ids.sort();
                ids
            },
            diagnostic_versions: state.client.diagnostic_versions.clone(),
        })
    }

    pub(crate) fn spawn_readers(
        self: &Arc<Self>,
        mut stdout: Box<dyn Read + Send>,
        mut stderr: Box<dyn Read + Send>,
    ) {
        // No strong session reference may span a blocked pipe read. An
        // inherited descriptor can deliver a frame even after disposal.
        let output_owner = Arc::downgrade(self);
        thread::spawn(move || {
            let mut frame_buffer = Vec::new();
            let mut chunk = vec![0_u8; 8 * 1024];
            while output_owner
                .upgrade()
                .is_some_and(|owner| owner.active.load(Ordering::Acquire))
            {
                let read = stdout.read(&mut chunk);
                let Some(output_session) = output_owner.upgrade() else {
                    break;
                };
                if !output_session.active.load(Ordering::Acquire) {
                    break;
                }
                let _host = lithe_workspace::enter(output_session.workspace_host.clone());
                match read {
                    Ok(0) => {
                        output_session.expect_exit();
                        break;
                    }
                    Ok(count) => {
                        match parse_server_messages(ParseServerMessagesRequest {
                            buffer: std::mem::take(&mut frame_buffer),
                            chunk: chunk[..count].to_vec(),
                        }) {
                            Ok(parsed) => {
                                frame_buffer = parsed.buffer;
                                for message in parsed.messages {
                                    if let Err(error) =
                                        output_session.handle_server_message(message)
                                    {
                                        output_session.fail(
                                            "invalidServerMessage",
                                            "transport",
                                            "Language server sent an invalid message.",
                                            Some(core_error_detail(&error)),
                                            None,
                                        );
                                        output_session.kill_process();
                                        return;
                                    }
                                }
                            }
                            Err(error) => {
                                output_session.fail(
                                    "transportFailed",
                                    "transport",
                                    "Language-server stdout framing failed.",
                                    Some(core_error_detail(&error)),
                                    None,
                                );
                                output_session.kill_process();
                                return;
                            }
                        }
                    }
                    Err(error) => {
                        output_session.fail_unless_stopping(
                            "transportFailed",
                            "transport",
                            "Could not read language-server stdout.",
                            Some(error.to_string()),
                            None,
                        );
                        output_session.kill_process();
                        return;
                    }
                }
            }
        });

        *self
            .stderr
            .capture
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            Some((Instant::now(), StderrLines::default()));
        // A blocked read must not keep the session, process and event queue alive.
        let owner = Arc::downgrade(self);
        thread::spawn(move || {
            let mut chunk = [0_u8; 4096];
            loop {
                let read = stderr.read(&mut chunk);
                let Some(session) = owner.upgrade() else {
                    break;
                };
                let mut capture = session
                    .stderr
                    .capture
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                let Some((started, lines)) = capture.as_mut() else {
                    break;
                };
                match read {
                    Ok(0) => {}
                    Ok(count) => {
                        lines.feed(
                            &chunk[..count],
                            started.elapsed().as_millis() as u64,
                            |fact| session.emit_stderr(fact),
                        );
                        continue;
                    }
                    Err(error) => session.log_issue(
                        "warning",
                        "stderr",
                        "stderrReadFailed",
                        EngineLog::StderrReadFailed,
                        "Could not read language-server stderr",
                        Some(error.to_string()),
                    ),
                }
                session.finish_stderr(&mut capture);
                break;
            }
        });
    }

    pub(crate) fn spawn_monitor(self: &Arc<Self>) {
        let session = self.clone();
        thread::spawn(move || {
            while session.active.load(Ordering::Acquire) {
                if let Some(exit_code) = session.process.exit_status() {
                    session.handle_process_exit(exit_code);
                    break;
                }
                session.expire_deadlines();
                session.monitor_wakeup.wait(session.monitor_pause());
            }
        });
    }
}

impl RuntimeSession {
    /// One session-owned writer sends deadline cancellations off the monitor thread.
    /// The monitor remains free to terminate a stalled write and expire other callers.
    pub(crate) fn spawn_outbound_maintenance(self: &Arc<Self>) {
        let session = self.clone();
        thread::spawn(move || {
            while session.active.load(Ordering::Acquire) {
                let pause = if session.pump_outbound_maintenance() {
                    IDLE_MAINTENANCE_INTERVAL
                } else {
                    EXIT_POLL_INTERVAL
                };
                session.maintenance_wakeup.wait(pause);
            }
        });
    }

    /// Ends the session's threads, which hold it until they notice.
    pub(crate) fn deactivate(&self) {
        self.active.store(false, Ordering::Release);
        self.monitor_wakeup.wake();
        self.maintenance_wakeup.wake();
    }

    /// Has the monitor look for the exit of a process that is ending. The exit can only be
    /// observed shortly after the output closes or the process is told to end.
    fn expect_exit(&self) {
        self.exit_expected.store(true, Ordering::Release);
        self.monitor_wakeup.wake();
    }

    /// How long the monitor may sleep: until the next deadline of this session. The longest
    /// pause bounds how late it notices what does not wake it, such as an exit that leaves the
    /// output open in a descendant, or the deadline of a relayed call.
    pub(crate) fn monitor_pause(&self) -> Duration {
        if self.exit_expected.load(Ordering::Acquire) {
            return EXIT_POLL_INTERVAL;
        }
        let Ok(state) = self.lock_state() else {
            return EXIT_POLL_INTERVAL;
        };
        let requests = state
            .pending
            .values()
            .filter_map(|pending| pending.deadline);
        let edits = state.apply_edit_requests.values().map(|edit| edit.deadline);
        let held = state
            .plugin_server
            .as_ref()
            .and_then(|server| server.next_held_deadline());
        [
            state.initialize_deadline,
            state.shutdown_deadline,
            state.maintenance_write_deadline,
            state.relay_write_deadline,
            held,
        ]
        .into_iter()
        .flatten()
        .chain(requests)
        .chain(edits)
        .min()
        .map_or(IDLE_MONITOR_INTERVAL, |deadline| {
            // A deadline handled by another thread may have passed already.
            deadline
                .saturating_duration_since(Instant::now())
                .clamp(EXIT_POLL_INTERVAL, IDLE_MONITOR_INTERVAL)
        })
    }

    /// Sends the queued messages. Returns false when it has to try again soon because another
    /// thread is writing.
    fn pump_outbound_maintenance(&self) -> bool {
        if !self
            .lock_state()
            .is_ok_and(|state| !state.deadline_messages.is_empty())
        {
            return true;
        }
        let Ok(outbound_order) = self.outbound_order.try_lock() else {
            return false;
        };
        let Ok(mut state) = self.lock_state() else {
            return false;
        };
        let messages = std::mem::take(&mut state.deadline_messages);
        if messages.is_empty() {
            return true;
        }
        state.maintenance_write_deadline = Some(Instant::now() + state.request_timeout);
        drop(state);
        // Process termination by the monitor releases a blocked native stdin write.
        // log-exempt: Same failure already recorded: send_messages_or_fail transitions the session and emits its transport failure.
        let _ = self.send_messages_or_fail(&outbound_order, messages, "outboundMaintenance");
        if let Ok(mut state) = self.lock_state() {
            state.maintenance_write_deadline = None;
        }
        true
    }

    fn expire_deadlines(&self) {
        self.expire_deadlines_at(Instant::now());
    }

    pub(crate) fn expire_deadlines_at(&self, now: Instant) {
        // Relayed calls that no callee runs yet have no session deadline.
        self.relay.expire(now);
        let mut initialize_timeout = false;
        let mut shutdown_timeout = false;
        let mut maintenance_write_timeout = false;
        let mut relay_write_timeout = false;
        let mut has_messages = false;
        if let Ok(mut state) = self.lock_state() {
            maintenance_write_timeout = state
                .maintenance_write_deadline
                .is_some_and(|deadline| now >= deadline);
            if maintenance_write_timeout {
                state.maintenance_write_deadline = None;
            }
            relay_write_timeout = state
                .relay_write_deadline
                .is_some_and(|deadline| now >= deadline);
            if relay_write_timeout {
                state.relay_write_deadline = None;
            }
            if state.lifecycle == LspLifecycleState::Initializing
                && state
                    .initialize_deadline
                    .is_some_and(|deadline| now >= deadline)
            {
                state.initialize_deadline = None;
                initialize_timeout = true;
                // Decided under the state lock, like the initialize response,
                // so exactly one of the two records the attempt.
                plugin_operations::finish(&self.startup_attempt, Some(AttemptStage::Timeout));
            }
            let expired: Vec<_> = state
                .pending
                .iter()
                .filter(|(_, pending)| {
                    matches!(
                        pending.kind,
                        PendingKind::Feature | PendingKind::PluginServer
                    ) && pending.deadline.is_some_and(|deadline| now >= deadline)
                })
                .map(|(id, _)| id.clone())
                .collect();
            for request_id in expired {
                let Some(pending) = state.pending.remove(&request_id) else {
                    continue;
                };
                state.client.pending_requests.remove(&request_id);
                state.client.pending_semantic_legends.remove(&request_id);
                if let Some(operation_id) = pending.operation_id.as_deref() {
                    state.request_by_operation.remove(operation_id);
                    state.function_by_operation.remove(operation_id);
                    let elapsed = now.saturating_duration_since(pending.created_at);
                    let error = runtime_error(
                        self,
                        "requestTimeout",
                        "request",
                        "Language-server request timed out.",
                        FailureContext::request(&pending.method, pending.document_uri.as_deref())
                            .with_underlying(Some(&format!(
                                "elapsedMilliseconds={}",
                                elapsed.as_millis()
                            ))),
                    );
                    push_request_event(
                        self,
                        &mut state,
                        operation_id,
                        &pending.method,
                        None,
                        Some(error),
                    );
                }
                state.deadline_messages.push(
                    json!({
                        "jsonrpc": "2.0",
                        "method": "$/cancelRequest",
                        "params": { "id": request_id }
                    })
                    .to_string(),
                );
            }
            let expired_edits = expire_apply_edits(self, &mut state, now);
            state.deadline_messages.extend(expired_edits);
            has_messages = !state.deadline_messages.is_empty();
            let held_expired = state
                .plugin_server
                .as_ref()
                .map(|server| server.expired_held(now))
                .unwrap_or_default();
            for waiter in held_expired {
                // Nothing was sent, so there is nothing to cancel on the wire.
                let error = runtime_error(
                    self,
                    "requestTimeout",
                    "request",
                    "Language-server request timed out waiting for the server to become ready.",
                    FailureContext::request(&waiter.method, None),
                );
                push_request_event(
                    self,
                    &mut state,
                    &waiter.operation_id,
                    &waiter.method,
                    None,
                    Some(error),
                );
            }
            if state.lifecycle == LspLifecycleState::Stopping
                && state
                    .shutdown_deadline
                    .is_some_and(|deadline| now >= deadline)
            {
                state.shutdown_deadline = None;
                shutdown_timeout = true;
                let message = "Language-server shutdown timed out; forcing termination";
                let error = runtime_error(
                    self,
                    "shutdownTimeout",
                    "shutdown",
                    message,
                    FailureContext::default(),
                );
                push_classified_log_event(
                    self,
                    &mut state,
                    "warning",
                    EngineLog::ShutdownTimedOut,
                    message,
                    None,
                    Some(error),
                );
            }
        }
        if has_messages {
            self.maintenance_wakeup.wake();
        }
        if maintenance_write_timeout {
            self.fail_unless_stopping(
                "transportFailed",
                "outboundMaintenance",
                "Language-server stdin write timed out.",
                None,
                None,
            );
            self.kill_process();
        } else if relay_write_timeout {
            // Killing the process releases the relay lane's blocked stdin write.
            self.fail_unless_stopping(
                "transportFailed",
                "relayWrite",
                "Language-server stdin write timed out.",
                None,
                None,
            );
            self.kill_process();
        } else if initialize_timeout {
            // Timeout termination must not wait behind a blocked stdin write;
            // killing the process is what releases that write.
            self.fail(
                "initializeTimeout",
                "initialize",
                "Language-server initialization timed out.",
                None,
                None,
            );
            self.kill_process();
        } else if shutdown_timeout {
            self.kill_process();
        }
    }

    fn handle_process_exit(&self, exit_code: Option<i32>) {
        self.deactivate();
        self.process.close_input();
        if let Ok(mut state) = self.lock_state() {
            let was_stopping = state.lifecycle == LspLifecycleState::Stopping;
            if !was_stopping {
                plugin_operations::finish(&self.startup_attempt, Some(AttemptStage::Exit));
            }
            if !state.terminal_event_emitted {
                let error = (!was_stopping).then(|| {
                    runtime_error(
                        self,
                        "serverExited",
                        "process",
                        "Language-server process exited.",
                        FailureContext::default().with_exit_code(exit_code),
                    )
                });
                fail_feature_requests(
                    self,
                    &mut state,
                    "serverExited",
                    "process",
                    "Language-server process exited before the request completed.",
                    exit_code,
                );
                clear_runtime_state(self, &mut state);
                transition_locked(
                    self,
                    &mut state,
                    if was_stopping {
                        LspLifecycleState::Stopped
                    } else {
                        LspLifecycleState::Failed
                    },
                    error,
                );
                state.terminal_event_emitted = true;
            }
        }
    }

    pub(crate) fn complete_request_with_error(
        &self,
        request_id: &str,
        code: &str,
        stage: &str,
        message: &str,
        underlying: Option<String>,
        exit_code: Option<i32>,
    ) {
        if let Ok(mut state) = self.lock_state() {
            let Some(pending) = state.pending.remove(request_id) else {
                return;
            };
            state.client.pending_requests.remove(request_id);
            state.client.pending_semantic_legends.remove(request_id);
            if let Some(operation_id) = pending.operation_id.as_deref() {
                state.request_by_operation.remove(operation_id);
                state.function_by_operation.remove(operation_id);
                let error = runtime_error(
                    self,
                    code,
                    stage,
                    message,
                    FailureContext::request(&pending.method, pending.document_uri.as_deref())
                        .with_underlying(underlying.as_deref())
                        .with_exit_code(exit_code),
                );
                push_request_event(
                    self,
                    &mut state,
                    operation_id,
                    &pending.method,
                    None,
                    Some(error),
                );
            }
        }
    }

    pub(crate) fn fail(
        &self,
        code: &str,
        stage: &str,
        message: &str,
        underlying: Option<String>,
        exit_code: Option<i32>,
    ) {
        self.fail_inner(code, stage, message, underlying, exit_code, false);
    }

    pub(crate) fn fail_unless_stopping(
        &self,
        code: &str,
        stage: &str,
        message: &str,
        underlying: Option<String>,
        exit_code: Option<i32>,
    ) -> bool {
        self.fail_inner(code, stage, message, underlying, exit_code, true)
    }

    fn fail_inner(
        &self,
        code: &str,
        stage: &str,
        message: &str,
        underlying: Option<String>,
        exit_code: Option<i32>,
        suppress_while_stopping: bool,
    ) -> bool {
        if let Ok(mut state) = self.lock_state() {
            if state.terminal_event_emitted
                || state.lifecycle.is_disposable()
                || (suppress_while_stopping && state.lifecycle == LspLifecycleState::Stopping)
            {
                return false;
            }
            // Timeouts were already taken by their caller; every other terminal
            // failure before `initialize` succeeded is a handshake failure.
            plugin_operations::finish(&self.startup_attempt, Some(AttemptStage::Initialize));
            fail_feature_requests(self, &mut state, code, stage, message, exit_code);
            clear_runtime_state(self, &mut state);
            let error = runtime_error(
                self,
                code,
                stage,
                message,
                FailureContext::default()
                    .with_underlying(underlying.as_deref())
                    .with_exit_code(exit_code),
            );
            transition_locked(self, &mut state, LspLifecycleState::Failed, Some(error));
            state.terminal_event_emitted = true;
            return true;
        }
        false
    }

    pub(crate) fn transition(
        &self,
        lifecycle: LspLifecycleState,
        error: Option<LspRuntimeError>,
    ) -> Result<(), CoreError> {
        let mut state = self.lock_state()?;
        transition_locked(self, &mut state, lifecycle, error);
        Ok(())
    }

    pub(crate) fn set_detailed_diagnostics(&self, enabled: bool) -> Result<(), CoreError> {
        let order = self.lock_outbound_order()?;
        let mut state = self.lock_state()?;
        let lifecycle = state.lifecycle;
        if matches!(
            lifecycle,
            LspLifecycleState::Stopped | LspLifecycleState::Failed | LspLifecycleState::Stopping
        ) {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "The session is no longer running.",
            ));
        }
        if !state.client.initialized {
            state.requested_diagnostics = enabled;
            return Ok(());
        }
        drop(state);
        self.send_messages_or_fail(&order, vec![trace_notification(enabled)], "setTrace")?;
        let mut state = self.lock_state()?;
        state.requested_diagnostics = enabled;
        state.detailed_diagnostics = enabled;
        Ok(())
    }

    pub(crate) fn log(
        &self,
        level: &str,
        identity: impl Into<EngineLogInput>,
        message: &str,
        detail: Option<String>,
    ) {
        if let Ok(mut state) = self.lock_state() {
            push_log_event(self, &mut state, level, identity, message, detail);
        }
    }

    pub(crate) fn log_issue(
        &self,
        level: &str,
        stage: &str,
        code: &str,
        identity: impl Into<EngineLogInput>,
        message: &str,
        detail: Option<String>,
    ) {
        if let Ok(mut state) = self.lock_state() {
            let error = runtime_error(self, code, stage, message, FailureContext::default());
            push_classified_log_event(
                self,
                &mut state,
                level,
                identity,
                message,
                detail,
                Some(error),
            );
        }
    }

    pub(crate) fn send_messages_or_fail(
        &self,
        outbound_order: &MutexGuard<'_, ()>,
        messages: Vec<String>,
        stage: &str,
    ) -> Result<(), CoreError> {
        if messages.is_empty() {
            return Ok(());
        }
        if let Err(error) = self.send_messages(outbound_order, messages) {
            if matches!(error.code, ErrorCode::ProcessFailed) {
                self.fail_unless_stopping(
                    "transportFailed",
                    stage,
                    "Could not write to language-server stdin.",
                    Some(core_error_detail(&error)),
                    None,
                );
            } else {
                self.fail(
                    "transportFailed",
                    stage,
                    "Could not write to language-server stdin.",
                    Some(core_error_detail(&error)),
                    None,
                );
            }
            self.kill_process();
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn send_messages(
        &self,
        _outbound_order: &MutexGuard<'_, ()>,
        messages: Vec<String>,
    ) -> Result<(), CoreError> {
        // A request is registered with its deadline before it is sent.
        self.monitor_wakeup.wake();
        for message in messages {
            let message = match &self.workspace_host {
                Some(host) => {
                    lithe_lsp_transport::remote_process::map_message(host, &message, true, None)?
                }
                None => message,
            };
            let frame = frame_message(FrameMessageRequest { message })?.frame;
            self.process.write_input(frame.as_bytes())?;
        }
        Ok(())
    }

    pub(crate) fn kill_process(&self) {
        self.process.terminate();
        self.expect_exit();
        if let Some(error) = self.process.take_termination_failure() {
            // The session owns process recovery; WARN reports cleanup degradation.
            // Reuse the role routing and runtime envelope without adding a v1 log row.
            if let Ok(mut state) = self.lock_state() {
                let category = format!("{:?}", error.kind());
                let error = runtime_error(
                    self,
                    "processCleanupFailed",
                    "cleanup",
                    "Engine process cleanup failed",
                    FailureContext::default(),
                );
                let input = EngineLog::ProcessCleanupFailed.with_fields(json!({}));
                let (id, mut fields) =
                    input
                        .identity
                        .fact(&self.log_identity, &input.fields, Some(&error));
                fields.insert("error_code".into(), json!(category));
                fields.insert("error_domain".into(), json!("io"));
                push_cleanup_fact(self, &mut state, id, fields, error);
            }
        }
    }

    pub(crate) fn lock_outbound_order(&self) -> Result<MutexGuard<'_, ()>, CoreError> {
        self.outbound_order.lock().map_err(|_| {
            CoreError::new(
                ErrorCode::Unknown,
                "Language-server outbound ordering lock was poisoned.",
            )
        })
    }

    pub(crate) fn lock_indexing_roots(&self) -> Result<MutexGuard<'_, Vec<String>>, CoreError> {
        self.indexing_roots
            .lock()
            .map_err(|_| CoreError::new(ErrorCode::Unknown, "LSP indexing lock was poisoned"))
    }

    pub(crate) fn lock_state(&self) -> Result<MutexGuard<'_, SessionState>, CoreError> {
        self.state.lock().map_err(|_| {
            CoreError::new(
                ErrorCode::Unknown,
                "Language-server session state lock was poisoned.",
            )
        })
    }
}

pub(crate) fn trace_notification(enabled: bool) -> String {
    json!({"jsonrpc":"2.0", "method":"$/setTrace", "params":{"value": if enabled { "verbose" } else { "off" }}}).to_string()
}

// Cleanup failure is a log row, never a state change: hosts take the latest
// `stateChanged` as the session state, so a stateless one would erase `failed`.
pub(crate) fn push_cleanup_fact(
    session: &RuntimeSession,
    state: &mut SessionState,
    id: String,
    fields: std::collections::BTreeMap<String, Value>,
    error: LspRuntimeError,
) {
    let sequence = take_sequence(state);
    enqueue_runtime_event(
        session,
        state,
        LspRuntimeEvent {
            kind: "log".to_string(),
            channel: None,
            plugin_id: None,
            role: None,
            event: Some(id),
            fields: Some(fields),
            catalog_level: None,
            sequence,
            provider_id: session.provider_id.clone(),
            session_id: session.id.clone(),
            state: None,
            operation_id: None,
            method: None,
            uri: None,
            version: None,
            diagnostics: None,
            result: None,
            error: Some(error),
            capabilities: None,
            completion_options: None,
            signature_help_options: None,
            server_info: None,
            level: Some("warning".to_string()),
            message: Some("Engine process cleanup failed".to_string()),
            detail: None,
        },
    );
}

pub(crate) fn transition_locked(
    session: &RuntimeSession,
    state: &mut SessionState,
    lifecycle: LspLifecycleState,
    error: Option<LspRuntimeError>,
) {
    if !state.lifecycle.can_transition_to(lifecycle) {
        return;
    }
    state.lifecycle = lifecycle;
    relay_hub::observe_lifecycle(session, lifecycle);
    agent_host::observe_lifecycle(session, lifecycle);
    let (id, fields) = EngineLog::SessionUpdated.fact(
        &session.log_identity,
        &json!({"state": lifecycle}),
        error.as_ref(),
    );
    let sequence = take_sequence(state);
    enqueue_runtime_event(
        session,
        state,
        LspRuntimeEvent {
            kind: "stateChanged".to_string(),
            channel: None,
            plugin_id: None,
            role: None,
            event: Some(id),
            fields: Some(fields),
            catalog_level: None,
            sequence,
            provider_id: session.provider_id.clone(),
            session_id: session.id.clone(),
            state: Some(lifecycle),
            operation_id: None,
            method: None,
            uri: None,
            version: None,
            diagnostics: None,
            result: None,
            error,
            capabilities: None,
            completion_options: None,
            signature_help_options: None,
            server_info: None,
            level: None,
            message: None,
            detail: None,
        },
    );
    if lifecycle == LspLifecycleState::Ready
        && state
            .plugin_server
            .as_ref()
            .is_some_and(|server| !server.gates_open())
    {
        push_plugin_server_readiness(session, state, true);
    }
}
