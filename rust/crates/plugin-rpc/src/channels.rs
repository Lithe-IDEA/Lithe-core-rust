//! Names and bounds of the channels between two plugins' backends (plan
//! API-35): ordered text both ways, carried by Core's relay.

/// Host service of the channel methods. Like `functions`, the grant comes from
/// the manifest, not from a permission: a plugin with `pluginExtensions` has
/// it, and Core checks both plugins' declarations when a channel opens.
pub const HOST_SERVICE_CHANNELS: &str = "channels";

/// Lists the enabled plugins at the other side of an extension point.
pub const CHANNELS_PEERS: &str = "lithe/host/channels/peers";
/// Opens a channel to one of them; answers its ID.
pub const CHANNELS_OPEN: &str = "lithe/host/channels/open";
/// Sends text; answered once the other backend's input took it.
pub const CHANNELS_SEND: &str = "lithe/host/channels/send";
/// Ends a channel in both directions.
pub const CHANNELS_CLOSE: &str = "lithe/host/channels/close";

/// Another plugin opened a channel to this backend.
pub const CHANNELS_DID_OPEN: &str = "lithe/host/channels/didOpen";
/// Text from the other end, in the order it was sent.
pub const CHANNELS_DID_RECEIVE: &str = "lithe/host/channels/didReceive";
/// The channel ended. Both ends receive it, as the last message about the
/// channel.
pub const CHANNELS_DID_CLOSE: &str = "lithe/host/channels/didClose";
/// The plugins at the other side of an extension point changed.
pub const CHANNELS_DID_CHANGE_PEERS: &str = "lithe/host/channels/didChangePeers";

/// Most UTF-8 bytes of one message's text. One message can carry an image as
/// base64, like one line of an agent write.
pub const MAX_CHANNEL_MESSAGE_BYTES: usize = 16 << 20;

/// Bound of one serialized `send` request: the text with room for its JSON
/// escapes, which can double a text that is JSON itself.
pub(crate) const MAX_CHANNEL_SEND_REQUEST_BYTES: usize = 2 * MAX_CHANNEL_MESSAGE_BYTES;

/// Longest channel ID a backend may name.
pub(crate) const MAX_CHANNEL_ID_BYTES: usize = 64;
