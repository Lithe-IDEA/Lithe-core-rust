//! Application-only operations for an in-memory view. No operation reads files or starts a CLI.

use super::{Projection, Value};
use crate::live::refusal;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Request {
    Open {
        agent: Option<String>,
        cwd: Option<String>,
    },
    Release {
        session: String,
    },
    Read {
        session: String,
        #[serde(default)]
        after: u64,
        #[serde(default)]
        offset: usize,
        snapshot: Option<u64>,
    },
    Chunk {
        session: String,
        frame: u64,
        offset: usize,
    },
    Page {
        session: String,
        ticket: u64,
        messages: Vec<Value>,
        start: u64,
        end: u64,
        before: bool,
        #[serde(default)]
        replace: bool,
    },
    ClearHistory {
        session: String,
        ticket: u64,
    },
}

/// Live IDs are allocated by the process owner. Detached history views have a separate namespace.
#[derive(Default)]
pub(crate) struct Views {
    sessions: Mutex<BTreeMap<String, Arc<Mutex<Projection>>>>,
    next: AtomicU64,
}

impl Views {
    pub(crate) fn open_live(
        &self,
        session: &str,
        owner: String,
        cwd: &str,
        previous: Option<&str>,
        catalog: &crate::catalog::Catalog,
    ) {
        let mut view = Projection {
            cwd: cwd.into(),
            owner: Some(owner),
            ..Projection::new()
        };
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(source) = previous.and_then(|id| sessions.get(id)) {
            let source = source.lock().unwrap_or_else(PoisonError::into_inner);
            if source.owner == view.owner {
                // A grant update can be purging the source while this view is published.
                let readable = source
                    .owner
                    .as_deref()
                    .and_then(|key| catalog.find_key(key))
                    .is_some_and(|agent| agent.may_read_sessions);
                view.resume_rows(&source, readable);
            }
        }
        sessions.insert(session.into(), Arc::new(Mutex::new(view)));
    }

    pub(crate) fn get(&self, session: &str) -> Option<Arc<Mutex<Projection>>> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(session)
            .cloned()
    }

    /// Capture view membership after a long poll without nesting the registry and event locks.
    pub(crate) fn session_ids(&self) -> std::collections::HashSet<String> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    pub(crate) fn release(&self, session: &str) {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session);
    }

    /// Drop cached historical rows after the catalog has revoked their source.
    pub(crate) fn purge_unreadable(&self, catalog: &crate::catalog::Catalog) {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for view in sessions {
            let mut p = view.lock().unwrap_or_else(PoisonError::into_inner);
            if p.has_record_cache
                && p.owner
                    .as_ref()
                    .is_some_and(|key| !catalog.find_key(key).is_some_and(|a| a.may_read_sessions))
            {
                p.clear_history();
            }
        }
    }

    pub(crate) fn execute(
        &self,
        catalog: &crate::catalog::Catalog,
        request: Request,
    ) -> Result<Value, CoreError> {
        let session = match &request {
            Request::Open { agent, cwd } => {
                let id = format!("history-{}", self.next.fetch_add(1, Ordering::Relaxed) + 1);
                let mut p = Projection {
                    owner: agent.clone(),
                    cwd: cwd.as_deref().unwrap_or_default().into(),
                    ..Projection::new()
                };
                p.header = json!({"canPrompt":false,"exit":{"reason":"recorded"}});
                self.sessions
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(id.clone(), Arc::new(Mutex::new(p)));
                return Ok(json!({"session":id}));
            }
            Request::Release { session } => {
                self.release(session);
                return Ok(json!({}));
            }
            Request::Read { session, .. }
            | Request::Chunk { session, .. }
            | Request::Page { session, .. }
            | Request::ClearHistory { session, .. } => session,
        };
        let viewer = session.starts_with("history-");
        let view = self.get(session).ok_or_else(|| {
            refusal(
                ErrorCode::InvalidRequest,
                "agents.unknownSession",
                "The transcript was released.",
            )
        })?;
        let mut p = view.lock().unwrap_or_else(PoisonError::into_inner);
        match request {
            Request::Read {
                after,
                offset,
                snapshot,
                ..
            } => {
                let page = p.read(after, offset, snapshot);
                Ok(p.wire.encode(page))
            }
            Request::Chunk { frame, offset, .. } => p.wire.chunk(frame, offset),
            Request::Page {
                ticket,
                messages,
                start,
                end,
                before,
                replace,
                ..
            } => {
                if p.owner
                    .as_ref()
                    .is_some_and(|key| !catalog.find_key(key).is_some_and(|a| a.may_read_sessions))
                {
                    return Err(refusal(
                        ErrorCode::PermissionDenied,
                        "agentSessions.readNotGranted",
                        "Session history access was withdrawn.",
                    ));
                }
                if end <= start {
                    return Err(refusal(
                        ErrorCode::InvalidRequest,
                        "agentSessions.invalidPage",
                        "The loaded byte range is empty.",
                    ));
                }
                crate::records::validate_projection_page(&messages)?;
                if viewer && !Projection::record_page_fits(&p.cwd, &messages) {
                    return Err(refusal(
                        ErrorCode::InvalidRequest,
                        "agentSessions.invalidPage",
                        "The page exceeds the viewer window.",
                    ));
                }
                p.page(ticket, (start, end, before), &messages, viewer, replace);
                Ok(json!({"restarted":p.restarted,"ticket":p.ticket}))
            }
            Request::ClearHistory { ticket, .. } => {
                if ticket > p.ticket {
                    p.clear_history();
                    p.ticket = ticket;
                    p.restarted = false;
                }
                Ok(json!({}))
            }
            _ => unreachable!("open and release return above"),
        }
    }
}
