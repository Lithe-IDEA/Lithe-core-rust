//! Reverse requests that a process sends to the host: forwarding and cancellation.

use super::*;

/// Handles a backend's `$/cancelRequest` for one of its own pending host
/// requests: the backend gets `plugin.host.cancelled` at once, so the
/// pending slot frees without waiting for the host, and the host gets a
/// `hostRequestCancelled` event naming the `hostRequestID` so it can stop
/// the work. A later answer from the host for that ID is refused like any
/// unknown ID. Returns false when the notification names no pending host
/// request, so it is handled like any other notification.
pub(crate) fn cancel_host_request_locked(
    session: &RuntimeSession,
    state: &mut SessionState,
    params: Option<&Value>,
    outbound: &mut Vec<String>,
) -> Result<bool, CoreError> {
    if state.client.plugin_function_version.is_none() {
        return Ok(false);
    }
    let Some(backend_id) = params.and_then(|params| params.get("id")) else {
        return Ok(false);
    };
    let Some(host_request_id) = state
        .host_requests
        .iter()
        .find(|(_, pending)| *pending == backend_id)
        .map(|(host_request_id, _)| host_request_id.clone())
    else {
        // Not a host request: it may name a call the backend relayed to
        // another plugin.
        return Ok(session.relay.cancel_from_caller(&session.id, backend_id));
    };
    let backend_id = state
        .host_requests
        .remove(&host_request_id)
        .unwrap_or(Value::Null);
    outbound.push(json_rpc_error_with_code(
        &backend_id,
        -32800,
        "The plugin process cancelled this host-service request.",
        lithe_plugin_rpc::codes::HOST_CANCELLED,
    )?);
    let sequence = take_sequence(state);
    enqueue_runtime_event(
        session,
        state,
        LspRuntimeEvent {
            kind: "hostRequestCancelled".to_string(),
            channel: None,
            plugin_id: None,
            role: None,
            event: None,
            fields: None,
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
            result: Some(json!({ "hostRequestID": host_request_id })),
            error: None,
            capabilities: None,
            completion_options: None,
            signature_help_options: None,
            server_info: None,
            level: None,
            message: None,
            detail: None,
        },
    );
    Ok(true)
}

/// Publishes the session's registered functions after a registry change.
/// Publishes a backend's well-formed host-service request as `hostRequest`,
/// or answers it at once when the session already has the most requests the
/// host may owe it. Returns the messages to send to the backend.
pub(crate) fn forward_host_request_locked(
    session: &RuntimeSession,
    state: &mut SessionState,
    method: String,
    request: Value,
) -> Result<Vec<String>, CoreError> {
    let backend_id = request.get("id").cloned().unwrap_or(Value::Null);
    if state.host_requests.len() >= lithe_plugin_rpc::MAX_PENDING_HOST_REQUESTS {
        let code = lithe_plugin_rpc::codes::HOST_LIMIT_EXCEEDED;
        return Ok(vec![json_rpc_error_with_code(
            &backend_id,
            lithe_plugin_rpc::host_rpc_code(code),
            "Too many host-service requests are waiting for the host.",
            code,
        )?]);
    }
    let host_request_id = format!("host-{}", state.next_host_request_id);
    state.next_host_request_id += 1;
    state
        .host_requests
        .insert(host_request_id.clone(), backend_id);
    let sequence = take_sequence(state);
    enqueue_runtime_event(
        session,
        state,
        LspRuntimeEvent {
            kind: "hostRequest".to_string(),
            channel: None,
            plugin_id: None,
            role: None,
            event: None,
            fields: None,
            catalog_level: None,
            sequence,
            provider_id: session.provider_id.clone(),
            session_id: session.id.clone(),
            state: None,
            operation_id: None,
            method: Some(method),
            uri: None,
            version: None,
            diagnostics: None,
            result: Some(json!({
                "hostRequestID": host_request_id,
                "service": request.get("service").cloned().unwrap_or(Value::Null),
                "params": request.get("params").cloned().unwrap_or(Value::Null),
            })),
            error: None,
            capabilities: None,
            completion_options: None,
            signature_help_options: None,
            server_info: None,
            level: None,
            message: None,
            detail: None,
        },
    );
    Ok(Vec::new())
}

const MAX_PENDING_APPLY_EDIT_REQUESTS: usize = 8;

/// Cancels a pending server-initiated `workspace/applyEdit` request on `$/cancelRequest`.
pub(crate) fn cancel_apply_edit_request_locked(
    session: &RuntimeSession,
    state: &mut SessionState,
    params: Option<&Value>,
    outbound: &mut Vec<String>,
) -> Result<bool, CoreError> {
    let Some(server_id) = params.and_then(|params| params.get("id")) else {
        return Ok(false);
    };
    let Some(apply_edit_id) = state
        .apply_edit_requests
        .iter()
        .find(|(_, pending)| &pending.server_id == server_id)
        .map(|(apply_edit_id, _)| apply_edit_id.clone())
    else {
        return Ok(false);
    };
    let pending = state
        .apply_edit_requests
        .remove(&apply_edit_id)
        .expect("the apply request was found under the same lock");
    revoke_apply_edit(session, state, &apply_edit_id);
    outbound.push(json_rpc_error(
        &pending.server_id,
        -32800,
        "Request cancelled",
    )?);
    Ok(true)
}

/// Removes expired host work and returns the protocol replies for the outbound worker.
pub(crate) fn expire_apply_edits(
    session: &RuntimeSession,
    state: &mut SessionState,
    now: Instant,
) -> Vec<String> {
    let expired: Vec<_> = state
        .apply_edit_requests
        .iter()
        .filter(|(_, request)| now >= request.deadline)
        .map(|(id, _)| id.clone())
        .collect();
    expired
        .into_iter()
        .map(|id| {
            let pending = state
                .apply_edit_requests
                .remove(&id)
                .expect("the apply request was found under the same lock");
            revoke_apply_edit(session, state, &id);
            rejected_apply_edit(&pending.server_id, "Workspace edit timed out.")
        })
        .collect()
}

/// Revokes queued and delivered requests. Graceful shutdown sends the replies;
/// a failed or exited process only needs the event-side cleanup.
pub(crate) fn abandon_apply_edits(
    session: &RuntimeSession,
    state: &mut SessionState,
    mut outbound: Option<&mut Vec<String>>,
) {
    for (id, pending) in std::mem::take(&mut state.apply_edit_requests) {
        revoke_apply_edit(session, state, &id);
        if let Some(messages) = outbound.as_deref_mut() {
            messages.push(rejected_apply_edit(
                &pending.server_id,
                "Language server session is shutting down.",
            ));
        }
    }
}

fn revoke_apply_edit(session: &RuntimeSession, state: &mut SessionState, id: &str) {
    let queued = state.events.iter().position(|event| {
        event.kind == "workspaceApplyEdit"
            && event
                .result
                .as_ref()
                .and_then(|result| result.get("applyEditId"))
                .and_then(Value::as_str)
                == Some(id)
    });
    if let Some(index) = queued {
        state.events.remove(index);
    } else {
        push_workspace_apply_edit_event(
            session,
            state,
            "workspaceApplyEditCancelled",
            json!({ "applyEditId": id }),
        );
    }
}

fn rejected_apply_edit(server_id: &Value, reason: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": server_id,
        "result": { "applied": false, "failureReason": reason }
    })
    .to_string()
}

/// Forwards a validated `workspace/applyEdit` request from the language server
/// to the host as `workspaceApplyEdit`, or declines it immediately when the
/// session is not ready or has reached the pending apply-edit cap.
pub(crate) fn forward_apply_edit_locked(
    session: &RuntimeSession,
    state: &mut SessionState,
    mut request: Value,
) -> Result<Vec<String>, CoreError> {
    let fields = request.as_object_mut().ok_or_else(|| {
        CoreError::new(
            ErrorCode::InvalidRequest,
            "Workspace edit event is missing its payload.",
        )
    })?;
    let server_id = fields.remove("id").unwrap_or(Value::Null);
    if session.log_identity.role != SessionRole::LanguageServer {
        return Ok(vec![json_rpc_error(
            &server_id,
            -32601,
            "Workspace edits require a language-server session.",
        )?]);
    }
    if state.lifecycle != LspLifecycleState::Ready || !state.client.initialized {
        return Ok(vec![rejected_apply_edit(
            &server_id,
            "Language server session is not ready.",
        )]);
    }
    if state.apply_edit_requests.len() >= MAX_PENDING_APPLY_EDIT_REQUESTS {
        return Ok(vec![rejected_apply_edit(
            &server_id,
            "Too many workspace edits are awaiting application.",
        )]);
    }
    let apply_edit_id = format!("apply-edit-{}", state.next_apply_edit_id);
    state.next_apply_edit_id += 1;
    state.apply_edit_requests.insert(
        apply_edit_id.clone(),
        PendingApplyEdit {
            server_id,
            deadline: Instant::now() + state.request_timeout,
        },
    );
    session.monitor_wakeup.wake();
    fields.insert("applyEditId".to_string(), json!(apply_edit_id));
    push_workspace_apply_edit_event(session, state, "workspaceApplyEdit", request);
    Ok(Vec::new())
}

fn push_workspace_apply_edit_event(
    session: &RuntimeSession,
    state: &mut SessionState,
    kind: &str,
    result: Value,
) {
    let sequence = take_sequence(state);
    enqueue_runtime_event(
        session,
        state,
        LspRuntimeEvent {
            kind: kind.to_string(),
            channel: None,
            plugin_id: None,
            role: None,
            event: None,
            fields: None,
            catalog_level: None,
            sequence,
            provider_id: session.provider_id.clone(),
            session_id: session.id.clone(),
            state: None,
            operation_id: None,
            method: Some("workspace/applyEdit".to_string()),
            uri: None,
            version: None,
            diagnostics: None,
            result: Some(result),
            error: None,
            capabilities: None,
            completion_options: None,
            signature_help_options: None,
            server_info: None,
            level: None,
            message: None,
            detail: None,
        },
    );
}
