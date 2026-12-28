//! Channels between two plugins' backends: the rules that decide who may open
//! one, and the state of the open ones.
//!
//! A channel is ordered text in both directions. Core carries the text and
//! never reads it. An extension point is what connects the two plugins: one
//! offers it and the other extends it in the same version, so both manifests
//! have agreed and no permission is involved.
//!
//! Like the function relay, [`ChannelTable`] is a pure state machine. It never
//! touches a session, a thread or the clock: every method changes only its own
//! tables and returns the [`ChannelAction`]s the engine must carry out, in
//! order. What it promises to both ends:
//!
//! - Text arrives in the order it was sent, and nothing accepted is dropped
//!   while the receiving process lives.
//! - Each end of an open channel receives exactly one `didClose`, and it is
//!   the last message about the channel. That holds for the end that closed
//!   it, too, so text that was on its way still arrives before it.
//!
//! The rules live in the plugin contract
//! (`shared/plugins/contract/v1/README.md`, "Plugin channels").

mod table;

pub use table::{ChannelTable, Delivery, OpenRequest, StartNotice};

use lithe_plugin_extensions::{ChannelPeer, PluginExtensionsDeclaration};
use lithe_plugin_rpc::codes;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// Most channels one backend may have open, those others opened included.
pub(crate) const MAX_CHANNELS_PER_BACKEND: usize = 64;

/// Most text one end of a channel may have on its way to the other. A message
/// is always taken when nothing is on its way, whatever its size.
pub(crate) const MAX_PENDING_BYTES: usize = lithe_plugin_rpc::MAX_CHANNEL_MESSAGE_BYTES;

/// Most messages one end of a channel may have on their way to the other.
pub(crate) const MAX_PENDING_MESSAGES: usize = 1024;

/// How long a channel waits for the other plugin's backend to start.
pub(crate) const PEER_START_TIMEOUT: Duration = Duration::from_secs(30);

/// The enabled plugins that declare extension points, by plugin ID.
pub type Declarations = BTreeMap<String, PluginExtensionsDeclaration>;

/// Why a request was refused or a channel ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelFailure {
    /// Stable `plugin.channel.*` or `plugin.host.*` code.
    pub code: &'static str,
    /// Message for the plugin.
    pub message: &'static str,
}

impl ChannelFailure {
    pub(crate) const fn new(code: &'static str, message: &'static str) -> Self {
        Self { code, message }
    }
}

/// The failure of a request that names no open channel of its backend.
pub(crate) const NOT_OPEN: ChannelFailure =
    ChannelFailure::new(codes::CHANNEL_CLOSED, "The channel is not open.");

/// Work the engine does after a state change, outside all session locks. The
/// messages to one session keep the order of the actions.
#[derive(Debug, Clone, PartialEq)]
pub enum ChannelAction {
    /// Answer a request of a backend.
    Reply {
        /// Session of the backend that asked.
        session_id: String,
        /// JSON-RPC ID of its request.
        rpc_id: Value,
        /// Result or failure to answer with.
        outcome: Result<Value, ChannelFailure>,
    },
    /// Send a backend one of the channel notifications.
    Notify {
        /// Session of the backend.
        session_id: String,
        /// Method of the notification.
        method: &'static str,
        /// Params of the notification.
        params: Value,
    },
    /// Write text to the other end, then report it with
    /// [`ChannelTable::delivered`].
    Deliver(Delivery),
    /// Find the other plugin's backend for a channel that is opening.
    Connect {
        /// The channel's ID.
        channel_id: String,
    },
    /// Report the open channels of a session to the host, which must not stop
    /// a backend that holds one for being idle. The engine reads the number
    /// from [`ChannelTable::open_channels`] when it gets here, so the last
    /// report is right even when two threads changed the table at once.
    ReportOpen {
        /// The session.
        session_id: String,
    },
    /// Tell every running backend of a plugin that the plugins at the other
    /// side of an extension point changed.
    PeersChanged {
        /// The plugin whose backends are told.
        plugin_id: String,
        /// The extension point.
        point: String,
    },
}

/// The plugins at the other side of `point` from `plugin_id`, by plugin ID.
/// Fails when the plugin has no part in the point.
pub(crate) fn peers(
    declarations: &Declarations,
    plugin_id: &str,
    point: &str,
) -> Result<Vec<ChannelPeer>, ChannelFailure> {
    let own = declared(declarations, plugin_id, point)?;
    Ok(declarations
        .iter()
        .filter(|(id, _)| id.as_str() != plugin_id)
        .filter_map(|(id, other)| own.peer(point, id, other))
        .collect())
}

/// The version of the contract that connects two plugins at `point`, or why
/// nothing does. The checks run in a fixed order, so the same request always
/// gets the same reason.
pub(crate) fn connection(
    declarations: &Declarations,
    plugin_id: &str,
    point: &str,
    peer_id: &str,
) -> Result<u32, ChannelFailure> {
    let own = declared(declarations, plugin_id, point)?;
    let other = declarations.get(peer_id).ok_or(ChannelFailure::new(
        codes::CHANNEL_PEER_DISABLED,
        "The other plugin is not enabled, or declares no extension points.",
    ))?;
    if let Some(peer) = own.peer(point, peer_id, other) {
        return Ok(peer.version);
    }
    if own.is_opposite(point, other) {
        return Err(ChannelFailure::new(
            codes::CHANNEL_VERSION_MISMATCH,
            "One plugin extends the extension point in a version the other does not offer.",
        ));
    }
    Err(ChannelFailure::new(
        codes::CHANNEL_NOT_DECLARED,
        "The other plugin is not at the other side of this extension point.",
    ))
}

fn declared<'a>(
    declarations: &'a Declarations,
    plugin_id: &str,
    point: &str,
) -> Result<&'a PluginExtensionsDeclaration, ChannelFailure> {
    declarations
        .get(plugin_id)
        .filter(|own| own.takes_part_in(point))
        .ok_or(ChannelFailure::new(
            codes::CHANNEL_NOT_DECLARED,
            "The plugin neither offers nor extends this extension point.",
        ))
}

#[cfg(test)]
mod tests;
