//! The prompt previews of `agentSessions.calls`: the start of the prompt that
//! started each call's turn, read back through the agent plugin's `read`
//! function ([`excerpts`](super::excerpts)) from the range the plugin's `scan`
//! reported, and cut by [`lithe_agent_sessions::preview`].
//!
//! The calls of one turn share their prompt, which is read once. Only `user`
//! messages of the range count, so a plugin that points at another kind of
//! line gives no preview rather than text the user never typed. Nothing read
//! here is kept: the cache holds the range alone.

use super::excerpts::{Excerpt, Purpose};
use super::Records;
use crate::Runtime;
use lithe_agent_sessions::{preview, CallEntry};
use std::collections::BTreeMap;

impl Records {
    /// The prompt preview of each of `entries`, in order, `None` where the
    /// call names no prompt or its prompt gives no text.
    pub(super) fn previews(&self, runtime: &Runtime, entries: &[CallEntry]) -> Vec<Option<String>> {
        let mut excerpts: Vec<Excerpt<'_>> = Vec::new();
        let mut known: BTreeMap<(&str, &str, u64, u64), usize> = BTreeMap::new();
        let mut slots = Vec::with_capacity(entries.len());
        for entry in entries {
            let Some(range) = entry.call.prompt_range else {
                slots.push(None);
                continue;
            };
            let key = (
                entry.agent.as_str(),
                entry.path.as_str(),
                range.start,
                range.end,
            );
            let slot = *known.entry(key).or_insert_with(|| {
                excerpts.push(Excerpt {
                    agent: &entry.agent,
                    path: &entry.path,
                    range,
                });
                excerpts.len() - 1
            });
            slots.push(Some(slot));
        }
        let texts: Vec<Option<String>> = self
            .read_excerpts(runtime, &excerpts, Purpose::Previews)
            .into_iter()
            .map(|messages| {
                preview(
                    messages?
                        .iter()
                        .filter(|message| message.role == "user")
                        .map(|message| message.text.as_str()),
                )
            })
            .collect();
        slots
            .into_iter()
            .map(|slot| slot.and_then(|index| texts[index].clone()))
            .collect()
    }
}
