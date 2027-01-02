//! Document synchronization: open, change, save and close, workspace file changes,
//! queued documents and the paths diagnostics are matched against.

use super::*;

/// Leave room in the host's per-server store for open documents. Limit the
/// size of each disk report as well as the number of distinct files.
pub(crate) const MAX_WORKSPACE_DIAGNOSTIC_FILES: usize = 512;
pub(crate) const MAX_WORKSPACE_DIAGNOSTIC_BYTES: usize = 128 * 1024;
const MAX_DIAGNOSTICS_PER_FILE: usize = 1000;

impl RuntimeSession {
    pub(crate) fn save_document(&self, request: SaveDocumentRequest) -> Result<bool, CoreError> {
        let outbound_order = self.lock_outbound_order()?;
        let message = {
            let mut state = self.lock_state()?;
            ensure_not_terminal(state.lifecycle)?;
            if state.lifecycle != LspLifecycleState::Ready {
                return Ok(false);
            }
            let Some(include_text) = state.client.text_document_save_include_text else {
                return Ok(false);
            };
            let Some(document) = state.client.open_documents.get(&request.uri) else {
                return Ok(false);
            };
            // A server may reload its working copy from the saved text. A
            // delayed save must not discard a newer editor revision already
            // synchronized.
            if *document.text != request.text {
                return Ok(false);
            }
            state.hover_cache.clear();
            let mut params = json!({"textDocument": {"uri": request.uri}});
            if include_text {
                params["text"] = json!(request.text);
            }
            json!({"jsonrpc": "2.0", "method": "textDocument/didSave", "params": params})
                .to_string()
        };
        self.send_messages_or_fail(&outbound_order, vec![message], "saveDocument")?;
        Ok(true)
    }

    pub(crate) fn workspace_files_changed(
        &self,
        changes: Vec<WorkspaceFileChange>,
    ) -> Result<(), CoreError> {
        if changes.is_empty() {
            return Ok(());
        }
        let _indexing_order = self.lock_indexing_roots()?;
        let mut normalized = BTreeMap::new();
        let mut excluded = Vec::new();
        for change in changes {
            if lithe_project::indexing::uri_is_excluded(&self.root_uri, &change.uri)? {
                excluded.push(change.uri);
                continue;
            }
            if !change.uri.contains("://") || change.uri.contains('\0') {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Workspace file changes require absolute document URIs.",
                )
                .with_details(change.uri));
            }
            // The last event for a URI represents its final filesystem state
            // and prevents a watcher burst from causing redundant imports.
            normalized.insert(change.uri, change.kind);
        }
        let outbound_order = self.lock_outbound_order()?;
        let message = {
            let mut state = self.lock_state()?;
            ensure_not_terminal(state.lifecycle)?;
            state.hover_cache.clear();
            for uri in normalized.keys().chain(&excluded) {
                if let Some(queue) = &mut state.remote_diagnostics {
                    queue.ownership_changed(uri);
                }
                self.withdraw_disk_diagnostics(&mut state, uri);
            }
            if normalized.is_empty() {
                return Ok(());
            }
            if !state.client.initialized {
                state.pending_workspace_file_changes.extend(normalized);
                return Ok(());
            }
            workspace_file_changes_notification(normalized)
        };
        self.send_messages_or_fail(&outbound_order, vec![message], "workspaceFilesChanged")
    }

    pub(crate) fn sync_document(
        &self,
        request: SyncDocumentRequest,
    ) -> Result<SyncDocumentResponse, CoreError> {
        self.sync_document_after_policy_check(request, || {})
    }

    pub(crate) fn sync_document_after_policy_check(
        &self,
        request: SyncDocumentRequest,
        after_policy_check: impl FnOnce(),
    ) -> Result<SyncDocumentResponse, CoreError> {
        let _indexing_order = self.lock_indexing_roots()?;
        if lithe_project::indexing::uri_is_excluded(&self.root_uri, &request.uri)? {
            return Err(CoreError::new(
                ErrorCode::InvalidRequest,
                "Document is excluded from indexing",
            ));
        }
        after_policy_check();
        let uri = request.uri;
        let mut messages = Vec::new();
        let mut stale_cancellations = Vec::new();
        let document_version;
        let outbound_order = self.lock_outbound_order()?;
        {
            let mut state = self.lock_state()?;
            ensure_not_terminal(state.lifecycle)?;
            if let Some(document) = state.client.open_documents.get(&uri) {
                // Hosts commonly publish both a ranged edit and the resulting
                // full text. Repeating that full text must not create another
                // server reconciliation cycle or advance the semantic version.
                if request.content_changes.is_empty() && *document.text == *request.text {
                    return Ok(SyncDocumentResponse {
                        document_version: document.version.max(1),
                        changed: false,
                    });
                }
            }
            state.hover_cache.clear();
            if state.client.initialized {
                let opening = !state.client.open_documents.contains_key(&uri);
                let had_diagnostics = state
                    .client
                    .diagnostics
                    .get(&uri)
                    .is_some_and(|items| !items.is_empty());
                let response = if state
                    .client
                    .open_documents
                    .get(&uri)
                    .is_some_and(|document| document.version > 0)
                {
                    client_change_document(ClientChangeDocumentRequest {
                        state: state.client.clone(),
                        uri: uri.clone(),
                        text: request.text,
                        content_changes: request.content_changes,
                    })?
                } else {
                    let text = unopened_document_text(
                        state.client.open_documents.get(&uri),
                        request.text,
                        &request.content_changes,
                    )?;
                    client_open_document(ClientOpenDocumentRequest {
                        state: state.client.clone(),
                        uri: uri.clone(),
                        language_id: request.language_id,
                        text,
                    })?
                };
                state.client = response.state;
                messages = response.messages;
                if let Some(queue) = &mut state.remote_diagnostics {
                    if opening {
                        queue.ownership_changed(&uri);
                    }
                    queue.edited(&uri);
                }
                if opening {
                    self.withdraw_disk_diagnostics(&mut state, &uri);
                } else if had_diagnostics {
                    push_diagnostics_event(self, &mut state, &uri, None, Vec::new());
                }
                document_version = state
                    .client
                    .open_documents
                    .get(&uri)
                    .map(|document| document.version)
                    .unwrap_or_default();
                stale_cancellations =
                    cancel_stale_document_requests_locked(self, &mut state, &uri, document_version);
            } else {
                // Version zero means the semantic document exists in the Rust
                // store but has not yet been opened on the server. The latest
                // sync wins until initialize completes.
                let text = unopened_document_text(
                    state.client.open_documents.get(&uri),
                    request.text,
                    &request.content_changes,
                )?;
                state.client.diagnostics.remove(&uri);
                state.client.diagnostic_versions.remove(&uri);
                state.client.open_documents.insert(
                    uri.clone(),
                    LspClientDocument {
                        uri,
                        language_id: request.language_id,
                        version: 0,
                        text: text.into(),
                    },
                );
                // Version zero remains an internal "not opened on the wire"
                // sentinel. Consumers receive version one, which is the exact
                // version the latest queued text will have after initialize.
                document_version = 1;
            }
        }
        messages.extend(stale_cancellations);
        self.send_messages_or_fail(&outbound_order, messages, "documentSync")?;
        Ok(SyncDocumentResponse {
            document_version,
            changed: true,
        })
    }

    /// Only the final commit takes the indexing lock, after all file checks.
    pub(crate) fn apply_diagnostics(
        &self,
        message: &Value,
        bytes: usize,
        edit_revision: u64,
        after_policy_check: &mut dyn FnMut(),
        retry_ownership: bool,
    ) -> Result<(), CoreError> {
        let Some(uri) = message.pointer("/params/uri").and_then(Value::as_str) else {
            return Ok(());
        };
        let params = &message["params"];
        let Some(items) = params["diagnostics"].as_array() else {
            return Ok(());
        };
        let (open, pending, has_buffers, full) = {
            let state = self.lock_state()?;
            if state.lifecycle != LspLifecycleState::Ready {
                return Ok(());
            }
            let documents = &state.client.open_documents;
            // Two buffers can share a real file but have different versions.
            // Use the client's URI comparison before considering links.
            let open = lithe_lsp_client::open_document_for_server_uri(documents, uri)
                .map(|document| document.uri.clone());
            let pending = if open.is_some() {
                Vec::new()
            } else {
                documents
                    .keys()
                    .filter(|key| !state.linked_document_paths.contains_key(*key))
                    .cloned()
                    .collect()
            };
            (
                open,
                pending,
                !documents.is_empty(),
                state.workspace_diagnostics.len() >= MAX_WORKSPACE_DIAGNOSTIC_FILES
                    || state.events.len() >= 2 * MAX_WORKSPACE_DIAGNOSTIC_FILES,
            )
        };
        let target = if open.is_none()
            && params["version"].is_null()
            && self.log_identity.role == SessionRole::LanguageServer
        {
            self.workspace_diagnostic_target(uri)
        } else {
            None
        };
        let key = target.as_ref().map_or(uri, |(key, _)| key.as_str());
        let excluded =
            lithe_project::indexing::uri_is_excluded(&self.root_uri, key).unwrap_or(true);
        let oversized =
            bytes > MAX_WORKSPACE_DIAGNOSTIC_BYTES || items.len() > MAX_DIAGNOSTICS_PER_FILE;
        let disk = target.is_some() && !excluded && !oversized && !items.is_empty();
        // Only look up newly opened buffers. Resolve the publication once for
        // both directions of a symlink and reuse it for disk admission. No
        // filesystem operation here holds the state or outbound mutex.
        let published = (open.is_none()
            && (has_buffers
                || disk
                || (target.is_some()
                    && (items.is_empty() || oversized)
                    && !self.lock_state()?.workspace_diagnostics.is_empty())))
        .then(|| resolved_file_of_uri(uri))
        .flatten();
        // Changes to an unrelated file must not discard the rest of a
        // workspace compilation. Compare spellings and links off the reader.
        let mut checked_revision = edit_revision;
        let mut recheck_alias = false;
        if open.is_none() {
            let (revision, changes) = {
                let state = self.lock_state()?;
                let Some(queue) = &state.remote_diagnostics else {
                    return Ok(());
                };
                if !queue.tracks_ownership(edit_revision) && !queue.known_alias(uri) {
                    lithe_diagnostics::core_events::note_dropped();
                    return Ok(());
                }
                queue.changes_since(edit_revision)
            };
            checked_revision = revision;
            for change in changes {
                if lithe_protocol::cancellation::check().is_err() {
                    return Ok(());
                }
                if self.diagnostic_owner_changed(&change, key, published.as_deref()) {
                    if !items.is_empty() {
                        return Ok(());
                    }
                    // A watcher can report the very save that produced this
                    // withdrawal. Only its still-open, unchanged owner may
                    // accept it after the worker rechecks the link.
                    recheck_alias = true;
                    break;
                }
            }
        }
        after_policy_check();
        let redirected = if let Some(path) = published.as_deref() {
            let paths = pending
                .into_iter()
                .filter_map(|key| resolved_file_of_uri(&key).map(|path| (key, path)))
                .collect::<Vec<_>>();
            let mut state = self.lock_state()?;
            let Some(queue) = &state.remote_diagnostics else {
                return Ok(());
            };
            if lithe_protocol::cancellation::check().is_err() {
                return Ok(());
            }
            if !queue.paths_current(checked_revision) {
                // Restart before spending a disk budget or reading a file
                // using an invalidated ownership snapshot.
                if retry_ownership {
                    drop(state);
                    return self.apply_diagnostics(
                        message,
                        bytes,
                        edit_revision,
                        &mut || {},
                        false,
                    );
                }
                if !items.is_empty() {
                    return Ok(());
                }
                None
            } else {
                state.linked_document_paths.extend(paths);
                let Ok(buffer) = matching_diagnostic_key(
                    &state.linked_document_paths,
                    path,
                    lithe_platform::Platform::HOST,
                ) else {
                    return Ok(());
                };
                buffer
            }
        } else {
            None
        };
        let mut redirected_params;
        let buffer = open.as_deref().or(redirected.as_deref());
        let params = if let Some(buffer) = buffer.filter(|key| *key != uri) {
            redirected_params = params.clone();
            redirected_params["uri"] = json!(buffer);
            &redirected_params
        } else {
            params
        };
        // An alias is a replacement even at capacity. Resolve before the
        // budget check, but skip opening and reading over-budget files.
        let owner = if disk && redirected.is_none() {
            let state = self.lock_state()?;
            let owner = published.as_deref().and_then(|path| {
                state
                    .workspace_diagnostics
                    .iter()
                    .find(|(_, file)| {
                        same_diagnostic_file(&file.real, path, lithe_platform::Platform::HOST)
                    })
                    .map(|(key, _)| key.clone())
            });
            if full && owner.is_none() && !state.workspace_diagnostics.contains_key(key) {
                lithe_diagnostics::core_events::note_dropped();
                return Ok(());
            }
            owner
        } else {
            None
        };
        let resolved = published
            .as_deref()
            .filter(|path| redirected.is_none() && disk && self.authorized_diagnostic_file(path));
        if lithe_protocol::cancellation::check().is_err() {
            return Ok(());
        }
        let _indexing_order = self.lock_indexing_roots()?;
        let mut state = self.lock_state()?;
        let Some(queue) = &state.remote_diagnostics else {
            return Ok(());
        };
        if state.lifecycle != LspLifecycleState::Ready
            || !queue.current(edit_revision, self.diagnostic_policy_revision(), buffer)
        {
            return Ok(());
        }
        if retry_ownership && open.is_none() && !queue.paths_current(checked_revision) {
            // A watcher can advance ownership during slow path resolution.
            // Recheck the original frame once, outside both locks. Keep its
            // edit revision so a reopen cannot inherit an older report.
            drop(state);
            drop(_indexing_order);
            return self.apply_diagnostics(message, bytes, edit_revision, &mut || {}, false);
        }
        if open.is_none()
            && (recheck_alias || !queue.tracks_ownership(edit_revision))
            && !redirected
                .as_deref()
                .is_some_and(|buffer| queue.confirms_alias(buffer, uri))
        {
            // A watcher change cannot grant a different buffer or a disk
            // file ownership of a previously reported link.
            return Ok(());
        }
        if open.is_none() && !queue.paths_current(checked_revision) {
            // This worker is the only disk publisher. A queued withdrawal can
            // still clear an earlier disk key, but must never enter a new buffer.
            if items.is_empty() && target.is_some() {
                self.clear_disk_diagnostics(&mut state, key, published.as_deref());
            }
            return Ok(());
        }
        if redirected.is_none() && target.is_some() {
            if oversized {
                lithe_diagnostics::core_events::note_dropped();
            }
            if resolved.is_none()
                && self.clear_disk_diagnostics(&mut state, key, published.as_deref())
            {
                return Ok(());
            }
        }
        if excluded {
            return Ok(());
        }
        let Some(event) = lithe_lsp_client::client_apply_diagnostics(
            &mut state.client,
            params,
            resolved.as_ref().map(|_| owner.as_deref().unwrap_or(key)),
        )?
        else {
            return Ok(());
        };
        let source = uri;
        let uri = event.uri.expect("diagnostic event has a document");
        let diagnostics = event.diagnostics.unwrap_or_default();
        if state.client.open_documents.contains_key(&uri) {
            if let Some(queue) = &mut state.remote_diagnostics {
                queue.record_source(&uri, source, !diagnostics.is_empty());
            }
        } else if diagnostics.is_empty() {
            if state.workspace_diagnostics.remove(&uri).is_none() {
                return Ok(());
            }
        } else if let (Some(path), Some((_, reported))) = (resolved, target) {
            // A stalled consumer may also have withdrawals queued for
            // files no longer counted in the active set.
            if !state.workspace_diagnostics.contains_key(&uri)
                && (state.workspace_diagnostics.len() >= MAX_WORKSPACE_DIAGNOSTIC_FILES
                    || state.events.len() >= 2 * MAX_WORKSPACE_DIAGNOSTIC_FILES)
            {
                lithe_diagnostics::core_events::note_dropped();
                return Ok(());
            }
            state.workspace_diagnostics.insert(
                uri.clone(),
                DiskDiagnosticFile {
                    real: path.to_owned(),
                    reported,
                },
            );
        }
        push_diagnostics_event(self, &mut state, &uri, event.version, diagnostics);
        Ok(())
    }

    /// Match the reported name even after removal, and the real file for links.
    /// Link resolution runs at most once per changed path in a queue generation.
    fn diagnostic_owner_changed(
        &self,
        change: &remote_diagnostics::OwnershipChange,
        key: &str,
        published: Option<&Path>,
    ) -> bool {
        if change.uri.as_ref() == key {
            return true;
        }
        let matches = |path: &Path| {
            published.is_some_and(|real| {
                same_diagnostic_file(real, path, lithe_platform::Platform::HOST)
            })
        };
        if self
            .workspace_diagnostic_target(&change.uri)
            .is_some_and(|(name, path)| name == key || matches(&path))
        {
            return true;
        }
        published.is_some()
            && change
                .resolved
                .get_or_init(|| resolved_file_of_uri(&change.uri))
                .as_deref()
                .is_some_and(matches)
    }

    /// The watcher and didOpen retain their original wire URIs. The withdrawal
    /// must use the exact key the host saw in the earlier disk publication.
    fn withdraw_disk_diagnostics(&self, state: &mut SessionState, uri: &str) {
        // Known spellings withdraw immediately. Resolve a new link only on
        // the worker that owns the session host, never in a placeholder tree.
        if self.clear_disk_diagnostics(state, uri, None)
            || state.workspace_diagnostics.is_empty()
            || self.workspace_diagnostic_target(uri).is_none()
        {
            return;
        }
        if state
            .remote_diagnostics
            .as_mut()
            .is_some_and(|queue| queue.enqueue_withdrawal(uri))
        {
            self.event_signal.notify_all();
        }
    }

    /// Resolve a host URI on the worker before any later disk report can replace it.
    pub(super) fn withdraw_linked_diagnostics(&self, uri: &str) -> Result<(), CoreError> {
        if self.lock_state()?.workspace_diagnostics.is_empty() {
            return Ok(());
        }
        let Some(path) = resolved_file_of_uri(uri) else {
            return Ok(());
        };
        let _indexing_order = self.lock_indexing_roots()?;
        let mut state = self.lock_state()?;
        if state.lifecycle == LspLifecycleState::Ready
            && lithe_protocol::cancellation::check().is_ok()
        {
            self.clear_disk_diagnostics(&mut state, uri, Some(&path));
        }
        Ok(())
    }

    fn clear_disk_diagnostics(
        &self,
        state: &mut SessionState,
        uri: &str,
        resolved: Option<&Path>,
    ) -> bool {
        if state.workspace_diagnostics.is_empty() {
            return false;
        }
        let platform = lithe_platform::Platform::HOST;
        let Some((key, path)) = self.workspace_diagnostic_target(uri) else {
            return false;
        };
        let mut removed = Vec::new();
        if state.workspace_diagnostics.remove(&key).is_some() {
            removed.push(key.clone());
        }
        // A linked buffer can own a different URI from a previous disk
        // report. Remember its real target at publication time, even if it
        // was deleted before the watcher or the buffer took ownership.
        state.workspace_diagnostics.retain(|published, file| {
            if resolved.is_some_and(|p| same_diagnostic_file(&file.real, p, platform))
                || same_diagnostic_file(&file.real, &path, platform)
                || same_diagnostic_file(&file.reported, &path, platform)
                || (platform.is_windows()
                    && lithe_document_uri::native_path_for_uri(published, platform).is_some_and(
                        |file| same_diagnostic_file(Path::new(&file), &path, platform),
                    ))
            {
                removed.push(published.clone());
                return false;
            }
            true
        });
        for original in &removed {
            push_diagnostics_event(self, state, original, None, Vec::new());
        }
        !removed.is_empty()
    }

    /// Keep the host's spelling even if the server resolved a linked root.
    /// A lexical identity is sufficient to withdraw an already deleted file.
    fn workspace_diagnostic_target(&self, uri: &str) -> Option<(String, PathBuf)> {
        let platform = lithe_platform::Platform::HOST;
        if uri.contains(['?', '#']) || has_encoded_separator(uri, platform) {
            return None;
        }
        let root = lithe_document_uri::native_path_for_uri(&self.root_uri, platform)?;
        let root = Path::new(&root);
        let path = PathBuf::from(lithe_document_uri::native_path_for_uri(uri, platform)?);
        let resolved_root = self.workspace_root.as_ref()?;
        let relative = diagnostic_relative_path(&path, root, platform)
            .or_else(|| diagnostic_relative_path(&path, resolved_root, platform))?;
        if relative
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        {
            return None;
        }
        let path = root.join(relative);
        let key = lithe_document_uri::DocumentPathPlatform::Auto
            .document_uri(path.to_str()?)
            .ok()?;
        Some((key, resolved_root.join(relative)))
    }

    fn authorized_diagnostic_file(&self, resolved: &Path) -> bool {
        let Some(root) = self.workspace_root.as_ref() else {
            return false;
        };
        if diagnostic_relative_path(resolved, root, lithe_platform::Platform::HOST).is_none() {
            return false;
        }
        if self.workspace_host.is_none() {
            // A local open on a FIFO could block the validation worker.
            return lithe_workspace::fs::is_file(resolved).unwrap_or(false)
                && lithe_workspace::fs::File::open(resolved).is_ok();
        }
        // Remote open checks regular-file metadata. A one-byte read verifies
        // actual access, including a successful EOF for an empty file.
        lithe_workspace::fs::File::open(resolved)
            .and_then(|mut file| file.read(&mut [0_u8; 1]))
            .is_ok()
    }

    pub(crate) fn close_document(&self, uri: &str) -> Result<(), CoreError> {
        let mut messages = Vec::new();
        let cleared;
        let outbound_order = self.lock_outbound_order()?;
        {
            let mut state = self.lock_state()?;
            ensure_not_terminal(state.lifecycle)?;
            let Some(document) = state.client.open_documents.get(uri).cloned() else {
                return Err(CoreError::new(
                    ErrorCode::InvalidRequest,
                    "Cannot close a document that is not owned by the language-server session.",
                ));
            };
            state.hover_cache.clear();
            if let Some(queue) = &mut state.remote_diagnostics {
                queue.ownership_changed(uri);
                queue.edited(uri);
            }
            state.linked_document_paths.remove(uri);
            cleared = state.client.diagnostics.contains_key(uri);
            if document.version == 0 {
                state.client.open_documents.remove(uri);
                state.client.diagnostics.remove(uri);
                state.client.diagnostic_versions.remove(uri);
            } else {
                let response = client_close_document(ClientCloseDocumentRequest {
                    state: state.client.clone(),
                    uri: uri.to_string(),
                })?;
                state.client = response.state;
                messages = response.messages;
            }
            if cleared {
                push_diagnostics_event(self, &mut state, uri, None, Vec::new());
            }
        }
        self.send_messages_or_fail(&outbound_order, messages, "documentClose")
    }
}

/// Remote workspace mapping cannot carry the extra URI components through
/// a native path. Other protocol messages and virtual URIs stay untouched.
pub(crate) fn can_map_diagnostic_uri(message: &Value) -> bool {
    if message["method"] != "textDocument/publishDiagnostics" {
        return true;
    }
    let Some(uri) = message.pointer("/params/uri").and_then(Value::as_str) else {
        return false;
    };
    !uri.get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
        || (!uri.contains(['?', '#'])
            && !has_encoded_separator(uri, lithe_platform::Platform::HOST))
}

/// Decoding the whole path must never turn a filename into a subdirectory.
pub(crate) fn has_encoded_separator(uri: &str, platform: lithe_platform::Platform) -> bool {
    uri.as_bytes().windows(3).any(|bytes| {
        bytes.eq_ignore_ascii_case(b"%2F")
            || (lithe_platform::paths::is_separator('\\', platform)
                && bytes.eq_ignore_ascii_case(b"%5C"))
    })
}

/// Compare native paths with the workspace platform's separator and case rules.
pub(crate) fn same_diagnostic_file(
    left: &Path,
    right: &Path,
    platform: lithe_platform::Platform,
) -> bool {
    if left == right {
        return true;
    }
    if !platform.is_windows() {
        return false;
    }
    use lithe_platform::paths::{simplify_verbatim_path, slash_separated_path, RelativePathKey};
    let normalized = |path: &Path| {
        slash_separated_path(
            &simplify_verbatim_path(path.to_path_buf(), platform),
            platform,
        )
    };
    RelativePathKey::new(&normalized(left), platform)
        == RelativePathKey::new(&normalized(right), platform)
}

/// The file a `file:` URI resolves to once symbolic links are followed, or
/// `None` for other schemes and for files that do not exist.
fn resolved_file_of_uri(uri: &str) -> Option<PathBuf> {
    if has_encoded_separator(uri, lithe_platform::Platform::HOST) || uri.contains(['?', '#']) {
        return None;
    }
    let path = url::Url::parse(uri).ok()?.to_file_path().ok()?;
    lithe_workspace::fs::canonicalize(path).ok()
}

/// A server may replace an existing report through a link. Keep its
/// latest spelling as well as the real file so either watcher notification
/// can withdraw the original host key even after the link disappears.
pub(crate) struct DiskDiagnosticFile {
    pub(crate) real: PathBuf,
    pub(crate) reported: PathBuf,
}

/// Remember both linked and ordinary open files. Either side of a server
/// publication can refer to an alias, even if the buffer has a real path.
pub(crate) type LinkedDocumentPaths = BTreeMap<String, PathBuf>;

/// A second match makes both buffer routing and disk admission unsafe.
pub(crate) fn matching_diagnostic_key(
    paths: &LinkedDocumentPaths,
    target: &Path,
    platform: lithe_platform::Platform,
) -> Result<Option<String>, ()> {
    let mut matches = paths
        .iter()
        .filter(|(_, path)| same_diagnostic_file(path, target, platform));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(());
    }
    Ok(first.map(|(key, _)| key.clone()))
}

/// Preserve the reported suffix, including Unicode case, when comparing
/// differently cased Windows roots or a canonical verbatim prefix.
pub(crate) fn diagnostic_relative_path<'a>(
    path: &'a Path,
    root: &Path,
    platform: lithe_platform::Platform,
) -> Option<&'a Path> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(relative);
    }
    if !platform.is_windows() {
        return None;
    }
    let prefix = path
        .ancestors()
        .find(|part| same_diagnostic_file(part, root, platform))?;
    path.strip_prefix(prefix).ok()
}

fn cancel_stale_document_requests_locked(
    session: &RuntimeSession,
    state: &mut SessionState,
    uri: &str,
    document_version: i64,
) -> Vec<String> {
    let stale_ids: Vec<String> = state
        .pending
        .iter()
        .filter(|(_, pending)| {
            pending.document_uri.as_deref() == Some(uri)
                && pending
                    .document_version
                    .is_some_and(|version| version < document_version)
                && is_stale_sensitive_method(&pending.method)
        })
        .map(|(request_id, _)| request_id.clone())
        .collect();
    let mut messages = Vec::new();
    for request_id in stale_ids {
        let Some(pending) = state.pending.remove(&request_id) else {
            continue;
        };
        state.client.pending_requests.remove(&request_id);
        state.client.pending_semantic_legends.remove(&request_id);
        if let Some(operation_id) = pending.operation_id.as_deref() {
            state.request_by_operation.remove(operation_id);
            state.function_by_operation.remove(operation_id);
            let error = runtime_error(
                session,
                "staleDocumentVersion",
                "request",
                "The document changed before the language-server result arrived.",
                FailureContext::request(&pending.method, Some(uri))
                    .with_underlying(Some("A newer document version superseded this request.")),
            );
            push_request_event(
                session,
                state,
                operation_id,
                &pending.method,
                None,
                Some(error),
            );
        }
        messages.push(
            json!({
                "jsonrpc": "2.0",
                "method": "$/cancelRequest",
                "params": { "id": request_id }
            })
            .to_string(),
        );
    }
    messages
}

fn is_stale_sensitive_method(method: &str) -> bool {
    matches!(
        method,
        "textDocument/completion"
            | "completionItem/resolve"
            | "textDocument/hover"
            | "textDocument/signatureHelp"
            | "textDocument/codeAction"
            | "codeAction/resolve"
            | "textDocument/inlayHint"
            | "inlayHint/resolve"
            | "textDocument/foldingRange"
            | "textDocument/codeLens"
            | "codeLens/resolve"
            | "textDocument/implementation"
    )
}

/// Resolves the text of a document that has not been opened on the wire yet.
///
/// Hosts may send only ranged edits, which then extend the text Core retained.
/// Edits for a document Core never received cannot be resolved, so the host
/// resends the full text.
fn unopened_document_text(
    stored: Option<&LspClientDocument>,
    text: String,
    changes: &[LspDocumentContentChange],
) -> Result<String, CoreError> {
    if !text.is_empty() || changes.is_empty() {
        return Ok(text);
    }
    let Some(stored) = stored else {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Cannot apply ranged edits to a document Core has not received.",
        )
        .with_details("documentNotSynchronized"));
    };
    lithe_text::apply_content_changes_sequential(&stored.text, changes)
}

pub(crate) fn flush_queued_documents_locked(
    state: &mut SessionState,
) -> Result<Vec<String>, CoreError> {
    let queued: Vec<_> = state
        .client
        .open_documents
        .values()
        .filter(|document| document.version == 0)
        .cloned()
        .collect();
    let mut messages = Vec::new();
    for document in queued {
        let response = client_open_document(ClientOpenDocumentRequest {
            state: state.client.clone(),
            uri: document.uri,
            language_id: document.language_id,
            text: document.text.to_string(),
        })?;
        state.client = response.state;
        messages.extend(response.messages);
    }
    if !state.pending_workspace_file_changes.is_empty() {
        let changes = std::mem::take(&mut state.pending_workspace_file_changes);
        messages.push(workspace_file_changes_notification(changes));
    }
    Ok(messages)
}

fn workspace_file_changes_notification(
    changes: BTreeMap<String, WorkspaceFileChangeKind>,
) -> String {
    let changes: Vec<_> = changes
        .into_iter()
        .map(|(uri, kind)| {
            let event_type = match kind {
                WorkspaceFileChangeKind::Created => 1,
                WorkspaceFileChangeKind::Changed => 2,
                WorkspaceFileChangeKind::Deleted => 3,
            };
            json!({ "uri": uri, "type": event_type })
        })
        .collect();
    json!({
        "jsonrpc": "2.0",
        "method": "workspace/didChangeWatchedFiles",
        "params": { "changes": changes }
    })
    .to_string()
}
