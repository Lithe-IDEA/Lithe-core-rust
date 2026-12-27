//! Local agent session records: the model calls, token counts and search
//! index Lithe derives from the session files agent CLIs keep on this machine.
//!
//! Agent CLIs record every conversation in their own files. This crate reads
//! those files incrementally and keeps a cache that can be deleted at any time
//! and rebuilt from them; Lithe never writes the agents' files.
//!
//! Core knows no agent. Which directories hold sessions and how their lines are
//! read both come from the agent's plugin: [`discover`] lists the files a
//! declared source matches, and a [`SessionParser`], backed by the plugin's
//! backend, turns whole lines into the records in [`model`]. Each plugin only
//! sees the files of its own agents.
//!
//! The cache ([`SessionStore`]) is one SQLite database in the platform's Caches
//! directory. It holds, per file, a cursor of what has been read; per call,
//! metadata and token counts; and a full-text index that keeps no text. The
//! index stores the words of each indexed span, not the span: its rows hold no
//! positions, so neither the text nor the order of its words can be read back.
//! Every record points at a byte range of its source file, which is read again
//! when a message is shown.
//!
//! The cost, cache hit rate and speed of calls are computed once, here, in
//! [`stats`], with prices from a models.dev table and the prices the user
//! set ([`pricing`]), and so are the figures per session and the messages
//! per hour or day. Text read
//! back for a view is shaped here too: a search hit's [`snippet`] and a
//! call's prompt [`preview`].
//!
//! [`folder_category`] tells which working directories of sessions are not
//! project folders (a disk's root, a temporary directory, a hidden folder in
//! a home), so every client folds the same ones away.

mod discover;
mod folders;
mod ingest;
pub mod model;
pub mod pricing;
pub mod stats;
mod store;
mod text;

#[cfg(test)]
mod tests;

pub use discover::{
    discover, discover_inputs, discover_outside, Discovery, SessionSource, SourceMatcher,
    MAX_DISCOVERY_DEPTH, MAX_FILES_PER_SOURCE, SNAPSHOT_DIRECTORY,
};
pub use folders::{folder_category, FolderCategory};
pub use ingest::{MAX_CHUNK_BYTES, MAX_LINE_BYTES};
pub use model::{
    ByteRange, CallRecord, IndexSpan, ScanChunk, ScanOutput, SessionMeta, SessionParser,
    ThreadMeta, Tokens,
};
pub use store::{
    archived_key, database_file_name, snapshot_digest, ArchiveView, CallEntry, CallFilter,
    FileFailure, SearchHit, SearchQuery, SessionCounts, SessionEntry, SessionFile, SessionFilter,
    SessionGroup, SessionOrder, SessionStore, SyncReport, ThreadEntry, MAX_FILTER_DIRECTORIES,
    MAX_ID_BYTES, MAX_INDEXED_SPAN_BYTES, MAX_LABEL_BYTES, MAX_READ_BYTES, MAX_RECORDS_PER_CHUNK,
    MAX_SEARCH_HITS, MAX_SESSIONS_PAGE, MAX_SESSION_FILES, MAX_SESSION_GROUPS, MAX_STATE_BYTES,
    MAX_TOOL_USES, SCHEMA_VERSION,
};
pub use text::{
    preview, snippet, Snippet, PREVIEW_CHARS, SNIPPET_AFTER_CHARS, SNIPPET_BEFORE_CHARS,
};
