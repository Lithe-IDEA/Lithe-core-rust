//! Verify every byte against the chunks actually passed to the parser. The
//! edge fingerprint used for incremental sync cannot prove exclusive ownership.

use super::{io_error, sql_error, FileStamp, SessionFile, SessionStore};
use crate::ingest::{MAX_LINE_BYTES, UNKNOWN_MODIFIED_MS};
use lithe_protocol::{cancellation, CoreError};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;

#[cfg(unix)]
pub(super) fn identity(file: &File) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().ok()?;
    (meta.nlink() == 1).then(|| (meta.dev(), meta.ino()))
}

#[cfg(windows)]
pub(super) fn identity(file: &File) -> Option<(u64, u64)> {
    let info = winapi_util::file::information(file).ok()?;
    (info.number_of_links() == 1).then(|| (info.volume_serial_number(), info.file_index()))
}

pub(super) fn digest(
    id: (u64, u64),
    agent: &str,
    path: &str,
    generation: i64,
    bytes: &[u8],
) -> [u8; 32] {
    Sha256::new()
        .chain_update(id.0.to_le_bytes())
        .chain_update(id.1.to_le_bytes())
        .chain_update(generation.to_le_bytes())
        .chain_update(agent)
        .chain_update([0])
        .chain_update(path)
        .chain_update([0])
        .chain_update(bytes)
        .finalize()
        .into()
}

impl SessionStore {
    /// Checks one freshly discovered source file against its completed scan.
    /// The caller must validate the source, including links, before opening it.
    pub fn verify_session_file(
        &self,
        agent: &str,
        entry: &SessionFile,
        parser_version: u32,
    ) -> Result<bool, CoreError> {
        if !entry.exclusive_and_complete
            || entry.parser_version != parser_version
            || entry.modified_ms == UNKNOWN_MODIFIED_MS
        {
            return Ok(false);
        }
        let read = |error| io_error("Could not verify an agent session file", error);
        let mut file = File::open(&entry.path).map_err(read)?;
        let Some(id) = identity(&file) else {
            return Ok(false);
        };
        let stamp = FileStamp {
            size: entry.size,
            modified_ms: entry.modified_ms,
        };
        let metadata = file.metadata().map_err(read)?;
        if !metadata.is_file() || FileStamp::of(&metadata) != stamp {
            return Ok(false);
        }
        let query = |error| sql_error("Could not verify the scanned chunks", error);
        let mut statement = self.connection.prepare_cached(
            "SELECT start, end_offset, digest FROM scanned_chunks WHERE file_id = ?1 ORDER BY start"
        ).map_err(query)?;
        let mut rows = statement.query([entry.file_id]).map_err(query)?;
        let mut offset = 0;
        let mut bytes = Vec::new();
        while let Some(row) = rows.next().map_err(query)? {
            cancellation::check()?;
            let start: u64 = row.get(0).map_err(query)?;
            let end: u64 = row.get(1).map_err(query)?;
            // A gap means a skipped line or a chunk without a reliable identity.
            if start != offset
                || end <= start
                || end > entry.size
                || end - start > MAX_LINE_BYTES as u64
            {
                return Ok(false);
            }
            bytes.resize((end - start) as usize, 0);
            file.read_exact(&mut bytes).map_err(read)?;
            let expected: Vec<u8> = row.get(2).map_err(query)?;
            if digest(id, agent, &entry.path, entry.generation, &bytes).as_slice() != expected {
                return Ok(false);
            }
            offset = end;
        }
        let current = File::open(&entry.path).map_err(read)?;
        Ok(offset == entry.size
            && identity(&current) == Some(id)
            && FileStamp::of(&current.metadata().map_err(read)?) == stamp)
    }
}
