//! The snippets of `agentSessions.search`: each hit's range read through the
//! agent plugin's `read` function ([`excerpts`](super::excerpts)), and the part
//! of its messages round the first searched word, with the words marked by the
//! rules the index matches by ([`lithe_agent_sessions::snippet`]).
//!
//! A hit the bounded read leaves out, or the plugin cannot read, gets no
//! snippet; none of them fails the search.

use super::excerpts::{Excerpt, Purpose};
use super::Records;
use crate::Runtime;
use lithe_agent_sessions::{snippet, SearchHit, Snippet};

impl Records {
    /// The snippet of each of `hits`, in order, `None` where there is none.
    pub(super) fn snippets(
        &self,
        runtime: &Runtime,
        hits: &[SearchHit],
        query: &str,
    ) -> Vec<Option<Snippet>> {
        let excerpts: Vec<Excerpt<'_>> = hits
            .iter()
            .map(|hit| Excerpt {
                agent: &hit.agent,
                path: &hit.path,
                range: hit.range,
            })
            .collect();
        self.read_excerpts(runtime, &excerpts, Purpose::Snippets)
            .into_iter()
            .map(|messages| snippet(messages?.iter().map(|message| message.text.as_str()), query))
            .collect()
    }
}
