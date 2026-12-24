//! Channels to other plugins' backends (plan API-35): ordered text in both
//! directions between two plugins that an extension point connects.
//!
//! Contract: `contract/v1/README.md`, "Plugin channels".

use crate::backend::{lock, Shared};
use crate::error::{sdk_codes, SdkError};
use crate::host::Host;
use crate::protocol::methods;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Why a channel ended: a `plugin.channel.*` code, or `sdk.session.closed`
/// when this backend's own session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelClosed {
    code: String,
    message: String,
}

impl ChannelClosed {
    fn session() -> Self {
        Self {
            code: sdk_codes::SESSION_CLOSED.to_string(),
            message: "The session ended.".to_string(),
        }
    }

    /// `plugin.channel.closed` when one of the ends closed the channel.
    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

/// What the reader thread keeps of one channel until its `didClose`.
struct Inbox {
    texts: Sender<String>,
    closed: Arc<Mutex<Option<ChannelClosed>>>,
    /// The receiving side, until a [`PluginChannel`] takes it. Text can arrive
    /// before the thread that opened the channel has read the answer.
    unclaimed: Option<Receiver<String>>,
}

impl Default for Inbox {
    fn default() -> Self {
        let (texts, receiver) = mpsc::channel();
        Self {
            texts,
            closed: Arc::default(),
            unclaimed: Some(receiver),
        }
    }
}

/// The session's channels, by ID.
#[derive(Default)]
pub(crate) struct Inboxes {
    open: HashMap<String, Inbox>,
    /// Channels that ended before they were claimed.
    ended: HashMap<String, Inbox>,
    /// The session ended, so nothing would end a channel claimed from now on.
    over: bool,
}

impl Inboxes {
    fn receive(&mut self, channel_id: &str, text: &str) {
        let inbox = self.open.entry(channel_id.to_string()).or_default();
        let _ = inbox.texts.send(text.to_string());
    }

    fn end(&mut self, channel_id: &str, reason: ChannelClosed) {
        let inbox = self.open.remove(channel_id).unwrap_or_default();
        *lock(&inbox.closed) = Some(reason);
        // Dropping a claimed inbox ends the receiving side.
        if inbox.unclaimed.is_some() {
            self.ended.insert(channel_id.to_string(), inbox);
        }
    }

    fn claim(&mut self, channel_id: &str) -> (Receiver<String>, Arc<Mutex<Option<ChannelClosed>>>) {
        let ended = self.ended.remove(channel_id);
        let mut inbox = ended.unwrap_or_else(|| self.open.remove(channel_id).unwrap_or_default());
        let receiver = inbox.unclaimed.take().unwrap_or_else(|| mpsc::channel().1);
        let closed = Arc::clone(&inbox.closed);
        if self.over {
            lock(&closed).get_or_insert_with(ChannelClosed::session);
        } else if lock(&closed).is_none() {
            self.open.insert(channel_id.to_string(), inbox);
        }
        (receiver, closed)
    }

    /// The session ended, and every channel with it.
    pub(crate) fn end_all(&mut self) {
        self.over = true;
        for (channel_id, inbox) in std::mem::take(&mut self.open) {
            *lock(&inbox.closed) = Some(ChannelClosed::session());
            if inbox.unclaimed.is_some() {
                self.ended.insert(channel_id, inbox);
            }
        }
    }
}

/// A plugin at the other side of an extension point.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelPeer {
    plugin_id: String,
    version: u32,
    data: Option<Map<String, Value>>,
}

impl ChannelPeer {
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    /// Version of the point's contract the two plugins share.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The `data` the peer declares for its extension of the point, if any. A
    /// plugin that offers the point has none.
    pub fn data(&self) -> Option<&Map<String, Value>> {
        self.data.as_ref()
    }

    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            plugin_id: value["pluginID"].as_str()?.to_string(),
            version: version(value)?,
            data: value["data"].as_object().cloned(),
        })
    }
}

fn version(value: &Value) -> Option<u32> {
    value["version"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
}

/// Channels to the plugins that an extension point connects this one with.
/// Needs `pluginExtensions` in the manifest.
pub struct Channels {
    host: Host,
}

impl Channels {
    pub(crate) fn new(host: Host) -> Self {
        Self { host }
    }

    /// The enabled plugins at the other side of `point`, sorted by plugin ID:
    /// its extensions for the plugin that offers it, and the plugins that
    /// offer it for an extension. Their backends need not run.
    pub fn peers(&self, point: &str) -> Result<Vec<ChannelPeer>, SdkError> {
        let answer = self
            .host
            .request(methods::CHANNELS_PEERS, json!({ "point": point }))?;
        let peers = answer["peers"].as_array();
        peers
            .and_then(|peers| peers.iter().map(ChannelPeer::from_value).collect())
            .ok_or_else(|| invalid_result(methods::CHANNELS_PEERS))
    }

    /// Opens a channel to the backend of `plugin_id`, which Lithe starts if it
    /// does not run. Fails with a `plugin.channel.*` code when the point does
    /// not connect the two plugins or the backend does not start.
    pub fn open(&self, plugin_id: &str, point: &str) -> Result<PluginChannel, SdkError> {
        let params = json!({ "pluginID": plugin_id, "point": point });
        let answer = self
            .host
            .request_unslotted(methods::CHANNELS_OPEN, params)?;
        let opened = answer["channelID"].as_str().zip(version(&answer));
        let (channel_id, version) = opened.ok_or_else(|| invalid_result(methods::CHANNELS_OPEN))?;
        Ok(PluginChannel::claim(
            self.host.session(),
            channel_id,
            plugin_id,
            point,
            version,
        ))
    }
}

fn invalid_result(method: &str) -> SdkError {
    SdkError::new(
        "sdk.host.invalidResult",
        format!("{method} answered without its result."),
    )
}

/// One open channel to another plugin's backend. Clones are the same channel,
/// and dropping the last one closes it.
#[derive(Clone)]
pub struct PluginChannel(Arc<End>);

struct End {
    host: Host,
    channel_id: String,
    plugin_id: String,
    point: String,
    version: u32,
    texts: Mutex<Receiver<String>>,
    closed: Arc<Mutex<Option<ChannelClosed>>>,
    /// Set once this end asked to close the channel.
    closing: AtomicBool,
}

impl Drop for End {
    fn drop(&mut self) {
        self.close();
    }
}

impl End {
    fn close(&self) {
        if !self.closing.swap(true, Ordering::Relaxed) && lock(&self.closed).is_none() {
            self.host.shared().post(
                methods::CHANNELS_CLOSE,
                json!({ "channelID": self.channel_id }),
            );
        }
    }
}

impl PluginChannel {
    fn claim(host: Host, channel_id: &str, plugin_id: &str, point: &str, version: u32) -> Self {
        let (texts, closed) = lock(&host.shared().channels).claim(channel_id);
        Self(Arc::new(End {
            host,
            channel_id: channel_id.to_string(),
            plugin_id: plugin_id.to_string(),
            point: point.to_string(),
            version,
            texts: Mutex::new(texts),
            closed,
            closing: AtomicBool::new(false),
        }))
    }

    /// The other plugin.
    pub fn plugin_id(&self) -> &str {
        &self.0.plugin_id
    }

    /// The extension point that connects the two plugins.
    pub fn point(&self) -> &str {
        &self.0.point
    }

    /// Version of the point's contract the two plugins share.
    pub fn version(&self) -> u32 {
        self.0.version
    }

    /// Sends one message of at most 16 MiB of text. It returns once the other
    /// backend's input took it, so a receiver that is slow to read slows its
    /// sender down. Messages arrive whole and in order.
    pub fn send(&self, text: &str) -> Result<(), SdkError> {
        let params = json!({ "channelID": self.0.channel_id, "text": text });
        self.0
            .host
            .request_unslotted(methods::CHANNELS_SEND, params)
            .map(drop)
    }

    /// The next message, waiting for it; `None` once the channel ended and
    /// everything sent before that was read. One thread at a time receives.
    pub fn recv(&self) -> Option<String> {
        lock(&self.0.texts).recv().ok()
    }

    /// Like [`recv`](Self::recv), waiting at most `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<String, RecvTimeoutError> {
        lock(&self.0.texts).recv_timeout(timeout)
    }

    /// Why the channel ended; `None` while it is open.
    pub fn closed(&self) -> Option<ChannelClosed> {
        lock(&self.0.closed).clone()
    }

    /// Ends the channel in both directions, without waiting. Messages already
    /// sent still arrive, here and at the other end, and then
    /// [`recv`](Self::recv) returns `None`.
    pub fn close(&self) {
        self.0.close();
    }
}

impl Shared {
    /// Takes the answer of a request whose caller was cancelled: a channel that
    /// opened all the same belongs to nobody and closes.
    pub(crate) fn abandon(&self, method: &str, answer: Option<&Result<Value, SdkError>>) {
        let Some(Ok(result)) = answer.filter(|_| method == methods::CHANNELS_OPEN) else {
            return;
        };
        if let Some(channel_id) = result["channelID"].as_str() {
            drop(lock(&self.channels).claim(channel_id));
            self.post(methods::CHANNELS_CLOSE, json!({ "channelID": channel_id }));
        }
    }

    /// Sends a host request whose answer nobody waits for.
    fn post(&self, method: &str, params: Value) {
        let id = format!("sdk-{}", self.next_request.fetch_add(1, Ordering::Relaxed));
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }
}

/// Whether `method` belongs to a channel and is routed by the SDK.
pub(crate) fn is_channel_notification(method: &str) -> bool {
    [
        methods::CHANNELS_DID_OPEN,
        methods::CHANNELS_DID_RECEIVE,
        methods::CHANNELS_DID_CLOSE,
        methods::CHANNELS_DID_CHANGE_PEERS,
    ]
    .contains(&method)
}

/// Takes `didReceive` and `didClose` on the thread that reads the host, which
/// keeps the order of the text.
pub(crate) fn route(shared: &Shared, method: &str, params: &Value) {
    let Some(channel_id) = params["channelID"].as_str() else {
        return;
    };
    let mut inboxes = lock(&shared.channels);
    if method == methods::CHANNELS_DID_RECEIVE {
        inboxes.receive(channel_id, params["text"].as_str().unwrap_or_default());
    } else {
        let text = |key: &str| params[key].as_str().unwrap_or_default().to_string();
        let reason = ChannelClosed {
            code: text("code"),
            message: text("message"),
        };
        inboxes.end(channel_id, reason);
    }
}

/// The channel a `didOpen` announces.
pub(crate) fn opened(shared: &Arc<Shared>, params: &Value) -> Option<PluginChannel> {
    Some(PluginChannel::claim(
        Host::new(Arc::clone(shared), Vec::new()),
        params["channelID"].as_str()?,
        params["pluginID"].as_str()?,
        params["point"].as_str()?,
        version(params)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer can be read just before the session ends and claimed after.
    #[test]
    fn a_channel_claimed_after_the_session_ended_is_over() {
        let mut inboxes = Inboxes::default();
        inboxes.receive("channel-1", "early");
        inboxes.end_all();
        for (channel, text) in [("channel-1", Some("early")), ("channel-2", None)] {
            let (texts, closed) = inboxes.claim(channel);
            assert_eq!(texts.try_recv().ok().as_deref(), text);
            assert!(texts.recv().is_err(), "{channel} still waits");
            assert_eq!(lock(&closed).as_ref().unwrap().code(), "sdk.session.closed");
        }
    }
}
