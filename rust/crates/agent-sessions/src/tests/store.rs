//! Syncs, queries and the privacy of the cache.

use std::fs;
use std::path::{Path, PathBuf};

use lithe_protocol::ErrorCode;
use serde_json::json;

use super::{append, call_line, session_line, text_line, LinesParser, TempDir};
use crate::ingest::ChunkLimits;
use crate::model::{ByteRange, ScanChunk, ScanOutput, SessionParser};
use crate::store::{
    database_file_name, CallEntry, CallFilter, SearchHit, SearchQuery, SessionCounts, SessionEntry,
    SessionFilter, SessionGroup, SessionOrder, SessionStore, SyncReport, ThreadEntry,
    MAX_FILTER_DIRECTORIES,
};
use crate::{MAX_CHUNK_BYTES, MAX_LINE_BYTES};

const AGENT: &str = "test-agent";
const OTHER_AGENT: &str = "other-agent";

/// Every line in a chunk of its own.
const LINE_CHUNKS: ChunkLimits = ChunkLimits {
    max_chunk_bytes: 1,
    max_line_bytes: MAX_LINE_BYTES,
};

struct Fixture {
    dir: TempDir,
    store: SessionStore,
}

impl Fixture {
    fn new(prefix: &str) -> Self {
        let dir = TempDir::new(prefix);
        fs::create_dir_all(dir.path().join("sessions")).expect("create the sessions directory");
        let store = SessionStore::open(&dir.path().join("cache")).expect("open the cache");
        Self { dir, store }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join("sessions").join(name)
    }

    fn sync(&mut self, files: &[PathBuf]) -> SyncReport {
        sync_as(&mut self.store, AGENT, files)
    }

    fn calls(&self) -> Vec<CallEntry> {
        calls(&self.store, &CallFilter::default())
    }

    fn search(&self, text: &str) -> Vec<SearchHit> {
        search(&self.store, text, &[])
    }
}

fn zstd_encode(log: &str) -> Vec<u8> {
    zstd::encode_all(log.as_bytes(), 1).unwrap()
}

/// Two members, as appending to a gzip file makes them.
fn gzip_encode(log: &str) -> Vec<u8> {
    let (first, second) = log.as_bytes().split_at(log.len() / 2);
    let mut bytes = Vec::new();
    for part in [first, second] {
        let mut encoder = flate2::write::GzEncoder::new(&mut bytes, flate2::Compression::fast());
        std::io::Write::write_all(&mut encoder, part).unwrap();
        encoder.finish().unwrap();
    }
    bytes
}

#[test]
fn compressed_sessions_use_decoded_offsets_and_restart_on_replacement() {
    decoded_offsets_and_restart("history.jsonl.zst", zstd_encode);
    decoded_offsets_and_restart("history.jsonl.gz", gzip_encode);
}

fn decoded_offsets_and_restart(name: &str, encode: fn(&str) -> Vec<u8>) {
    let mut fixture = Fixture::new("compressed");
    fixture.store.limits = LINE_CHUNKS;
    let path = fixture.file(name);
    let files = std::slice::from_ref(&path);
    let title = session_line("s1", "/work/app", 1_000);
    let text = text_line(1_050, &"needle ".repeat(100));
    let log = title.clone() + &text + &call_line("c1", 1_100, "m", 2, 3);
    fs::write(&path, encode(&log)).unwrap();
    let report = fixture.sync(files);
    assert_eq!(
        (report.files_failed, report.bytes_read),
        (0, log.len() as u64)
    );
    assert_eq!(keys(&fixture.calls()), ["c1"]);
    let hit = &fixture.search("needle")[0];
    assert_eq!(hit.read_bytes, log.len() as u64);
    assert_eq!(hit.range.start, title.len() as u64);
    assert_eq!(
        fixture
            .store
            .read_range(AGENT, &hit.path, hit.range)
            .unwrap()
            .unwrap(),
        text.as_bytes()
    );
    assert_eq!(fixture.sync(files).files_unchanged, 1);
    fs::write(&path, b"corrupt stream").unwrap();
    assert!(fixture
        .store
        .read_range(AGENT, &hit.path, hit.range)
        .unwrap()
        .is_none());
    assert_eq!(fixture.sync(files).files_failed, 1);
    fs::write(&path, encode(&session_line("s2", "/w", 2_000))).unwrap();
    assert_eq!(fixture.sync(files).files_restarted, 1);
    assert!(fixture.calls().is_empty());
    assert_eq!(
        session_ids(&sessions(&fixture.store, every_session())),
        ["s2"]
    );
}

#[test]
fn a_truncated_archive_keeps_the_records_it_replaces() {
    for (name, encode) in [
        ("s.jsonl.zst", zstd_encode as fn(&str) -> Vec<u8>),
        ("s.jsonl.gz", gzip_encode),
    ] {
        let mut fixture = Fixture::new("truncated-archive");
        let path = fixture.file(name);
        let files = std::slice::from_ref(&path);
        let log = session_line("s1", "/w", 1_000) + &call_line("c1", 1_100, "m", 2, 3);
        fs::write(&path, encode(&log)).unwrap();
        assert_eq!(fixture.sync(files).files_read, 1, "{name}");
        let longer = encode(&(log + &call_line("c2", 1_200, "m", 2, 3)));
        fs::write(&path, &longer[..longer.len() - 9]).unwrap();
        assert_eq!(fixture.sync(files).files_failed, 1, "{name}");
        assert_eq!(keys(&fixture.calls()), ["c1"], "{name}");
    }
}

#[test]
fn ranges_of_one_file_come_back_in_the_order_asked() {
    let lines: Vec<String> = (0..4)
        .map(|n| session_line(&format!("s{n}"), "/w", 1_000 + n))
        .collect();
    let log = lines.concat();
    let mut start = 0;
    let line_ranges: Vec<ByteRange> = lines
        .iter()
        .map(|line| {
            let range = ByteRange {
                start,
                end: start + line.len() as u64,
            };
            start = range.end;
            range
        })
        .collect();
    let outside = ByteRange {
        start,
        end: start + 1,
    };
    let whole = ByteRange {
        start: 0,
        end: start,
    };
    for (name, bytes) in [
        ("s.jsonl", log.clone().into_bytes()),
        ("s.jsonl.zst", zstd_encode(&log)),
        ("s.jsonl.gz", gzip_encode(&log)),
    ] {
        let mut fixture = Fixture::new("ranges");
        let path = fixture.file(name);
        fs::write(&path, bytes).unwrap();
        fixture.sync(std::slice::from_ref(&path));
        let read = fixture
            .store
            .read_ranges(
                AGENT,
                path.to_str().unwrap(),
                &[
                    line_ranges[3],
                    line_ranges[1],
                    outside,
                    whole,
                    line_ranges[1],
                ],
            )
            .unwrap();
        let expected = [
            Some(lines[3].as_bytes().to_vec()),
            Some(lines[1].as_bytes().to_vec()),
            None,
            Some(log.as_bytes().to_vec()),
            Some(lines[1].as_bytes().to_vec()),
        ];
        assert_eq!(read, expected, "{name}");
    }
}

fn sync_as(store: &mut SessionStore, agent: &str, files: &[PathBuf]) -> SyncReport {
    store
        .sync_agent(agent, files, &mut LinesParser::default())
        .expect("sync the session files")
}

fn calls(store: &SessionStore, filter: &CallFilter) -> Vec<CallEntry> {
    let mut entries = Vec::new();
    store
        .for_each_call(filter, |entry| {
            entries.push(entry);
            Ok(())
        })
        .expect("query the calls");
    entries
}

fn sessions(store: &SessionStore, filter: SessionFilter) -> Vec<SessionEntry> {
    store.sessions(&filter).expect("list the sessions")
}

fn every_session() -> SessionFilter {
    SessionFilter {
        limit: 100,
        ..SessionFilter::default()
    }
}

fn search(store: &SessionStore, text: &str, agents: &[&str]) -> Vec<SearchHit> {
    store
        .search(&SearchQuery {
            text: text.to_string(),
            agents: agents.iter().map(|agent| agent.to_string()).collect(),
            session_id: None,
            limit: 100,
            ..SearchQuery::default()
        })
        .expect("search the sessions")
}

fn keys(entries: &[CallEntry]) -> Vec<&str> {
    entries
        .iter()
        .map(|entry| entry.call.key.as_str())
        .collect()
}

fn session_ids(entries: &[SessionEntry]) -> Vec<&str> {
    entries
        .iter()
        .map(|entry| entry.session_id.as_str())
        .collect()
}

fn hit_times(hits: &[SearchHit]) -> Vec<Option<i64>> {
    hits.iter().map(|hit| hit.at_ms).collect()
}

fn use_line(id: &str) -> String {
    format!("{}\n", json!({ "type": "use", "id": id }))
}

fn path_text(path: &Path) -> &str {
    path.to_str().expect("a Unicode test path")
}

fn size(path: &Path) -> u64 {
    fs::metadata(path).expect("read the file size").len()
}

#[test]
fn appended_lines_are_read_from_the_cursor() {
    let mut fixture = Fixture::new("append");
    let path = fixture.file("a.jsonl");
    append(
        &path,
        &(session_line("s1", "/work/app", 1_000) + &call_line("c1", 1_100, "model-a", 10, 20)),
    );
    let report = fixture.sync(std::slice::from_ref(&path));
    assert_eq!(
        (
            report.files_listed,
            report.files_read,
            report.sessions,
            report.calls
        ),
        (1, 1, 1, 1)
    );
    let first_size = size(&path);
    assert_eq!(report.bytes_read, first_size);

    append(&path, &call_line("c2", 1_200, "model-a", 5, 6));
    let report = fixture.sync(std::slice::from_ref(&path));
    assert_eq!(
        (report.files_read, report.files_restarted, report.calls),
        (1, 0, 1)
    );
    assert_eq!(report.bytes_read, size(&path) - first_size);
    let entries = fixture.calls();
    assert_eq!(keys(&entries), ["c1", "c2"]);
    // The parser state carried the session over to the appended line.
    assert_eq!(entries[1].call.session_id, "s1");
    assert_eq!(entries[1].cwd.as_deref(), Some("/work/app"));
    assert_eq!(entries[1].path, path_text(&path));

    let report = fixture.sync(&[path.clone(), path]);
    assert_eq!(
        (
            report.files_listed,
            report.files_unchanged,
            report.files_read,
            report.bytes_read
        ),
        (1, 1, 0, 0)
    );
}

#[test]
fn a_later_report_of_a_call_replaces_it() {
    let mut fixture = Fixture::new("re-report");
    let path = fixture.file("a.jsonl");
    append(
        &path,
        &(session_line("s1", "/work/app", 1_000) + &call_line("c1", 1_100, "model-a", 10, 20)),
    );
    fixture.sync(std::slice::from_ref(&path));
    let first_size = size(&path);

    // A parser that learns a call's timing only later reports the call
    // again under its key, in the chunk it learned it from.
    let timed = json!({ "type": "call", "key": "c1", "at": 1_100, "model": "model-a",
        "input": 10, "output": 20, "firstTokenMs": 500, "durationMs": 2_000 });
    append(&path, &format!("{timed}\n"));
    let report = fixture.sync(std::slice::from_ref(&path));
    assert_eq!((report.files_read, report.files_failed), (1, 0));
    let entries = fixture.calls();
    assert_eq!(keys(&entries), ["c1"]);
    let call = &entries[0].call;
    assert_eq!(
        (call.first_token_ms, call.duration_ms),
        (Some(500), Some(2_000))
    );
    assert_eq!(call.tokens.output, Some(20));
    assert_eq!(
        call.range,
        ByteRange {
            start: first_size,
            end: size(&path)
        }
    );
}

#[test]
fn rewritten_and_truncated_files_are_read_again() {
    let mut fixture = Fixture::new("rewrite");
    let path = fixture.file("a.jsonl");
    append(
        &path,
        &(session_line("s1", "/w", 1_000)
            + &call_line("c1", 1_100, "m", 1, 2)
            + &call_line("c2", 1_200, "m", 1, 2)),
    );
    fixture.sync(std::slice::from_ref(&path));

    fs::write(
        &path,
        session_line("s2", "/w", 2_000)
            + &call_line("c3", 2_100, "m", 1, 2)
            + &call_line("c4", 2_200, "m", 1, 2)
            + &call_line("c5", 2_300, "m", 1, 2),
    )
    .expect("rewrite the file");
    let report = fixture.sync(std::slice::from_ref(&path));
    assert_eq!((report.files_read, report.files_restarted), (1, 1));
    assert_eq!(keys(&fixture.calls()), ["c3", "c4", "c5"]);

    fs::write(&path, session_line("s3", "/w", 3_000)).expect("truncate the file");
    let report = fixture.sync(&[path]);
    assert_eq!(report.files_restarted, 1);
    assert!(fixture.calls().is_empty());
    assert_eq!(
        session_ids(&sessions(&fixture.store, every_session())),
        ["s3"]
    );
}

#[test]
fn overlong_lines_are_skipped() {
    let mut fixture = Fixture::new("long-line");
    fixture.store.limits = ChunkLimits {
        max_chunk_bytes: MAX_CHUNK_BYTES,
        max_line_bytes: 256,
    };
    let path = fixture.file("a.jsonl");
    append(
        &path,
        &(session_line("s1", "/w", 1_000)
            + &text_line(1_050, &"word ".repeat(100))
            + &call_line("c1", 1_100, "m", 1, 2)),
    );
    let report = fixture.sync(std::slice::from_ref(&path));
    assert_eq!((report.skipped_lines, report.spans), (1, 0));
    assert_eq!(report.bytes_read, size(&path));
    assert_eq!(keys(&fixture.calls()), ["c1"]);
    assert!(fixture.search("word").is_empty());
    assert!(!verified(&fixture.store, "s1"));
}

fn verified(store: &SessionStore, session: &str) -> bool {
    let files = store.session_files(AGENT, session).unwrap();
    assert!(!files.is_empty());
    files
        .iter()
        .all(|file| store.verify_session_file(AGENT, file, 0).unwrap())
}

#[test]
fn preflight_checks_every_chunk_and_agent_even_with_an_unchanged_stamp() {
    let mut fixture = Fixture::new("preflight");
    fixture.store.limits = LINE_CHUNKS;
    let path = fixture.file("history.jsonl");
    let files = std::slice::from_ref(&path);
    let line = text_line(2, &"x".repeat(5000));
    append(&path, &(session_line("s", "/work", 1) + &line));
    fixture.sync(files);
    append(&path, &(text_line(3, "middle") + &line));
    fixture.sync(files);
    assert!(verified(&fixture.store, "s"));
    let file = fs::File::options().write(true).open(&path).unwrap();
    let modified = file.metadata().unwrap().modified().unwrap();
    let original = fs::read_to_string(&path).unwrap();
    fs::write(&path, original.replace("middle", "edited")).unwrap();
    file.set_modified(modified).unwrap();
    assert!(!verified(&fixture.store, "s"));
    fs::write(&path, original).unwrap();
    file.set_modified(modified).unwrap();
    assert!(verified(&fixture.store, "s"));
    sync_as(&mut fixture.store, OTHER_AGENT, files);
    assert!(!verified(&fixture.store, "s"));
    fixture.store.remove_agent(OTHER_AGENT).unwrap();
    append(&path, "partial");
    fixture.sync(files);
    assert!(!verified(&fixture.store, "s"));
}

#[test]
fn preflight_rejects_a_truncated_list() {
    let mut fixture = Fixture::new("preflight-limit");
    let files: Vec<_> = (0..=crate::MAX_SESSION_FILES)
        .map(|i| {
            let path = fixture.file(&format!("{i}.jsonl"));
            append(&path, &session_line("s", "/work", 1));
            path
        })
        .collect();
    fixture.sync(&files);
    assert_eq!(
        fixture.store.session_files(AGENT, "s").unwrap().len(),
        crate::MAX_SESSION_FILES
    );
    assert!(!verified(&fixture.store, "s"));
    fixture.sync(&files[1..]);
    assert!(verified(&fixture.store, "s"));
}

#[test]
fn a_line_waits_for_its_newline() {
    let mut fixture = Fixture::new("partial");
    let path = fixture.file("a.jsonl");
    let call = call_line("c1", 1_100, "m", 1, 2);
    let (head, tail) = call.split_at(call.len() - 5);
    append(&path, &(session_line("s1", "/w", 1_000) + head));
    fixture.sync(std::slice::from_ref(&path));
    assert!(fixture.calls().is_empty());
    assert_eq!(fixture.sync(std::slice::from_ref(&path)).files_unchanged, 1);

    append(&path, tail);
    let report = fixture.sync(&[path]);
    assert_eq!(
        (report.files_read, report.files_restarted, report.calls),
        (1, 0, 1)
    );
    assert_eq!(keys(&fixture.calls()), ["c1"]);
}

#[test]
fn unlisted_deleted_and_removed_files_lose_their_records() {
    let mut fixture = Fixture::new("forget");
    let a = fixture.file("a.jsonl");
    let b = fixture.file("b.jsonl");
    let other = fixture.file("other.jsonl");
    append(
        &a,
        &(session_line("sa", "/w", 1_000) + &call_line("ca", 1_100, "m", 1, 2)),
    );
    append(
        &b,
        &(session_line("sb", "/w", 2_000) + &call_line("cb", 2_100, "m", 1, 2)),
    );
    append(
        &other,
        &(session_line("so", "/w", 3_000) + &call_line("co", 3_100, "m", 1, 2)),
    );
    fixture.sync(&[a.clone(), b.clone()]);
    sync_as(&mut fixture.store, OTHER_AGENT, &[other]);
    assert_eq!(keys(&fixture.calls()), ["ca", "cb", "co"]);

    assert_eq!(fixture.sync(std::slice::from_ref(&a)).files_removed, 1);
    assert_eq!(keys(&fixture.calls()), ["ca", "co"]);

    fixture.sync(&[a.clone(), b.clone()]);
    fs::remove_file(&b).expect("delete a session file");
    assert_eq!(fixture.sync(&[a.clone(), b]).files_removed, 1);
    assert_eq!(keys(&fixture.calls()), ["ca", "co"]);

    assert_eq!(
        fixture.store.remove_agent(AGENT).expect("remove the agent"),
        1
    );
    assert_eq!(keys(&fixture.calls()), ["co"]);
    assert_eq!(
        session_ids(&sessions(&fixture.store, every_session())),
        ["so"]
    );
    // A removed agent's files are read from the start when it comes back.
    let report = fixture.sync(&[a]);
    assert_eq!((report.files_read, report.files_restarted), (1, 0));
}

#[test]
fn a_parser_upgrade_resumes_at_the_last_committed_chunk_after_reopen() {
    let mut fixture = Fixture::new("parser-retry");
    fixture.store.limits = LINE_CHUNKS;
    let path = fixture.file("a.jsonl");
    let files = std::slice::from_ref(&path);
    let first = session_line("s", "/work", 1);
    let second = call_line("new-call", 2, "sample", 5, 6);
    append(&path, &first);
    fixture.sync(files);
    append(&path, &second);

    let mut parser = LinesParser {
        version: 1,
        fail_on: Some("session"),
        ..Default::default()
    };
    let report = fixture.store.sync_agent(AGENT, files, &mut parser).unwrap();
    assert_eq!((report.files_restarted, report.files_failed), (1, 1));
    parser.fail_on = Some("new-call");
    let report = fixture.store.sync_agent(AGENT, files, &mut parser).unwrap();
    assert_eq!(
        (report.files_restarted, report.sessions, report.files_failed),
        (0, 1, 1)
    );
    drop(fixture.store);
    let mut store = SessionStore::open(&fixture.dir.path().join("cache")).unwrap();
    parser.fail_on = None;
    let report = store.sync_agent(AGENT, files, &mut parser).unwrap();
    assert_eq!(
        (report.files_restarted, report.bytes_read),
        (0, second.len() as u64)
    );
    assert_eq!(keys(&calls(&store, &CallFilter::default())), ["new-call"]);
    assert_eq!(
        store
            .sync_agent(AGENT, files, &mut parser)
            .unwrap()
            .files_unchanged,
        1
    );
    // An older, unversioned parser must rebuild even if the file has not changed.
    assert_eq!(sync_as(&mut store, AGENT, files).bytes_read, size(&path));
}

#[test]
fn two_writers_do_not_publish_the_same_search_span() {
    struct Interleaved(SessionStore, LinesParser);
    impl SessionParser for Interleaved {
        fn parser_version(&self, _: &Path) -> u32 {
            1
        }

        fn scan(&mut self, chunk: ScanChunk<'_>) -> Result<ScanOutput, lithe_protocol::CoreError> {
            self.0.sync_agent(
                AGENT,
                &[chunk.path.to_owned()],
                &mut LinesParser {
                    version: 1,
                    ..Default::default()
                },
            )?;
            self.1.scan(chunk)
        }
    }

    let mut fixture = Fixture::new("overlapping-revision");
    let file = fixture.file("a.jsonl");
    append(
        &file,
        &(session_line("s", "/work", 1) + &text_line(2, "unique")),
    );
    let files = std::slice::from_ref(&file);
    fixture.sync(files);
    let other = SessionStore::open(&fixture.dir.path().join("cache")).unwrap();
    let mut parser = Interleaved(other, LinesParser::default());
    fixture.store.sync_agent(AGENT, files, &mut parser).unwrap();
    assert_eq!(fixture.search("unique").len(), 1);
    assert_eq!(
        fixture
            .store
            .sync_agent(AGENT, files, &mut parser)
            .unwrap()
            .files_unchanged,
        1
    );
}

#[test]
fn legacy_cursor_writes_cannot_relabel_results_after_rollback() {
    use crate::ingest::{fingerprint, plan, Cursor, FileStamp, Plan};

    let mut fixture = Fixture::new("legacy-rollback");
    let path = fixture.file("a.jsonl");
    append(
        &path,
        &(session_line("s", "/work", 1) + &call_line("a", 2, "modern", 1, 2)),
    );
    let files = std::slice::from_ref(&path);
    let mut parser = LinesParser {
        version: 1,
        ..Default::default()
    };
    fixture.store.sync_agent(AGENT, files, &mut parser).unwrap();
    let cache = fixture.dir.path().join("cache");
    drop(fixture.store);
    let legacy = rusqlite::Connection::open(cache.join(database_file_name())).unwrap();
    // Read only the columns known to v6. Even before an append the old host must restart.
    let (offset, hash, modified_ms): (u64, Vec<u8>, Option<i64>) = legacy
        .query_row(
            "SELECT cursor_offset, fingerprint, stamp_modified_ms FROM files",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert!(modified_ms.is_none());
    let mut file = fs::File::open(&path).unwrap();
    let cursor = Cursor {
        offset,
        fingerprint: hash,
        stamp: None,
    };
    let stamp = FileStamp::of(&file.metadata().unwrap());
    assert_eq!(
        plan(&mut file, stamp, Some(&cursor)).unwrap(),
        Plan::FromStart
    );
    append(&path, &call_line("b", 3, "modern", 1, 2));
    let stamp = FileStamp::of(&file.metadata().unwrap());
    // Simulate the legacy scan committing its output and ordinary fingerprint.
    let tx = legacy.unchecked_transaction().unwrap();
    tx.execute("UPDATE calls SET model = 'legacy'", []).unwrap();
    tx.execute("INSERT INTO calls(file_id, call_key, session_id, started_at_ms, model, compaction, cancelled, range_start, range_end)
        SELECT file_id, 'b', session_id, 3, 'legacy', 0, 0, ?1, ?2 FROM calls WHERE call_key = 'a'",
        rusqlite::params![offset, stamp.size]).unwrap();
    tx.execute(
        "UPDATE files SET cursor_offset = ?1, fingerprint = ?2,
                stamp_size = ?1, stamp_modified_ms = ?3",
        rusqlite::params![
            stamp.size,
            fingerprint(&mut file, stamp.size).unwrap(),
            stamp.modified_ms
        ],
    )
    .unwrap();
    tx.commit().unwrap();
    drop(legacy);
    let mut store = SessionStore::open(&cache).unwrap();
    assert_eq!(
        store
            .sync_agent(AGENT, files, &mut parser)
            .unwrap()
            .files_restarted,
        1
    );
    let rows = calls(&store, &CallFilter::default());
    assert_eq!(keys(&rows), ["a", "b"]);
    assert!(rows
        .iter()
        .all(|entry| entry.call.model.as_deref() == Some("modern")));
}

#[test]
fn an_existing_cache_gains_parser_versions_without_losing_records() {
    let mut fixture = Fixture::new("parser-migration");
    let path = fixture.file("history.jsonl");
    append(
        &path,
        &(session_line("s", "/work", 1) + &call_line("cached", 2, "m", 3, 4)),
    );
    let files = std::slice::from_ref(&path);
    fixture.sync(files);
    let cache = fixture.dir.path().join("cache");
    drop(fixture.store);
    rusqlite::Connection::open(cache.join(database_file_name()))
        .unwrap()
        .execute_batch("ALTER TABLE files DROP COLUMN parser_version; ALTER TABLE files DROP COLUMN parser_fingerprint; ALTER TABLE files DROP COLUMN parser_modified_ms")
        .unwrap();
    for _ in 0..2 {
        let mut store = SessionStore::open(&cache).unwrap();
        assert_eq!(sync_as(&mut store, AGENT, files).files_unchanged, 1);
        assert_eq!(keys(&calls(&store, &CallFilter::default())), ["cached"]);
    }
}

#[test]
fn a_failed_chunk_is_offered_again() {
    let mut fixture = Fixture::new("retry");
    fixture.store.limits = LINE_CHUNKS;
    let path = fixture.file("a.jsonl");
    append(
        &path,
        &(session_line("s1", "/w", 1_000)
            + &call_line("c1", 1_100, "m", 1, 2)
            + &text_line(1_150, "boom")
            + &call_line("c2", 1_200, "m", 1, 2)),
    );
    let mut failing = LinesParser {
        fail_on: Some("boom"),
        ..LinesParser::default()
    };
    let report = fixture
        .store
        .sync_agent(AGENT, std::slice::from_ref(&path), &mut failing)
        .expect("sync the session files");
    assert_eq!((report.files_read, report.files_failed), (1, 1));
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].path, path);
    assert!(matches!(report.failures[0].code, ErrorCode::ParseFailed));
    assert_eq!(keys(&fixture.calls()), ["c1"]);

    let mut parser = LinesParser::default();
    let report = fixture
        .store
        .sync_agent(AGENT, &[path], &mut parser)
        .expect("sync the session files");
    assert_eq!((report.files_failed, report.files_restarted), (0, 0));
    // Only the failed line and the one after it are read again.
    assert_eq!(parser.chunks, 2);
    let entries = fixture.calls();
    assert_eq!(keys(&entries), ["c1", "c2"]);
    assert_eq!(entries[1].call.session_id, "s1");
}

#[test]
fn invalid_records_fail_their_file_only() {
    let mut fixture = Fixture::new("invalid");
    let line = |value: serde_json::Value| format!("{value}\n");
    let sentence_label = fixture.file("a.jsonl");
    append(
        &sentence_label,
        &(session_line("s1", "/w", 1_000)
            + &line(json!({ "type": "call", "key": "c1", "at": 1, "model": "a whole sentence" }))),
    );
    let outside_range = fixture.file("b.jsonl");
    append(
        &outside_range,
        &(session_line("s2", "/w", 1_000)
            + &line(json!({ "type": "call", "key": "c2", "at": 1, "badRange": true }))),
    );
    let text_id = fixture.file("c.jsonl");
    append(
        &text_id,
        &line(json!({ "type": "session", "id": "第一个会话", "cwd": "/w", "at": 1 })),
    );
    let control_cwd = fixture.file("d.jsonl");
    append(
        &control_cwd,
        &line(json!({ "type": "session", "id": "s4", "cwd": "/w\nsecond line", "at": 1 })),
    );
    let valid = fixture.file("e.jsonl");
    append(
        &valid,
        &(session_line("s5", "/w", 1_000) + &call_line("ok", 2, "m", 1, 2)),
    );
    let prompt_after = fixture.file("f.jsonl");
    append(
        &prompt_after,
        &(session_line("s6", "/w", 1_000)
            + &line(json!({ "type": "call", "key": "c6", "at": 1, "badPrompt": true }))),
    );

    let report = fixture.sync(&[
        sentence_label.clone(),
        outside_range.clone(),
        text_id.clone(),
        control_cwd.clone(),
        valid,
        prompt_after.clone(),
    ]);
    assert_eq!(report.files_failed, 5);
    let failed: Vec<&Path> = report
        .failures
        .iter()
        .map(|failure| failure.path.as_path())
        .collect();
    assert_eq!(
        failed,
        [
            &sentence_label,
            &outside_range,
            &text_id,
            &control_cwd,
            &prompt_after
        ]
    );
    assert!(report
        .failures
        .iter()
        .all(|failure| matches!(failure.code, ErrorCode::ParseFailed)));
    assert_eq!(keys(&fixture.calls()), ["ok"]);
    assert_eq!(
        session_ids(&sessions(&fixture.store, every_session())),
        ["s5"]
    );
}

/// A call names the prompt of its turn even when the prompt was read in an
/// earlier sync, and carries how much of its file the cache read and under
/// which generation, so a viewer can page to it.
#[test]
fn calls_keep_their_prompt_range_and_their_file_reading() {
    let mut fixture = Fixture::new("prompt-ranges");
    fixture.store.limits = LINE_CHUNKS;
    let path = fixture.file("a.jsonl");
    let session = session_line("s1", "/w", 1_000);
    let prompt = format!("{}\n", json!({ "type": "prompt" }));
    append(&path, &(session.clone() + &prompt));
    fixture.sync(std::slice::from_ref(&path));
    append(
        &path,
        &(call_line("c1", 1_100, "m", 1, 2) + &call_line("c2", 1_200, "m", 3, 4)),
    );
    let report = fixture.sync(std::slice::from_ref(&path));
    assert_eq!(report.files_failed, 0);

    let start = session.len() as u64;
    let expected = Some(ByteRange {
        start,
        end: start + prompt.len() as u64,
    });
    let entries = fixture.calls();
    assert_eq!(keys(&entries), ["c1", "c2"]);
    assert!(entries
        .iter()
        .all(|entry| entry.call.prompt_range == expected));
    let size = fs::metadata(&path).expect("the file").len();
    let listed = sessions(&fixture.store, every_session());
    for entry in &entries {
        assert_eq!(entry.read_bytes, size);
        assert_eq!(entry.generation, listed[0].generation);
    }
}

#[test]
fn caller_identifiers_are_checked() {
    let mut fixture = Fixture::new("caller-ids");
    let error = fixture
        .store
        .sync_agent("an agent", &[], &mut LinesParser::default())
        .expect_err("an agent ID with a space is refused");
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
    let error = fixture
        .store
        .remove_agent("")
        .expect_err("an empty agent ID is refused");
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
}

#[test]
fn the_cache_holds_no_conversation_text() {
    let mut fixture = Fixture::new("privacy");
    let path = fixture.file("a.jsonl");
    append(
        &path,
        &(session_line("s1", "/w", 1_000)
            + &text_line(1_100, "The quick brown fox jumps over the lazy dog")
            + &text_line(1_200, "今天去公园散步")
            + &call_line("c1", 1_300, "m", 1, 2)),
    );
    fixture.sync(&[path]);
    assert_eq!(hit_times(&fixture.search("quick fox")), [Some(1_100)]);
    assert_eq!(hit_times(&fixture.search("公园")), [Some(1_200)]);

    let cache = fixture.dir.path().join("cache");
    let mut files = 0;
    for entry in fs::read_dir(&cache).expect("list the cache") {
        let path = entry.expect("list the cache").path();
        let bytes = fs::read(&path).expect("read a cache file");
        for needle in [
            "quick brown",
            "brown fox",
            "lazy dog",
            "今天去公园",
            "去公园散步",
            "公园散步",
        ] {
            assert!(
                !bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes()),
                "{} holds {needle:?}",
                path.display()
            );
        }
        files += 1;
    }
    assert!(files >= 1);
}

#[test]
fn copied_calls_are_counted_once() {
    let mut fixture = Fixture::new("copies");
    let original = fixture.file("a.jsonl");
    let resumed = fixture.file("b.jsonl");
    append(
        &original,
        &(session_line("s1", "/w", 1_000)
            + &call_line("c1", 1_100, "m", 10, 20)
            + &call_line("c2", 1_200, "m", 10, 20)),
    );
    // A resumed session copies an earlier call and carries on.
    append(
        &resumed,
        &(use_line("s1")
            + &call_line("c1", 1_100, "m", 10, 20)
            + &call_line("c3", 1_300, "m", 1, 2)),
    );
    let report = fixture.sync(&[original.clone(), resumed.clone()]);
    assert_eq!(report.calls, 4);
    let entries = fixture.calls();
    assert_eq!(keys(&entries), ["c1", "c2", "c3"]);
    assert_eq!(entries[0].path, path_text(&original));
    // The resumed file only mentions the session; its cwd comes from the other.
    assert_eq!(entries[2].cwd.as_deref(), Some("/w"));
    let listed = sessions(&fixture.store, every_session());
    assert_eq!(session_ids(&listed), ["s1"]);
    assert_eq!(listed[0].file_count, 2);

    fs::remove_file(&original).expect("delete the original");
    fixture.sync(&[original, resumed.clone()]);
    let entries = fixture.calls();
    assert_eq!(keys(&entries), ["c1", "c3"]);
    assert_eq!(entries[0].path, path_text(&resumed));
}

#[test]
fn sessions_merge_their_files_and_filter() {
    let mut fixture = Fixture::new("sessions");
    let continued = fixture.file("a.jsonl");
    let described = fixture.file("b.jsonl");
    let other = fixture.file("c.jsonl");
    let other_agent = fixture.file("d.jsonl");
    // `a` sorts first but only continues the session `b` describes.
    append(
        &continued,
        &(use_line("s1") + &call_line("c9", 5_000, "m", 1, 2)),
    );
    append(
        &described,
        &(session_line("s1", "/w", 1_000) + &call_line("c1", 1_100, "m", 1, 2)),
    );
    append(&other, &session_line("s2", "/x", 3_000));
    append(&other_agent, &session_line("s3", "/w", 2_000));
    fixture.sync(&[continued, described.clone(), other]);
    sync_as(&mut fixture.store, OTHER_AGENT, &[other_agent]);

    let listed = sessions(&fixture.store, every_session());
    assert_eq!(session_ids(&listed), ["s2", "s3", "s1"]);
    let merged = &listed[2];
    assert_eq!(merged.agent, AGENT);
    assert_eq!(merged.path, path_text(&described));
    assert_eq!(merged.file_count, 2);
    assert_eq!(merged.cwd.as_deref(), Some("/w"));
    assert_eq!(
        (merged.started_at_ms, merged.updated_at_ms),
        (Some(1_000), Some(1_000))
    );
    assert!(merged.title_range.is_some());
    // The cache has read every whole line of the file the entry names.
    assert_eq!(
        merged.read_bytes,
        std::fs::metadata(&described).expect("stat the file").len()
    );

    let only = |filter: SessionFilter| session_ids(&sessions(&fixture.store, filter)).join(",");
    assert_eq!(
        only(SessionFilter {
            session_id: Some("s3".to_string()),
            ..every_session()
        }),
        "s3"
    );
    assert_eq!(
        only(SessionFilter {
            agents: vec![AGENT.to_string()],
            ..every_session()
        }),
        "s2,s1"
    );
    assert_eq!(
        only(SessionFilter {
            cwd: Some("/w".to_string()),
            ..every_session()
        }),
        "s3,s1"
    );
    assert_eq!(
        only(SessionFilter {
            active_since_ms: Some(2_000),
            ..every_session()
        }),
        "s2,s3"
    );
    assert_eq!(
        only(SessionFilter {
            offset: 1,
            limit: 1,
            ..SessionFilter::default()
        }),
        "s3"
    );
}

#[test]
fn calls_filter_by_agent_session_and_time() {
    let mut fixture = Fixture::new("call-filter");
    let a = fixture.file("a.jsonl");
    let b = fixture.file("b.jsonl");
    append(
        &a,
        &(session_line("s1", "/w", 1_000)
            + &call_line("c1", 1_000, "m", 1, 2)
            + &session_line("s2", "/w", 2_000)
            + &call_line("c2", 2_000, "m", 1, 2)),
    );
    append(
        &b,
        &(session_line("s3", "/w", 3_000) + &call_line("c3", 3_000, "m", 1, 2)),
    );
    fixture.sync(&[a]);
    sync_as(&mut fixture.store, OTHER_AGENT, &[b]);

    let only = |filter: CallFilter| {
        calls(&fixture.store, &filter)
            .iter()
            .map(|entry| entry.call.key.clone())
            .collect::<Vec<_>>()
            .join(",")
    };
    assert_eq!(only(CallFilter::default()), "c1,c2,c3");
    assert_eq!(
        only(CallFilter {
            agents: vec![OTHER_AGENT.to_string()],
            ..CallFilter::default()
        }),
        "c3"
    );
    assert_eq!(
        only(CallFilter {
            session_id: Some("s2".to_string()),
            ..CallFilter::default()
        }),
        "c2"
    );
    // The start is inclusive and the end exclusive.
    assert_eq!(
        only(CallFilter {
            since_ms: Some(2_000),
            until_ms: Some(3_000),
            ..CallFilter::default()
        }),
        "c2"
    );
}

#[test]
fn a_rebuild_with_other_chunks_gives_the_same_records() {
    let dir = TempDir::new("rebuild-equal");
    let sessions_dir = dir.path().join("sessions");
    fs::create_dir_all(&sessions_dir).expect("create the sessions directory");
    let a = sessions_dir.join("a.jsonl");
    let b = sessions_dir.join("b.jsonl");
    let files = [a.clone(), b.clone()];
    let first_half = session_line("s1", "/w", 1_000)
        + &call_line("c1", 1_100, "m", 10, 20)
        + &text_line(1_150, "数据库迁移 migration plan");
    let second_half = call_line("c2", 1_200, "m", 30, 40)
        + &session_line("s2", "/x", 2_000)
        + &text_line(2_100, "another migration")
        + &call_line("c3", 2_200, "n", 50, 60);
    append(&a, &first_half);
    append(&b, &(use_line("s1") + &call_line("c1", 1_100, "m", 10, 20)));

    // One cache follows the files line by line as they grow; the other reads
    // them once, whole.
    let mut incremental = SessionStore::open(&dir.path().join("incremental")).expect("open");
    incremental.limits = LINE_CHUNKS;
    sync_as(&mut incremental, AGENT, &files);
    append(&a, &second_half);
    append(&b, &call_line("c4", 3_000, "n", 1, 2));
    sync_as(&mut incremental, AGENT, &files);
    let mut whole = SessionStore::open(&dir.path().join("whole")).expect("open");
    sync_as(&mut whole, AGENT, &files);

    // Each cache reads a file under its own generation; the records are the same.
    let same_reading = |store: &SessionStore| {
        let mut entries = calls(store, &CallFilter::default());
        entries.iter_mut().for_each(|entry| entry.generation = 0);
        entries
    };
    assert_eq!(same_reading(&incremental), same_reading(&whole));
    assert_eq!(
        keys(&calls(&whole, &CallFilter::default())),
        ["c1", "c2", "c3", "c4"]
    );
    let records = |store: &SessionStore| {
        let mut entries = sessions(store, every_session());
        entries.iter_mut().for_each(|entry| entry.generation = 0);
        entries
    };
    assert_eq!(records(&incremental), records(&whole));
    let hits = |store: &SessionStore, text: &str| {
        let mut hits = search(store, text, &[]);
        hits.iter_mut().for_each(|hit| hit.generation = 0);
        hits
    };
    for text in ["migration", "数据库", "数据库迁移", "an"] {
        assert_eq!(hits(&incremental, text), hits(&whole, text), "{text}");
    }
    assert_eq!(search(&whole, "migration", &[]).len(), 2);
}

#[test]
fn search_finds_chinese_and_english_words() {
    let mut fixture = Fixture::new("search");
    let a = fixture.file("a.jsonl");
    let b = fixture.file("b.jsonl");
    append(
        &a,
        &(session_line("s1", "/w", 1_000)
            + &text_line(1_000, "数据库连接失败了")
            + &text_line(2_000, "Connection refused by the database")
            + &text_line(3_000, "我在中间")),
    );
    append(
        &b,
        &(session_line("s2", "/w", 4_000) + &text_line(4_000, "数据库很快")),
    );
    fixture.sync(&[a]);
    sync_as(&mut fixture.store, OTHER_AGENT, &[b]);

    assert_eq!(
        hit_times(&fixture.search("数据库")),
        [Some(4_000), Some(1_000)]
    );
    assert_eq!(
        hit_times(&search(&fixture.store, "数据库", &[AGENT])),
        [Some(1_000)]
    );
    assert_eq!(hit_times(&fixture.search("库连")), [Some(1_000)]);
    // One character finds every run it is in, wherever it sits.
    assert_eq!(hit_times(&fixture.search("中")), [Some(3_000)]);
    assert_eq!(hit_times(&fixture.search("据")), [Some(4_000), Some(1_000)]);
    assert_eq!(hit_times(&fixture.search("间")), [Some(3_000)]);
    // A spaced word matches as a prefix, case-insensitively.
    assert_eq!(hit_times(&fixture.search("CONNECT")), [Some(2_000)]);
    assert_eq!(
        hit_times(&fixture.search("connect database")),
        [Some(2_000)]
    );
    assert!(fixture.search("connect 数据库").is_empty());
    assert!(fixture.search("refusal").is_empty());
    assert!(fixture.search("!!! ...").is_empty());

    let hits = fixture
        .store
        .search(&SearchQuery {
            text: "数据库".to_string(),
            agents: Vec::new(),
            session_id: Some("s2".to_string()),
            limit: 100,
            ..SearchQuery::default()
        })
        .expect("search the sessions");
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].agent.as_str(), hits[0].session_id.as_str()),
        (OTHER_AGENT, "s2")
    );
    let hits = fixture
        .store
        .search(&SearchQuery {
            text: "数据库".to_string(),
            limit: 1,
            ..SearchQuery::default()
        })
        .expect("search the sessions");
    assert_eq!(hit_times(&hits), [Some(4_000)]);
}

#[test]
fn read_range_returns_the_bytes_until_the_file_changes() {
    let mut fixture = Fixture::new("read-range");
    let path = fixture.file("a.jsonl");
    let text = text_line(1_100, "deploy the service");
    append(&path, &(session_line("s1", "/w", 1_000) + &text));
    fixture.sync(std::slice::from_ref(&path));
    let hits = fixture.search("deploy");
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    let file_size = std::fs::metadata(&path).expect("stat the file").len();
    assert_eq!(hit.read_bytes, file_size);
    assert_eq!(
        Some(hit.generation),
        fixture
            .store
            .generation(AGENT, &hit.path)
            .expect("read the generation")
    );
    let read = |store: &SessionStore, range: ByteRange| store.read_range(AGENT, &hit.path, range);
    assert_eq!(
        read(&fixture.store, hit.range)
            .expect("read the range")
            .as_deref(),
        Some(text.as_bytes())
    );

    // Appending leaves the bytes already read as they were.
    append(&path, &call_line("c1", 1_200, "m", 1, 2));
    assert!(read(&fixture.store, hit.range)
        .expect("read the range")
        .is_some());

    for range in [
        ByteRange { start: 5, end: 5 },
        ByteRange {
            start: 0,
            end: size(&path),
        },
    ] {
        let error = read(&fixture.store, range).expect_err("a range past the cursor");
        assert!(matches!(error.code, ErrorCode::InvalidRequest));
    }
    let error = fixture
        .store
        .read_range(AGENT, "/never/read.jsonl", hit.range)
        .expect_err("a file the cache has not read");
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
    let error = fixture
        .store
        .read_range(OTHER_AGENT, &hit.path, hit.range)
        .expect_err("a file of another agent");
    assert!(matches!(error.code, ErrorCode::InvalidRequest));

    fs::write(&path, session_line("s9", "/w", 9_000) + &text).expect("rewrite the file");
    assert_eq!(
        read(&fixture.store, hit.range).expect("read the range"),
        None
    );
    fs::remove_file(&path).expect("delete the file");
    assert_eq!(
        read(&fixture.store, hit.range).expect("read the range"),
        None
    );
}

#[test]
fn old_and_damaged_caches_are_rebuilt() {
    let dir = TempDir::new("rebuild");
    let cache = dir.path().join("cache");
    fs::create_dir_all(&cache).expect("create the cache directory");
    let stale = cache.join("agent-sessions-v0.sqlite3");
    let stale_wal = cache.join("agent-sessions-v0.sqlite3-wal");
    let unrelated = cache.join("notes.txt");
    for path in [&stale, &stale_wal, &unrelated] {
        fs::write(path, b"left by someone else").expect("write a file");
    }
    let session = dir.path().join("a.jsonl");
    append(
        &session,
        &(session_line("s1", "/w", 1_000) + &call_line("c1", 1_100, "m", 1, 2)),
    );

    let mut store = SessionStore::open(&cache).expect("open the cache");
    assert!(!stale.exists() && !stale_wal.exists());
    assert!(unrelated.exists());
    sync_as(&mut store, AGENT, std::slice::from_ref(&session));
    drop(store);
    let reopened = SessionStore::open(&cache).expect("open the cache");
    assert_eq!(keys(&calls(&reopened, &CallFilter::default())), ["c1"]);
    drop(reopened);

    let database = cache.join(database_file_name());
    {
        let connection = rusqlite::Connection::open(&database).expect("open the database");
        connection
            .pragma_update(None, "user_version", 99)
            .expect("set another schema version");
    }
    let mut store = SessionStore::open(&cache).expect("rebuild the cache");
    assert!(calls(&store, &CallFilter::default()).is_empty());
    sync_as(&mut store, AGENT, std::slice::from_ref(&session));
    assert_eq!(keys(&calls(&store, &CallFilter::default())), ["c1"]);
    drop(store);

    for suffix in ["-wal", "-shm"] {
        let side_file = cache.join(format!("{}{suffix}", database_file_name()));
        if side_file.exists() {
            fs::remove_file(side_file).expect("delete a side file");
        }
    }
    fs::write(&database, vec![b'x'; 4096]).expect("damage the database");
    let mut store = SessionStore::open(&cache).expect("rebuild the cache");
    assert!(calls(&store, &CallFilter::default()).is_empty());
    sync_as(&mut store, AGENT, &[session]);
    assert_eq!(keys(&calls(&store, &CallFilter::default())), ["c1"]);
}

fn thread_call_line(key: &str, at: i64, model: &str, thread: &str) -> String {
    format!(
        "{}\n",
        json!({ "type": "call", "key": key, "at": at, "model": model, "thread": thread })
    )
}

fn session_at(id: &str, cwd: Option<&str>, started: i64, updated: i64) -> String {
    let mut line = json!({ "type": "session", "id": id, "at": started, "updated": updated });
    if let Some(cwd) = cwd {
        line["cwd"] = json!(cwd);
    }
    format!("{line}\n")
}

#[test]
fn listed_sessions_count_messages_and_subagents_and_name_the_main_model() {
    let mut fixture = Fixture::new("activity");
    let main = fixture.file("a.jsonl");
    let subagent = fixture.file("b.jsonl");
    let only_subagents = fixture.file("c.jsonl");
    let quiet = fixture.file("d.jsonl");
    let opening = session_line("s1", "/w", 1_000)
        + &text_line(1_000, "the prompt")
        + &call_line("c1", 1_100, "main-old", 1, 2)
        + &call_line("c2", 1_300, "main-new", 1, 2);
    let reply = text_line(1_350, "the reply");
    append(
        &main,
        &(opening.clone() + &reply + &thread_call_line("c3", 1_400, "sub-model", "t1")),
    );
    // A subagent's own file: its calls and text belong to the session, but
    // only the session's own file counts messages.
    append(
        &subagent,
        &(use_line("s1")
            + &thread_call_line("c4", 1_500, "sub-model", "t2")
            + &thread_call_line("c5", 1_600, "sub-model", "t2")
            + &text_line(1_600, "the subagent's report")),
    );
    append(
        &only_subagents,
        &(session_line("s2", "/w", 900) + &thread_call_line("c6", 950, "sub-only", "t3")),
    );
    append(&quiet, &session_line("s3", "/w", 800));
    fixture.sync(&[main.clone(), subagent, only_subagents, quiet]);

    let listed = sessions(&fixture.store, every_session());
    assert_eq!(session_ids(&listed), ["s1", "s2", "s3"]);
    let busy = &listed[0];
    assert_eq!(busy.path, path_text(&main));
    assert_eq!(busy.message_count, 2);
    let start = opening.len() as u64;
    assert_eq!(
        busy.last_message_range,
        Some(ByteRange {
            start,
            end: start + reply.len() as u64
        })
    );
    assert_eq!(busy.subagent_count, 2);
    // The main thread's latest call names the model, though a subagent
    // called later.
    assert_eq!(busy.model.as_deref(), Some("main-new"));

    assert_eq!(listed[1].model.as_deref(), Some("sub-only"));
    assert_eq!(listed[1].subagent_count, 1);
    assert_eq!(listed[1].message_count, 0);

    let quiet = &listed[2];
    assert_eq!(
        (
            quiet.message_count,
            quiet.subagent_count,
            quiet.model.as_deref(),
            quiet.last_message_range
        ),
        (0, 0, None, None)
    );
    let serialized = serde_json::to_value(busy).expect("serialize the entry");
    assert_eq!(serialized["messageCount"], 2);
    assert_eq!(serialized["subagentCount"], 2);
    assert_eq!(serialized["model"], "main-new");
    assert_eq!(serialized["lastMessageRange"]["start"], start);
    let serialized = serde_json::to_value(quiet).expect("serialize the entry");
    assert!(serialized.get("model").is_none());
    assert!(serialized.get("lastMessageRange").is_none());
}

fn thread_line(id: &str, fields: serde_json::Value) -> String {
    let mut line = json!({ "type": "thread", "id": id });
    for (name, value) in fields.as_object().expect("thread fields") {
        line[name] = value.clone();
    }
    format!("{line}\n")
}

#[test]
fn threads_merge_across_files_and_leave_with_them() {
    let mut fixture = Fixture::new("threads");
    let main = fixture.file("a.jsonl");
    let child = fixture.file("b.jsonl");
    let opening = session_line("s1", "/w", 1_000);
    let described = thread_line(
        "t1",
        json!({ "kind": "reviewer", "at": 1_200, "title": true }),
    );
    append(
        &main,
        &(opening.clone()
            + &described
            + &thread_line("t2", json!({ "parent": "t1", "at": 1_300 }))),
    );
    // The child's own file says more about t1 and starts it later.
    append(
        &child,
        &(use_line("s1")
            + &thread_line(
                "t1",
                json!({ "kind": "other", "at": 1_250, "updated": 1_900, "title": true }),
            )),
    );
    fixture.sync(&[main.clone(), child.clone()]);

    let threads = fixture.store.threads(AGENT, "s1").expect("read threads");
    let start = opening.len() as u64;
    assert_eq!(
        threads,
        [
            ThreadEntry {
                thread_id: "t1".into(),
                parent_thread_id: None,
                kind: Some("reviewer".into()),
                started_at_ms: Some(1_200),
                updated_at_ms: Some(1_900),
                title: Some((
                    path_text(&main).to_owned(),
                    ByteRange {
                        start,
                        end: start + described.len() as u64
                    }
                )),
            },
            ThreadEntry {
                thread_id: "t2".into(),
                parent_thread_id: Some("t1".into()),
                kind: None,
                started_at_ms: Some(1_300),
                updated_at_ms: None,
                title: None,
            },
        ]
    );
    assert!(fixture
        .store
        .threads(OTHER_AGENT, "s1")
        .expect("read")
        .is_empty());
    assert!(fixture.store.threads(AGENT, "s9").expect("read").is_empty());
    let serialized = serde_json::to_value(&threads[1]).expect("serialize a thread");
    assert_eq!(
        serialized,
        json!({ "threadID": "t2", "parentThreadID": "t1", "startedAtMs": 1_300 })
    );

    // A file that leaves the list takes its threads with it.
    fixture.sync(std::slice::from_ref(&child));
    let threads = fixture.store.threads(AGENT, "s1").expect("read threads");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].kind.as_deref(), Some("other"));
    assert_eq!(
        threads[0].title.as_ref().map(|(path, _)| path.as_str()),
        Some(path_text(&child))
    );
}

#[test]
fn invalid_threads_fail_their_file() {
    let mut fixture = Fixture::new("bad threads");
    let looped = fixture.file("a.jsonl");
    append(
        &looped,
        &(session_line("s1", "/w", 1_000) + &thread_line("t1", json!({ "parent": "t1" }))),
    );
    let report = fixture.sync(&[looped]);
    assert_eq!(report.files_failed, 1, "{report:?}");
    assert!(fixture.store.threads(AGENT, "s1").expect("read").is_empty());
}

#[test]
fn sessions_filter_under_directories_and_order_by_start() {
    let mut fixture = Fixture::new("under");
    let files: Vec<PathBuf> = [
        ("s1", Some("/w"), 1_000, 9_000),
        ("s2", Some("/w/app"), 3_000, 3_000),
        ("s3", Some("/wx"), 4_000, 4_000),
        ("s4", Some(r"C:\w\y"), 5_000, 5_000),
        ("s5", None, 6_000, 6_000),
    ]
    .iter()
    .map(|(id, cwd, started, updated)| {
        let path = fixture.file(&format!("{id}.jsonl"));
        append(&path, &session_at(id, *cwd, *started, *updated));
        path
    })
    .collect();
    fixture.sync(&files);

    let only = |filter: SessionFilter| session_ids(&sessions(&fixture.store, filter)).join(",");
    let under = |directories: &[&str]| SessionFilter {
        cwd_under: directories
            .iter()
            .map(|directory| directory.to_string())
            .collect(),
        ..every_session()
    };
    // A directory matches itself and what lies below it, not a sibling that
    // shares its start; a trailing separator changes nothing.
    assert_eq!(only(under(&["/w"])), "s1,s2");
    assert_eq!(only(under(&["/w/"])), "s1,s2");
    assert_eq!(only(under(&["/w/app", r"C:\w"])), "s4,s2");
    assert_eq!(only(under(&[r"C:\"])), "s4");
    // A root holds every path below it; sessions without a directory are
    // under none.
    assert_eq!(only(under(&["/"])), "s1,s3,s2");
    assert_eq!(only(under(&["/elsewhere"])), "");
    assert_eq!(only(every_session()), "s1,s5,s4,s3,s2");
    assert_eq!(
        only(SessionFilter {
            order: SessionOrder::Started,
            ..every_session()
        }),
        "s5,s4,s3,s2,s1"
    );

    let too_many = SessionFilter {
        cwd_under: vec!["/w".to_string(); MAX_FILTER_DIRECTORIES + 1],
        ..every_session()
    };
    let error = fixture
        .store
        .sessions(&too_many)
        .expect_err("too many directories");
    assert!(matches!(error.code, ErrorCode::InvalidRequest));
}

#[test]
fn session_counts_ignore_the_page_and_group_by_directory() {
    let mut fixture = Fixture::new("counts");
    let files: Vec<PathBuf> = [
        ("s1", Some("/w"), 1_000),
        ("s2", Some("/w"), 2_000),
        ("s3", Some("/w/app"), 3_000),
        ("s4", None, 500),
    ]
    .iter()
    .map(|(id, cwd, at)| {
        let path = fixture.file(&format!("{id}.jsonl"));
        append(&path, &session_at(id, *cwd, *at, *at));
        path
    })
    .collect();
    fixture.sync(&files);

    let page = SessionFilter {
        limit: 1,
        ..every_session()
    };
    assert_eq!(sessions(&fixture.store, page.clone()).len(), 1);
    let group = |cwd: Option<&str>, count, updated| SessionGroup {
        cwd: cwd.map(str::to_string),
        count,
        updated_at_ms: Some(updated),
        category: None,
    };
    assert_eq!(
        fixture.store.session_counts(&page).expect("count"),
        SessionCounts {
            total: 4,
            groups: vec![
                group(Some("/w/app"), 1, 3_000),
                group(Some("/w"), 2, 2_000),
                group(None, 1, 500),
            ],
            groups_truncated: false,
        }
    );
    let counts = fixture
        .store
        .session_counts(&SessionFilter {
            cwd: Some("/w".to_string()),
            ..every_session()
        })
        .expect("count");
    assert_eq!((counts.total, counts.groups.len()), (2, 1));
    let serialized = serde_json::to_value(&counts).expect("serialize the counts");
    assert_eq!(
        serialized,
        json!({ "total": 2, "groups": [{ "cwd": "/w", "count": 2, "updatedAtMs": 2_000 }],
                "groupsTruncated": false })
    );
}

#[test]
fn gateway_history_yields_to_native_sessions_across_queries_and_cached_days() {
    use crate::stats::{CallSelector, GroupBy, OverviewQuery};
    let mut f = Fixture::new("gateway-history");
    let gateway = "dev.lithe.test.bridge/history";
    let native = "dev.lithe.test.client/client";
    let path = f.file("bridge.jsonl");
    let duplicate = "gateway:client:abc:123";
    let other = "gateway:other:abc:123";
    append(
        &path,
        &(session_line(duplicate, "/bridge", 400)
            + &text_line(401, "collision")
            + &call_line("bridge", 402, "m", 90, 40)
            + &session_line(other, "/bridge", 300)
            + &text_line(301, "unique")
            + &call_line("other", 302, "m", 2, 3)),
    );
    let local = f.file("local.jsonl");
    append(
        &local,
        &(session_line("abc:123", "/native", 100)
            + &text_line(101, "collision")
            + &call_line("native", 102, "m", 5, 6)),
    );
    let totals = |store: &SessionStore| {
        let overview = store
            .usage_overview(
                &CallFilter::default(),
                &CallSelector::default(),
                None,
                GroupBy::Day {
                    utc_offset_seconds: 0,
                },
                GroupBy::Agent,
                &OverviewQuery {
                    today_ms: 86_400_000,
                    initial_offset: 0,
                    offsets: vec![],
                    speeds: false,
                },
            )
            .unwrap();
        let total = &overview.summaries[0];
        (total.calls, total.tokens.input, total.tokens.output)
    };
    sync_as(&mut f.store, gateway, std::slice::from_ref(&path));
    assert_eq!(totals(&f.store), (2, 92, 43));
    sync_as(&mut f.store, native, std::slice::from_ref(&local));
    assert_eq!(totals(&f.store), (2, 7, 9));
    assert_eq!(
        session_ids(&sessions(&f.store, every_session())),
        [other, "abc:123"]
    );
    assert_eq!(f.store.session_counts(&every_session()).unwrap().total, 2);
    assert_eq!(
        session_ids(&sessions(
            &f.store,
            SessionFilter {
                limit: 1,
                ..every_session()
            }
        )),
        [other]
    );
    assert_eq!(keys(&f.calls()), ["native", "other"]);
    assert_eq!(
        f.store
            .for_each_message_time(&CallFilter::default(), |_| {})
            .unwrap(),
        2
    );
    let hits = f.search("collision");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].agent, native);
    assert_eq!(f.search("unique")[0].agent, gateway);
    // A source outside the grant/filter cannot suppress a readable fallback.
    assert_eq!(search(&f.store, "collision", &[gateway])[0].agent, gateway);
    assert_eq!(
        search(&f.store, "collision", &[gateway, native])[0].agent,
        native
    );
    assert_eq!(
        keys(&calls(
            &f.store,
            &CallFilter {
                agents: vec![gateway.into(), native.into()],
                ..CallFilter::default()
            }
        )),
        ["native", "other"]
    );
    f.store.remove_agent(native).unwrap();
    assert_eq!(totals(&f.store), (2, 92, 43));
    assert_eq!(f.search("collision")[0].agent, gateway);
    f.store.remove_agent(gateway).unwrap();
    sync_as(&mut f.store, native, &[local]);
    sync_as(&mut f.store, gateway, &[path]);
    assert_eq!(totals(&f.store), (2, 7, 9));
}

#[test]
fn multiple_gateways_select_one_readable_source_and_preserve_unrelated_ids() {
    let mut f = Fixture::new("gateway-peers");
    let path = f.file("bridge.jsonl");
    append(
        &path,
        &(session_line("gateway:client:x:y", "/w", 50)
            + &call_line("one", 51, "m", 1, 1)
            + &session_line("gateway:client:", "/w", 10)),
    );
    for agent in ["b/history", "a/history"] {
        sync_as(&mut f.store, agent, std::slice::from_ref(&path));
    }
    assert_eq!(f.store.session_counts(&every_session()).unwrap().total, 3);
    assert_eq!(f.calls().len(), 1);
    assert_eq!(f.calls()[0].agent, "a/history");
    f.store.remove_agent("a/history").unwrap();
    assert_eq!(f.calls()[0].agent, "b/history");
}

#[test]
fn daily_overview_tracks_replaced_and_forgotten_copies() {
    use crate::pricing::PriceTable;
    use crate::stats::{CallSelector, GroupBy, OverviewQuery, Summarizer};
    const DAY: i64 = 86_400_000;
    let mut f = Fixture::new("daily-copies");
    let a = f.file("a");
    let b = f.file("b");
    let c = f.file("c");
    append(
        &a,
        &(session_line("s", "/work", 0) + &call_line("copy", 1, "m", 12, 100)),
    );
    append(
        &b,
        &(session_line("s", "/work", 0)
            + &call_line("copy", DAY + 5, "m", 24, 300)
            + &call_line("unique", DAY + 10, "m", 12, 100)),
    );
    append(
        &c,
        &(session_line("s", "/work", 0) + &call_line("stable", 2 * DAY + 1, "m", 12, 100)),
    );
    f.sync(&[a.clone(), b.clone(), c.clone()]);
    let calendar = OverviewQuery {
        today_ms: 5 * DAY,
        initial_offset: 0,
        offsets: vec![],
        speeds: false,
    };
    let filter = CallFilter {
        agents: vec![AGENT.into()],
        ..CallFilter::default()
    };
    let check = |store: &SessionStore, prices: Option<&PriceTable>, selector: CallSelector| {
        let overview = store
            .usage_overview(
                &filter,
                &selector,
                prices,
                GroupBy::Day {
                    utc_offset_seconds: 0,
                },
                GroupBy::Model,
                &calendar,
            )
            .expect("overview");
        let mut total = Summarizer::new(GroupBy::All, prices).detailed();
        let mut series = Summarizer::new(
            GroupBy::Day {
                utc_offset_seconds: 0,
            },
            prices,
        )
        .split_by(GroupBy::Model)
        .detailed();
        store
            .for_each_call(&filter, |entry| {
                if selector.keeps(&entry) {
                    total.add(&entry);
                    series.add(&entry);
                }
                Ok(())
            })
            .expect("scan");
        let compare = |mut actual: Vec<crate::stats::Summary>,
                       expected: Vec<crate::stats::Summary>| {
            for (row, reference) in actual.iter_mut().zip(&expected) {
                if let (Some(cost), Some(want)) = (&mut row.cost, reference.cost) {
                    assert!((cost.usd - want.usd).abs() <= 1e-12 * want.usd.abs().max(1.0));
                    cost.usd = want.usd;
                }
            }
            assert_eq!(actual, expected);
        };
        compare(overview.summaries, total.finish());
        compare(overview.series, series.finish());
    };
    check(&f.store, None, CallSelector::default());
    f.store = SessionStore::open(&f.dir.path().join("cache")).expect("reopen");
    check(&f.store, None, CallSelector::default());
    let days = |s: &SessionStore| {
        s.connection
            .prepare("SELECT start_ms FROM usage_days ORDER BY start_ms")
            .unwrap()
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(days(&f.store), [0, DAY, 2 * DAY]);
    f.sync(&[b.clone(), c.clone()]);
    assert_eq!(days(&f.store), [2 * DAY]);
    check(&f.store, None, CallSelector::default());
    append(&b, &call_line("unique", 3 * DAY + 10, "m", 7, 400));
    f.sync(&[b, c]);
    assert_eq!(days(&f.store), [2 * DAY]);
    for rate in [1, 2] {
        let table = PriceTable::from_models_dev(
            &serde_json::to_vec(
                &json!({"vendor":{"models":{"m":{"cost":{"input":rate,"output":rate}}}}}),
            )
            .unwrap(),
        )
        .unwrap();
        check(&f.store, Some(&table), CallSelector::default());
    }
    check(&f.store, None, CallSelector::default().with_search("work"));
    f.store.remove_agent(AGENT).unwrap();
    assert!(days(&f.store).is_empty());
    check(&f.store, None, CallSelector::default());
}

#[test]
fn warm_overview_answers_from_saved_days_and_busy_writer_keeps_precise_results() {
    use crate::stats::{CallSelector, GroupBy, OverviewQuery, Summarizer};
    const DAY: i64 = 86_400_000;
    let mut f = Fixture::new("warm-speeds");
    let file = f.file("history");
    let mut input = session_line("session", "/workspace", 0);
    for i in 0..256 {
        input += &format!(
            "{}\n",
            json!({"type":"call","key":format!("c{i}"),"at":i%2*DAY+1,
            "model": if i%3==0 {"a"} else {"b"}, "provider":"p", "input":100,"cacheRead":5,
            "output":120+i, "durationMs":1700+i%23, "firstTokenMs":100+i%11})
        );
    }
    append(&file, &input);
    f.sync(&[file]);
    let filter = CallFilter {
        agents: vec![AGENT.into()],
        ..CallFilter::default()
    };
    let calendar = OverviewQuery {
        today_ms: 3 * DAY,
        initial_offset: 0,
        offsets: vec![],
        speeds: false,
    };
    let expected = |filter: &CallFilter| {
        let mut sums = Summarizer::new(GroupBy::All, None).detailed();
        f.store
            .for_each_call(filter, |entry| {
                sums.add(&entry);
                Ok(())
            })
            .unwrap();
        sums.finish()
    };
    let read = |filter: &CallFilter| {
        f.store
            .usage_overview(
                filter,
                &CallSelector::default(),
                None,
                GroupBy::Day {
                    utc_offset_seconds: 0,
                },
                GroupBy::Model,
                &calendar,
            )
            .unwrap()
            .summaries
    };
    let total = expected(&filter);
    let writer = SessionStore::open(&f.dir.path().join("cache")).unwrap();
    writer.connection.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(read(&filter), total);
    writer.connection.execute_batch("ROLLBACK").unwrap();
    assert_eq!(read(&filter), total);
    let partial = CallFilter {
        since_ms: Some(2),
        until_ms: Some(DAY + 2),
        ..filter.clone()
    };
    assert_eq!(read(&partial), expected(&partial));

    let saved_day = || {
        f.store
            .connection
            .query_row(
                "SELECT hex(counts) || ':' || hex(samples) FROM usage_days WHERE start_ms=0",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
    };
    let valid_day = saved_day();
    for damage in [
        "counts=x'ff'",
        "counts=CAST(json_set(CAST(counts AS TEXT),'$[0].blocks[0].count',0) AS BLOB)",
        "counts=CAST(json_set(CAST(counts AS TEXT),'$[0].blocks[0].low',1e12) AS BLOB)",
        "samples=zeroblob(0)",
        "samples=zeroblob(length(samples))",
    ] {
        f.store
            .connection
            .execute(
                &format!("UPDATE usage_days SET {damage} WHERE start_ms=0"),
                [],
            )
            .unwrap();
        assert_eq!(read(&filter), total, "{damage}");
        assert_eq!(saved_day(), valid_day, "repair after {damage}");
    }
    f.store
        .connection
        .execute_batch("UPDATE usage_days SET prices=x'ff'; PRAGMA query_only=ON;")
        .unwrap();
    assert_eq!(read(&filter), total);
    f.store
        .connection
        .execute_batch(
            "PRAGMA query_only=OFF; DELETE FROM usage_days;
         CREATE TEMP TRIGGER refuse_publication BEFORE INSERT ON usage_days
         BEGIN SELECT RAISE(ABORT,'fixture'); END;",
        )
        .unwrap();
    assert_eq!(read(&filter), total);
    f.store
        .connection
        .execute_batch("DROP TRIGGER refuse_publication")
        .unwrap();

    let priced = |rates: &[u8]| {
        let table = crate::pricing::PriceTable::from_models_dev(rates).unwrap();
        f.store
            .usage_overview(
                &filter,
                &CallSelector::default(),
                Some(&table),
                GroupBy::Day {
                    utc_offset_seconds: 0,
                },
                GroupBy::Model,
                &calendar,
            )
            .unwrap()
            .summaries
    };
    let price_before = priced(br#"{"p":{"models":{"a":{"cost":{"input":1,"output":2}}}}}"#);
    f.store
        .connection
        .execute_batch("UPDATE usage_days SET prices=x'ff'")
        .unwrap();
    assert_eq!(
        priced(br#"{"p":{"models":{"a":{"cost":{"input":1,"output":2}}}}}"#),
        price_before
    );
    // Shadow the detail table on the reader only. Changing a price for a model
    // absent from this day must still allow the warm read to complete.
    f.store
        .connection
        .execute_batch("CREATE TEMP VIEW calls AS SELECT 1 AS blocked")
        .unwrap();
    assert_eq!(priced(br#"{"p":{"models":{"a":{"cost":{"input":1,"output":2}},"unused":{"cost":{"input":3,"output":4}}}}}"#), price_before);
}

#[test]
fn overview_reuses_only_days_with_identical_calendar_bounds() {
    use crate::stats::{CallSelector, GroupBy, GroupKey, OverviewQuery};
    const DAY: i64 = 86_400_000;
    let mut f = Fixture::new("changed-zone");
    let file = f.file("calls");
    let time = DAY - 5 * 3_600_000 - 40 * 60_000;
    append(
        &file,
        &(session_line("s", "/work", 0) + &call_line("boundary", time, "m", 100, 20)),
    );
    f.sync(&[file]);
    // The store-level empty filter includes every agent, just like for_each_call.
    let second = f.file("other");
    append(
        &second,
        &(session_line("second", "/work", 0) + &call_line("other", time, "m", 1, 2)),
    );
    sync_as(&mut f.store, OTHER_AGENT, &[second]);
    let filter = CallFilter::default();
    for (offset, expected) in [
        (0, "1970-01-01"),
        (20_700, "1970-01-02"),
        (19_800, "1970-01-01"),
    ] {
        let query = OverviewQuery {
            today_ms: 4 * DAY - i64::from(offset) * 1000,
            initial_offset: offset,
            offsets: vec![],
            speeds: false,
        };
        let answer = f
            .store
            .usage_overview(
                &filter,
                &CallSelector::default(),
                None,
                GroupBy::Day {
                    utc_offset_seconds: offset,
                },
                GroupBy::Agent,
                &query,
            )
            .unwrap();
        assert_eq!(answer.series.len(), 2);
        assert_eq!(
            answer.series[0].key,
            GroupKey::Day {
                date: expected.into()
            }
        );
        assert_eq!(answer.summaries[0].calls, 2);
    }
}

#[test]
fn prepare_scan_is_skipped_for_unchanged_files_and_aborts_without_mutating_changed_files() {
    struct RejectingParser {
        prepare_calls: usize,
        scan_calls: usize,
    }
    impl SessionParser for RejectingParser {
        fn prepare_scan(&mut self, _path: &Path) -> Result<(), lithe_protocol::CoreError> {
            self.prepare_calls += 1;
            Err(
                lithe_protocol::CoreError::new(ErrorCode::InvalidRequest, "backend not running")
                    .with_details("agentSessions.backendUnavailable"),
            )
        }

        fn scan(&mut self, _chunk: ScanChunk<'_>) -> Result<ScanOutput, lithe_protocol::CoreError> {
            self.scan_calls += 1;
            unreachable!("scan must not run when prepare_scan fails")
        }
    }

    let mut f = Fixture::new("prepare-scan");
    let file = f.file("session.jsonl");
    append(
        &file,
        &(session_line("s1", "/work", 1_000) + &call_line("c1", 1_100, "m", 10, 5)),
    );
    let initial = f.sync(std::slice::from_ref(&file));
    assert_eq!(initial.files_read, 1);

    // Unchanged file skips prepare_scan and scan completely.
    let mut rejecting = RejectingParser {
        prepare_calls: 0,
        scan_calls: 0,
    };
    let unchanged = f
        .store
        .sync_agent(AGENT, std::slice::from_ref(&file), &mut rejecting)
        .expect("unchanged file must not require parser backend");
    assert_eq!(unchanged.files_unchanged, 1);
    assert_eq!(unchanged.files_read, 0);
    assert_eq!(rejecting.prepare_calls, 0);
    assert_eq!(rejecting.scan_calls, 0);

    // Once the file changes, prepare_scan aborts before modifying the cached cursor/records.
    append(&file, &call_line("c2", 1_200, "m", 20, 5));
    let err = f
        .store
        .sync_agent(AGENT, std::slice::from_ref(&file), &mut rejecting)
        .expect_err("changed file must abort when prepare_scan fails");
    assert_eq!(
        err.details.as_deref(),
        Some("agentSessions.backendUnavailable")
    );
    assert_eq!(rejecting.prepare_calls, 1);
    assert_eq!(rejecting.scan_calls, 0);
    // Existing records survive intact and a subsequent sync with a live parser picks up the append.
    assert_eq!(keys(&f.calls()), ["c1"]);
    let resumed = f.sync(std::slice::from_ref(&file));
    assert_eq!(resumed.files_read, 1);
    assert_eq!(keys(&f.calls()), ["c1", "c2"]);
}

#[test]
fn prepare_scan_runs_before_decompressing_compressed_archives() {
    struct RejectingParser {
        prepare_calls: usize,
    }
    impl SessionParser for RejectingParser {
        fn prepare_scan(&mut self, _path: &Path) -> Result<(), lithe_protocol::CoreError> {
            self.prepare_calls += 1;
            Err(
                lithe_protocol::CoreError::new(ErrorCode::InvalidRequest, "backend not running")
                    .with_details("agentSessions.backendUnavailable"),
            )
        }

        fn scan(&mut self, _chunk: ScanChunk<'_>) -> Result<ScanOutput, lithe_protocol::CoreError> {
            unreachable!("scan must not run when prepare_scan fails")
        }
    }

    let mut f = Fixture::new("prepare-scan-compressed");
    let archive = f.file("session.jsonl.zst");
    let payload = session_line("s1", "/work", 1_000) + &call_line("c1", 1_100, "m", 10, 5);
    fs::write(&archive, zstd::encode_all(payload.as_bytes(), 1).unwrap()).unwrap();
    let initial = f.sync(std::slice::from_ref(&archive));
    assert_eq!(initial.files_read, 1);
    assert_eq!(keys(&f.calls()), ["c1"]);

    // Unchanged archive still fast-returns without invoking prepare_scan.
    let mut rejecting = RejectingParser { prepare_calls: 0 };
    let unchanged = f
        .store
        .sync_agent(AGENT, std::slice::from_ref(&archive), &mut rejecting)
        .expect("unchanged compressed archive must skip prepare_scan");
    assert_eq!(unchanged.files_unchanged, 1);
    assert_eq!(rejecting.prepare_calls, 0);

    // Replace with corrupt zstd data of a different size. If decoded_size ran
    // before prepare_scan, sync_agent would record a file read error instead of
    // aborting with backendUnavailable.
    fs::write(&archive, b"not-valid-zstd-payload-extra-bytes").unwrap();
    let err = f
        .store
        .sync_agent(AGENT, std::slice::from_ref(&archive), &mut rejecting)
        .expect_err("changed archive must fail prepare_scan before decompressing");
    assert_eq!(
        err.details.as_deref(),
        Some("agentSessions.backendUnavailable")
    );
    assert_eq!(rejecting.prepare_calls, 1);
    assert_eq!(keys(&f.calls()), ["c1"]);

    // Once the backend is available, full-stream validation still catches the
    // corrupt archive without replacing previously cached records.
    let failed = f.sync(std::slice::from_ref(&archive));
    assert_eq!(failed.files_failed, 1);
    assert_eq!(keys(&f.calls()), ["c1"]);
}
