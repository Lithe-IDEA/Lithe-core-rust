package lithe

// Channels to other plugins' backends (plan API-35): ordered text in both
// directions between two plugins that an extension point connects.
//
// Contract: contract/v1/README.md, "Plugin channels".

import (
	"encoding/json"
	"math"
	"strconv"
	"sync"
	"sync/atomic"
	"time"
)

const (
	methodChannelsPeers    = "lithe/host/channels/peers"
	methodChannelsOpen     = "lithe/host/channels/open"
	methodChannelsSend     = "lithe/host/channels/send"
	methodChannelsClose    = "lithe/host/channels/close"
	methodChannelsDidOpen  = "lithe/host/channels/didOpen"
	methodChannelsDidRecv  = "lithe/host/channels/didReceive"
	methodChannelsDidClose = "lithe/host/channels/didClose"
	methodChannelsDidPeers = "lithe/host/channels/didChangePeers"
)

func isChannelNotification(method string) bool {
	switch method {
	case methodChannelsDidOpen, methodChannelsDidRecv, methodChannelsDidClose, methodChannelsDidPeers:
		return true
	}
	return false
}

// ChannelHandler serves a channel another plugin opened; see
// [Backend.OnChannel].
type ChannelHandler func(channel *PluginChannel) error

// ChannelPeer is a plugin at the other side of an extension point.
type ChannelPeer struct {
	PluginID string
	// Version of the point's contract the two plugins share.
	Version uint32
	// Data is the object the peer declares for its extension of the point,
	// or nil. A plugin that offers the point has none.
	Data json.RawMessage
}

// inbox is what the reading goroutine keeps of one channel.
type inbox struct {
	texts   *queue[string]
	claimed bool
	// closed is why the channel ended, nil while it is open.
	closed atomic.Pointer[SdkError]
}

// end records why the channel ended and lets its receiver run out.
func (i *inbox) end(reason *SdkError) {
	i.closed.CompareAndSwap(nil, reason)
	i.texts.close()
}

// inboxes are the session's channels, by ID.
type inboxes struct {
	mu   sync.Mutex
	open map[string]*inbox
	// ended are channels that ended before they were claimed.
	ended map[string]*inbox
	// over is set once the session ended: nothing would end a channel claimed
	// from then on.
	over bool
}

// at is the open channel's inbox. Text can arrive before the goroutine that
// opened the channel has read the answer, so the first use makes it. The
// caller holds mu.
func (b *inboxes) at(channelID string) *inbox {
	entry := b.open[channelID]
	if entry == nil {
		entry = &inbox{texts: newQueue[string]()}
		if b.open == nil {
			b.open, b.ended = map[string]*inbox{}, map[string]*inbox{}
		}
		b.open[channelID] = entry
	}
	return entry
}

func (b *inboxes) receive(channelID, text string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.at(channelID).texts.push(text)
}

func (b *inboxes) end(channelID string, reason *SdkError) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.endLocked(channelID, reason)
}

func (b *inboxes) endLocked(channelID string, reason *SdkError) {
	entry := b.at(channelID)
	entry.end(reason)
	delete(b.open, channelID)
	if !entry.claimed {
		b.ended[channelID] = entry
	}
}

func (b *inboxes) claim(channelID string) *inbox {
	b.mu.Lock()
	defer b.mu.Unlock()
	if entry := b.ended[channelID]; entry != nil {
		delete(b.ended, channelID)
		return entry
	}
	entry := b.at(channelID)
	entry.claimed = true
	if b.over {
		b.endLocked(channelID, closedError())
	}
	return entry
}

// endAll ends every channel with the session.
func (b *inboxes) endAll() {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.over = true
	for channelID := range b.open {
		b.endLocked(channelID, closedError())
	}
}

// Channels is channels to the plugins that an extension point connects this
// one with. It needs pluginExtensions in the manifest.
type Channels struct{ host *Host }

// Peers are the enabled plugins at the other side of point, sorted by plugin
// ID: its extensions for the plugin that offers it, and the plugins that offer
// it for an extension. Their backends need not run.
func (c *Channels) Peers(point string) ([]ChannelPeer, error) {
	result, err := c.host.request(methodChannelsPeers, map[string]any{"point": point})
	if err != nil {
		return nil, err
	}
	list, ok := field(result, "peers").([]any)
	if !ok {
		return nil, invalidResult(methodChannelsPeers)
	}
	peers := make([]ChannelPeer, 0, len(list))
	for _, value := range list {
		pluginID, named := field(value, "pluginID").(string)
		version, versioned := contractVersion(value)
		if !named || !versioned {
			return nil, invalidResult(methodChannelsPeers)
		}
		peer := ChannelPeer{PluginID: pluginID, Version: version}
		if data, ok := field(value, "data").(map[string]any); ok {
			peer.Data = raw(data)
		}
		peers = append(peers, peer)
	}
	return peers, nil
}

// Open opens a channel to the backend of pluginID, which Lithe starts if it
// does not run. It fails with a plugin.channel.* code when the point does not
// connect the two plugins or the backend does not start. The caller closes
// the channel.
func (c *Channels) Open(pluginID, point string) (*PluginChannel, error) {
	result, err := c.host.requestUnslotted(methodChannelsOpen, map[string]any{"pluginID": pluginID, "point": point})
	if err != nil {
		return nil, err
	}
	channelID, named := field(result, "channelID").(string)
	version, versioned := contractVersion(result)
	if !named || !versioned {
		return nil, invalidResult(methodChannelsOpen)
	}
	return c.host.shared.claimChannel(channelID, pluginID, point, version), nil
}

func contractVersion(value any) (uint32, bool) {
	version, ok := unsignedInteger(field(value, "version"))
	return uint32(version), ok && version <= math.MaxUint32
}

// PluginChannel is one open channel to another plugin's backend. Every method
// is safe for concurrent use.
type PluginChannel struct {
	// host is the session's, not the one of the call that opened the channel:
	// a channel outlives it.
	host     *Host
	id       string
	pluginID string
	point    string
	version  uint32
	inbox    *inbox
	closing  atomic.Bool
}

func (s *shared) claimChannel(channelID, pluginID, point string, version uint32) *PluginChannel {
	return &PluginChannel{
		host: &Host{shared: s}, id: channelID, pluginID: pluginID, point: point, version: version,
		inbox: s.channels.claim(channelID),
	}
}

// abandon takes the answer of a request whose caller was cancelled: a channel
// that opened all the same belongs to nobody and closes.
func (s *shared) abandon(method string, answer settled) {
	if channelID, ok := field(answer.value, "channelID").(string); ok && method == methodChannelsOpen {
		s.claimChannel(channelID, "", "", 0).Close()
	}
}

// PluginID is the other plugin.
func (c *PluginChannel) PluginID() string { return c.pluginID }

// Point is the extension point that connects the two plugins.
func (c *PluginChannel) Point() string { return c.point }

// Version is the version of the point's contract the two plugins share.
func (c *PluginChannel) Version() uint32 { return c.version }

// Send sends one message of at most 16 MiB of text. It returns once the other
// backend's input took it, so a receiver that is slow to read slows its sender
// down. Messages arrive whole and in order.
func (c *PluginChannel) Send(text string) error {
	_, err := c.host.requestUnslotted(methodChannelsSend, map[string]any{"channelID": c.id, "text": text})
	return err
}

// Receive is the next message, waiting for it. Once the channel ended and
// everything sent before that was read, it fails with [PluginChannel.Closed].
func (c *PluginChannel) Receive() (string, error) { return c.ReceiveTimeout(0) }

// ReceiveTimeout is like Receive but waits at most timeout, when it is
// positive, and then fails with [ErrRecvTimeout].
func (c *PluginChannel) ReceiveTimeout(timeout time.Duration) (string, error) {
	text, err := c.inbox.texts.pop(timeout)
	if err == ErrSubscriptionDisposed {
		return "", c.Closed()
	}
	return text, err
}

// Closed is why the channel ended, nil while it is open: an [*SdkError] with a
// plugin.channel.* code, plugin.channel.closed when one of the ends closed it,
// or [CodeSessionClosed] when this backend's own session ended.
func (c *PluginChannel) Closed() error {
	if reason := c.inbox.closed.Load(); reason != nil {
		return reason
	}
	return nil
}

// Close ends the channel in both directions, without waiting. Messages already
// sent still arrive, here and at the other end, and then [PluginChannel.Receive]
// fails.
func (c *PluginChannel) Close() {
	if c.closing.Swap(true) || c.Closed() != nil {
		return
	}
	s := c.host.shared
	s.write(map[string]any{
		"jsonrpc": "2.0",
		// Nobody waits for this answer.
		"id":     "sdk-" + strconv.FormatUint(s.nextRequest.Add(1), 10),
		"method": methodChannelsClose,
		"params": map[string]any{"channelID": c.id},
	})
}

// OnChannel serves the channels other plugins open to this one. Each runs
// handler on a goroutine of its own, and closes when the handler returns.
// Without a handler the SDK closes every channel at once.
func (b *Backend) OnChannel(handler ChannelHandler) { b.channelOpened = handler }

// OnChannelPeersChanged runs handler when the plugins at the other side of one
// of this plugin's extension points changed; [Channels.Peers] lists them.
func (b *Backend) OnChannelPeersChanged(handler func(point string) error) { b.peersChanged = handler }

// routeChannelNotification takes a channel's notifications on the reading
// goroutine, which keeps the order of its text.
func (b *Backend) routeChannelNotification(method string, params map[string]any) {
	s := b.shared
	text := func(key string) string {
		value, _ := params[key].(string)
		return value
	}
	channelID := text("channelID")
	switch method {
	case methodChannelsDidRecv:
		s.channels.receive(channelID, text("text"))
	case methodChannelsDidClose:
		s.channels.end(channelID, newSdkError(text("code"), text("message")))
	case methodChannelsDidPeers:
		if handler := b.peersChanged; handler != nil {
			s.notifyHandler(func() error { return handler(text("point")) })
		}
	case methodChannelsDidOpen:
		version, ok := contractVersion(params)
		if channelID == "" || !ok {
			return
		}
		channel := s.claimChannel(channelID, text("pluginID"), text("point"), version)
		handler := b.channelOpened
		if handler == nil {
			s.failed("notification", "channel_unhandled")
			channel.Close()
			return
		}
		s.notifyHandler(func() error {
			defer channel.Close()
			return handler(channel)
		})
	}
}
