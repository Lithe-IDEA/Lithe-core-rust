package io.github.litheidea.plugin.sdk;

import static io.github.litheidea.plugin.sdk.Fixtures.map;
import static io.github.litheidea.plugin.sdk.HostTest.failure;
import static io.github.litheidea.plugin.sdk.HostTest.nextRequest;
import static io.github.litheidea.plugin.sdk.HostTest.session;
import static io.github.litheidea.plugin.sdk.HostTest.value;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

/** Channels to other plugins; mirrors {@code sdk/node/test/channels.test.mjs}. */
@Timeout(value = 30, unit = TimeUnit.SECONDS)
class ChannelsTest {
    private static final String THEMES = "dev.lithe.fixture.chartthemes";
    private static final String POINT = "charts.themes";

    private TestHost host;

    /** A channel the backend opened, with the text "early" right behind the answer. */
    private PluginChannel opened() {
        Backend backend = Backend.create(null, null);
        host = session(backend);
        CompletableFuture<PluginChannel> opening = backend.host().channels().open(THEMES, POINT);
        Map<String, Object> request = nextRequest(host, Protocol.HOST_CHANNELS_OPEN);
        assertEquals(map("pluginID", THEMES, "point", POINT), request.get("params"));
        host.send(map("id", request.get("id"), "result", map("channelID", "channel-1", "version", 2L)));
        receive("channel-1", "early");
        return value(opening);
    }

    private void receive(String channelId, String text) {
        host.notify(Protocol.HOST_CHANNELS_DID_RECEIVE, map("channelID", channelId, "text", text));
    }

    private void end(String channelId, String code) {
        host.notify(Protocol.HOST_CHANNELS_DID_CLOSE, map("channelID", channelId, "code", code, "message", "It ended."));
    }

    private void announce(String channelId) {
        host.notify(Protocol.HOST_CHANNELS_DID_OPEN,
                map("channelID", channelId, "pluginID", THEMES, "point", POINT, "version", 1L));
    }

    private long closes() {
        return host.messages().stream().filter(message -> Protocol.HOST_CHANNELS_CLOSE.equals(message.get("method"))).count();
    }

    @Test
    void anOpenedChannelSendsAndReceivesInOrder() {
        PluginChannel channel = opened();
        assertEquals(THEMES, channel.pluginId());
        assertEquals(POINT, channel.point());
        assertEquals(2, channel.version());
        assertNull(channel.closed());
        receive("channel-1", "second");
        assertEquals("early", value(channel.receive()));
        assertEquals("second", value(channel.receive()));

        CompletableFuture<Void> sending = channel.send("hello");
        Map<String, Object> request = nextRequest(host, Protocol.HOST_CHANNELS_SEND);
        assertEquals(map("channelID", "channel-1", "text", "hello"), request.get("params"));
        host.send(map("id", request.get("id"), "result", null));
        value(sending);
        host.close();
    }

    @Test
    void everythingSentBeforeTheEndIsReadFirst() {
        PluginChannel channel = opened();
        receive("channel-1", "last");
        end("channel-1", "plugin.channel.peerUnavailable");
        assertEquals("early", value(channel.receive()));
        assertEquals("last", value(channel.receive()));
        assertNull(value(channel.receive()));
        assertEquals("plugin.channel.peerUnavailable", channel.closed().code());
        assertEquals("It ended.", channel.closed().message());
        // It is over, so closing it asks for nothing.
        channel.close();
        host.close();
        assertEquals(0, closes());
    }

    @Test
    void closingAChannelAsksOnceAndItsEndStillArrives() {
        PluginChannel channel = opened();
        assertEquals("early", value(channel.receive()));
        CompletableFuture<String> next = channel.receive();
        channel.close();
        channel.close();
        assertEquals(map("channelID", "channel-1"), nextRequest(host, Protocol.HOST_CHANNELS_CLOSE).get("params"));
        end("channel-1", "plugin.channel.closed");
        assertNull(value(next));
        assertEquals("plugin.channel.closed", channel.closed().code());
        host.close();
        assertEquals(1, closes());
    }

    @Test
    void theEndOfTheSessionEndsItsChannels() {
        PluginChannel channel = opened();
        assertEquals("early", value(channel.receive()));
        CompletableFuture<String> next = channel.receive();
        host.close();
        assertNull(value(next));
        assertEquals("sdk.session.closed", channel.closed().code());
    }

    @Test
    void aChannelThatOpensAfterItsCallerGaveUpIsClosed() {
        CompletableFuture<CompletableFuture<PluginChannel>> started = new CompletableFuture<>();
        CompletableFuture<Void> release = new CompletableFuture<>();
        Backend backend = Backend.create(null, null).function("themes.connect", (arguments, context) -> {
            started.complete(context.host().channels().open(THEMES, POINT));
            release.join();
            return null;
        });
        host = session(backend);
        host.requestAsync(Protocol.FUNCTION_INVOKE,
                map("functionID", "themes.connect", "operationID", "1", "params", map()), 40L);
        Map<String, Object> request = nextRequest(host, Protocol.HOST_CHANNELS_OPEN);
        // The call ends, and with it what it asked for.
        release.complete(null);
        assertTrue(failure(value(started)) instanceof CancelledException);
        host.waitFor(message -> Protocol.CANCEL_REQUEST.equals(message.get("method")), Protocol.CANCEL_REQUEST);
        // Lithe had connected it before it read the cancellation.
        host.send(map("id", request.get("id"), "result", map("channelID", "channel-1", "version", 2L)));
        assertEquals(map("channelID", "channel-1"), nextRequest(host, Protocol.HOST_CHANNELS_CLOSE).get("params"));
        host.close();
    }

    @Test
    void aChannelAnotherPluginOpensReachesTheHandlerAndClosesWithIt() {
        CompletableFuture<List<Object>> seen = new CompletableFuture<>();
        CompletableFuture<Void> release = new CompletableFuture<>();
        Backend backend = Backend.create(null, null).onChannel(channel -> {
            seen.complete(Arrays.asList(channel.pluginId(), channel.version(), channel.receive().join()));
            release.join();
        });
        host = session(backend);
        announce("channel-7");
        receive("channel-7", "hello");
        assertEquals(Arrays.<Object>asList(THEMES, 1L, "hello"), value(seen));
        assertEquals(0, closes());
        release.complete(null);
        assertEquals(map("channelID", "channel-7"), nextRequest(host, Protocol.HOST_CHANNELS_CLOSE).get("params"));
        host.close();
    }

    @Test
    void withoutAHandlerAChannelIsClosed() {
        host = session(Backend.create(null, null));
        announce("channel-7");
        nextRequest(host, Protocol.HOST_CHANNELS_CLOSE);
        host.waitFor(message -> String.valueOf(message.get("params")).contains("channel_unhandled"), "the log");
        host.close();
    }

    @Test
    void peersAreListedWithTheirDataAndChangesAnnounced() {
        CompletableFuture<String> changed = new CompletableFuture<>();
        Backend backend = Backend.create(null, null).onChannelPeersChanged(changed::complete);
        host = session(backend);
        CompletableFuture<List<Host.ChannelPeer>> listing = backend.host().channels().peers(POINT);
        Map<String, Object> request = nextRequest(host, Protocol.HOST_CHANNELS_PEERS);
        assertEquals(map("point", POINT), request.get("params"));
        host.send(map("id", request.get("id"), "result", map("peers", Arrays.asList(
                map("pluginID", THEMES, "version", 2L, "data", map("title", "Nord")),
                map("pluginID", "dev.lithe.fixture.plain", "version", 1L)))));
        List<Host.ChannelPeer> peers = value(listing);
        assertEquals(2, peers.size());
        assertEquals(THEMES, peers.get(0).pluginId());
        assertEquals(2, peers.get(0).version());
        assertEquals(map("title", "Nord"), peers.get(0).data());
        assertNull(peers.get(1).data());
        host.notify(Protocol.HOST_CHANNELS_DID_CHANGE_PEERS, map("point", POINT));
        assertEquals(POINT, value(changed));
        host.close();
    }

    @Test
    void aRefusedChannelKeepsItsCode() {
        Backend backend = Backend.create(null, null);
        host = session(backend);
        Set<Object> taken = new HashSet<>();
        for (Map<String, Object> testCase : HostTest.cases("channelErrors")) {
            String name = (String) testCase.get("name");
            CompletableFuture<PluginChannel> opening = backend.host().channels().open(THEMES, POINT);
            Object id = nextRequest(host, Protocol.HOST_CHANNELS_OPEN, taken).get("id");
            // The number alone names the code.
            host.send(map("id", id, "error", map("code", testCase.get("rpcCode"), "message", "Refused.")));
            assertEquals(testCase.get("code"), ((HostError) failure(opening)).code(), name);
        }
        host.close();
    }

    @Test
    void channelNotificationsAreTheSdks() {
        for (String event : Arrays.asList("didOpen", "didReceive", "didClose", "didChangePeers")) {
            PluginSdkError error = assertThrows(PluginSdkError.class,
                    () -> Backend.create(null, null).onHostNotification("lithe/host/channels/" + event, params -> { }));
            assertEquals("sdk.method.reserved", error.code(), event);
        }
    }
}
