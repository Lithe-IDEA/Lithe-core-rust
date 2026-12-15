//! `agentSessions.subagents`: the subagents of a recorded session, each with
//! its calls and their usage. A subagent is a thread other than the
//! session's main one: the plugin's scan names it on calls (`threadID`) and
//! may describe it (`threads`), and Core only joins and sums the two. A
//! plugin that reports neither leaves the list empty.

use super::{
    call_read, call_row, decode_title, find_session, not_configured, readable_key, rooted_sources,
    source_index, text_lines, ContextWindows, Records,
};
use crate::Runtime;
use lithe_agent_sessions::stats::{GroupBy, Summarizer};
use lithe_agent_sessions::{CallFilter, ThreadEntry};
use lithe_protocol::CoreError;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::PoisonError;

/// Most subagents one answer lists; the rest are counted in
/// `subagentsTruncated`.
const MAX_SUBAGENTS: usize = 256;
/// Most call rows one answer holds across its subagents. Usage still sums
/// every call.
const MAX_SUBAGENT_CALL_ROWS: usize = 2000;

/// One subagent, as the cache holds it.
#[derive(Default)]
struct Subagent {
    meta: Option<ThreadEntry>,
    /// Rows of its first calls, oldest first.
    calls: Vec<Value>,
    call_count: usize,
    first_call_ms: Option<i64>,
    usage: Option<Value>,
}

impl Records {
    /// `agentSessions.subagents`: the session's subagents, earliest first,
    /// with their calls oldest first and each one's usage.
    pub fn subagents(&self, runtime: &Runtime, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct SubagentsRequest {
            agent: String,
            #[serde(rename = "sessionID")]
            session_id: String,
        }
        let request: SubagentsRequest = crate::decode(payload)?;
        let agent = readable_key(runtime, &request.agent)?;
        let windows = ContextWindows::of(runtime, std::slice::from_ref(&request.agent));
        let (threads, titles) =
            self.subagent_records(&request.agent, &request.session_id, &windows)?;
        // The plugin reads the titles after the cache and prices are let go.
        let titles = read_titles(runtime, self, &agent, titles);

        let mut ordered: Vec<(String, Subagent)> = threads.into_iter().collect();
        let start = |subagent: &Subagent| {
            subagent
                .meta
                .as_ref()
                .and_then(|meta| meta.started_at_ms)
                .or(subagent.first_call_ms)
                .unwrap_or(i64::MAX)
        };
        ordered.sort_by(|(left_id, left), (right_id, right)| {
            start(left)
                .cmp(&start(right))
                .then_with(|| left_id.cmp(right_id))
        });
        let truncated = ordered.len() > MAX_SUBAGENTS;
        ordered.truncate(MAX_SUBAGENTS);
        let subagents: Vec<Value> = ordered
            .into_iter()
            .map(|(thread_id, subagent)| {
                let mut value = match &subagent.meta {
                    Some(meta) => serde_json::to_value(meta).unwrap_or_else(|_| json!({})),
                    None => json!({ "threadID": thread_id }),
                };
                if let Some(title) = titles.get(&thread_id) {
                    value["title"] = json!(title);
                }
                if let Some(usage) = subagent.usage {
                    value["usage"] = usage;
                }
                value["callsTruncated"] = json!(subagent.calls.len() < subagent.call_count);
                value["calls"] = Value::Array(subagent.calls);
                value
            })
            .collect();
        Ok(json!({ "subagents": subagents, "subagentsTruncated": truncated }))
    }

    /// The session's threads from the cache, with their call rows and usage,
    /// and the bytes of the titles to read: thread, file and bytes.
    #[allow(clippy::type_complexity)]
    fn subagent_records(
        &self,
        agent: &str,
        session_id: &str,
        windows: &ContextWindows,
    ) -> Result<(BTreeMap<String, Subagent>, Vec<(String, String, Vec<u8>)>), CoreError> {
        // The reader before the prices, in the order every reader of both
        // takes them.
        let reader = self.lock_reader();
        let store = reader.as_ref().ok_or_else(not_configured)?;
        let prices = self.prices.read().unwrap_or_else(PoisonError::into_inner);
        let session = find_session(store, agent, session_id)?;
        let mut threads: BTreeMap<String, Subagent> = BTreeMap::new();
        let mut titles = Vec::new();
        for meta in store.threads(agent, &session.session_id)? {
            if let Some((path, range)) = &meta.title {
                if let Some(bytes) = store.read_range(agent, path, *range)? {
                    titles.push((meta.thread_id.clone(), path.clone(), bytes));
                }
            }
            threads.insert(
                meta.thread_id.clone(),
                Subagent {
                    meta: Some(meta),
                    ..Subagent::default()
                },
            );
        }
        let filter = CallFilter {
            agents: vec![agent.to_owned()],
            session_id: Some(session.session_id.clone()),
            session_ids: Vec::new(),
            since_ms: None,
            until_ms: None,
        };
        let mut usage: BTreeMap<String, Summarizer<'_>> = BTreeMap::new();
        let mut rows = 0;
        store.for_each_call(&filter, |entry| {
            // Calls without a thread are the main thread's.
            let Some(thread) = entry.call.thread_id.clone() else {
                return Ok(());
            };
            usage
                .entry(thread.clone())
                .or_insert_with(|| Summarizer::new(GroupBy::All, prices.as_ref()))
                .add(&entry);
            let subagent = threads.entry(thread).or_default();
            subagent.call_count += 1;
            subagent.first_call_ms = subagent.first_call_ms.or(Some(entry.call.started_at_ms));
            if rows < MAX_SUBAGENT_CALL_ROWS {
                rows += 1;
                subagent
                    .calls
                    .push(call_row(entry, prices.as_ref(), windows));
            }
            Ok(())
        })?;
        for (thread, summarizer) in usage {
            let Some(summary) = summarizer.finish().into_iter().next() else {
                continue;
            };
            let mut summary = serde_json::to_value(summary).unwrap_or_else(|_| json!({}));
            if let Some(object) = summary.as_object_mut() {
                // Every call of the thread is one group; its key says nothing.
                object.remove("key");
            }
            if let Some(subagent) = threads.get_mut(&thread) {
                subagent.usage = Some(summary);
            }
        }
        Ok((threads, titles))
    }
}

/// The titles of the threads that have one, as the plugin reads them: one
/// `read` call per source. A title the plugin cannot read is left out.
fn read_titles(
    runtime: &Runtime,
    records: &Records,
    agent: &crate::catalog::CatalogAgent,
    titles: Vec<(String, String, Vec<u8>)>,
) -> BTreeMap<String, String> {
    let mut read = BTreeMap::new();
    let Some(config) = records.config() else {
        return read;
    };
    let sources = rooted_sources(agent, &config);
    let mut by_source: BTreeMap<usize, Vec<(String, Value)>> = BTreeMap::new();
    for (thread_id, path, bytes) in titles {
        if let Some(source) = source_index(&sources, Path::new(&path)) {
            let item = json!({ "path": path, "lines": text_lines(&bytes) });
            by_source.entry(source).or_default().push((thread_id, item));
        }
    }
    for (source, items) in by_source {
        let (threads, items): (Vec<String>, Vec<Value>) = items.into_iter().unzip();
        let Ok(answers) = call_read(
            &*runtime.link,
            agent,
            &sources[source].source,
            "titles",
            items,
            false,
        ) else {
            continue;
        };
        for (thread_id, answer) in threads.into_iter().zip(answers) {
            if let Some(title) = decode_title(&answer) {
                read.insert(thread_id, title);
            }
        }
    }
    read
}
