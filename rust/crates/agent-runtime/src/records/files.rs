//! `agentSessions.files`: the files that record one session, each with how
//! many other sessions it records. A host that deletes a session moves its
//! files to the trash itself and can tell from the count whether a file holds
//! other sessions too, which deleting it would take with it. Core never
//! removes an agent's files.

use super::{find_session, not_configured, readable_key, Records};
use crate::Runtime;
use lithe_protocol::CoreError;
use serde::Deserialize;
use serde_json::{json, Value};

impl Records {
    /// `agentSessions.files {agent, sessionID}`: the session's files by path,
    /// at most `MAX_SESSION_FILES`.
    pub fn files(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FilesRequest {
            agent: String,
            #[serde(rename = "sessionID")]
            session_id: String,
        }
        let request: FilesRequest = crate::decode(payload)?;
        readable_key(runtime, &request.agent)?;
        let reader = self.lock_reader();
        let store = reader.as_ref().ok_or_else(not_configured)?;
        let session = find_session(store, &request.agent, &request.session_id)?;
        let files = store.session_files(&request.agent, &session.session_id)?;
        Ok(json!({ "files": files }))
    }
}
