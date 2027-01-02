//! Serialize remote diagnostic validation without making the protocol reader wait for RPCs.

use super::*;
use lithe_protocol::cancellation;

// Retain the wire bytes to bound memory independently of JSON tree overhead.
// A worker can additionally own one frame while it validates the file.
const MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;

struct Publication {
    uri: String,
    version: Option<i64>,
    message: String,
    edit_revision: u64,
}

impl Publication {
    fn bytes(&self) -> usize {
        self.uri.len() + self.message.len()
    }
}

/// Protected by the session state lock, including cancellation at an ownership change.
#[derive(Default)]
pub(super) struct RemoteDiagnostics {
    pending: VecDeque<Publication>,
    bytes: usize,
    validating: Option<String>,
    policy_revision: Option<u64>,
    edit_revision: u64,
    edited: BTreeMap<String, u64>,
}

impl RemoteDiagnostics {
    /// Returns whether the worker needs waking. A late version must not
    /// displace a valid publication for a different version of the buffer.
    pub(super) fn enqueue(
        &mut self,
        value: &Value,
        message: String,
        policy_revision: Option<u64>,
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
            *self = Self::default();
            self.policy_revision = policy_revision;
        }
        let message = if message.len() + uri.len() > MAX_PENDING_BYTES {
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
        let wake = self.pending.is_empty();
        if let Some(index) = self
            .pending
            .iter()
            .position(|item| item.uri == uri && item.version == version)
        {
            self.bytes -= self.pending.remove(index).unwrap().bytes();
        }
        let item = Publication {
            uri: uri.to_owned(),
            version,
            message,
            edit_revision: self.edit_revision,
        };
        // Append replacements at their new position to preserve the wire
        // order of the remaining reports, including alternate URI spellings.
        while self.pending.len() >= MAX_WORKSPACE_DIAGNOSTIC_FILES
            || self.bytes + item.bytes() > MAX_PENDING_BYTES
        {
            self.pop().expect("a single publication fits the budget");
            lithe_diagnostics::core_events::note_dropped();
        }
        self.bytes += item.bytes();
        self.pending.push_back(item);
        wake
    }

    fn pop(&mut self) -> Option<Publication> {
        let item = self.pending.pop_front()?;
        self.bytes -= item.bytes();
        Some(item)
    }

    /// Typing must not discard the backlog for unrelated workspace files.
    /// Track only buffers edited while reports were outstanding.
    pub(super) fn edited(&mut self, uri: &str) {
        if self.validating.is_none() && self.pending.is_empty() {
            return;
        }
        if self.edited.len() >= MAX_WORKSPACE_DIAGNOSTIC_FILES {
            *self = Self::default();
            return;
        }
        self.edit_revision += 1;
        self.edited.insert(uri.to_owned(), self.edit_revision);
    }

    /// An unresolved alias can still match an edited buffer via URI normalization.
    pub(super) fn current(
        &self,
        revision: u64,
        policy_revision: Option<u64>,
        buffer: Option<&str>,
        linked: &LinkedDocumentPaths,
        resolved: bool,
    ) -> bool {
        if self.validating.is_none()
            || self.policy_revision != policy_revision
            || cancellation::check().is_err()
        {
            return false;
        }
        if revision == self.edit_revision {
            return true;
        }
        match buffer {
            Some(uri) => self.edited.get(uri).is_none_or(|last| *last <= revision),
            None => {
                resolved
                    && self
                        .edited
                        .iter()
                        .all(|(uri, last)| *last <= revision || linked.contains_key(uri))
            }
        }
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
    /// A queued URI can be a link to the changed file. Until validation has
    /// resolved both sides, even different spellings can have the same owner.
    pub(super) fn invalidate_remote_diagnostics(&mut self) {
        if let Some(queue) = &mut self.remote_diagnostics {
            *queue = RemoteDiagnostics::default();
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
        if ensure_not_terminal(state.lifecycle).is_err() || state.remote_diagnostics.is_some() {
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
                let timeout = Some(DEFAULT_REQUEST_TIMEOUT_MS);
                let scope = cancellation::Scope::begin(Some(id.to_owned()), timeout);
                return Some((item, scope));
            }
            queue.validating = None;
            queue.edited.clear();
            state = self
                .event_signal
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    fn validate_remote_diagnostics(
        &self,
        item: Publication,
        after_policy_check: impl FnOnce(),
    ) -> Result<(), CoreError> {
        let bytes = item.message.len();
        let message = match &self.workspace_host {
            Some(host) => {
                lithe_lsp_transport::remote_process::map_message(host, &item.message, false, None)?
            }
            None => item.message,
        };
        let value = serde_json::from_str(&message).map_err(|error| {
            CoreError::new(
                ErrorCode::ParseFailed,
                "Invalid mapped LSP server JSON message.",
            )
            .with_details(error.to_string())
        })?;
        self.apply_diagnostics(&value, bytes, Some(item.edit_revision), after_policy_check)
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
            queue.enqueue(&value, value.to_string(), None);
        }
        assert_eq!(queue.pending.len(), MAX_WORKSPACE_DIAGNOSTIC_FILES);
        assert_eq!(queue.pop().unwrap().uri, "file:///1");
        for name in ["first", "second"] {
            let value = json!({"params":{
                "uri":name, "diagnostics":[{"message":"x".repeat(MAX_PENDING_BYTES / 2)}]
            }});
            queue.enqueue(&value, value.to_string(), None);
        }
        assert!(queue.bytes <= MAX_PENDING_BYTES);
        assert_eq!(queue.pop().unwrap().uri, "second");
        assert_eq!(queue.bytes, 0);
    }

    #[test]
    fn remote_diagnostics_oversized_replacement_only_withdraws_its_buffer_version() {
        let mut queue = RemoteDiagnostics::default();
        let mut value = json!({"params":{
            "uri":"file:///buffer", "version":2, "diagnostics":[{"message":"current"}]
        }});
        queue.enqueue(&value, value.to_string(), None);
        value["params"]["version"] = json!(1);
        queue.enqueue(&value, value.to_string(), None);
        value["params"]["diagnostics"][0]["message"] = json!("x".repeat(MAX_PENDING_BYTES));
        queue.enqueue(&value, value.to_string(), None);
        assert_eq!(queue.pop().unwrap().version, Some(2));
        let replacement = queue.pop().unwrap();
        assert_eq!(replacement.version, Some(1));
        let message: Value = serde_json::from_str(&replacement.message).unwrap();
        assert_eq!(message["params"]["diagnostics"], json!([]));
        assert_eq!(queue.bytes, 0);
    }
}
