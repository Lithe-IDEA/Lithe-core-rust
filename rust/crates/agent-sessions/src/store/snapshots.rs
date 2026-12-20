//! Immutable converted files are scanned before publishing anything. A single
//! SQLite commit swaps the index of all sources, including a valid empty set.
//! No transaction is held while the plugin works or calls back into Core.

use super::*;
use lithe_platform::scoped_read::Directory;
use sha2::{Digest, Sha256};

fn invalid_snapshot() -> CoreError {
    CoreError::new(
        ErrorCode::InvalidRequest,
        "The converted session snapshot changed or is unsafe.",
    )
    .with_details("agentSessions.conversionCacheFailed")
}

/// Binds both the exact output name and the complete payload to the generation.
/// A case-only rename must not alias an old file during pruning on macOS.
pub fn snapshot_digest(name: &str, bytes: &[u8]) -> String {
    format!(
        "{:x}",
        Sha256::new()
            .chain_update(name)
            .chain_update([0])
            .chain_update(bytes)
            .finalize()
    )
}

/// Read through held directories. Check the whole content, not only the edges:
/// unlike append-only logs, these files may change only in the middle.
pub(super) fn contents(path: &Path) -> Result<Vec<u8>, CoreError> {
    let parent = path.parent().ok_or_else(invalid_snapshot)?;
    let digest = parent
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(invalid_snapshot)?;
    let directory = Directory::open_strict(parent).map_err(|_| invalid_snapshot())?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(invalid_snapshot)?;
    let file = directory
        .file(name.as_ref())
        .map_err(|_| invalid_snapshot())?;
    if !lithe_platform::entries::same_named_entry(path, path).unwrap_or(false) {
        return Err(invalid_snapshot());
    }
    let mut bytes = vec![];
    file.take(MAX_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid_snapshot())?;
    if bytes.len() as u64 > MAX_READ_BYTES || snapshot_digest(name, &bytes) != digest {
        return Err(invalid_snapshot());
    }
    Ok(bytes)
}

struct Prepared<'a> {
    path: &'a str,
    version: u32,
    size: u64,
    chunks: Vec<ScanOutput>,
}

impl SessionStore {
    /// Indexed paths of the private snapshot, for cleanup after a refused sync.
    pub fn snapshot_paths(&self, agent: &str) -> Result<BTreeSet<PathBuf>, CoreError> {
        Ok(self
            .known_files(agent)?
            .into_iter()
            .map(|(_, path)| PathBuf::from(path))
            .filter(|path| path.starts_with(&self.snapshot_root))
            .collect())
    }

    /// Publish a complete conversion alongside any ordinary append-only sources.
    /// `authorize` checks the current grant before and after backend work.
    pub fn sync_snapshot(
        &mut self,
        agent: &str,
        files: &[PathBuf],
        parser: &mut dyn SessionParser,
        authorize: impl Fn() -> Result<(), CoreError>,
    ) -> Result<SyncReport, CoreError> {
        check_caller_id("agent", agent)?;
        let listed: BTreeSet<_> = files
            .iter()
            .map(|p| p.to_str().ok_or_else(invalid_snapshot))
            .collect::<Result<_, _>>()?;
        let mut report = SyncReport {
            files_listed: listed.len() as u64,
            ..SyncReport::default()
        };
        let mut prepared = vec![];
        let mut ordinary = vec![];
        for &text in &listed {
            let path = Path::new(text);
            if !path.starts_with(&self.snapshot_root) {
                ordinary.push((text, path));
                continue;
            }
            cancellation::check()?;
            let version = parser.parser_version(path);
            let known = self.known_file(agent, text)?;
            if known
                .as_ref()
                .is_some_and(|file| file.parser_version == version)
            {
                report.files_unchanged += 1;
                continue;
            }
            parser.prepare_scan(path)?;
            let bytes = contents(path)?;
            let size = bytes.len() as u64;
            let mut chunks: Vec<ScanOutput> = vec![];
            let progress = ingest::read_lines(
                &mut bytes.as_slice(),
                0,
                size,
                self.limits,
                |offset, bytes| {
                    cancellation::check()?;
                    authorize()?;
                    let output = parser.scan(ScanChunk {
                        path,
                        offset,
                        bytes,
                        state: chunks.last().and_then(|chunk| chunk.state.as_ref()),
                    })?;
                    state_json(output.state.as_ref())?;
                    chunks.push(validate(output, offset, offset + bytes.len() as u64)?);
                    Ok::<_, CoreError>(())
                },
            )?;
            if progress.end != size || progress.skipped_lines != 0 {
                return Err(invalid_snapshot());
            }
            if known.is_some() {
                report.files_restarted += 1;
            }
            report.files_read += 1;
            report.bytes_read += size;
            prepared.push(Prepared {
                path: text,
                version,
                size,
                chunks,
            });
        }
        for (text, path) in ordinary {
            cancellation::check()?;
            authorize()?;
            match self.sync_file(agent, text, path, parser, &mut report) {
                Ok(()) | Err(SyncFailure::Superseded) => {}
                Err(SyncFailure::File(error)) => report.record_failure(path, error.code),
                Err(SyncFailure::Abort(error)) => return Err(error),
            }
        }
        // Even a generation skipped above may have changed during another
        // file's scan. Verify outside the transaction, after the last callback.
        authorize()?;
        for &text in &listed {
            let path = Path::new(text);
            if path.starts_with(&self.snapshot_root) {
                cancellation::check()?;
                parser.verify_snapshot(path)?;
            }
        }
        let known = self.known_files(agent)?;
        let tx = self.transaction()?;
        for (id, path) in known {
            if !listed.contains(path.as_str()) {
                forget_file(&tx, id)?;
                report.files_removed += 1;
            }
        }
        for file in prepared {
            cancellation::check()?;
            // No stamp or scanned_chunks: a derived file is never eligible for trash.
            let id = tx.query_row(&format!("INSERT INTO files (agent,path,cursor_offset,fingerprint,generation)
                VALUES (?1,?2,0,x'',{NEW_GENERATION}) ON CONFLICT(agent,path) DO UPDATE SET generation = {NEW_GENERATION} RETURNING id"),
                params![agent, file.path], |row| row.get(0)).map_err(|error| sql_error("Could not index converted sessions", error))?;
            clear_file(&tx, id)?;
            for output in file.chunks {
                write_chunk(&tx, id, &output, &mut report)?;
            }
            update_cursor(&tx, id, file.size, &[1], None, None, file.version)?;
        }
        cancellation::check()?;
        authorize()?;
        commit(tx)?;
        Ok(report)
    }
}
