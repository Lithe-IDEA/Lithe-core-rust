//! Bounded reads of recorded ranges for the text a list shows beside its rows:
//! a search hit's snippet and a call's prompt preview. Each range is read from
//! its file and handed to the agent plugin's `read` function in `messages`
//! mode, one call per agent and source, each with at most a batch of bytes
//! unless one range alone is larger.
//!
//! Reading costs a plugin call, so it is bounded: a range longer than
//! [`MAX_EXCERPT_SOURCE_BYTES`] or past [`MAX_EXCERPT_TOTAL_BYTES`] of one
//! command is not read. Such a range, one whose file changed and one the
//! plugin cannot read give no messages, and none of them fails the command.
//! A read the plugin fails is logged with the plugin, agent, purpose and
//! stable reason, never a path or text.

use super::{
    call_read, decode_messages, rooted_sources, source_index, text_lines, ReadMessage, Records,
    RECORD_BATCH_BYTES,
};
use crate::catalog::CatalogAgent;
use crate::{log, Runtime};
use lithe_agent_sessions::ByteRange;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Most bytes of one range read for its excerpt.
pub(crate) const MAX_EXCERPT_SOURCE_BYTES: u64 = 256 * 1024;
/// Most bytes one command reads for its excerpts, in the order of its ranges.
pub(crate) const MAX_EXCERPT_TOTAL_BYTES: u64 = 4 * 1024 * 1024;

/// One recorded range to read.
pub(super) struct Excerpt<'a> {
    /// The record key of the agent whose file holds the range.
    pub(super) agent: &'a str,
    /// The session file, as the cache lists it.
    pub(super) path: &'a str,
    pub(super) range: ByteRange,
}

/// What a command reads excerpts for, as `agent.records.excerpts_failed`
/// names it.
#[derive(Debug, Clone, Copy)]
pub(super) enum Purpose {
    /// `agentSessions.search` with `snippets`.
    Snippets,
    /// `agentSessions.calls` with `previews`.
    Previews,
}

impl Purpose {
    fn token(self) -> &'static str {
        match self {
            Purpose::Snippets => "snippets",
            Purpose::Previews => "previews",
        }
    }
}

impl Records {
    /// The messages of each of `excerpts`, in order, `None` where the range
    /// was not read or the plugin could not read it.
    pub(super) fn read_excerpts(
        &self,
        runtime: &Runtime,
        excerpts: &[Excerpt<'_>],
        purpose: Purpose,
    ) -> Vec<Option<Vec<ReadMessage>>> {
        let mut read = Vec::new();
        read.resize_with(excerpts.len(), || None);
        let Some(config) = self.config() else {
            return read;
        };
        let mut bytes: Vec<Option<Vec<u8>>> = vec![None; excerpts.len()];
        {
            let reader = self.lock_reader();
            let Some(store) = reader.as_ref() else {
                return read;
            };
            let mut total = 0;
            for (index, excerpt) in excerpts.iter().enumerate() {
                let size = excerpt.range.end.saturating_sub(excerpt.range.start);
                if size == 0
                    || size > MAX_EXCERPT_SOURCE_BYTES
                    || total + size > MAX_EXCERPT_TOTAL_BYTES
                {
                    continue;
                }
                total += size;
                bytes[index] = store
                    .read_range(excerpt.agent, excerpt.path, excerpt.range)
                    .ok()
                    .flatten();
            }
        }
        // One read call per agent and source, each with at most a batch of
        // bytes unless one range alone is larger.
        let mut agents: BTreeMap<&str, Option<(CatalogAgent, Vec<_>)>> = BTreeMap::new();
        let mut batches: BTreeMap<(&str, usize), Vec<Vec<usize>>> = BTreeMap::new();
        let mut batch_bytes: BTreeMap<(&str, usize), usize> = BTreeMap::new();
        for (index, excerpt) in excerpts.iter().enumerate() {
            let Some(source_bytes) = &bytes[index] else {
                continue;
            };
            let route = agents.entry(excerpt.agent).or_insert_with(|| {
                let agent = super::readable_key(runtime, excerpt.agent).ok()?;
                let sources = rooted_sources(&agent, &config);
                Some((agent, sources))
            });
            let Some((_, sources)) = route else { continue };
            let Some(source) = source_index(sources, Path::new(excerpt.path)) else {
                continue;
            };
            let key = (excerpt.agent, source);
            let groups = batches.entry(key).or_default();
            let used = batch_bytes.entry(key).or_default();
            if groups.is_empty() || *used + source_bytes.len() > RECORD_BATCH_BYTES {
                groups.push(Vec::new());
                *used = 0;
            }
            *used += source_bytes.len();
            groups.last_mut().expect("a batch").push(index);
        }
        // Ranges left without messages, by agent and stable reason, logged
        // once per command.
        let mut failures: BTreeMap<(&str, String), u64> = BTreeMap::new();
        for ((agent_key, source), groups) in batches {
            let Some(Some((agent, sources))) = agents.get(agent_key) else {
                continue;
            };
            for group in groups {
                let items: Vec<Value> = group
                    .iter()
                    .map(|index| {
                        let lines = text_lines(bytes[*index].as_deref().unwrap_or_default());
                        json!({ "path": excerpts[*index].path, "lines": lines })
                    })
                    .collect();
                let answers = match call_read(
                    runtime,
                    agent,
                    &sources[source].source,
                    "messages",
                    items,
                    false,
                ) {
                    Ok(answers) => answers,
                    Err(error) => {
                        *failures.entry((agent_key, reason(&error))).or_default() +=
                            group.len() as u64;
                        continue;
                    }
                };
                for (index, answer) in group.into_iter().zip(answers) {
                    match decode_messages(answer, false) {
                        Ok(messages) => read[index] = Some(messages),
                        Err(error) => {
                            *failures.entry((agent_key, reason(&error))).or_default() += 1;
                        }
                    }
                }
            }
        }
        for ((agent_key, reason), ranges) in failures {
            let Some(Some((agent, _))) = agents.get(agent_key) else {
                continue;
            };
            log(
                "agent.records.excerpts_failed",
                [
                    ("plugin", json!(agent.plugin_id)),
                    ("agent", json!(agent.agent.id)),
                    ("purpose", json!(purpose.token())),
                    ("reason", json!(reason)),
                    ("ranges", json!(ranges)),
                ],
            );
        }
        read
    }
}

/// The stable code of a failed read, as the refusal carries it.
fn reason(error: &lithe_protocol::CoreError) -> String {
    error
        .details
        .clone()
        .unwrap_or_else(|| "agentSessions.readFailed".to_string())
}
