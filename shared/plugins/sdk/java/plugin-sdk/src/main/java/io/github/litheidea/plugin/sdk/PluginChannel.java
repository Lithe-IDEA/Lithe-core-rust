package io.github.litheidea.plugin.sdk;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.RejectedExecutionException;

/**
 * One open channel to another plugin's backend: ordered text in both
 * directions between two plugins that an extension point connects (plan
 * API-35). Open one with {@link Host.Channels#open}, or serve those other
 * plugins open with {@link Backend#onChannel}. Every method is safe to call
 * from any thread.
 *
 * <p>Contract: {@code contract/v1/README.md}, "Plugin channels".
 */
public final class PluginChannel {
    /** Why a channel ended. */
    public static final class Closed {
        private final String code;
        private final String message;

        Closed(String code, String message) {
            this.code = code;
            this.message = message;
        }

        /**
         * A {@code plugin.channel.*} code, {@code plugin.channel.closed} when
         * one of the ends closed the channel, or {@code sdk.session.closed}
         * when this backend's own session ended.
         */
        public String code() {
            return code;
        }

        public String message() {
            return message;
        }
    }

    private final Registry registry;
    private final Inbox inbox;
    private final String id;
    private final String pluginId;
    private final String point;
    private final long version;
    private boolean closing;

    private PluginChannel(Registry registry, Inbox inbox, String id, String pluginId, String point, long version) {
        this.registry = registry;
        this.inbox = inbox;
        this.id = id;
        this.pluginId = pluginId;
        this.point = point;
        this.version = version;
    }

    /** The other plugin. */
    public String pluginId() {
        return pluginId;
    }

    /** The extension point that connects the two plugins. */
    public String point() {
        return point;
    }

    /** Version of the point's contract the two plugins share. */
    public long version() {
        return version;
    }

    /**
     * Sends one message of at most 16 MiB of text. The future completes once
     * the other backend's input took it, so waiting for it paces a sender to
     * its receiver. Messages arrive whole and in order.
     */
    public CompletableFuture<Void> send(String text) {
        Map<String, Object> params = channelParams();
        params.put("text", text);
        return registry.transport.request(Protocol.HOST_CHANNELS_SEND, params).thenApply(result -> null);
    }

    /**
     * The next message; null once the channel ended and everything sent before
     * that was read.
     */
    public CompletableFuture<String> receive() {
        return inbox.receive();
    }

    /** Why the channel ended, or null while it is open. */
    public Closed closed() {
        synchronized (inbox) {
            return inbox.closed;
        }
    }

    /**
     * Ends the channel in both directions, without waiting. Messages already
     * sent still arrive, here and at the other end, and then
     * {@link #receive()} answers null.
     */
    public void close() {
        synchronized (inbox) {
            if (closing || inbox.closed != null) {
                return;
            }
            closing = true;
        }
        registry.transport.post(Protocol.HOST_CHANNELS_CLOSE, channelParams());
    }

    private Map<String, Object> channelParams() {
        Map<String, Object> params = new LinkedHashMap<>();
        params.put("channelID", id);
        return params;
    }

    /** The session's wire, as channels use it. */
    interface Transport {
        CompletableFuture<Object> request(String method, Object params);

        /** Sends a request whose answer nobody waits for. */
        void post(String method, Object params);

        /** Runs plugin code off the reader thread. */
        void execute(Runnable task);
    }

    /** What the reader thread keeps of one channel; guarded by itself. */
    private static final class Inbox {
        final Transport transport;
        final ArrayDeque<String> texts = new ArrayDeque<>();
        final ArrayDeque<CompletableFuture<String>> waiting = new ArrayDeque<>();
        Closed closed;
        /** Guarded by the registry. */
        boolean claimed;

        Inbox(Transport transport) {
            this.transport = transport;
        }

        CompletableFuture<String> receive() {
            CompletableFuture<String> next = new CompletableFuture<>();
            synchronized (this) {
                if (texts.isEmpty() && closed == null) {
                    waiting.add(next);
                    return next;
                }
                next.complete(texts.poll());
            }
            return next;
        }

        synchronized void push(String text) {
            CompletableFuture<String> next = waiting.poll();
            if (next == null) {
                texts.add(text);
            } else {
                complete(next, text);
            }
        }

        synchronized void end(Closed reason) {
            closed = reason;
            for (CompletableFuture<String> next : waiting) {
                complete(next, null);
            }
            waiting.clear();
        }

        private void complete(CompletableFuture<String> next, String text) {
            try {
                transport.execute(() -> next.complete(text));
            } catch (RejectedExecutionException ended) {
                next.complete(text);
            }
        }
    }

    /** The session's channels, by ID. */
    static final class Registry {
        private final Transport transport;
        private final Map<String, Inbox> open = new HashMap<>();
        /** Channels that ended before they were claimed. */
        private final Map<String, Inbox> ended = new HashMap<>();
        /** The session ended: nothing would end a channel claimed from now on. */
        private boolean over;

        Registry(Transport transport) {
            this.transport = transport;
        }

        /**
         * The open channel's inbox. Text can arrive before the thread that
         * opened the channel has seen the answer, so the first use makes it.
         */
        private Inbox inbox(String channelId) {
            return open.computeIfAbsent(channelId, id -> new Inbox(transport));
        }

        synchronized void receive(String channelId, String text) {
            inbox(channelId).push(text);
        }

        synchronized void end(String channelId, String code, String message) {
            Inbox inbox = inbox(channelId);
            inbox.end(new Closed(code, message));
            open.remove(channelId);
            if (!inbox.claimed) {
                ended.put(channelId, inbox);
            }
        }

        /** The channel an {@code open} answer or a {@code didOpen} names. */
        synchronized PluginChannel claim(String channelId, String pluginId, String point, long version) {
            Inbox inbox = ended.remove(channelId);
            if (inbox == null) {
                inbox = inbox(channelId);
                inbox.claimed = true;
                if (over) {
                    endWithSession(channelId);
                }
            }
            return new PluginChannel(this, inbox, channelId, pluginId, point, version);
        }

        /** Ends every channel with the session. */
        synchronized void close() {
            over = true;
            List<String> channelIds = new ArrayList<>(open.keySet());
            for (String channelId : channelIds) {
                endWithSession(channelId);
            }
        }

        private void endWithSession(String channelId) {
            end(channelId, "sdk.session.closed", "The session ended.");
        }
    }
}
