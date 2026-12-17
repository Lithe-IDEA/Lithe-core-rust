//! User-requested preflight for moving a recorded session to the trash.
//! Core never moves files. The host repeats this check after confirmation.

use super::{
    find_session, not_configured, readable_key, rooted_sources, source_index, Records, RootedSource,
};
use crate::{refusal, require_user, Runtime};
use lithe_agent_sessions::{discover_outside, SessionFile, SessionSource, SessionStore};
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, Path};

impl Records {
    /// Returns the bounded file list even when it cannot authorize the whole set.
    pub fn files(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        require_user(|| {
            refusal(
                ErrorCode::PermissionDenied,
                "agentSessions.userActionRequired",
                "Only the user can check session files for removal.",
            )
        })?;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FilesRequest {
            agent: String,
            #[serde(rename = "sessionID")]
            session_id: String,
        }
        let request: FilesRequest = crate::decode(payload)?;
        // Serialize with sync and forget without blocking the normal list reader.
        let writer = self.lock_writer();
        let agent = readable_key(runtime, &request.agent)?;
        let store = writer.as_ref().ok_or_else(not_configured)?;
        let config = self.config().ok_or_else(not_configured)?;
        let sources = rooted_sources(&agent, &config);
        let session = find_session(store, &request.agent, &request.session_id)?;
        let files = store.session_files(&request.agent, &session.session_id)?;
        // Refuse before rediscovery or verification. Neither raw inputs nor
        // private copies are user-owned per-session files. This also protects
        // existing rows during a direct-to-converted manifest transition.
        if files.iter().any(|file| {
            let path = Path::new(&file.path);
            path.starts_with(&config.cache_directory) || super::raw_input(&sources, path)
        }) {
            return Ok(json!({ "files": [], "trashable": false }));
        }
        let trashable = !files.is_empty()
            && session.file_count == files.len() as u64
            && verify_files(store, &request.agent, &sources, &files)?;
        Ok(json!({ "files": files, "trashable": trashable }))
    }
}

fn verify_files(
    store: &SessionStore,
    agent: &str,
    sources: &[RootedSource],
    files: &[SessionFile],
) -> Result<bool, CoreError> {
    let mut verified = 0;
    for (index, source) in sources.iter().enumerate() {
        if !files
            .iter()
            .any(|file| source_index(sources, Path::new(&file.path)) == Some(index))
        {
            continue;
        }
        if source.source.convert.is_some() || !link_free(&source.root) {
            return Ok(false);
        }
        let listing = discover_outside(
            &SessionSource {
                root: source.root.clone(),
                include: source.source.include.clone(),
            },
            Some(&source.cache),
        )?;
        if listing.truncated || listing.unreadable_entries != 0 {
            return Ok(false);
        }
        for file in files {
            let path = Path::new(&file.path);
            if source_index(sources, path) != Some(index) {
                continue;
            }
            let version = source.source.parser_version.map_or(0, |v| v.get());
            if !listing
                .files
                .binary_search_by(|candidate| candidate.as_path().cmp(path))
                .is_ok_and(|i| listing.files[i].as_os_str() == path.as_os_str())
                || !link_free(path)
                || !store.verify_session_file(agent, file, version)?
                || !link_free(path)
            {
                return Ok(false);
            }
            verified += 1;
        }
    }
    Ok(verified == files.len())
}

pub(super) fn link_free(path: &Path) -> bool {
    path.is_absolute()
        && !path.components().any(|part| part == Component::ParentDir)
        && path.ancestors().all(|part| {
            part.symlink_metadata().is_ok_and(|meta| {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        return false;
                    }
                }
                !meta.is_symlink()
            })
        })
}
