//! The sessions the user archived (`agentSessions.archive`): a mark Lithe
//! keeps, so the History view can hide a session without touching the files
//! the agent CLI keeps. Archiving never changes an agent's session files;
//! the CLI still lists and resumes an archived session.
//!
//! The marks are user data: `archived-sessions.json` in the data directory
//! the host names in the platform's application data, owner-only, written
//! whole through a temporary file, never in the application bundle or the
//! Caches directory. Without a data directory nothing can be archived. A file
//! Core cannot read is moved to `archived-sessions.unreadable.json` rather
//! than overwritten. `agentSessions.forget` drops the agent's marks.

use super::{log, now_ms, refusal, split_record_key, unknown_agent, Records};
use crate::files::{read_bounded, replace_file};
use crate::require_user;
use lithe_agent_sessions::{archived_key, MAX_ID_BYTES};
use lithe_protocol::{CoreError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The file of the marks in the data directory.
pub(crate) const ARCHIVE_FILE: &str = "archived-sessions.json";

/// Where an unreadable [`ARCHIVE_FILE`] is set aside.
const UNREADABLE_ARCHIVE_FILE: &str = "archived-sessions.unreadable.json";

/// Largest archive file Core reads.
const MAX_ARCHIVE_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Most sessions the user can archive across every agent.
pub(crate) const MAX_ARCHIVED_SESSIONS: usize = 50_000;

/// The archived sessions: by agent record key, then session ID, the time
/// each was archived in Unix milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct ArchivedSessions(BTreeMap<String, BTreeMap<String, i64>>);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveFile {
    version: u32,
    sessions: ArchivedSessions,
}

impl ArchivedSessions {
    /// The marks kept in `directory`; none when there is no file. A file that
    /// cannot be read is set aside, so a later save does not lose it.
    pub fn load(directory: &Path) -> Self {
        let path = directory.join(ARCHIVE_FILE);
        let parsed = match read_bounded(&path, MAX_ARCHIVE_FILE_BYTES) {
            Ok(None) => return Self::default(),
            Ok(Some(bytes)) => serde_json::from_slice::<ArchiveFile>(&bytes)
                .ok()
                .filter(|file| file.version == 1),
            Err(_) => None,
        };
        match parsed {
            Some(file) => {
                let mut sessions = file.sessions;
                sessions.retain_valid();
                sessions
            }
            None => {
                log_failure("read");
                if fs::rename(&path, directory.join(UNREADABLE_ARCHIVE_FILE)).is_err() {
                    log_failure("setAside");
                }
                Self::default()
            }
        }
    }

    /// Drops what a hand-edited file could hold that Core would not write.
    fn retain_valid(&mut self) {
        self.0.retain(|key, sessions| {
            sessions.retain(|session, _| session_id_valid(session));
            split_record_key(key).is_some() && !sessions.is_empty()
        });
        while self.len() > MAX_ARCHIVED_SESSIONS {
            let Some(mut last) = self.0.last_entry() else {
                break;
            };
            last.get_mut().pop_last();
            if last.get().is_empty() {
                last.remove();
            }
        }
    }

    fn len(&self) -> usize {
        self.0.values().map(BTreeMap::len).sum()
    }

    /// Whether `session` of the agent `key` is archived.
    pub fn contains(&self, key: &str, session: &str) -> bool {
        self.0
            .get(key)
            .is_some_and(|sessions| sessions.contains_key(session))
    }

    /// The filter keys of the archived sessions of `agents`.
    pub fn keys(&self, agents: &[String]) -> Vec<String> {
        agents
            .iter()
            .filter_map(|agent| self.0.get(agent).map(|sessions| (agent, sessions)))
            .flat_map(|(agent, sessions)| {
                sessions
                    .keys()
                    .map(move |session| archived_key(agent, session))
            })
            .collect()
    }

    /// Archives or restores one session; whether anything changed.
    fn set(&mut self, key: &str, session: &str, archived: bool, at_ms: i64) -> bool {
        if archived {
            let sessions = self.0.entry(key.to_owned()).or_default();
            if sessions.contains_key(session) {
                return false;
            }
            sessions.insert(session.to_owned(), at_ms);
            return true;
        }
        let Some(sessions) = self.0.get_mut(key) else {
            return false;
        };
        let removed = sessions.remove(session).is_some();
        if sessions.is_empty() {
            self.0.remove(key);
        }
        removed
    }

    /// Drops every mark of the agent `key`; whether there was any.
    pub fn forget(&mut self, key: &str) -> bool {
        self.0.remove(key).is_some()
    }

    /// Writes the marks to `directory`.
    pub fn save(&self, directory: &Path) -> Result<(), CoreError> {
        let bytes = serde_json::to_vec(&ArchiveFile {
            version: 1,
            sessions: self.clone(),
        })
        .map_err(|_| save_failed())?;
        if bytes.len() as u64 > MAX_ARCHIVE_FILE_BYTES {
            log_failure("write");
            return Err(save_failed());
        }
        replace_file(&directory.join(ARCHIVE_FILE), &bytes, |_| {
            log_failure("cleanup");
        })
        .map_err(|_| {
            log_failure("write");
            save_failed()
        })
    }
}

/// A session ID as the store keeps one.
fn session_id_valid(session: &str) -> bool {
    !session.is_empty() && session.len() <= MAX_ID_BYTES && !session.chars().any(char::is_control)
}

fn save_failed() -> CoreError {
    refusal(
        ErrorCode::PermissionDenied,
        "agentSessions.archiveSaveFailed",
        "The archived sessions could not be saved.",
    )
}

fn log_failure(stage: &str) {
    log(
        "agent.records.archive_failed",
        [
            ("stage", json!(stage)),
            (
                "error",
                json!("The archived sessions file could not be read or written"),
            ),
        ],
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveRequest {
    /// `<pluginID>/<agentID>`.
    agent: String,
    #[serde(rename = "sessionID")]
    session_id: String,
    archived: bool,
}

impl Records {
    /// `agentSessions.archive {agent, sessionID, archived}`: archives or
    /// restores one session. Only the user can, and only with a data
    /// directory; the agent need not be installed, so a session of a removed
    /// agent can still be restored.
    pub fn archive(&self, payload: Value) -> Result<Value, CoreError> {
        require_user(|| {
            refusal(
                ErrorCode::PermissionDenied,
                "agentSessions.userActionRequired",
                "Only the user can archive or restore a session.",
            )
        })?;
        let request: ArchiveRequest = crate::decode(payload)?;
        let (plugin_id, agent_id) = split_record_key(&request.agent).ok_or_else(unknown_agent)?;
        if !session_id_valid(&request.session_id) {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.invalidSession",
                "The session ID is not valid.",
            ));
        }
        let mut usage = self.lock_usage();
        let Some(directory) = usage.directory().map(Path::to_path_buf) else {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.noDataDirectory",
                "No data directory is configured for archived sessions.",
            ));
        };
        let archived = &mut usage.archived;
        if request.archived
            && !archived.contains(&request.agent, &request.session_id)
            && archived.len() >= MAX_ARCHIVED_SESSIONS
        {
            return Err(refusal(
                ErrorCode::InvalidRequest,
                "agentSessions.tooManyArchived",
                "Too many sessions are archived.",
            ));
        }
        let mut next = archived.clone();
        if next.set(
            &request.agent,
            &request.session_id,
            request.archived,
            now_ms(),
        ) {
            next.save(&directory)?;
            *archived = next;
            log(
                "agent.records.archive_changed",
                [
                    ("plugin", json!(plugin_id)),
                    ("agent", json!(agent_id)),
                    ("archived", json!(request.archived)),
                ],
            );
        }
        Ok(json!({}))
    }

    /// The filter keys of the archived sessions of `agents`.
    pub(super) fn archived_keys(&self, agents: &[String]) -> Vec<String> {
        self.lock_usage().archived.keys(agents)
    }

    /// Whether `session` of the agent `key` is archived.
    pub(super) fn is_archived(&self, key: &str, session: &str) -> bool {
        self.lock_usage().archived.contains(key, session)
    }

    /// Forgets the agent's archived sessions.
    pub(super) fn forget_archived(&self, key: &str) {
        let mut usage = self.lock_usage();
        let Some(directory) = usage.directory().map(Path::to_path_buf) else {
            return;
        };
        let mut next = usage.archived.clone();
        if next.forget(key) && next.save(&directory).is_ok() {
            usage.archived = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_round_trip_and_unreadable_files_are_set_aside() {
        let temp = crate::tests::TempDir::new("archive");
        let dir = temp.path();

        let mut marks = ArchivedSessions::default();
        assert!(marks.set("p/a", "s1", true, 5));
        assert!(
            !marks.set("p/a", "s1", true, 6),
            "archiving twice changes nothing"
        );
        assert!(marks.set("p/b", "s2", true, 7));
        marks.save(dir).unwrap();
        let loaded = ArchivedSessions::load(dir);
        assert_eq!(loaded, marks);
        assert_eq!(
            loaded.keys(&["p/a".into()]),
            vec![archived_key("p/a", "s1")]
        );

        assert!(marks.set("p/a", "s1", false, 8));
        assert!(!marks.contains("p/a", "s1"));
        assert!(marks.forget("p/b"));
        assert_eq!(marks.len(), 0);

        fs::write(dir.join(ARCHIVE_FILE), b"not json").unwrap();
        assert_eq!(ArchivedSessions::load(dir), ArchivedSessions::default());
        assert!(dir.join(UNREADABLE_ARCHIVE_FILE).is_file());
    }

    #[test]
    fn oversized_archive_preserves_the_previous_marks() {
        let temp = crate::tests::TempDir::new("archive-limit");
        let mut marks = ArchivedSessions::default();
        marks.set("p/a", "saved", true, 1);
        marks.save(temp.path()).unwrap();
        let saved = marks.clone();
        for i in 0..35_000 {
            let id = format!("{i:05}{}", "\"".repeat(MAX_ID_BYTES - 5));
            assert!(session_id_valid(&id));
            marks.set("p/a", &id, true, 2);
        }
        assert!(marks.save(temp.path()).is_err());
        assert_eq!(ArchivedSessions::load(temp.path()), saved);
    }

    #[test]
    fn hand_edited_marks_are_bounded() {
        let mut marks = ArchivedSessions::default();
        marks
            .0
            .insert("no-slash".into(), BTreeMap::from([("s".into(), 1)]));
        marks.0.insert(
            "p/a".into(),
            BTreeMap::from([("".into(), 1), ("ok".into(), 2)]),
        );
        marks.retain_valid();
        assert_eq!(
            marks.keys(&["p/a".into(), "no-slash".into()]),
            vec![archived_key("p/a", "ok")]
        );
    }
}
