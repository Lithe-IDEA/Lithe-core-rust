package lithe_test

// Channels to other plugins against a scripted host; mirrors the Rust SDK's
// tests/channels.rs.

import (
	"encoding/json"
	"errors"
	"testing"
	"time"

	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
)

const (
	themes      = "dev.lithe.fixture.chartthemes"
	themesPoint = "charts.themes"
)

func (h *testHost) receive(channel, text string) {
	h.t.Helper()
	h.notify("lithe/host/channels/didReceive", map[string]any{"channelID": channel, "text": text})
}

func (h *testHost) end(channel, code string) {
	h.t.Helper()
	h.notify("lithe/host/channels/didClose", map[string]any{"channelID": channel, "code": code, "message": "It ended."})
}

func (h *testHost) announce(channel string) {
	h.t.Helper()
	h.notify("lithe/host/channels/didOpen", map[string]any{
		"channelID": channel, "pluginID": themes, "point": themesPoint, "version": 1,
	})
}

// openChannel is a session and one channel its backend opened, with the text
// "early" right behind the answer.
func openChannel(t *testing.T) (*session, *lithe.PluginChannel) {
	t.Helper()
	backend := lithe.NewBackend("test-backend")
	channels := backend.Handle().Host().Channels()
	s := startSession(t, backend, []any{0})
	opening := background(func() (*lithe.PluginChannel, error) { return channels.Open(themes, themesPoint) })
	request := s.take("lithe/host/channels/open")
	eq(t, request["params"], `{"pluginID": "dev.lithe.fixture.chartthemes", "point": "charts.themes"}`)
	s.reply(request, map[string]any{"channelID": "channel-1", "version": 2})
	s.receive("channel-1", "early")
	opened := done(t, opening)
	must(t, opened.err)
	return s, opened.value
}

func expectText(t *testing.T, channel *lithe.PluginChannel, want string) {
	t.Helper()
	if text, err := channel.ReceiveTimeout(wait); err != nil || text != want {
		t.Fatalf("received %q, %v; want %q", text, err, want)
	}
}

func expectEnd(t *testing.T, channel *lithe.PluginChannel, want string) {
	t.Helper()
	if _, err := channel.ReceiveTimeout(wait); code(err) != want {
		t.Fatalf("ended with %v, want %s", err, want)
	}
	if code(channel.Closed()) != want {
		t.Errorf("closed = %v, want %s", channel.Closed(), want)
	}
}

func TestAnOpenedChannelSendsAndReceivesInOrder(t *testing.T) {
	s, channel := openChannel(t)
	if channel.PluginID() != themes || channel.Point() != themesPoint || channel.Version() != 2 {
		t.Errorf("channel = %s, %s, %d", channel.PluginID(), channel.Point(), channel.Version())
	}
	if channel.Closed() != nil {
		t.Errorf("an open channel is closed: %v", channel.Closed())
	}
	s.receive("channel-1", "second")
	expectText(t, channel, "early")
	expectText(t, channel, "second")
	if _, err := channel.ReceiveTimeout(time.Millisecond); err != lithe.ErrRecvTimeout {
		t.Errorf("an idle channel received %v", err)
	}

	sending := background(func() (any, error) { return nil, channel.Send("hello") })
	request := s.take("lithe/host/channels/send")
	eq(t, request["params"], `{"channelID": "channel-1", "text": "hello"}`)
	s.reply(request, nil)
	must(t, done(t, sending).err)
}

func TestEverythingSentBeforeTheEndIsReadFirst(t *testing.T) {
	s, channel := openChannel(t)
	s.receive("channel-1", "last")
	s.end("channel-1", "plugin.channel.peerUnavailable")
	expectText(t, channel, "early")
	expectText(t, channel, "last")
	expectEnd(t, channel, "plugin.channel.peerUnavailable")
	// It is over, so closing it asks for nothing.
	channel.Close()
	s.assertQuiet()
}

func TestClosingAChannelAsksOnceAndTheEndStillArrives(t *testing.T) {
	s, channel := openChannel(t)
	channel.Close()
	channel.Close()
	request := s.take("lithe/host/channels/close")
	eq(t, request["params"], `{"channelID": "channel-1"}`)
	s.reply(request, nil)
	s.assertQuiet()
	s.end("channel-1", "plugin.channel.closed")
	expectText(t, channel, "early")
	expectEnd(t, channel, "plugin.channel.closed")
}

func TestTheEndOfTheSessionEndsItsChannels(t *testing.T) {
	s, channel := openChannel(t)
	s.close()
	expectText(t, channel, "early")
	expectEnd(t, channel, lithe.CodeSessionClosed)
}

func TestAChannelThatOpensAfterItsCallerGaveUpIsClosed(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	cancellation := lithe.NewCancellation()
	channels := backend.Handle().Host().WithCancellation(cancellation).Channels()
	s := startSession(t, backend, []any{0})
	opening := background(func() (*lithe.PluginChannel, error) { return channels.Open(themes, themesPoint) })
	request := s.take("lithe/host/channels/open")
	cancellation.Cancel()
	if err := done(t, opening).err; code(err) != lithe.CodeCallCancelled {
		t.Errorf("open failed with %v", err)
	}
	cancel := s.takeWhere(func(frame map[string]any) bool { return frame["method"] == "$/cancelRequest" })
	if at(cancel, "params", "id") != request["id"] {
		t.Errorf("cancelled %s", encode(t, cancel))
	}
	// Lithe had connected it before it read the cancellation.
	s.reply(request, map[string]any{"channelID": "channel-1", "version": 2})
	eq(t, s.take("lithe/host/channels/close")["params"], `{"channelID": "channel-1"}`)
}

func TestAChannelAnotherPluginOpensReachesTheHandler(t *testing.T) {
	seen := make(chan string, 1)
	backend := lithe.NewBackend("test-backend")
	backend.OnChannel(func(channel *lithe.PluginChannel) error {
		text, err := channel.Receive()
		seen <- channel.PluginID() + " " + text
		return errors.Join(err, errors.New("the handler ends"))
	})
	s := startSession(t, backend, []any{0})
	s.announce("channel-7")
	s.receive("channel-7", "hello")
	if got := within(t, seen); got != themes+" hello" {
		t.Errorf("the handler saw %q", got)
	}
	// The handler has returned, which closes its channel.
	request := s.take("lithe/host/channels/close")
	eq(t, request["params"], `{"channelID": "channel-7"}`)
}

func TestWithoutAHandlerAChannelIsClosed(t *testing.T) {
	s := startSession(t, lithe.NewBackend("test-backend"), []any{0})
	s.announce("channel-7")
	s.take("lithe/host/channels/close")
	if logged := s.sent("lithe/log"); len(logged) != 1 || at(logged[0], "params", "code") != "channel_unhandled" {
		t.Errorf("logged %s", encode(t, logged))
	}
}

func TestPeersAreListedWithTheirDataAndChangesAnnounced(t *testing.T) {
	changed := make(chan string, 1)
	backend := lithe.NewBackend("test-backend")
	backend.OnChannelPeersChanged(func(point string) error {
		changed <- point
		return nil
	})
	channels := backend.Handle().Host().Channels()
	s := startSession(t, backend, []any{0})
	listing := background(func() ([]lithe.ChannelPeer, error) { return channels.Peers(themesPoint) })
	request := s.take("lithe/host/channels/peers")
	eq(t, request["params"], `{"point": "charts.themes"}`)
	s.reply(request, j(t, `{"peers": [
		{"pluginID": "dev.lithe.fixture.chartthemes", "version": 2, "data": {"title": "Nord"}},
		{"pluginID": "dev.lithe.fixture.plain", "version": 1}
	]}`))
	listed := done(t, listing)
	must(t, listed.err)
	if len(listed.value) != 2 || listed.value[0].PluginID != themes || listed.value[0].Version != 2 || listed.value[1].Data != nil {
		t.Fatalf("peers = %+v", listed.value)
	}
	eq(t, decode(listed.value[0].Data), `{"title": "Nord"}`)

	s.notify("lithe/host/channels/didChangePeers", map[string]any{"point": themesPoint})
	if point := within(t, changed); point != themesPoint {
		t.Errorf("changed = %q", point)
	}
}

func TestARefusedChannelKeepsItsCode(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	channels := backend.Handle().Host().Channels()
	s := startSession(t, backend, []any{0})
	for _, c := range cases(t, fixture(t), "channelErrors") {
		opening := background(func() (*lithe.PluginChannel, error) { return channels.Open(themes, themesPoint) })
		// The number alone names the code.
		s.refuse(s.take("lithe/host/channels/open"), map[string]any{"code": c["rpcCode"], "message": "Refused."})
		if err := done(t, opening).err; code(err) != c["code"] {
			t.Errorf("%s: %v", c["name"], err)
		}
	}
}

func TestChannelNotificationsAreTheSDKs(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	for _, method := range []string{"didOpen", "didReceive", "didClose", "didChangePeers"} {
		err := backend.OnHostNotification("lithe/host/channels/"+method, func(json.RawMessage) error { return nil })
		if code(err) != "sdk.method.reserved" {
			t.Errorf("%s: %v", method, err)
		}
	}
}
