package io.github.litheidea.plugin.sdk;

import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.Base64;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.Supplier;

/**
 * The plugin backend session: one process the host starts from the plugin's
 * manifest and talks to over stdio with the LSP base protocol.
 *
 * <p>The SDK owns everything Lithe manages uniformly -- the lifecycle, protocol
 * negotiation, cancellation, error codes, and the {@code lithe/*} namespace --
 * and leaves the plugin free to decide what its handlers do. Declare handlers,
 * then call {@link #listen()}. Handlers run on their own threads, so several
 * calls can be in flight at once; shared plugin state needs its own locking.
 *
 * <p>Host services ({@code lithe/host/*}) are in {@link #host()}, or a
 * handler's {@link CallContext#host()}.
 *
 * <p>Contract: {@code contract/v1/README.md} ("Build providers"
 * and "Plugin functions"). Behaviour and error codes match the Node.js SDK.
 */
public final class Backend {
    /** Answers a typed build request or a plugin function. */
    @FunctionalInterface
    public interface Handler {
        Object handle(Map<String, Object> params, CallContext context) throws Exception;
    }

    /** Answers one call to a view function; null means nothing changed. */
    @FunctionalInterface
    public interface ViewHandler {
        ViewResult handle(ViewEvent event, CallContext context) throws Exception;
    }

    /** Answers an independently negotiated shortcut import request. */
    @FunctionalInterface
    public interface KeymapImportHandler {
        Object handle(KeymapSnapshot snapshot, CallContext context) throws Exception;
    }

    /** One file within the user's selected source; its path is a relative label. */
    public static final class KeymapSourceFile {
        private final String id;
        private final String path;
        private final long byteCount;
        KeymapSourceFile(String id, String path, long byteCount) { this.id = id; this.path = path; this.byteCount = byteCount; }
        public String id() { return id; }
        public String path() { return path; }
        public long byteCount() { return byteCount; }
    }

    /** Opaque selected source scoped to one import and backend session. */
    public static final class KeymapSnapshot {
        private final String providerId;
        private final String snapshotId;
        private final Host host;
        KeymapSnapshot(String providerId, String snapshotId, Host host) {
            this.providerId = providerId; this.snapshotId = snapshotId; this.host = host;
        }
        public String providerId() { return providerId; }
        public String snapshotId() { return snapshotId; }
        private Map<String, Object> scope() {
            Map<String, Object> result = singleton("providerID", providerId);
            result.put("snapshotID", snapshotId);
            return result;
        }
        public CompletableFuture<List<KeymapSourceFile>> listInputs() {
            return host.request("lithe/host/keymapImport/listInputs", scope()).thenApply(raw -> {
                Object files = raw instanceof Map ? ((Map<?, ?>) raw).get("files") : null;
                if (!(files instanceof List) || ((List<?>) files).size() > 128) throw invalidKeymapResponse();
                List<KeymapSourceFile> result = new ArrayList<>();
                for (Object item : (List<?>) files) {
                    if (!(item instanceof Map)) throw invalidKeymapResponse();
                    Map<?, ?> file = (Map<?, ?>) item;
                    Object id = file.get("id"), path = file.get("path"), count = file.get("byteCount");
                    if (!(id instanceof String) || !validSnapshotToken((String) id) || !(path instanceof String)
                            || ((String) path).isEmpty() || ((String) path).getBytes(StandardCharsets.UTF_8).length > 4096
                            || !(count instanceof Number) || ((Number) count).doubleValue() != ((Number) count).longValue()
                            || ((Number) count).longValue() < 0 || ((Number) count).longValue() > 1048576) throw invalidKeymapResponse();
                    result.add(new KeymapSourceFile((String) id, (String) path, ((Number) count).longValue()));
                }
                return result;
            });
        }
        public CompletableFuture<byte[]> readChunk(String fileId, long offset, int maximumBytes) {
            if (!validSnapshotToken(fileId) || offset < 0 || offset > 1048576 || maximumBytes < 1 || maximumBytes > 131072) {
                throw invalidKeymapResponse();
            }
            Map<String, Object> params = scope();
            params.put("fileID", fileId); params.put("offset", offset); params.put("maximumBytes", maximumBytes);
            return host.request("lithe/host/keymapImport/readChunk", params).thenApply(raw -> {
                Object encoded = raw instanceof Map ? ((Map<?, ?>) raw).get("data") : null;
                if (!(encoded instanceof String) || ((String) encoded).length() > 174764) throw invalidKeymapResponse();
                final byte[] bytes;
                try { bytes = Base64.getDecoder().decode((String) encoded); }
                catch (IllegalArgumentException error) { throw invalidKeymapResponse(); }
                if (bytes.length > maximumBytes || !Base64.getEncoder().encodeToString(bytes).equals(encoded)) throw invalidKeymapResponse();
                return bytes;
            });
        }
    }

    /** Answers a standard LSP request, for a backend that is also a language server. */
    @FunctionalInterface
    public interface RequestHandler {
        Object handle(Object params, CallContext context) throws Exception;
    }

    /** Handles a standard LSP notification. */
    @FunctionalInterface
    public interface NotificationHandler {
        void handle(Object params) throws Exception;
    }

    /**
     * Handles {@code lithe/host/commands/didRun} for one of the plugin's
     * commands. {@code workspaceContext} is the {@code { contextID, generation }}
     * of the window the command ran in, or null.
     */
    @FunctionalInterface
    public interface CommandHandler {
        void handle(String commandId, Map<String, Object> workspaceContext) throws Exception;
    }

    /**
     * Makes the translation of a native agent session Core started. A failure
     * or null leaves the session without a handler: its turns end as failed.
     */
    @FunctionalInterface
    public interface AgentSessionStarter {
        AgentSession start(AgentSessionStart start, AgentSessionHandle session) throws Exception;
    }

    /** Serves a channel another plugin opened, on a thread of its own. */
    @FunctionalInterface
    public interface ChannelHandler {
        void handle(PluginChannel channel) throws Exception;
    }

    /** Learns that the plugins at the other side of an extension point changed. */
    @FunctionalInterface
    public interface ChannelPeersHandler {
        void handle(String point) throws Exception;
    }

    /** Runs before the {@code initialize} answer. */
    @FunctionalInterface
    public interface InitializeHook {
        void run(Map<String, Object> params, Negotiated negotiated) throws Exception;
    }

    /** Runs once after the initialize answer and buffered diagnostics. */
    @FunctionalInterface
    public interface ReadyHook {
        void run() throws Exception;
    }

    /** Runs on {@code shutdown}, after running calls were cancelled. */
    @FunctionalInterface
    public interface ShutdownHook {
        void run() throws Exception;
    }

    /** Protocols the host agreed to in {@code initialize}. */
    public static final class Negotiated {
        static final Negotiated NONE = new Negotiated(false, false);

        private final boolean functions;
        private final boolean build;

        Negotiated(boolean functions, boolean build) {
            this.functions = functions;
            this.build = build;
        }

        /**
         * Whether the host negotiated plugin functions ({@code litheFunctions}),
         * which also carry the host services, the workspace contexts, the host
         * notifications, and the calls to other plugins' functions.
         */
        public boolean functions() {
            return functions;
        }

        /** Whether the host negotiated typed build requests and this backend declared a build handler. */
        public boolean build() {
            return build;
        }
    }

    private enum Phase { IDLE, LISTENING, INITIALIZING, READY, SHUTTING_DOWN, EXITED }

    /** The {@code version} every build result document carries. */
    private static final long BUILD_DOCUMENT_VERSION = 0;

    /** Canonical result format of each typed build request. */
    private static final Map<String, String> BUILD_FORMATS;

    static {
        Map<String, String> formats = new HashMap<>();
        formats.put(Protocol.BUILD_MODEL, "litheBuildModel");
        formats.put(Protocol.BUILD_DEPENDENCIES, "litheDependencies");
        formats.put(Protocol.BUILD_DISCOVER_TESTS, "litheTestDiscovery");
        formats.put(Protocol.BUILD_RUN_ENTRYPOINTS, "litheRunEntrypoints");
        BUILD_FORMATS = Collections.unmodifiableMap(formats);
    }

    /** Notifications of channels to other plugins, which the SDK routes. */
    private static final Set<String> CHANNEL_NOTIFICATIONS = Collections.unmodifiableSet(new TreeSet<>(Arrays.asList(
            Protocol.HOST_CHANNELS_DID_OPEN, Protocol.HOST_CHANNELS_DID_RECEIVE,
            Protocol.HOST_CHANNELS_DID_CLOSE, Protocol.HOST_CHANNELS_DID_CHANGE_PEERS)));

    private volatile boolean logging;
    /** The negotiated build protocol version, the newest the host offered; -1 before. */
    private volatile int buildVersion = -1;
    private boolean loggingReady;
    private final List<Map<String, Object>> earlyDiagnostics = new ArrayList<>();
    private final java.util.Set<String> quietSuccess = new java.util.HashSet<>();
    private final String name;
    private final String version;
    private final Map<String, Object> capabilities;
    private final Object lock = new Object();
    private final Object writeLock = new Object();
    private final Map<String, Handler> functions = new HashMap<>();
    private final Map<String, KeymapImportHandler> keymapProviders = new HashMap<>();
    private final Set<String> selectedKeymapProviders = new TreeSet<>();
    private final Map<String, Handler> buildHandlers = new HashMap<>();
    private final Map<String, RequestHandler> requestHandlers = new HashMap<>();
    private final Map<String, NotificationHandler> notificationHandlers = new HashMap<>();
    private final Map<String, CommandHandler> commandHandlers = new HashMap<>();
    private final Map<String, NotificationHandler> hostNotificationHandlers = new HashMap<>();
    private final AgentSessions agentSessions = new AgentSessions(this);
    private volatile ChannelHandler channelHandler;
    private volatile ChannelPeersHandler peersHandler;
    private NotificationHandler contextsHandler;
    private final List<ReadyHook> readyHooks = new ArrayList<>();
    private final List<InitializeHook> initializeHooks = new ArrayList<>();
    private final List<ShutdownHook> shutdownHooks = new ArrayList<>();
    /** Host requests being handled, by JSON-RPC ID. */
    private final Map<String, Call> incoming = new HashMap<>();
    /** Requests this backend sent to the host, by JSON-RPC ID. */
    private final Map<String, Pending> outgoing = new HashMap<>();
    private final AtomicInteger nextRequestId = new AtomicInteger(1);
    private final ExecutorService executor = Executors.newCachedThreadPool(new ThreadNamer());
    private final HostChannel channel = new HostChannel(new Wire());
    private final Host host = new Host(channel, Collections.<Cancellation>emptyList(), null);
    /** Serializes register/unregister so the host sees them in call order. */
    private CompletableFuture<Void> registrations = CompletableFuture.completedFuture(null);
    private volatile Phase phase = Phase.IDLE;
    private volatile Negotiated negotiated = Negotiated.NONE;
    private volatile Map<String, Object> initializeParams;
    private volatile String locale;
    private volatile OutputStream output;
    private volatile PrintStream errorOutput = System.err;
    private int exitCode = 1;

    private Backend(String name, String version, Map<String, Object> capabilities) {
        Object experimental = capabilities.get("experimental");
        if (experimental instanceof Map
                && (((Map<?, ?>) experimental).containsKey("litheBuild")
                        || ((Map<?, ?>) experimental).containsKey("litheFunctions")
                        || ((Map<?, ?>) experimental).containsKey("litheKeymapImport")
                        || ((Map<?, ?>) experimental).containsKey("litheLogging"))) {
            throw new PluginSdkError("sdk.capabilities.reserved",
                    "litheBuild, litheFunctions, litheKeymapImport and litheLogging are negotiated by the SDK; declare handlers instead.");
        }
        this.name = name == null ? "lithe-plugin-backend" : name;
        this.version = version;
        this.capabilities = new LinkedHashMap<>(capabilities);
    }

    /**
     * Creates a backend.
     *
     * @param name reported as {@code serverInfo.name} and used as the log prefix
     * @param version reported as {@code serverInfo.version}; may be null
     */
    public static Backend create(String name, String version) {
        return new Backend(name, version, Collections.<String, Object>emptyMap());
    }

    /**
     * Creates a backend that also declares standard LSP server capabilities.
     * {@code experimental.litheBuild} and {@code experimental.litheFunctions}
     * are negotiated by the SDK and cannot be set here.
     */
    public static Backend create(String name, String version, Map<String, Object> capabilities) {
        return new Backend(name, version, capabilities == null ? Collections.<String, Object>emptyMap() : capabilities);
    }

    /** Protocols the host agreed to in {@code initialize}; both false before it. */
    public Negotiated negotiated() {
        return negotiated;
    }

    /**
     * Host services, usable once the session is ready. Prefer a handler's {@link CallContext#host()}, whose
     * requests end with the call; this one belongs to no call, so its calls to
     * other plugins name no parent call unless the call says one.
     */
    public Host host() {
        return host;
    }

    /** The host's {@code initialize} params, or null before it arrives. */
    public Map<String, Object> initializeParams() {
        return initializeParams;
    }

    /**
     * The host's UI language from the completed {@code initialize} request,
     * or null before initialization commits, when omitted, or after exit.
     */
    public String locale() {
        return locale;
    }

    /** IDs of the functions this backend currently serves, sorted. */
    public List<String> functionIds() {
        synchronized (lock) {
            List<String> ids = new ArrayList<>(functions.keySet());
            Collections.sort(ids);
            return ids;
        }
    }

    /** Answers {@code lithe/build/model} with a {@code litheBuildModel} document. */
    public Backend onModel(Handler handler) {
        return declareBuild(Protocol.BUILD_MODEL, handler);
    }

    /** Answers {@code lithe/build/dependencies} with a {@code litheDependencies} document. */
    public Backend onDependencies(Handler handler) {
        return declareBuild(Protocol.BUILD_DEPENDENCIES, handler);
    }

    /** Executes a bounded provider task. */
    public Backend onExecute(Handler handler) {
        return declareBuild(Protocol.BUILD_EXECUTE, handler);
    }

    /** Runs exact test selectors. */
    public Backend onTest(Handler handler) {
        return declareBuild(Protocol.BUILD_TEST, handler);
    }

    /** Returns the upstream engine's runnable test selectors, with the format stamped. */
    public Backend onDiscoverTests(Handler handler) {
        return declareBuild(Protocol.BUILD_DISCOVER_TESTS, handler);
    }

    /** Prepares native executable target facts. */
    public Backend onPrepareDebug(Handler handler) {
        return declareBuild(Protocol.BUILD_PREPARE_DEBUG, handler);
    }

    /**
     * Prepares a portable launch. A run editor labels existing options.
     * Copy its named environment fields from {@code launchOptions.environment}
     * to the application's environment without logging their values.
     */
    public Backend onPrepareRun(Handler handler) {
        return declareBuild(Protocol.BUILD_PREPARE_RUN, handler);
    }

    /**
     * Names the entrypoints of one source file that an entrypoint run starts
     * ({@code buildProviders} 1), with the format stamped.
     */
    public Backend onRunEntrypoints(Handler handler) {
        return declareBuild(Protocol.BUILD_RUN_ENTRYPOINTS, handler);
    }

    /**
     * Declares a plugin function offered from the start, in the {@code initialize}
     * answer. To add one later, use {@link #registerFunction}.
     *
     * @param id dot-separated lowerCamelCase segments, such as {@code snapshot.refresh}
     */
    public Backend function(String id, Handler handler) {
        synchronized (lock) {
            if (!beforeAnswer()) {
                throw new PluginSdkError("sdk.function.lateDeclaration",
                        "After initialize, add functions with registerFunction().");
            }
            checkNewFunction(id, handler);
            functions.put(id, handler);
        }
        return this;
    }

    /**
     * Declares the view function a tool window or settings region names in
     * {@code view.function}: a plugin function whose params are a
     * {@link ViewEvent}. The SDK answers the handler's {@link ViewResult}, and
     * {@code {}} when it returns null. Params that are not a view event fail
     * the call before the handler runs.
     */
    public Backend view(String id, ViewHandler handler) {
        Handler answer = handler == null ? null : (params, context) -> {
            ViewResult result = handler.handle(ViewEvent.parse(params), context);
            return (result == null ? ViewResult.unchanged() : result).toJson();
        };
        return function(id, answer);
    }

    /** Declares a shortcut import provider before initialization. */
    public Backend keymapImportProvider(String id, KeymapImportHandler handler) {
        synchronized (lock) {
            if (!beforeAnswer() || !validKeymapProvider(id) || handler == null
                    || keymapProviders.containsKey(id) || keymapProviders.size() >= 8) {
                throw new PluginSdkError("sdk.keymap.invalidRegistration", "Invalid or duplicate shortcut import provider.");
            }
            keymapProviders.put(id, handler);
        }
        return this;
    }

    /** Handles a standard LSP request, for a backend that is also a language server. */
    public Backend onRequest(String method, RequestHandler handler) {
        checkDeclared(method, handler);
        synchronized (lock) {
            requestHandlers.put(method, handler);
        }
        return this;
    }

    /** Handles a standard LSP notification. */
    public Backend onNotification(String method, NotificationHandler handler) {
        checkDeclared(method, handler);
        synchronized (lock) {
            notificationHandlers.put(method, handler);
        }
        return this;
    }

    /**
     * Handles {@code lithe/host/commands/didRun} for one of the plugin's
     * commands. It is an event: the host waits for no result.
     *
     * @param commandId the command's ID from the manifest, 1-128 of {@code [a-z0-9.-]}
     */
    public Backend onCommand(String commandId, CommandHandler handler) {
        if (!Protocol.isCommandId(commandId)) {
            throw new PluginSdkError("sdk.command.invalidID", "Command ID \"" + commandId + "\" must be 1-128 of [a-z0-9.-].");
        }
        if (handler == null) {
            throw new IllegalArgumentException("A command handler must not be null.");
        }
        synchronized (lock) {
            commandHandlers.put(commandId, handler);
        }
        return this;
    }

    /** Receives {@code {context, revision, values}} after workspace().watchSettings(). */
    public Backend onSettingsChanged(NotificationHandler handler) {
        return onHostNotification(Protocol.HOST_SETTINGS_DID_CHANGE, handler);
    }

    /**
     * Handles {@code lithe/host/workspace/didChangeContexts} with
     * {@code { revision }}; call {@code host().workspace().listContexts()} for
     * the contexts.
     */
    public Backend onContextsChanged(NotificationHandler handler) {
        if (handler == null) {
            throw new IllegalArgumentException("A handler must not be null.");
        }
        synchronized (lock) {
            contextsHandler = handler;
        }
        return this;
    }

    /**
     * Handles a {@code lithe/host/*} notification a later host adds. Commands,
     * context changes, subscription events, agent sessions, and channels have
     * their own APIs.
     */
    public Backend onHostNotification(String method, NotificationHandler handler) {
        if (method == null || !method.startsWith(Protocol.HOST_PREFIX)) {
            throw new PluginSdkError("sdk.method.invalid", method + " is not a host notification.");
        }
        if (method.equals(Protocol.HOST_DID_CHANGE_CONTEXTS) || method.equals(Protocol.HOST_SUBSCRIPTION_NOTIFY)
                || method.equals(Protocol.HOST_COMMAND_DID_RUN)) {
            throw new PluginSdkError("sdk.method.reserved",
                    method + " is routed by the SDK; use onCommand, onContextsChanged, or Host.subscribe.");
        }
        if (AgentSessions.NOTIFICATIONS.contains(method)) {
            throw new PluginSdkError("sdk.method.reserved", method + " is routed by the SDK; use onAgentSessions.");
        }
        if (CHANNEL_NOTIFICATIONS.contains(method)) {
            throw new PluginSdkError("sdk.method.reserved",
                    method + " is routed by the SDK; use onChannel or onChannelPeersChanged.");
        }
        if (handler == null) {
            throw new IllegalArgumentException("A handler must not be null.");
        }
        synchronized (lock) {
            hostNotificationHandlers.put(method, handler);
        }
        return this;
    }

    /**
     * Translates the native sessions of the plugin's agents (plan API-45).
     * For each {@code lithe/host/agents/didStart}, {@code starter} makes the
     * session's {@link AgentSession} on a worker of the session's own, which
     * then gets the session's {@code didOutput}, {@code didPrompt},
     * {@code didCancel}, {@code didDecidePermission},
     * {@code didSetConfigOption} and {@code didExit} one at a time, in the
     * order Core sent them. When the start fails, or a
     * prompt fails, the SDK reports {@code turnEnded} with reason
     * {@code failed} for the turn. A later registration replaces the earlier
     * one.
     */
    public Backend onAgentSessions(AgentSessionStarter starter) {
        if (starter == null) {
            throw new IllegalArgumentException("A starter must not be null.");
        }
        agentSessions.starter(starter);
        return this;
    }

    /**
     * Serves the channels other plugins open to this one (plan API-35). Each
     * runs {@code handler} on a thread of its own, and closes when the handler
     * returns. Without a handler the SDK closes every channel at once.
     */
    public Backend onChannel(ChannelHandler handler) {
        if (handler == null) {
            throw new IllegalArgumentException("A handler must not be null.");
        }
        channelHandler = handler;
        return this;
    }

    /**
     * Runs {@code handler} when the plugins at the other side of one of this
     * plugin's extension points changed; {@link Host.Channels#peers} lists them.
     */
    public Backend onChannelPeersChanged(ChannelPeersHandler handler) {
        if (handler == null) {
            throw new IllegalArgumentException("A handler must not be null.");
        }
        peersHandler = handler;
        return this;
    }

    /** Runs before the {@code initialize} answer, with the host's params and the negotiation. */
    public Backend onInitialize(InitializeHook hook) {
        synchronized (lock) {
            initializeHooks.add(hook);
        }
        return this;
    }

    /** Runs off the reader thread, so a hook can wait for a negotiated host request. */
    public Backend onReady(ReadyHook hook) {
        synchronized (lock) {
            readyHooks.add(hook);
        }
        return this;
    }

    /** Runs on {@code shutdown}, after running calls were cancelled. */
    public Backend onShutdown(ShutdownHook hook) {
        synchronized (lock) {
            shutdownHooks.add(hook);
        }
        return this;
    }

    /**
     * Adds a function. Before the {@code initialize} answer (including from an
     * {@link #onInitialize} hook) it joins the initial list; afterwards the host
     * must accept it first. The future completes once the function is served.
     */
    public CompletableFuture<Void> registerFunction(String id, Handler handler) {
        synchronized (lock) {
            if (beforeAnswer()) {
                try {
                    checkNewFunction(id, handler);
                    functions.put(id, handler);
                    return CompletableFuture.completedFuture(null);
                } catch (RuntimeException error) {
                    return failed(error);
                }
            }
        }
        return queueRegistration(() -> {
            synchronized (lock) {
                requireFunctions();
                checkNewFunction(id, handler);
                // Installed before the request: the host may invoke it as soon as
                // its registry changed, before this backend reads the reply.
                functions.put(id, handler);
            }
            Map<String, Object> entry = new LinkedHashMap<>();
            entry.put("id", id);
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("functions", Collections.singletonList(entry));
            return request(Protocol.FUNCTION_REGISTER, params).handle((result, error) -> {
                if (error != null) {
                    synchronized (lock) {
                        functions.remove(id);
                        quietSuccess.remove(id);
                    }
                    throw new CompletionException(unwrap(error));
                }
                return null;
            });
        });
    }

    /** Withdraws a function. The host ends its running calls as revoked. */
    public CompletableFuture<Void> unregisterFunction(String id) {
        synchronized (lock) {
            if (beforeAnswer()) {
                if (functions.remove(id) == null) {
                    return failed(unknownFunction(id));
                }
                quietSuccess.remove(id);
                return CompletableFuture.completedFuture(null);
            }
        }
        return queueRegistration(() -> {
            synchronized (lock) {
                requireFunctions();
                if (!functions.containsKey(id)) {
                    throw unknownFunction(id);
                }
            }
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("ids", Collections.singletonList(id));
            return request(Protocol.FUNCTION_UNREGISTER, params).thenApply(result -> {
                List<Call> running = new ArrayList<>();
                synchronized (lock) {
                    functions.remove(id);
                    quietSuccess.remove(id);
                    for (Call call : incoming.values()) {
                        if (id.equals(call.functionId)) {
                            running.add(call);
                        }
                    }
                }
                for (Call call : running) {
                    call.cancellation.cancel("The function was withdrawn.");
                }
                return null;
            });
        });
    }

    /** Sends a standard LSP request to the host. {@code lithe/*} methods are reserved. */
    public CompletableFuture<Object> sendRequest(String method, Object params) {
        checkOutgoing(method);
        return request(method, params);
    }

    /** Sends a standard LSP notification to the host. {@code lithe/*} methods are reserved. */
    public void sendNotification(String method, Object params) {
        checkOutgoing(method);
        Map<String, Object> message = message(null, method);
        if (params != null) {
            message.put("params", params);
        }
        write(message);
    }

    public Diagnostics diagnostics() { return new Diagnostics(this, null); }

    public Backend suppressSuccessDiagnostics(String operation) {
        if (!loggingOperation(operation)) throw new PluginSdkError("sdk.logging.invalidOperation", "Suppress a registered operation.");
        synchronized (lock) { quietSuccess.add(operation); }
        return this;
    }

    boolean loggingOperation(String operation) {
        synchronized (lock) { return Diagnostics.OPERATIONS.contains(operation) || functions.containsKey(operation); }
    }

    void logFact(Map<String, Object> params) {
        synchronized (lock) {
            if (!logging) return;
            if (!loggingReady) { if (earlyDiagnostics.size() < 8) earlyDiagnostics.add(params); return; }
        }
        Map<String, Object> notification = message(null, "lithe/log");
        notification.put("params", params);
        write(notification);
    }

    /**
     * Serves the host over stdio until it sends {@code exit} or closes stdin,
     * then exits the process with the session's exit code: 0 after a
     * {@code shutdown}, 1 otherwise. {@code System.out} is redirected to stderr
     * first, because stdout carries the protocol and a stray line there would
     * end the session.
     */
    public void listen() {
        OutputStream protocol = new FileOutputStream(FileDescriptor.out);
        System.setOut(System.err);
        int code = listen(System.in, protocol, System.err);
        System.exit(code);
    }

    /**
     * Serves the host over the given streams and returns the exit code once the
     * session ended, without exiting the process. Blocks the calling thread.
     */
    public int listen(InputStream input, OutputStream output, PrintStream errorOutput) {
        synchronized (lock) {
            if (phase != Phase.IDLE) {
                throw new PluginSdkError("sdk.listen.repeated", "A backend listens once.");
            }
            phase = Phase.LISTENING;
            locale = null;
            this.output = output;
            this.errorOutput = errorOutput;
        }
        Framing.Decoder decoder = new Framing.Decoder();
        byte[] chunk = new byte[64 * 1024];
        try {
            while (phase != Phase.EXITED) {
                int count = input.read(chunk);
                if (count < 0) {
                    finish(phase == Phase.SHUTTING_DOWN ? 0 : 1);
                    break;
                }
                List<Object> messages;
                try {
                    messages = decoder.push(chunk, 0, count);
                } catch (Framing.FramingException error) {
                    diagnostics().terminal("notification", new IllegalStateException(), System.nanoTime());
                    finish(1);
                    break;
                }
                for (Object message : messages) {
                    if (phase == Phase.EXITED) {
                        break;
                    }
                    dispatch(message);
                }
            }
        } catch (IOException error) {
            finish(1);
        }
        synchronized (lock) {
            return exitCode;
        }
    }

    private void dispatch(Object message) {
        if (message == Framing.MALFORMED) {
            respond(null, null, error(Protocol.PARSE_ERROR, "The message is not valid JSON."));
            return;
        }
        // Valid JSON that is not a message object, such as `null` or a batch.
        if (!(message instanceof Map)) {
            respond(null, null, error(Protocol.INVALID_REQUEST, "The message is not a JSON-RPC object."));
            return;
        }
        Map<String, Object> object = Json.object(message);
        Object id = object.get("id");
        Object method = object.get("method");
        if (!(method instanceof String)) {
            if (id != null) {
                settleOutgoing(object);
            }
            return;
        }
        if (id != null) {
            handleRequest(id, (String) method, object.get("params"));
        } else {
            handleNotification((String) method, object.get("params"));
        }
    }

    private void handleRequest(Object id, String method, Object params) {
        if (method.equals(Protocol.INITIALIZE)) {
            initialize(id, params instanceof Map ? Json.object(params) : new LinkedHashMap<>());
            return;
        }
        if (method.equals(Protocol.SHUTDOWN)) {
            shutdown(id);
            return;
        }
        Phase current = phase;
        if (current == Phase.LISTENING || current == Phase.INITIALIZING) {
            respond(id, null, error(Protocol.SERVER_NOT_INITIALIZED, "The backend is not initialized."));
            return;
        }
        if (current != Phase.READY) {
            respond(id, null, error(Protocol.INVALID_REQUEST, "The backend is shutting down."));
            return;
        }
        if (method.equals(Protocol.FUNCTION_INVOKE)) {
            invokeFunction(id, params);
            return;
        }
        if (method.equals("lithe/keymap/import")) {
            invokeKeymap(id, params);
            return;
        }
        Handler build;
        RequestHandler handler;
        synchronized (lock) {
            build = negotiated.build() ? buildHandlers.get(method) : null;
            handler = requestHandlers.get(method);
        }
        if (build != null) {
            if (params != null && !(params instanceof Map)) {
                respond(id, null, error(Protocol.INVALID_PARAMS, method + " params must be an object."));
                return;
            }
            Map<String, Object> arguments = Json.object(params);
            invokeBuild(id, method, arguments, build);
            return;
        }
        if (handler != null) {
            run(id, null, null, context -> handler.handle(params, context), result -> result, null);
            return;
        }
        respond(id, null, error(Protocol.METHOD_NOT_FOUND, "Unsupported method: " + method));
    }

    private void handleNotification(String method, Object params) {
        if (method.equals(Protocol.EXIT)) {
            finish(phase == Phase.SHUTTING_DOWN ? 0 : 1);
            return;
        }
        if (method.equals(Protocol.CANCEL_REQUEST)) {
            Object id = params instanceof Map ? ((Map<?, ?>) params).get("id") : null;
            Call call;
            synchronized (lock) {
                call = incoming.get(requestKey(id));
            }
            if (call != null) {
                call.cancellation.cancel("The request was cancelled.");
            }
            return;
        }
        if (phase != Phase.READY || method.equals(Protocol.INITIALIZED)) {
            return;
        }
        if (method.startsWith(Protocol.HOST_PREFIX)) {
            hostNotification(method, params);
            return;
        }
        NotificationHandler handler;
        synchronized (lock) {
            handler = notificationHandlers.get(method);
        }
        if (handler == null) {
            return;
        }
        notifyHandler(method, () -> handler.handle(params));
    }

    /**
     * Routes a host notification. Core checked its shape and the session's
     * grant; one this SDK does not know is ignored, as the contract asks.
     */
    private void hostNotification(String method, Object raw) {
        if (!negotiated.functions() || !(raw instanceof Map)) {
            return;
        }
        Map<String, Object> params = Json.object(raw);
        if (method.equals(Protocol.HOST_SUBSCRIPTION_NOTIFY)) {
            channel.deliver(params);
            return;
        }
        if (method.equals(Protocol.HOST_COMMAND_DID_RUN)) {
            Object commandId = params.get("commandID");
            CommandHandler handler;
            synchronized (lock) {
                handler = commandId instanceof String ? commandHandlers.get(commandId) : null;
            }
            if (handler == null) {
                diagnostics().failed("notification", "command_unhandled");
                return;
            }
            Map<String, Object> context = workspaceContext(params.get("context"));
            notifyHandler(method, () -> handler.handle((String) commandId, context));
            return;
        }
        if (AgentSessions.NOTIFICATIONS.contains(method)) {
            agentSessions.route(method, params, executor);
            return;
        }
        if (CHANNEL_NOTIFICATIONS.contains(method)) {
            channelNotification(method, params);
            return;
        }
        NotificationHandler handler;
        synchronized (lock) {
            handler = method.equals(Protocol.HOST_DID_CHANGE_CONTEXTS) ? contextsHandler : hostNotificationHandlers.get(method);
        }
        if (handler != null) {
            notifyHandler(method, () -> handler.handle(params));
        }
    }

    /** Takes a channel's notifications on the reader thread, which keeps the order of its text. */
    private void channelNotification(String method, Map<String, Object> params) {
        String channelId = Json.string(params, "channelID");
        switch (method) {
            case Protocol.HOST_CHANNELS_DID_RECEIVE:
                channel.channels.receive(channelId, Json.string(params, "text"));
                return;
            case Protocol.HOST_CHANNELS_DID_CLOSE:
                channel.channels.end(channelId, Json.string(params, "code"), Json.string(params, "message"));
                return;
            case Protocol.HOST_CHANNELS_DID_CHANGE_PEERS:
                ChannelPeersHandler changed = peersHandler;
                if (changed != null) {
                    notifyHandler(method, () -> changed.handle(Json.string(params, "point")));
                }
                return;
            default:
                PluginChannel opened = channel.channels.claim(channelId, Json.string(params, "pluginID"),
                        Json.string(params, "point"), Host.contractVersion(params));
                ChannelHandler handler = channelHandler;
                if (handler == null) {
                    diagnostics().failed("notification", "channel_unhandled");
                    opened.close();
                    return;
                }
                notifyHandler(method, () -> {
                    try {
                        handler.handle(opened);
                    } finally {
                        opened.close();
                    }
                });
        }
    }

    private interface Notified {
        void run() throws Exception;
    }

    /** Runs a notification handler off the reader thread; a failure is logged. */
    private void notifyHandler(String method, Notified handler) {
        executor.execute(() -> {
            try {
                handler.run();
            } catch (Throwable error) {
                diagnostics().terminal("notification", error, System.nanoTime());
            }
        });
    }

    private void initialize(Object id, Map<String, Object> params) {
        Negotiated agreed;
        List<InitializeHook> hooks;
        final String attemptLocale;
        synchronized (lock) {
            if (phase != Phase.LISTENING) {
                respond(id, null, error(Protocol.INVALID_REQUEST, "initialize was already received."));
                return;
            }
            phase = Phase.INITIALIZING;
            initializeParams = params;
            Map<String, Object> offered = experimental(params.get("capabilities"));
            loggingReady = false;
            earlyDiagnostics.clear();
            logging = offers(offered.get("litheLogging"), Protocol.LOGGING_VERSION);
            if (!logging) {
                phase = Phase.LISTENING;
                respond(id, null, error(Protocol.INVALID_REQUEST,
                        "The backend requires litheLogging version " + Protocol.LOGGING_VERSION + "."));
                return;
            }
            attemptLocale = extractLocale(params);
            buildVersion = -1;
            for (int version = Protocol.BUILD_VERSION; version >= 0 && buildVersion < 0; version--) {
                if (offers(offered.get("litheBuild"), version)) {
                    buildVersion = version;
                }
            }
            agreed = new Negotiated(
                    offers(offered.get("litheFunctions"), Protocol.FUNCTIONS_VERSION),
                    !buildHandlers.isEmpty() && buildVersion >= 0);
            negotiated = agreed;
            hooks = new ArrayList<>(initializeHooks);
        }
        executor.execute(() -> {
            try {
                for (InitializeHook hook : hooks) {
                    hook.run(params, agreed);
                }
            } catch (Throwable failure) {
                synchronized (lock) {
                    if (phase == Phase.INITIALIZING) {
                        phase = Phase.LISTENING;
                    }
                }
                respond(id, null, toResponseError(failure, null));
                return;
            }
            List<ReadyHook> ready;
            synchronized (lock) {
                // A shutdown or exit that arrived while a hook ran ended the
                // session; finishing initialize must not reopen it.
                if (phase != Phase.INITIALIZING) {
                    respond(id, null, error(Protocol.INVALID_REQUEST, "The session ended during initialize."));
                    return;
                }
                if (!agreed.functions() && !functions.isEmpty()) {
                    diagnostics().degraded("initialize", "functions_unavailable");
                }
                Map<String, Object> experimental = new LinkedHashMap<>(experimental(capabilities));
                experimental.put("litheLogging", singleton("version", Protocol.LOGGING_VERSION));
                Map<String, Object> offeredCapabilities = experimental(params.get("capabilities"));
                Object keymap = offeredCapabilities.get("litheKeymapImport");
                if (offers(keymap, Protocol.KEYMAP_IMPORT_VERSION) && keymap instanceof Map) {
                    Object providers = ((Map<?, ?>) keymap).get("providers");
                    if (providers instanceof List && ((List<?>) providers).size() <= 8) {
                        selectedKeymapProviders.clear();
                        for (Object provider : (List<?>) providers) {
                            if (provider instanceof String && keymapProviders.containsKey(provider)) selectedKeymapProviders.add((String) provider);
                        }
                        if (!selectedKeymapProviders.isEmpty()) {
                            Map<String, Object> entry = singleton("version", Protocol.KEYMAP_IMPORT_VERSION);
                            entry.put("providers", new ArrayList<>(selectedKeymapProviders));
                            experimental.put("litheKeymapImport", entry);
                        }
                    }
                }
                if (agreed.build()) {
                    experimental.put("litheBuild", singleton("version", buildVersion));
                }
                if (agreed.functions()) {
                    List<Object> offered = new ArrayList<>();
                    for (String functionId : functionIds()) {
                        offered.add(singleton("id", functionId));
                    }
                    Map<String, Object> entry = singleton("version", Protocol.FUNCTIONS_VERSION);
                    entry.put("functions", offered);
                    experimental.put("litheFunctions", entry);
                }
                Map<String, Object> answered = new LinkedHashMap<>(capabilities);
                answered.put("experimental", experimental);
                Map<String, Object> serverInfo = singleton("name", name);
                if (version != null) {
                    serverInfo.put("version", version);
                }
                Map<String, Object> result = singleton("capabilities", answered);
                result.put("serverInfo", serverInfo);
                locale = attemptLocale;
                phase = Phase.READY;
                if (!respond(id, result, null)) {
                    locale = null;
                    return;
                }
                loggingReady = true;
                List<Map<String, Object>> early = new ArrayList<>(earlyDiagnostics);
                earlyDiagnostics.clear();
                for (Map<String, Object> fact : early) logFact(fact);
                ready = new ArrayList<>(readyHooks);
            }
            // Initialization already runs on the executor. Keep the reader and state lock free.
            for (ReadyHook hook : ready) {
                if (phase != Phase.READY || output == null) return;
                try {
                    hook.run();
                } catch (Throwable failure) {
                    diagnostics().terminal("notification", failure, System.nanoTime());
                }
            }
        });
    }

    private void shutdown(Object id) {
        List<ShutdownHook> hooks;
        synchronized (lock) {
            if (phase != Phase.READY && phase != Phase.LISTENING && phase != Phase.INITIALIZING) {
                respond(id, null, error(Protocol.INVALID_REQUEST, "shutdown was already received."));
                return;
            }
            phase = Phase.SHUTTING_DOWN;
            hooks = new ArrayList<>(shutdownHooks);
        }
        cancelAll("The backend is shutting down.");
        executor.execute(() -> {
            for (ShutdownHook hook : hooks) {
                try {
                    hook.run();
                } catch (Throwable error) {
                    diagnostics().terminal("shutdown", error, System.nanoTime());
                }
            }
            Processes.killAll();
            respond(id, null, null);
        });
    }

    private void invokeKeymap(Object id, Object raw) {
        Map<String, Object> params = raw instanceof Map ? Json.object(raw) : new LinkedHashMap<>();
        Object provider = params.get("providerID"), snapshot = params.get("snapshotID");
        KeymapImportHandler handler;
        synchronized (lock) {
            handler = provider instanceof String && selectedKeymapProviders.contains(provider) ? keymapProviders.get(provider) : null;
        }
        if (params.size() != 2 || !(provider instanceof String) || !validKeymapProvider((String) provider)
                || !(snapshot instanceof String) || !validSnapshotToken((String) snapshot) || handler == null) {
            respond(id, null, error(Protocol.INVALID_PARAMS, "Invalid shortcut import request."));
            return;
        }
        run(id, null, null, null, context -> handler.handle(new KeymapSnapshot((String) provider, (String) snapshot, context.host()), context),
                Backend::functionResult, null, null, "lithe/keymap/import", null, null);
    }

    private static boolean validKeymapProvider(String id) {
        return id != null && id.matches("[a-z][a-z0-9-]{0,63}");
    }

    private static boolean validSnapshotToken(String id) {
        return id != null && id.matches("[a-zA-Z0-9_-]{1,128}");
    }

    private static PluginSdkError invalidKeymapResponse() {
        return new PluginSdkError("sdk.keymap.invalidResponse", "Invalid shortcut source response.");
    }

    private void invokeFunction(Object id, Object raw) {
        Map<String, Object> invocation = raw instanceof Map ? Json.object(raw) : new LinkedHashMap<>();
        Object functionId = invocation.get("functionID");
        Object operationId = invocation.get("operationID");
        Object params = invocation.get("params");
        Map<String, Object> workspaceContext = workspaceContext(invocation.get("context"));
        Map<String, Object> caller = callerReference(invocation.get("caller"));
        Handler handler;
        synchronized (lock) {
            handler = negotiated.functions() && functionId instanceof String ? functions.get(functionId) : null;
        }
        if (handler == null) {
            respond(id, null, error(Protocol.INVALID_PARAMS, "Function " + functionId + " is not registered."));
            return;
        }
        if (params != null && !(params instanceof Map)) {
            respond(id, null, error(Protocol.INVALID_PARAMS, "Function " + functionId + " params must be an object."));
            return;
        }
        String function = (String) functionId;
        String operation = operationId instanceof String ? (String) operationId : null;
        Map<String, Object> arguments = Json.object(params);
        AtomicBoolean reporting = new AtomicBoolean(true);
        CallContext.ProgressSink progress = (message, percentage) -> {
            if (!reporting.get()) {
                return;
            }
            Map<String, Object> report = new LinkedHashMap<>();
            report.put("operationID", operationId);
            if (message != null) {
                report.put("message", Protocol.boundedText(message));
            }
            if (percentage != null && !percentage.isNaN() && !percentage.isInfinite()) {
                report.put("percentage", Math.min(100L, Math.max(0L, Math.round(percentage))));
            }
            Map<String, Object> notification = message(null, Protocol.FUNCTION_PROGRESS);
            notification.put("params", report);
            write(notification);
        };
        // The call's wire operation ID is the parent of the calls it makes to other plugins.
        String parentOperationId = Protocol.isParentOperationId(operation) ? operation : null;
        run(id, function, operation, workspaceContext, context -> handler.handle(arguments, context),
                Backend::functionResult, () -> reporting.set(false), progress, function, caller, parentOperationId);
    }

    private void invokeBuild(Object id, String method, Map<String, Object> arguments, Handler handler) {
        if (!Protocol.buildProgress(method)) {
            run(id, null, null, null, context -> handler.handle(arguments, context), result -> buildResult(method, result), null, null, method,
                    null, null);
            return;
        }
        Object wireId = arguments.get("operationID");
        if (!(wireId instanceof String)) {
            respond(id, null, error(Protocol.INVALID_PARAMS, "A build request needs its wire operationID."));
            return;
        }
        AtomicBoolean reporting = new AtomicBoolean(true);
        CallContext.ProgressSink progress = new CallContext.ProgressSink() {
            @Override
            public void report(String message, Double percentage) { report(message, percentage, null); }
            @Override
            public void report(String text, Double percentage, String output) {
                if (!reporting.get()) return;
                Map<String, Object> report = singleton("operationID", wireId);
                if (text != null) report.put("message", Protocol.boundedText(text, Protocol.MAX_BUILD_MESSAGE_BYTES));
                if (output != null) report.put("output", Protocol.boundedText(output, Protocol.MAX_BUILD_OUTPUT_BYTES));
                if (percentage != null && !percentage.isNaN() && !percentage.isInfinite()) {
                    report.put("percentage", Math.min(100L, Math.max(0L, Math.round(percentage))));
                }
                Map<String, Object> notification = message(null, Protocol.BUILD_PROGRESS);
                notification.put("params", report);
                write(notification);
            }
        };
        run(id, null, (String) wireId, null, context -> handler.handle(arguments, context),
                result -> buildResult(method, result), () -> reporting.set(false), progress, method, null, null);
    }

    private interface Invocation {
        Object invoke(CallContext context) throws Exception;
    }

    private interface Shape {
        Object apply(Object result);
    }

    private void run(Object id, String functionId, String operationId, Invocation invoke, Shape shape, Runnable onSettled) {
        run(id, functionId, operationId, null, invoke, shape, onSettled, null);
    }

    /** Runs one handler with its own cancellation and answers exactly once. */
    private void run(Object id, String functionId, String operationId, Map<String, Object> workspaceContext,
            Invocation invoke, Shape shape, Runnable onSettled, CallContext.ProgressSink progress) {
        run(id, functionId, operationId, workspaceContext, invoke, shape, onSettled, progress,
                functionId == null ? "function-call" : functionId, null, null);
    }

    /**
     * {@code caller} is the plugin that called a function through the relay and
     * {@code parentOperationId} the wire operation ID calls to other plugins
     * name as their parent; both are null for every call but a function call.
     */
    private void run(Object id, String functionId, String operationId, Map<String, Object> workspaceContext,
            Invocation invoke, Shape shape, Runnable onSettled, CallContext.ProgressSink progress, String diagnosticOperation,
            Map<String, Object> caller, String parentOperationId) {
        long started = System.nanoTime();
        String diagnosticOperationId = Diagnostics.requestOperationId(operationId, id);
        Cancellation cancellation = new Cancellation(() -> diagnostics().degraded("notification", "cancellation_listener_failed"));
        String key = requestKey(id);
        synchronized (lock) {
            incoming.put(key, new Call(cancellation, functionId));
        }
        CallContext context = new CallContext(cancellation, this, functionId, diagnosticOperationId, progress,
                new Host(channel, Collections.singletonList(cancellation), parentOperationId), workspaceContext, caller);
        executor.execute(() -> {
            Object result = null;
            Map<String, Object> error = null;
            try {
                Object value = invoke.invoke(context);
                cancellation.throwIfCancelled();
                result = shape.apply(value);
            } catch (Throwable failure) {
                if (!cancellation.isCancelled()) {
                    new Diagnostics(this, diagnosticOperationId).terminal(diagnosticOperation, failure, started);
                }
                error = toResponseError(failure, cancellation);
            }
            if (error == null && !cancellation.isCancelled()) {
                boolean quiet;
                synchronized (lock) { quiet = context.quietSuccess() || quietSuccess.contains(diagnosticOperation); }
                if (!quiet) new Diagnostics(this, diagnosticOperationId).terminal(diagnosticOperation, null, started);
            }
            try {
                if (onSettled != null) {
                    onSettled.run();
                }
            } finally {
                synchronized (lock) {
                    incoming.remove(key);
                }
                // Work belongs to its call: tools still running when the handler
                // returned end now. Other calls have their own cancellation.
                cancellation.cancel("The call ended.");
                // Answered whatever the clean-up did, so Lithe never waits for
                // its timeout.
                respond(id, result, error);
            }
        });
    }

    private Backend declareBuild(String method, Handler handler) {
        if (handler == null) {
            throw new IllegalArgumentException("A build handler must not be null.");
        }
        synchronized (lock) {
            if (phase != Phase.IDLE) {
                throw new PluginSdkError("sdk.build.lateDeclaration", "Declare build handlers before listen().");
            }
            buildHandlers.put(method, handler);
        }
        return this;
    }

    private static void checkDeclared(String method, Object handler) {
        if (method == null || Protocol.isReservedMethod(method)) {
            throw new PluginSdkError("sdk.method.reserved", method + " is managed by the SDK and Lithe.");
        }
        if (handler == null) {
            throw new IllegalArgumentException("A handler must not be null.");
        }
    }

    private void checkNewFunction(String id, Handler handler) {
        if (!Protocol.isFunctionId(id)) {
            throw new PluginSdkError("sdk.function.invalidID", "Function ID \"" + id
                    + "\" must be dot-separated lowerCamelCase segments of at most 128 bytes.");
        }
        if (handler == null) {
            throw new IllegalArgumentException("A function handler must not be null.");
        }
        if (functions.containsKey(id)) {
            throw new PluginSdkError("sdk.function.duplicate", "Function " + id + " is already declared.");
        }
        if (functions.size() >= Protocol.MAX_FUNCTIONS) {
            throw new PluginSdkError("sdk.function.limit",
                    "A backend serves at most " + Protocol.MAX_FUNCTIONS + " functions.");
        }
    }

    /** True until the {@code initialize} answer fixes the initial function list. */
    private boolean beforeAnswer() {
        return phase == Phase.IDLE || phase == Phase.LISTENING || phase == Phase.INITIALIZING;
    }

    private void requireFunctions() {
        if (phase != Phase.READY || !negotiated.functions()) {
            throw new PluginSdkError("sdk.functions.unavailable", "The host has not negotiated plugin functions.");
        }
    }

    private static PluginSdkError unknownFunction(String id) {
        return new PluginSdkError("sdk.function.unknown", "Function " + id + " is not registered.");
    }

    private CompletableFuture<Void> queueRegistration(Supplier<CompletableFuture<Void>> change) {
        synchronized (lock) {
            CompletableFuture<Void> next = registrations.thenComposeAsync(ignored -> {
                try {
                    return change.get();
                } catch (RuntimeException error) {
                    return failed(error);
                }
            }, executor);
            registrations = next.handle((result, error) -> null);
            return next;
        }
    }

    private void checkOutgoing(String method) {
        if (method == null || Protocol.isReservedMethod(method)) {
            throw new PluginSdkError("sdk.method.reserved", method
                    + " is reserved. A backend never asks the host to run a domain operation or a function.");
        }
        if (phase != Phase.READY) {
            throw new PluginSdkError("sdk.session.notReady", "The session is not initialized.");
        }
    }

    private CompletableFuture<Object> request(String method, Object params) {
        return send(method, params).response;
    }

    /** Writes a request; params JSON cannot encode throw before anything is registered. */
    private HostChannel.Sent send(String method, Object params) {
        String id = "sdk-" + nextRequestId.getAndIncrement();
        CompletableFuture<Object> future = new CompletableFuture<>();
        Map<String, Object> message = message(id, method);
        if (params != null) {
            message.put("params", params);
        }
        byte[] frame = Framing.encode(message);
        synchronized (lock) {
            if (phase == Phase.EXITED) {
                future.completeExceptionally(new PluginSdkError("sdk.session.closed", "The session ended."));
                return new HostChannel.Sent(id, future);
            }
            outgoing.put(id, new Pending(future, method));
        }
        writeEncoded(frame);
        return new HostChannel.Sent(id, future);
    }

    private void settleOutgoing(Map<String, Object> message) {
        Object id = message.get("id");
        Pending pending;
        synchronized (lock) {
            pending = id instanceof String ? outgoing.remove(id) : null;
        }
        if (pending == null) {
            return;
        }
        Object error = message.get("error");
        // Completed on a handler thread: the reader thread never runs plugin code.
        if (error instanceof Map) {
            HostError rejection = HostError.fromResponse(pending.method, Json.object(error));
            executor.execute(() -> pending.future.completeExceptionally(rejection));
        } else {
            Object result = message.get("result");
            executor.execute(() -> pending.future.complete(result));
        }
    }

    private void cancelAll(String reason) {
        List<Call> calls;
        synchronized (lock) {
            calls = new ArrayList<>(incoming.values());
        }
        for (Call call : calls) {
            call.cancellation.cancel(reason);
        }
    }

    private void finish(int code) {
        List<Pending> pending;
        synchronized (lock) {
            if (phase == Phase.EXITED) {
                return;
            }
            phase = Phase.EXITED;
            locale = null;
            exitCode = code;
            pending = new ArrayList<>(outgoing.values());
            outgoing.clear();
        }
        channel.close();
        cancelAll("The session ended.");
        // Agent sessions still open get no further notices.
        agentSessions.closeAll();
        Processes.killAll();
        for (Pending request : pending) {
            request.future.completeExceptionally(new PluginSdkError("sdk.session.closed", "The session ended."));
        }
        // Running handlers finish on their own threads; nothing new starts.
        executor.shutdown();
    }

    boolean awaitExecutorTermination(long timeoutMillis) throws InterruptedException {
        return executor.awaitTermination(timeoutMillis, TimeUnit.MILLISECONDS);
    }

    private boolean respond(Object id, Object result, Map<String, Object> error) {
        if (phase == Phase.EXITED) {
            return false;
        }
        Map<String, Object> message = message(id, null);
        if (error != null) {
            message.put("error", error);
        } else {
            message.put("result", result);
        }
        try {
            writeEncoded(Framing.encode(message));
            return output != null;
        } catch (Json.JsonException failure) {
            // A result JSON cannot encode must not end the session.
            diagnostics().terminal("result-encoding", failure, System.nanoTime());
            Map<String, Object> fallback = message(id, null);
            fallback.put("error", toResponseError(failure, null));
            write(fallback);
            return false;
        }
    }

    private void write(Map<String, Object> message) {
        writeEncoded(Framing.encode(message));
    }

    private void writeEncoded(byte[] frame) {
        synchronized (writeLock) {
            OutputStream stream = output;
            if (stream == null || phase == Phase.EXITED) {
                return;
            }
            try {
                stream.write(frame);
                stream.flush();
            } catch (IOException error) {
                // The host closed the pipe; the input side ends the session.
                output = null;
            }
        }
    }

    /**
     * The JSON-RPC error object for a handler failure. Only {@link PluginError}
     * carries a plugin code; any other exception becomes a generic internal
     * error so that stack traces and machine paths never reach the host's UI.
     */
    static Map<String, Object> toResponseError(Throwable failure, Cancellation cancellation) {
        Throwable error = unwrap(failure);
        if (cancellation != null && cancellation.isCancelled() && error instanceof CancelledException) {
            return error(Protocol.REQUEST_CANCELLED, "The request was cancelled.");
        }
        if (error instanceof PluginError) {
            Map<String, Object> response = error(Protocol.REQUEST_FAILED, Protocol.boundedText(error.getMessage()));
            response.put("data", singleton("code", ((PluginError) error).code()));
            return response;
        }
        // Unexpected exceptions often embed absolute paths or internals; the
        // caller logs only a fixed failure category to stderr.
        return error(Protocol.INTERNAL_ERROR, "The plugin backend failed unexpectedly.");
    }

    /**
     * Stamps the canonical format on a build result, so a handler can return the
     * plain document. A result in another format is a backend bug: Core would
     * refuse it as {@code plugin.build.invalidOutput}, so it fails here with a log.
     */
    static Object buildResult(String method, Object result) {
        String expected = BUILD_FORMATS.get(method);
        if (!(result instanceof Map)) {
            throw new PluginSdkError("sdk.build.invalidResult", method + " must return a reply object.");
        }
        Map<String, Object> document = new LinkedHashMap<>(Json.object(result));
        if (expected != null) {
            Object format = document.get("format");
            if (format != null && !expected.equals(format)) {
                throw new PluginSdkError("sdk.build.invalidResult", method + " returned another format.");
            }
            Object version = document.get("version");
            if (version != null && !(version instanceof Number && ((Number) version).doubleValue() == BUILD_DOCUMENT_VERSION)) {
                throw new PluginSdkError("sdk.build.invalidResult",
                        method + " returned a version other than " + BUILD_DOCUMENT_VERSION + ".");
            }
            document.put("format", expected);
            document.put("version", BUILD_DOCUMENT_VERSION);
        }
        if (Protocol.BUILD_EXECUTE.equals(method) || Protocol.BUILD_TEST.equals(method)) {
            Object exit = document.get("exitCode");
            Object output = document.get("output");
            if (!(exit instanceof Number) || ((Number) exit).doubleValue() < Integer.MIN_VALUE
                    || ((Number) exit).doubleValue() > Integer.MAX_VALUE
                    || ((Number) exit).doubleValue() != ((Number) exit).longValue()
                    || !(output instanceof String) || Protocol.utf8Length((String) output) > Protocol.MAX_BUILD_RESULT_BYTES) {
                throw new PluginSdkError("sdk.build.invalidResult", method + " needs an int32 exitCode and bounded output.");
            }
            document.put("exitCode", ((Number) exit).longValue());
        }
        if (Protocol.BUILD_PREPARE_DEBUG.equals(method)) {
            if (!(document.get("program") instanceof String) || !(document.get("workingDirectory") instanceof String)
                    || !stringList(document.get("arguments")) || !stringMap(document.get("environment"))
                    || document.size() != 4) {
                throw new PluginSdkError("sdk.build.invalidResult", "Native debug preparation needs program, arguments, workingDirectory and environment only.");
            }
        }
        if (Protocol.BUILD_PREPARE_RUN.equals(method)) {
            Map<String, Object> executable = Json.object(document.get("executable"));
            Object placement = document.get("placement");
            if (!("toolchain".equals(executable.get("kind")) || "command".equals(executable.get("kind")))
                    || !(executable.get("value") instanceof String) || !(document.get("workingDirectory") instanceof String)
                    || !stringList(document.get("arguments")) || !stringMap(document.get("environment"))
                    || (document.containsKey("placement") && !Protocol.PLACEMENT_WORKSPACE.equals(placement)
                        && !Protocol.PLACEMENT_UI.equals(placement))) {
                throw new PluginSdkError("sdk.build.invalidResult", method + " needs a portable launch plan.");
            }
        }
        // Workspace containment and domain facts remain Core/provider responsibilities.
        if (Protocol.utf8Length(Json.stringify(document)) > Protocol.MAX_BUILD_RESULT_BYTES) {
            throw new PluginSdkError("sdk.build.invalidResult", method + " exceeds the build-result size limit.");
        }
        return document;
    }

    private static boolean stringList(Object value) {
        if (!(value instanceof List)) return false;
        for (Object item : (List<?>) value) if (!(item instanceof String)) return false;
        return true;
    }

    private static boolean stringMap(Object value) {
        if (!(value instanceof Map)) return false;
        for (Map.Entry<?, ?> item : ((Map<?, ?>) value).entrySet()) {
            if (!(item.getKey() instanceof String) || !(item.getValue() instanceof String)) return false;
        }
        return true;
    }

    /**
     * A function result as the JSON value Core accepts. A value JSON cannot
     * encode, or one over Core's 1 MiB limit, fails here as a backend bug with a
     * log line, instead of breaking the response frame or being refused by Core.
     */
    static Object functionResult(Object result) {
        String encoded;
        try {
            encoded = Json.stringify(result);
        } catch (Json.JsonException error) {
            throw new PluginSdkError("sdk.function.invalidResult", "The result is not JSON: " + error.getMessage());
        }
        if (encoded.getBytes(StandardCharsets.UTF_8).length > Protocol.MAX_RESULT_BYTES) {
            throw new PluginSdkError("sdk.function.invalidResult",
                    "The result exceeds " + Protocol.MAX_RESULT_BYTES + " bytes.");
        }
        return result;
    }

    private static boolean offers(Object entry, int version) {
        if (!(entry instanceof Map)) {
            return false;
        }
        Object versions = ((Map<?, ?>) entry).get("versions");
        if (!(versions instanceof List)) {
            return false;
        }
        for (Object offered : (List<?>) versions) {
            if (offered instanceof Number && ((Number) offered).doubleValue() == version) {
                return true;
            }
        }
        return false;
    }

    /** {@code capabilities.experimental}, or an empty map. */
    private static Map<String, Object> experimental(Object capabilities) {
        Object experimental = capabilities instanceof Map ? ((Map<?, ?>) capabilities).get("experimental") : null;
        return experimental instanceof Map ? Json.object(experimental) : Collections.<String, Object>emptyMap();
    }

    /** The JSON-RPC ID as a map key; numbers and strings never collide. */
    private static String requestKey(Object id) {
        if (id instanceof Number) {
            Number number = (Number) id;
            return "number:" + (number.doubleValue() == number.longValue() ? Long.toString(number.longValue()) : number);
        }
        return (id instanceof String ? "string:" : "other:") + id;
    }

    private static Map<String, Object> message(Object id, String method) {
        Map<String, Object> message = new LinkedHashMap<>();
        message.put("jsonrpc", "2.0");
        if (id != null || method == null) {
            message.put("id", id);
        }
        if (method != null) {
            message.put("method", method);
        }
        return message;
    }

    private static Map<String, Object> error(int code, String text) {
        Map<String, Object> error = new LinkedHashMap<>();
        error.put("code", code);
        error.put("message", text);
        return error;
    }

    private static Map<String, Object> singleton(String key, Object value) {
        Map<String, Object> map = new LinkedHashMap<>();
        map.put(key, value);
        return map;
    }

    /** The failure inside {@code CompletableFuture}'s wrappers, from {@code join()} or {@code get()}. */
    static Throwable unwrap(Throwable error) {
        Throwable current = error;
        while ((current instanceof CompletionException || current instanceof ExecutionException) && current.getCause() != null) {
            current = current.getCause();
        }
        return current;
    }

    private static <T> CompletableFuture<T> failed(Throwable error) {
        CompletableFuture<T> future = new CompletableFuture<>();
        future.completeExceptionally(error);
        return future;
    }

    /** The {@code { contextID, generation }} the host sent, or null. */
    private static Map<String, Object> workspaceContext(Object value) {
        return Protocol.isContextReference(value) ? Host.contextReference(Json.object(value)) : null;
    }

    /**
     * The {@code { pluginID }} of the plugin that called a function through the
     * relay, or null. Core adds it only to a relayed call, and only as exactly
     * {@code { pluginID }}; anything else is not a caller.
     */
    private Map<String, Object> callerReference(Object value) {
        if (!negotiated.functions() || !(value instanceof Map)) {
            return null;
        }
        Map<?, ?> caller = (Map<?, ?>) value;
        Object pluginId = caller.get("pluginID");
        if (caller.size() != 1 || !(pluginId instanceof String) || ((String) pluginId).isEmpty()) {
            return null;
        }
        return Collections.<String, Object>singletonMap("pluginID", pluginId);
    }

    private static String extractLocale(Map<String, Object> params) {
        if (params == null) {
            return null;
        }
        Object raw = params.get("locale");
        if (raw instanceof String && !((String) raw).isEmpty()) {
            return (String) raw;
        }
        return null;
    }

    /** The session's wire, for host services. */
    private final class Wire implements HostChannel.Transport {
        @Override
        public boolean negotiated() {
            return negotiated.functions();
        }

        @Override
        public boolean ready() {
            return phase == Phase.READY;
        }

        @Override
        public HostChannel.Sent send(String method, Object params) {
            return Backend.this.send(method, params);
        }

        @Override
        public void notify(String method, Object params) {
            Map<String, Object> notification = message(null, method);
            notification.put("params", params);
            write(notification);
        }

        @Override
        public void log(String message) {
            Backend.this.diagnostics().degraded("notification", "subscription_queue_full");
        }

        @Override
        public void log(String message, Throwable error) {
            Backend.this.diagnostics().terminal("notification", error, System.nanoTime());
        }

        @Override
        public void execute(Runnable task) {
            executor.execute(task);
        }
    }

    /** One host request being handled. */
    private static final class Call {
        final Cancellation cancellation;
        final String functionId;

        Call(Cancellation cancellation, String functionId) {
            this.cancellation = cancellation;
            this.functionId = functionId;
        }
    }

    /** One request this backend sent to the host. */
    private static final class Pending {
        final CompletableFuture<Object> future;
        final String method;

        Pending(CompletableFuture<Object> future, String method) {
            this.future = future;
            this.method = method;
        }
    }

    /** Daemon threads, so a handler still running never keeps the process alive after exit. */
    private static final class ThreadNamer implements java.util.concurrent.ThreadFactory {
        private final AtomicInteger next = new AtomicInteger(1);

        @Override
        public Thread newThread(Runnable runnable) {
            Thread thread = new Thread(runnable, "lithe-sdk-call-" + next.getAndIncrement());
            thread.setDaemon(true);
            return thread;
        }
    }
}
