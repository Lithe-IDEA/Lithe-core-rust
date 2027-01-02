//! Serialize diagnostic validation without making the protocol reader wait for file I/O or RPCs.

use super::*;
use lithe_protocol::cancellation;

// Retain the wire bytes to bound memory independently of JSON tree overhead.
// A worker can additionally own one frame while it validates the file.
const MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;

struct Publication {
    uri: String,
    version: Option<i64>,
    /// Host withdrawals carry only a workspace URI, never a wire payload.
    message: Option<String>,
    buffer: bool,
    withdrawal: bool,
    edit_revision: u64,
}

impl Publication {
    fn bytes(&self) -> usize {
        self.uri.len() + self.message.as_ref().map_or(0, String::len)
    }

    // Prefer the open editor, then a withdrawal over a new disk report.
    // Keep FIFO order among surviving frames.
    fn priority(&self) -> (bool, bool) {
        (self.buffer, self.withdrawal)
    }
}

/// Protected by the session state lock, including cancellation at policy changes and stop.
#[derive(Default)]
pub(super) struct RemoteDiagnostics {
    pending: VecDeque<Publication>,
    bytes: usize,
    validating: Option<String>,
    withdrawing: bool,
    policy_revision: Option<u64>,
    edit_revision: u64,
    ownership_revision: u64,
    ownership_floor: u64,
    changed: BTreeMap<Arc<str>, Arc<OwnershipChange>>,
    changed_bytes: usize,
    edited: BTreeMap<String, u64>,
    // At most the latest alternate URI of each buffer with visible diagnostics.
    aliases: BTreeMap<String, String>,
}

/// Resolve a changed link once on the worker, never under the session lock.
/// A burst of queued reports can share the same lookup.
pub(super) struct OwnershipChange {
    revision: u64,
    pub(super) uri: Arc<str>,
    pub(super) resolved: OnceLock<Option<PathBuf>>,
}

impl RemoteDiagnostics {
    /// Returns whether the worker needs waking. A late version must not
    /// displace a valid publication for a different version of the buffer.
    pub(super) fn enqueue(
        &mut self,
        value: &Value,
        message: String,
        policy_revision: Option<u64>,
        buffer: bool,
    ) -> bool {
        let params = &value["params"];
        let Some(uri) = params["uri"].as_str() else {
            return false;
        };
        let version = params["version"].as_i64();
        let invalid_version = version.is_none() && !params["version"].is_null();
        if !params["diagnostics"].is_array() || invalid_version {
            return false;
        }
        if self.policy_revision != policy_revision {
            self.invalidate_reports();
            self.policy_revision = policy_revision;
        }
        let oversized = message.len() + uri.len() > MAX_PENDING_BYTES;
        let message = if oversized {
            lithe_diagnostics::core_events::note_dropped();
            // Forget an oversized replacement without retaining its payload
            // or leaving the previous report visible indefinitely.
            if uri.len() > MAX_WORKSPACE_DIAGNOSTIC_BYTES {
                return false;
            }
            json!({
                "jsonrpc":"2.0", "method":"textDocument/publishDiagnostics",
                "params":{"uri":uri, "version":version, "diagnostics":[]}
            })
            .to_string()
        } else {
            message
        };
        let withdrawal = oversized || params["diagnostics"].as_array().is_some_and(Vec::is_empty);
        if !buffer {
            // A new report can still fail admission or be cancelled by a
            // policy change. Preserve the preceding withdrawal until applied.
            self.pending.retain(|item| {
                if !item.buffer
                    && item.message.is_some()
                    && item.uri == uri
                    && item.version == version
                    && (withdrawal || !item.withdrawal)
                {
                    self.bytes -= item.bytes();
                    return false;
                }
                true
            });
        }
        let item = Publication {
            uri: uri.to_owned(),
            version,
            message: Some(message),
            buffer,
            withdrawal,
            edit_revision: self.edit_revision,
        };
        self.push(item)
    }

    fn push(&mut self, item: Publication) -> bool {
        let wake = self.pending.is_empty();
        while self.pending.len() >= MAX_WORKSPACE_DIAGNOSTIC_FILES
            || self.bytes + item.bytes() > MAX_PENDING_BYTES
        {
            lithe_diagnostics::core_events::note_dropped();
            let Some((index, oldest)) = self
                .pending
                .iter()
                .enumerate()
                .min_by_key(|(_, frame)| frame.priority())
            else {
                return false;
            };
            if oldest.priority() > item.priority()
                || (item.message.is_none() && oldest.priority() == item.priority())
            {
                return false;
            }
            self.bytes -= self.pending.remove(index).unwrap().bytes();
        }
        self.bytes += item.bytes();
        self.pending.push_back(item);
        wake
    }

    /// Resolve an unfamiliar link on the session host, before later reports
    /// can replace its target. Never displace a queued withdrawal for it.
    pub(super) fn enqueue_withdrawal(&mut self, uri: &str) -> bool {
        if uri.len() > MAX_PENDING_BYTES {
            lithe_diagnostics::core_events::note_dropped();
            return false;
        }
        self.push(Publication {
            uri: uri.to_owned(),
            version: None,
            message: None,
            buffer: false,
            withdrawal: true,
            edit_revision: self.edit_revision,
        })
    }

    /// Reports depend on the old policy. Revocations can never add data
    /// and must still clear eligible buffers after unrelated policy changes.
    fn invalidate_reports(&mut self) {
        if !self.withdrawing {
            if let Some(id) = &self.validating {
                cancellation::cancel(id);
            }
        }
        self.pending.retain(|item| item.withdrawal);
        self.bytes = self.pending.iter().map(Publication::bytes).sum();
    }

    fn pop(&mut self) -> Option<Publication> {
        let item = self.pending.pop_front()?;
        self.bytes -= item.bytes();
        Some(item)
    }

    /// This cache only protects a frame in transit. The worker still resolves
    /// the path and checks for a unique, current buffer before applying it.
    pub(super) fn known_alias(&self, uri: &str) -> bool {
        self.aliases.values().any(|reported| reported == uri)
    }

    pub(super) fn record_source(&mut self, buffer: &str, source: &str, visible: bool) {
        if visible && source != buffer {
            self.aliases.insert(buffer.to_owned(), source.to_owned());
        } else {
            self.aliases.remove(buffer);
        }
    }

    pub(super) fn confirms_alias(&self, buffer: &str, source: &str) -> bool {
        self.aliases.get(buffer).is_some_and(|uri| uri == source)
    }

    /// Track only buffers changed while reports were outstanding. Reopening
    /// the same URI starts at version one again, but has a new revision here.
    pub(super) fn edited(&mut self, uri: &str) {
        self.aliases.remove(uri);
        if self.validating.is_none() && self.pending.is_empty() {
            return;
        }
        if self.edited.len() >= MAX_WORKSPACE_DIAGNOSTIC_FILES && !self.edited.contains_key(uri) {
            *self = Self::default();
            return;
        }
        self.edit_revision += 1;
        self.edited.insert(uri.to_owned(), self.edit_revision);
    }

    /// Unresolved aliases may change owners on open, close or a watcher event.
    /// A publication addressed to another open buffer keeps its owner.
    pub(super) fn ownership_changed(&mut self, uri: &str) {
        if self.validating.is_none() && self.pending.is_empty() {
            return;
        }
        if !self.changed.contains_key(uri) {
            if self.changed.len() >= MAX_WORKSPACE_DIAGNOSTIC_FILES
                || self.changed_bytes + uri.len() > MAX_PENDING_BYTES
            {
                // Forget only unresolved ownership. Known buffers still have
                // per-document edit revisions and must survive watcher bursts.
                self.edit_revision += 1;
                self.ownership_revision = self.edit_revision;
                self.ownership_floor = self.edit_revision;
                self.changed.clear();
                self.changed_bytes = 0;
                return;
            }
            self.changed_bytes += uri.len();
        }
        self.edit_revision += 1;
        self.ownership_revision = self.edit_revision;
        let uri: Arc<str> = Arc::from(uri);
        self.changed.insert(
            Arc::clone(&uri),
            Arc::new(OwnershipChange {
                revision: self.edit_revision,
                uri,
                resolved: OnceLock::new(),
            }),
        );
    }

    /// Older unresolved paths cannot be checked after a watcher overflow.
    pub(super) fn tracks_ownership(&self, revision: u64) -> bool {
        revision >= self.ownership_floor
    }

    /// Only the files touched since receipt can invalidate a queued disk report.
    pub(super) fn changes_since(&self, revision: u64) -> (u64, Vec<Arc<OwnershipChange>>) {
        if self.paths_current(revision) {
            return (self.ownership_revision, Vec::new());
        }
        let changes = self
            .changed
            .values()
            .filter(|x| x.revision > revision)
            .cloned()
            .collect();
        (self.ownership_revision, changes)
    }

    /// Whether a path lookup still describes the owners at publication time.
    pub(super) fn paths_current(&self, revision: u64) -> bool {
        revision >= self.ownership_revision
    }

    /// A known buffer only depends on its own edits and the session policy.
    pub(super) fn current(
        &self,
        revision: u64,
        policy_revision: Option<u64>,
        buffer: Option<&str>,
    ) -> bool {
        if self.validating.is_none()
            || (!self.withdrawing && self.policy_revision != policy_revision)
            || cancellation::check().is_err()
        {
            return false;
        }
        buffer
            .and_then(|uri| self.edited.get(uri))
            .is_none_or(|last| *last <= revision)
    }
}

impl Drop for RemoteDiagnostics {
    fn drop(&mut self) {
        if let Some(id) = &self.validating {
            cancellation::cancel(id);
        }
    }
}

impl SessionState {
    /// A policy change invalidates queued publications, but not withdrawals.
    pub(super) fn invalidate_remote_diagnostics(&mut self) {
        if let Some(queue) = &mut self.remote_diagnostics {
            queue.invalidate_reports();
        }
    }
}

impl RuntimeSession {
    /// A policy can be replaced before its callback reaches this session.
    /// Use the cached root so this lookup never touches the filesystem.
    pub(super) fn diagnostic_policy_revision(&self) -> Option<u64> {
        self.workspace_root
            .as_deref()
            .and_then(lithe_project::indexing::active_provider_context)
            .map(|policy| policy.revision)
    }

    /// Start one worker for this session, inheriting the workspace that owns its server.
    pub(super) fn start_remote_diagnostics(
        self: &Arc<Self>,
        mut after_policy_check: impl FnMut() + Send + 'static,
    ) -> Result<(), CoreError> {
        let mut state = self.lock_state()?;
        if state.lifecycle != LspLifecycleState::Ready || state.remote_diagnostics.is_some() {
            return Ok(());
        }
        state.remote_diagnostics = Some(RemoteDiagnostics::default());
        drop(state);
        let session = Arc::clone(self);
        thread::spawn(move || {
            let _host = lithe_workspace::enter(session.workspace_host.clone());
            let id = format!("lsp-diagnostics-{:?}", thread::current().id());
            while let Some((item, scope)) = session.next_remote_diagnostic(&id) {
                let result = session.validate_remote_diagnostics(item, &mut after_policy_check);
                drop(scope);
                if let Err(error) = result {
                    if session.fail_unless_stopping(
                        "invalidServerMessage",
                        "transport",
                        "Language server sent an invalid message.",
                        Some(core_error_detail(&error)),
                        None,
                    ) {
                        session.kill_process();
                    }
                    return;
                }
            }
        });
        Ok(())
    }

    fn next_remote_diagnostic(&self, id: &str) -> Option<(Publication, cancellation::Scope)> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let queue = state.remote_diagnostics.as_mut()?;
            if let Some(item) = queue.pop() {
                // Register before releasing the lock so stop and invalidation
                // can interrupt even the first workspace RPC.
                queue.validating = Some(id.to_owned());
                queue.withdrawing = item.withdrawal;
                let timeout = Some(DEFAULT_REQUEST_TIMEOUT_MS);
                let scope = cancellation::Scope::begin(Some(id.to_owned()), timeout);
                return Some((item, scope));
            }
            if queue.validating.take().is_some() {
                queue.edited.clear();
                queue.changed.clear();
                queue.changed_bytes = 0;
                #[cfg(test)]
                self.event_signal.notify_all();
            }
            state = self
                .event_signal
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    fn validate_remote_diagnostics(
        &self,
        item: Publication,
        after_policy_check: &mut dyn FnMut(),
    ) -> Result<(), CoreError> {
        let Some(message) = item.message else {
            return self.withdraw_linked_diagnostics(&item.uri);
        };
        let bytes = message.len();
        let message = match &self.workspace_host {
            Some(host) => {
                lithe_lsp_transport::remote_process::map_message(host, &message, false, None)?
            }
            None => message,
        };
        let value = serde_json::from_str(&message).map_err(|error| {
            CoreError::new(
                ErrorCode::ParseFailed,
                "Invalid mapped LSP server JSON message.",
            )
            .with_details(error.to_string())
        })?;
        self.apply_diagnostics(&value, bytes, item.edit_revision, after_policy_check, true)
    }

    /// Wait for both queued and in-flight work, including discarded reports.
    #[cfg(test)]
    pub(super) fn wait_for_diagnostics(&self) {
        let busy = |state: &mut SessionState| {
            state
                .remote_diagnostics
                .as_ref()
                .is_some_and(|queue| queue.validating.is_some() || !queue.pending.is_empty())
        };
        let (mut state, _) = self
            .event_signal
            .wait_timeout_while(self.lock_state().unwrap(), Duration::from_secs(5), busy)
            .unwrap();
        assert!(!busy(&mut state), "diagnostic validation did not finish");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_diagnostics_bound_both_frame_count_and_retained_bytes() {
        let mut queue = RemoteDiagnostics::default();
        for n in 0..=MAX_WORKSPACE_DIAGNOSTIC_FILES {
            let value = json!({"params":{"uri":format!("file:///{n}"), "diagnostics":[]}});
            queue.enqueue(&value, value.to_string(), None, false);
        }
        assert_eq!(queue.pending.len(), MAX_WORKSPACE_DIAGNOSTIC_FILES);
        assert!(!queue.enqueue_withdrawal("file:///link"));
        assert_eq!(queue.pending.len(), MAX_WORKSPACE_DIAGNOSTIC_FILES);
        assert_eq!(queue.pop().unwrap().uri, "file:///1");
        // Ordinary disk reports cannot displace even the oldest withdrawal.
        let value = json!({"params":{"uri":"new", "diagnostics":[{"message":"new"}]}});
        queue.enqueue(&value, value.to_string(), None, false);
        let value = json!({"params":{"uri":"next", "diagnostics":[{"message":"next"}]}});
        queue.enqueue(&value, value.to_string(), None, false);
        assert_eq!(queue.pop().unwrap().uri, "file:///2");
        while queue.pop().is_some() {}
        for name in ["first", "second"] {
            let value = json!({"params":{
                "uri":name, "diagnostics":[{"message":"x".repeat(MAX_PENDING_BYTES / 2)}]
            }});
            queue.enqueue(&value, value.to_string(), None, false);
        }
        assert!(queue.bytes <= MAX_PENDING_BYTES);
        assert_eq!(queue.pop().unwrap().uri, "second");
        assert_eq!(queue.bytes, 0);
        assert!(queue.enqueue_withdrawal("file:///link"));
        assert!(queue.pop().unwrap().message.is_none());
        assert_eq!(queue.bytes, 0);
    }

    #[test]
    fn disk_withdrawal_survives_a_coalesced_update_and_policy_change() {
        let mut queue = RemoteDiagnostics::default();
        let mut value = json!({"params":{"uri":"file:///disk", "diagnostics":[]}});
        queue.enqueue(&value, value.to_string(), None, false);
        value["params"]["diagnostics"] = json!([{"message":"new"}]);
        queue.enqueue(&value, value.to_string(), None, false);
        queue.invalidate_reports();
        let item = queue
            .pop()
            .expect("the earlier withdrawal must still be delivered");
        assert!(item.withdrawal);
        assert_eq!(item.uri, "file:///disk");
        assert_eq!(queue.bytes, 0);
    }

    #[test]
    fn remote_diagnostics_oversized_replacement_only_withdraws_its_buffer_version() {
        let mut queue = RemoteDiagnostics::default();
        let mut value = json!({"params":{
            "uri":"file:///buffer", "version":2, "diagnostics":[{"message":"current"}]
        }});
        queue.enqueue(&value, value.to_string(), None, false);
        value["params"]["version"] = json!(1);
        queue.enqueue(&value, value.to_string(), None, false);
        value["params"]["diagnostics"][0]["message"] = json!("x".repeat(MAX_PENDING_BYTES));
        queue.enqueue(&value, value.to_string(), None, false);
        assert_eq!(queue.pop().unwrap().version, Some(2));
        let replacement = queue.pop().unwrap();
        assert_eq!(replacement.version, Some(1));
        let message: Value = serde_json::from_str(&replacement.message.unwrap()).unwrap();
        assert_eq!(message["params"]["diagnostics"], json!([]));
        assert_eq!(queue.bytes, 0);
    }
}
