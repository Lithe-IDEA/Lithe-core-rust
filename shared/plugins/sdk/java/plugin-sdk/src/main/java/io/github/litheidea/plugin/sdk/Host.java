package io.github.litheidea.plugin.sdk;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.CompletableFuture;
import java.util.function.BooleanSupplier;
import java.util.function.Function;

/**
 * Host services ({@code lithe/host/*}): credentials; workspace contexts,
 * files, documents, the editor, previews, the browser, messages, and
 * capability discovery; calls to other plugins' functions. Every method
 * answers with a future and never blocks; failures the host reports arrive as
 * {@link HostError}.
 *
 * <p>{@link Backend#host()} is usable once the session is ready. A handler's
 * {@link CallContext#host()} belongs to its call: requests still unanswered
 * when the call is cancelled or ends fail with {@link CancelledException} and
 * are cancelled on the wire. At most 16 requests are on the wire at once; the
 * rest wait their turn. Channel requests do not count.
 *
 * <p>Contract: {@code contract/v1/README.md}, "Host services".
 */
public final class Host {
    /** Receives a subscription's events, one at a time and in order. */
    @FunctionalInterface
    public interface Listener {
        void onEvent(Event event) throws Exception;
    }

    /** One {@code lithe/host/subscriptions/notify}. */
    public static final class Event {
        private final String subscriptionId;
        private final long sequence;
        private final boolean gap;
        private final Object event;

        Event(String subscriptionId, long sequence, boolean gap, Object event) {
            this.subscriptionId = subscriptionId;
            this.sequence = sequence;
            this.gap = gap;
            this.event = event;
        }

        public String subscriptionId() {
            return subscriptionId;
        }

        /** Starts at 1 and grows by one per event of the subscription. */
        public long sequence() {
            return sequence;
        }

        /**
         * True when events before this one were lost, so state built from
         * earlier events should be refreshed, for example by rescanning.
         */
        public boolean gap() {
            return gap;
        }

        /** The event, usually an object. */
        public Object event() {
            return event;
        }
    }

    /** A host subscription, such as a file watch or registered editor actions. */
    public static final class Subscription {
        private final String id;
        private final BooleanSupplier live;
        private final HostChannel channel;

        Subscription(String id, BooleanSupplier live, HostChannel channel) {
            this.id = id;
            this.live = live;
            this.channel = channel;
        }

        public String id() {
            return id;
        }

        /** True once disposed here or the session ended. */
        public boolean isDisposed() {
            return !live.getAsBoolean();
        }

        /** Stops routing events at once and asks the host to dispose the subscription. */
        public CompletableFuture<Void> dispose() {
            return channel.dispose(id);
        }
    }

    /**
     * A path on the remote host of a {@code remote} workspace context, from
     * {@link Workspace#getHostPaths}. It is not a {@code String} or a
     * {@code java.nio.file.Path}, so it cannot reach {@code Files} or
     * {@code ProcessBuilder.directory} by mistake: the machine that runs the
     * backend has no file there. {@link #value()} is the absolute POSIX path,
     * for what runs on that host -- process arguments and working
     * directories, a debug configuration's {@code program} or {@code cwd}, a
     * language server's {@code initializationOptions}. In request params it is
     * written as that string.
     */
    public static final class HostPath {
        private final String value;

        private HostPath(String value) {
            this.value = value;
        }

        /**
         * @throws IllegalArgumentException unless {@code value} is an absolute
         *     POSIX path, a string starting with {@code /}
         */
        public static HostPath of(String value) {
            if (!isHostPath(value)) {
                throw new IllegalArgumentException("A host path is an absolute POSIX path, a string starting with \"/\".");
            }
            return new HostPath(value);
        }

        public String value() {
            return value;
        }

        @Override
        public String toString() {
            return value;
        }

        @Override
        public boolean equals(Object other) {
            return other instanceof HostPath && value.equals(((HostPath) other).value);
        }

        @Override
        public int hashCode() {
            return value.hashCode();
        }
    }

    /** One root of a {@link Workspace#getHostPaths} answer. */
    public static final class HostFolder {
        private final String rootId;
        private final HostPath hostPath;

        HostFolder(String rootId, HostPath hostPath) {
            this.rootId = rootId;
            this.hostPath = hostPath;
        }

        public String rootId() {
            return rootId;
        }

        public HostPath hostPath() {
            return hostPath;
        }
    }

    /**
     * One dated local entry of an {@code upsert} operation: a local path on the
     * machine that runs Lithe and when the source tool last opened it, in Unix
     * milliseconds.
     */
    public static final class RecentProjectEntry {
        private final String path;
        private final long lastOpenedAt;

        /** A non-empty path of at most 4096 UTF-8 bytes without NUL, and a non-negative time. */
        public RecentProjectEntry(String path, long lastOpenedAt) {
            if (path == null || path.isEmpty()
                    || path.getBytes(java.nio.charset.StandardCharsets.UTF_8).length > 4096
                    || path.indexOf('\0') >= 0 || lastOpenedAt < 0) {
                throw new PluginSdkError("sdk.host.invalidParams",
                        "A recent project entry is a 1-4096 byte path without NUL and a non-negative millisecond time.");
            }
            this.path = path;
            this.lastOpenedAt = lastOpenedAt;
        }

        public String path() {
            return path;
        }

        public long lastOpenedAt() {
            return lastOpenedAt;
        }

        Map<String, Object> toMap() {
            Map<String, Object> value = new LinkedHashMap<>();
            value.put("path", path);
            value.put("lastOpenedAt", lastOpenedAt);
            return value;
        }
    }

    /**
     * The answer of {@link Workspace#recentProjectsEdit}: the paths newly
     * retained and the paths no longer retained after the batch and the cap.
     */
    public static final class RecentProjectsChange {
        private final List<String> added;
        private final List<String> removed;

        RecentProjectsChange(List<String> added, List<String> removed) {
            this.added = added;
            this.removed = removed;
        }

        public List<String> added() {
            return added;
        }

        public List<String> removed() {
            return removed;
        }
    }

    /** The answer of {@link Workspace#recentProjectsSetCapacity}. */
    public static final class RecentProjectsCapacity {
        private final int capacity;
        private final List<String> removed;

        RecentProjectsCapacity(int capacity, List<String> removed) {
            this.capacity = capacity;
            this.removed = removed;
        }

        public int capacity() {
            return capacity;
        }

        public List<String> removed() {
            return removed;
        }
    }

    /**
     * One entry of {@link RecentProjectsList}. A remote project carries only
     * its display name in {@link #remoteName()}, no connection route.
     */
    public static final class RecentProject {
        private final String path;
        private final long lastOpenedAt;
        private final boolean pinned;
        private final List<String> tags;
        private final String remoteName;

        RecentProject(String path, long lastOpenedAt, boolean pinned, List<String> tags, String remoteName) {
            this.path = path;
            this.lastOpenedAt = lastOpenedAt;
            this.pinned = pinned;
            this.tags = tags;
            this.remoteName = remoteName;
        }

        public String path() {
            return path;
        }

        public long lastOpenedAt() {
            return lastOpenedAt;
        }

        public boolean pinned() {
            return pinned;
        }

        public List<String> tags() {
            return tags;
        }

        public String remoteName() {
            return remoteName;
        }
    }

    /** The answer of {@link Workspace#recentProjectsList}. */
    public static final class RecentProjectsList {
        private final int capacity;
        private final int defaultCapacity;
        private final List<RecentProject> entries;

        RecentProjectsList(int capacity, int defaultCapacity, List<RecentProject> entries) {
            this.capacity = capacity;
            this.defaultCapacity = defaultCapacity;
            this.entries = entries;
        }

        public int capacity() {
            return capacity;
        }

        public int defaultCapacity() {
            return defaultCapacity;
        }

        public List<RecentProject> entries() {
            return entries;
        }
    }

    /**
     * A root of a context as a process started for it names its working
     * directory, from {@link Workspace#processRoots}: {@link #path()} for a
     * {@code local} context, {@link #hostPath()} for a {@code remote} one. The
     * other one is null.
     */
    public static final class ProcessRoot {
        private final String rootId;
        private final String path;
        private final HostPath hostPath;

        ProcessRoot(String rootId, String path, HostPath hostPath) {
            this.rootId = rootId;
            this.path = path;
            this.hostPath = hostPath;
        }

        public String rootId() {
            return rootId;
        }

        /** The root on the machine that runs the backend, or null for a remote root. */
        public String path() {
            return path;
        }

        /** The root on the remote host, or null for a local root. */
        public HostPath hostPath() {
            return hostPath;
        }

        public boolean isRemote() {
            return hostPath != null;
        }
    }

    private final HostChannel channel;
    private final List<Cancellation> scope;
    /** The wire operation ID of the function call this Host belongs to, or null; the default parent of {@link Functions#invoke}. */
    private final String parentOperationId;
    private final Credentials credentials = new Credentials();
    private final Build build = new Build();
    private final Subscriptions subscriptions = new Subscriptions();
    private final Workspace workspace = new Workspace();
    private final Documents documents = new Documents();
    private final Editor editor = new Editor();
    private final Preview preview = new Preview();
    private final Browser browser = new Browser();
    private final Tests tests = new Tests();
    private final Window window = new Window();
    private final Functions functions = new Functions();

    Host(HostChannel channel, List<Cancellation> scope, String parentOperationId) {
        this.channel = channel;
        this.scope = Collections.unmodifiableList(new ArrayList<>(scope));
        this.parentOperationId = parentOperationId;
    }

    /** Whether the host offered plugin functions ({@code litheFunctions}); false before {@code initialize}. */
    public boolean negotiated() {
        return channel.negotiated();
    }

    /**
     * The same services, with requests also cancelled by {@code cancellation},
     * for work a plugin may stop for its own reasons. Calls to other plugins
     * keep the parent call of this Host.
     */
    public Host withCancellation(Cancellation cancellation) {
        if (cancellation == null) {
            throw new IllegalArgumentException("A cancellation must not be null.");
        }
        List<Cancellation> combined = new ArrayList<>(scope);
        combined.add(cancellation);
        return new Host(channel, combined, parentOperationId);
    }

    /**
     * Sends any {@code lithe/host/*} request, including methods a later host
     * adds; {@link #supports} says whether the session may call it.
     */
    public CompletableFuture<Object> request(String method, Object params) {
        return channel.request(method, params, scope);
    }

    /**
     * Sends a request that answers {@code { subscriptionID }} and routes the
     * subscription's events to {@code listener}.
     */
    public CompletableFuture<Subscription> subscribe(String method, Object params, Listener listener) {
        return channel.subscribe(method, params, listener, scope);
    }

    /**
     * {@code { protocolVersion, backendAuthority, services, limits }}, asked
     * once per session.
     */
    public CompletableFuture<Map<String, Object>> capabilities() {
        return channel.capabilities();
    }

    /** Accesses workspace build instances and the calling plugin's effective build options. */
    public Build build() {
        return build;
    }

    /** Whether this session may call {@code method}, as {@link #capabilities} lists it. */
    public CompletableFuture<Boolean> supports(String method) {
        return channel.supports(method);
    }

    public Credentials credentials() {
        return credentials;
    }

    public Subscriptions subscriptions() {
        return subscriptions;
    }

    public Workspace workspace() {
        return workspace;
    }

    public Documents documents() {
        return documents;
    }

    public Editor editor() {
        return editor;
    }

    public Preview preview() {
        return preview;
    }

    public Browser browser() {
        return browser;
    }

    public Terminal terminal() {
        return new Terminal();
    }

    /** Native test runs owned by this backend session. */
    public Tests tests() {
        return tests;
    }

    /** Access retained workspace executions. */
    public Operations operations() {
        return new Operations();
    }

    /** Access published workspace diagnostics and document checks. */
    public WorkspaceDiagnostics diagnostics() {
        return new WorkspaceDiagnostics();
    }

    /** Access workspace language indexes. */
    public Symbols symbols() {
        return new Symbols();
    }

    /** Workspace run configurations with separate grants per action. */
    public Run run() {
        return new Run();
    }

    public Window window() {
        return window;
    }

    /** Calls to functions other plugins export. */
    public Functions functions() {
        return functions;
    }

    /**
     * {@code { contextID, generation }} of a context reference or of a full
     * context from {@code listContexts} or {@code getContext}, so either can be
     * passed on.
     *
     * @throws PluginSdkError {@code sdk.host.invalidContext} for anything else
     */
    public static Map<String, Object> contextReference(Map<String, ?> context) {
        Object id = context == null ? null : context.get("contextID");
        Object generation = context == null ? null : context.get("generation");
        if (!(id instanceof String) || !Protocol.isCredentialKey((String) id) || !Protocol.isGeneration(generation)) {
            throw new PluginSdkError("sdk.host.invalidContext",
                    "A context is { contextID, generation }: an ID of 1-128 ASCII letters, digits, \".\", \"_\", \":\" or \"-\", and a positive generation.");
        }
        Map<String, Object> reference = new LinkedHashMap<>();
        reference.put("contextID", id);
        reference.put("generation", ((Number) generation).longValue());
        return Collections.unmodifiableMap(reference);
    }

    /** Secrets in the operating system's credential store, scoped to the plugin. */
    public final class Credentials {
        private Credentials() {}

        /** The stored secret, or null when nothing is stored under {@code key}. */
        public CompletableFuture<String> get(String key) {
            if (!Protocol.isCredentialKey(key)) {
                return failed(invalidKey());
            }
            return channel.request(Protocol.HOST_CREDENTIALS_GET, params("key", key), scope).thenApply(result -> {
                if (result == null) {
                    return null;
                }
                Object secret = result instanceof Map ? ((Map<?, ?>) result).get("secret") : null;
                if (!(secret instanceof String)) {
                    throw new PluginSdkError("sdk.host.invalidResult", "The host answered credentials/get without a secret.");
                }
                return (String) secret;
            });
        }

        public CompletableFuture<Void> set(String key, String secret) {
            if (!Protocol.isCredentialKey(key)) {
                return failed(invalidKey());
            }
            if (secret == null || secret.getBytes(StandardCharsets.UTF_8).length > Protocol.MAX_CREDENTIAL_SECRET_BYTES) {
                return failed(new PluginSdkError("sdk.credentials.invalidSecret", "A secret is a string of at most 16 KiB."));
            }
            Map<String, Object> params = params("key", key);
            params.put("secret", secret);
            return channel.request(Protocol.HOST_CREDENTIALS_SET, params, scope).thenApply(result -> null);
        }

        /** Deletes the secret; also succeeds when nothing was stored. */
        public CompletableFuture<Void> delete(String key) {
            if (!Protocol.isCredentialKey(key)) {
                return failed(invalidKey());
            }
            return channel.request(Protocol.HOST_CREDENTIALS_DELETE, params("key", key), scope).thenApply(result -> null);
        }
    }

    public final class Subscriptions {
        private Subscriptions() {}

        /** Disposes a subscription by ID; also succeeds for an unknown or disposed one. */
        public CompletableFuture<Void> dispose(String subscriptionId) {
            return channel.dispose(subscriptionId);
        }
    }

    /** The local build configuration host service. Probe support before use. */
    public final class Build {
        private Build() {}

        /** Read build summaries or a page of details. Requires {@code build.model.read}. */
        public CompletableFuture<Map<String, Object>> inspect(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_BUILD_INSPECT, context, params);
        }

        /** Reload a known build instance. Requires {@code build.execute}. */
        public CompletableFuture<Map<String, Object>> reload(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_BUILD_RELOAD, context, params);
        }

        /** Set or reset a declared build option. Requires {@code build.options.write}. */
        public CompletableFuture<Map<String, Object>> setOption(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_BUILD_SET_OPTION, context, params);
        }

        /** Execute a declared task with an optional bounded wait. Requires {@code build.execute}. */
        public CompletableFuture<Map<String, Object>> execute(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_BUILD_EXECUTE, context, params);
        }

        /** Returns {@code { options }} for a declared system and slash-separated workspace-relative root. */
        public CompletableFuture<Map<String, Object>> getOptions(Map<String, ?> context, String systemId, String root) {
            Map<String, Object> request = params("buildSystemID", systemId);
            request.put("root", root);
            return scoped(Protocol.HOST_BUILD_GET_OPTIONS, context, request);
        }

        /** Watches build preferences and up to four absolute configuration file paths. */
        public CompletableFuture<Subscription> watchConfiguration(
                Map<String, ?> context, List<String> files, Listener listener) {
            Map<String, Object> request;
            try {
                request = withContext(context, params("files", files));
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_BUILD_WATCH_CONFIGURATION, request, listener, scope);
        }
    }

    /**
     * Workspace contexts and files. Every method but
     * {@link #listContexts} names a context: a reference from
     * {@link CallContext#workspaceContext()}, or a context from
     * {@link #listContexts}.
     */
    public final class Workspace {
        /** Asks the host to confirm trust, answering {@code {trusted}}. No decision is sent. */
        public CompletableFuture<Map<String, Object>> requestTrust(Map<String, ?> context) {
            return scoped(Protocol.HOST_WORKSPACE_REQUEST_TRUST, context, null);
        }

        /** Offers an absolute path for confirmation or, without a path, opens the picker. */
        public CompletableFuture<Map<String, Object>> openFolder(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_OPEN_FOLDER, context, params);
        }

        /** Answers {@code {revision, values}}. Register onSettingsChanged first. */
        public CompletableFuture<Map<String, Object>> watchSettings(Map<String, ?> context) {
            return scoped(Protocol.HOST_SETTINGS_WATCH, context, null);
        }

        /** Reveal a saved resource in the file manager. Permission workspace.reveal. */
        public CompletableFuture<Map<String,Object>> reveal(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_WORKSPACE_REVEAL,context,params);}
        public CompletableFuture<Map<String,Object>> setDirectoryTypes(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_WORKSPACE_SET_DIRECTORY_TYPES,context,params);}
        public CompletableFuture<Map<String,Object>> setDirectoryMarks(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_WORKSPACE_SET_DIRECTORY_MARKS,context,params);}

        /**
         * Registers a custom Search Everywhere provider ({@code id, title, function, icon?, includeInAll?})
         * backed by one of this session's functions; disposing the subscription removes it.
         * Permission {@code workspace.searchProviders}.
         */
        public CompletableFuture<Subscription> registerSearchProvider(Map<String, ?> context, Map<String, ?> params) {
            Map<String, Object> message;
            try {
                message = withContext(context, params);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_WORKSPACE_REGISTER_SEARCH_PROVIDER, message, null, scope);
        }

        private Workspace() {}

        /** {@code { revision, contexts }}. */
        public CompletableFuture<Map<String, Object>> listContexts() {
            return object(Protocol.HOST_WORKSPACE_LIST_CONTEXTS, channel.request(
                    Protocol.HOST_WORKSPACE_LIST_CONTEXTS, new LinkedHashMap<String, Object>(), scope));
        }

        public CompletableFuture<Map<String, Object>> getContext(Map<String, ?> context) {
            return scoped(Protocol.HOST_WORKSPACE_GET_CONTEXT, context, null);
        }

        /** {@code { folders }}. */
        public CompletableFuture<Map<String, Object>> getFolders(Map<String, ?> context) {
            return scoped(Protocol.HOST_WORKSPACE_GET_FOLDERS, context, null);
        }

        /**
         * Acquires a workspace lease so the host keeps the backend alive across
         * idle periods while the workspace remains open, until disposed or the
         * context or session ends. Permission {@code workspace.metadata}, as a
         * method grant of its own.
         */
        public CompletableFuture<Subscription> retain(Map<String, ?> context) {
            Map<String, Object> message;
            try {
                message = withContext(context, null);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_WORKSPACE_RETAIN, message, null, scope);
        }

        /** Every root of a {@code remote} context on its remote host; see {@link #getHostPaths(Map, List)}. */
        public CompletableFuture<List<HostFolder>> getHostPaths(Map<String, ?> context) {
            return getHostPaths(context, null);
        }

        /**
         * The roots of a {@code remote} context on its remote host:
         * {@code rootIds} null for every root, or 1-256 distinct root IDs.
         * It needs the {@code workspace.metadata} permission; a local context
         * fails with {@code plugin.host.authorityUnsupported}, an unknown root
         * ID with {@code plugin.host.notFound}.
         */
        public CompletableFuture<List<HostFolder>> getHostPaths(Map<String, ?> context, List<String> rootIds) {
            Map<String, Object> params = new LinkedHashMap<>();
            if (rootIds != null) {
                if (!distinctRootIds(rootIds)) {
                    return failed(new PluginSdkError("sdk.host.invalidParams",
                            "rootIDs is 1-256 distinct root IDs of 1-128 ASCII letters, digits, \".\", \"_\", \":\" or \"-\"."));
                }
                params.put("rootIDs", new ArrayList<>(rootIds));
            }
            Map<String, Object> message;
            try {
                message = withContext(context, params);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.request(Protocol.HOST_WORKSPACE_GET_HOST_PATHS, message, scope).thenApply(Host::hostFolders);
        }

        /**
         * Reads the welcome screen's recent projects list and retention
         * capacity. A remote entry carries only its display name. It needs the
         * {@code workspace.recentProjects.read} permission, a method grant of
         * its own.
         */
        public CompletableFuture<RecentProjectsList> recentProjectsList() {
            return channel.request(Protocol.HOST_WORKSPACE_RECENT_PROJECTS_LIST, new LinkedHashMap<String, Object>(), scope)
                    .thenApply(Host::recentProjectsList);
        }

        /**
         * Applies a non-empty batch of operations ({@code upsert},
         * {@code remove}, {@code setPinned}, {@code setTags}) to the latest
         * list, atomically; {@code dryRun} computes without saving or
         * publishing. It needs the {@code workspace.recentProjects.write}
         * permission. Each operation is a map such as
         * {@code Map.of("op", "upsert", "entries", ...)}.
         */
        public CompletableFuture<RecentProjectsChange> recentProjectsEdit(List<Map<String, Object>> operations, boolean dryRun) {
            if (operations == null || operations.isEmpty()) {
                return failed(new PluginSdkError("sdk.host.invalidParams", "operations is a non-empty array of recent project edits."));
            }
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("operations", new ArrayList<Object>(operations));
            params.put("dryRun", dryRun);
            return channel.request(Protocol.HOST_WORKSPACE_RECENT_PROJECTS_EDIT, params, scope)
                    .thenApply(Host::recentProjectsChange);
        }

        /**
         * Sets the unpinned retention capacity (1-200); {@code dryRun} computes
         * without saving or publishing. Lowering trims the unpinned projects
         * beyond the limit. Pass {@link RecentProjectsList#defaultCapacity()} to
         * restore the default. It needs the
         * {@code workspace.recentProjects.write} permission.
         */
        public CompletableFuture<RecentProjectsCapacity> recentProjectsSetCapacity(int capacity, boolean dryRun) {
            if (capacity < 1 || capacity > 200) {
                return failed(new PluginSdkError("sdk.host.invalidParams", "capacity is 1-200."));
            }
            Map<String, Object> params = new LinkedHashMap<>();
            params.put("capacity", capacity);
            params.put("dryRun", dryRun);
            return channel.request(Protocol.HOST_WORKSPACE_RECENT_PROJECTS_SET_CAPACITY, params, scope)
                    .thenApply(Host::recentProjectsCapacity);
        }

        /**
         * The roots of a full context from {@link #listContexts} or
         * {@link #getContext} as a process started for it names its working
         * directory. A {@code local} context's folders are read without asking
         * the host; for any other authority it calls {@link #getHostPaths(Map)}.
         */
        public CompletableFuture<List<ProcessRoot>> processRoots(Map<String, ?> context) {
            Object authority = context == null ? null : context.get("authority");
            Object kind = authority instanceof Map ? ((Map<?, ?>) authority).get("kind") : null;
            if (!(kind instanceof String)) {
                return failed(new PluginSdkError("sdk.host.invalidContext",
                        "processRoots takes a full context, with its authority and folders, from listContexts or getContext."));
            }
            if ("local".equals(kind)) {
                try {
                    return CompletableFuture.completedFuture(localFolders(context.get("folders")));
                } catch (PluginSdkError error) {
                    return failed(error);
                }
            }
            return getHostPaths(context).thenApply(folders -> {
                List<ProcessRoot> roots = new ArrayList<>(folders.size());
                for (HostFolder folder : folders) {
                    roots.add(new ProcessRoot(folder.rootId(), null, folder.hostPath()));
                }
                return Collections.unmodifiableList(roots);
            });
        }

        /** {@code params}: {@code resource, cursor?, limit?}. */
        public CompletableFuture<Map<String, Object>> readDirectory(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_READ_DIRECTORY, context, params);
        }

        /** {@code params}: {@code resource}. */
        public CompletableFuture<Map<String, Object>> stat(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_STAT, context, params);
        }

        /** {@code params}: {@code resource, maximumBytes?}. */
        public CompletableFuture<Map<String, Object>> readFile(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_READ_FILE, context, params);
        }

        /**
         * Watches {@code resource, recursive?}; events are
         * {@code { rootID, changedPaths, requiresRescan }}.
         */
        public CompletableFuture<Subscription> watch(Map<String, ?> context, Map<String, ?> params, Listener listener) {
            Map<String, Object> message;
            try {
                message = withContext(context, params);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_WORKSPACE_WATCH, message, listener, scope);
        }

        /** {@code params}: root {@code resource, query, fileMask?, cursor?, limit?}. */
        public CompletableFuture<Map<String, Object>> findFiles(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_FIND_FILES, context, params);
        }

        /** {@code params}: root {@code resource, pattern}, and optional search options. */
        public CompletableFuture<Map<String, Object>> findText(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_FIND_TEXT, context, params);
        }

        /**
         * Permission {@code workspace.files.write}. {@code params}: {@code resource, kind} ({@code "file"},
         * {@code "directory"} or {@code "symlink"}), {@code text?} for a file and {@code linkTarget} for a
         * symlink; answers {@code { resource, kind }}. A link stores {@code linkTarget} verbatim, absolute or
         * relative to the link's directory, and makes nothing outside the root readable. An existing
         * {@code resource} fails with {@code plugin.host.alreadyExists}; nothing is overwritten.
         */
        public CompletableFuture<Map<String, Object>> create(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_CREATE, context, params);
        }

        /**
         * Permission {@code workspace.files.write}. {@code params}: {@code resource, target}, the full new path;
         * answers {@code { resource }}. The host saves the open documents under {@code resource} first, and they
         * follow the move.
         */
        public CompletableFuture<Map<String, Object>> rename(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_RENAME, context, params);
        }

        /** Permission {@code workspace.files.write}. {@code params}: {@code resource, target}; answers {@code { resource }}. */
        public CompletableFuture<Map<String, Object>> copy(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_COPY, context, params);
        }

        /**
         * Permission {@code workspace.files.write}. {@code params}: {@code resource}; answers null. The host saves
         * and closes the open documents under it, then moves it to the system trash.
         */
        public CompletableFuture<Map<String, Object>> trash(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WORKSPACE_TRASH, context, params);
        }
    }

    /** Open documents, read from their live buffers. */
    public final class Documents {
        private Documents() {}

        /** {@code { documents }}. */
        public CompletableFuture<Map<String, Object>> list(Map<String, ?> context) {
            return scoped(Protocol.HOST_DOCUMENTS_LIST, context, null);
        }

        /**
         * {@code params}: {@code documentID, offset?, expectedVersion?}; answers {@code { document, text }}. A text
         * over 128 KiB is read in parts: with {@code offset}, in UTF-8 bytes from 0, the answer adds
         * {@code byteCount} and {@code nextOffset}, null after the last part. Later parts also take
         * {@code expectedVersion}, the version of the first; a changed text is {@code plugin.host.versionConflict}.
         */
        public CompletableFuture<Map<String, Object>> getSnapshot(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_DOCUMENTS_GET_SNAPSHOT, context, params);
        }

        /**
         * Follows the open document {@code documentID}, whoever changes it. Every event is {@code { document }}, its
         * summary; the last one is {@code { closed: true }}. Read the text of a new version with {@link #getSnapshot}.
         */
        public CompletableFuture<Subscription> watch(Map<String, ?> context, Map<String, ?> params, Listener listener) {
            Map<String, Object> message;
            try {
                message = withContext(context, params);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_DOCUMENTS_WATCH, message, listener, scope);
        }

        /**
         * Permission {@code documents.save}. {@code params}: {@code documentID, expectedVersion?}; answers
         * {@code { document }}. A file changed on disk fails with {@code plugin.host.diskChanged}, and nothing is
         * written.
         */
        public CompletableFuture<Map<String, Object>> save(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_DOCUMENTS_SAVE, context, params);
        }

        /**
         * Permission {@code documents.save}. {@code params}: {@code documentID, target}, which must not exist;
         * answers {@code { document }} of the new file, which the host opens.
         */
        public CompletableFuture<Map<String, Object>> saveAs(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_DOCUMENTS_SAVE_AS, context, params);
        }

        /**
         * Permission {@code documents.save}. {@code params}: {@code documentID}; answers null. The host saves the
         * document first and never discards the user's edits.
         */
        public CompletableFuture<Map<String, Object>> close(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_DOCUMENTS_CLOSE, context, params);
        }
    }

    /**
     * One-shot text generation with the AI provider the user configured (plan
     * API-34). {@code generate} needs {@code ai.generate}; the provider, model,
     * endpoint and credential stay with the host.
     */
    public Ai ai() {
        return new Ai();
    }

    public final class Ai {
        /**
         * {@code { prompt, system? }} answers {@code { text }}: the generated
         * text, trimmed, with one Markdown fence wrapping the whole answer
         * removed. {@code prompt} is at most 32000 UTF-8 bytes and must not be
         * blank; {@code system} is optional and at most 16000 UTF-8 bytes.
         */
        public CompletableFuture<Map<String,Object>> generate(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_AI_GENERATE,context,params);}

        private Ai() {}
    }

    /** The text editor. */
    public final class Editor {
        /** Opens the host's workspace-wide changes UI without reading any diff. */
        public CompletableFuture<Map<String, Object>> showWorkspaceChanges(Map<String, ?> context) {
            return scoped(Protocol.HOST_EDITOR_SHOW_WORKSPACE_CHANGES, context, null);
        }

        /** Compare two read-only inline texts. Permission editor.open. */
        public CompletableFuture<Map<String,Object>> showDiff(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_EDITOR_SHOW_DIFF,context,params);}

        /**
         * Opens one of this plugin's declared tool window views in an editor
         * tab, answering {@code { opened: true }}. Permission editor.open;
         * {@code viewID} must be a {@code ui.toolWindows} entry of this
         * plugin's manifest. A {@code processView} has a tab for each
         * {@code key}.
         */
        public CompletableFuture<Map<String,Object>> openView(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_EDITOR_OPEN_VIEW,context,params);}

        private Editor() {}

        /** The foreground text tab's document summary, or null. */
        public CompletableFuture<Map<String, Object>> getActive(Map<String, ?> context) {
            return scoped(Protocol.HOST_EDITOR_GET_ACTIVE, context, null);
        }

        /** {@code params}: {@code documentID}. */
        public CompletableFuture<Map<String, Object>> getSelections(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_EDITOR_GET_SELECTIONS, context, params);
        }

        /** Pass documentID, expectedVersion and edits. When getSelections returns
         * supportsEditSelections, optionally include both selectionBefore and selectionAfter. */
        public CompletableFuture<Map<String, Object>> applyEdits(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_EDITOR_APPLY_EDITS, context, params);
        }

        /** {@code params}: {@code documentID, expectedVersion, selections, replacements}. */
        public CompletableFuture<Map<String, Object>> replaceSelections(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_EDITOR_REPLACE_SELECTIONS, context, params);
        }

        /** {@code params}: {@code documentID, expectedVersion, at, text}. */
        public CompletableFuture<Map<String, Object>> insertText(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_EDITOR_INSERT_TEXT, context, params);
        }

        /** {@code params}: {@code resource, activation?, range?, tab?}. */
        public CompletableFuture<Map<String, Object>> open(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_EDITOR_OPEN, context, params);
        }

        /** {@code params}: {@code resource, activation?, range?, tab?}. */
        public CompletableFuture<Map<String, Object>> reveal(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_EDITOR_REVEAL, context, params);
        }

        /**
         * Registers editor actions ({@code id, function, selector}) that invoke
         * one of the backend's functions; disposing the subscription removes them.
         */
        public CompletableFuture<Subscription> registerActions(Map<String, ?> context, Map<String, ?> params) {
            Map<String, Object> message;
            try {
                message = withContext(context, params);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_EDITOR_REGISTER_ACTIONS, message, null, scope);
        }

        /**
         * Registers language features and decorations ({@code id, selector,
         * providers}) answered by this backend's functions; disposing the
         * subscription removes them. Register again to have the host ask for
         * an unchanged document anew. {@code services.editor.options.providerTypes}
         * of {@link #getCapabilities} lists the types the host draws.
         * Permission editor.providers.
         */
        public CompletableFuture<Subscription> registerProviders(Map<String, ?> context, Map<String, ?> params) {
            Map<String, Object> message;
            try {
                message = withContext(context, params);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_EDITOR_REGISTER_PROVIDERS, message, null, scope);
        }
    }

    /** Markdown and HTML previews. */
    public final class Preview {
        /** Show a resource or read-only inline Markdown. Permission preview.open. */
        public CompletableFuture<Map<String,Object>> openMarkdown(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_PREVIEW_OPEN_MARKDOWN,context,params);}

        private Preview() {}

        /** {@code params}: HTML {@code resource} or inline {@code id,title,text}, plus {@code presentation?,range?}. */
        public CompletableFuture<Map<String, Object>> openHtml(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_PREVIEW_OPEN_HTML, context, params);
        }
    }

    /** The system browser. */
    public final class Browser {
        private Browser() {}

        /** {@code params}: exactly one of an HTTP(S) {@code url} or an HTML {@code resource}. */
        public CompletableFuture<Map<String, Object>> openExternal(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_BROWSER_OPEN_EXTERNAL, context, params);
        }
    }

    /** Native terminals private to the backend session and workspace. */
    public final class Terminal {
        private Terminal() {}
        /** Params: executable, arguments?, title?, cwd?, environment?, show?. */
        public CompletableFuture<Map<String, Object>> create(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_TERMINAL_CREATE, context, params);
        }
        public CompletableFuture<Map<String, Object>> show(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_TERMINAL_SHOW, context, params);
        }
        public CompletableFuture<Map<String, Object>> close(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_TERMINAL_CLOSE, context, params);
        }
        /** Restarts the saved argv, restoring only the chosen plain display suffix. */
        public CompletableFuture<Map<String, Object>> reopen(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_TERMINAL_REOPEN, context, params);
        }
        /** Forgets the handle and its retained display history. */
        public CompletableFuture<Map<String, Object>> dispose(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_TERMINAL_DISPOSE, context, params);
        }
        /** Params: terminalID; disposing the subscription does not close the terminal. */
        public CompletableFuture<Subscription> onExit(Map<String, ?> context, Map<String, ?> params) {
            Map<String, Object> message;
            try { message = withContext(context, params); }
            catch (PluginSdkError error) { return failed(error); }
            return channel.subscribe(Protocol.HOST_TERMINAL_ON_EXIT, message, null, scope);
        }
    }

    /** Runs tests and reads completed case statuses. */
    public final class Tests {
        public CompletableFuture<Map<String,Object>> start(Map<String,?> context, Map<String,?> params) {
            return scoped(Protocol.HOST_TESTS_START, context, params);
        }

        public CompletableFuture<Map<String,Object>> results(Map<String,?> context, Map<String,?> params) {
            return scoped(Protocol.HOST_TESTS_RESULTS, context, params);
        }

        private Tests() {}
    }

    /** Access to retained workspace executions. */
    public final class Operations {
        private Operations() {}

        /** Read a bounded page or matching output lines. Requires {@code operations.read}. */
        public CompletableFuture<Map<String, Object>> readOutput(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_OPERATIONS_READ_OUTPUT, context, params);
        }

        /** List retained executions. Requires {@code operations.read}. */
        public CompletableFuture<Map<String, Object>> list(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_OPERATIONS_LIST, context, params);
        }

        /** Stop an exact execution. Requires {@code operations.stop}. */
        public CompletableFuture<Map<String, Object>> stop(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_OPERATIONS_STOP, context, params);
        }
    }

    /** Access to published workspace diagnostics and document checks. */
    public final class WorkspaceDiagnostics {
        private WorkspaceDiagnostics() {}

        /**
         * Read published workspace diagnostics, or structured compilation errors for a retained
         * execution when {@code operationID} is supplied. Requires {@code diagnostics.read}.
         */
        public CompletableFuture<Map<String, Object>> read(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_DIAGNOSTICS_READ, context, params);
        }

        /** Check a document against disk and versioned diagnostics. Requires {@code diagnostics.check}. */
        public CompletableFuture<Map<String, Object>> checkDocument(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_DIAGNOSTICS_CHECK_DOCUMENT, context, params);
        }
    }

    /** Access to workspace language indexes. */
    public final class Symbols {
        private Symbols() {}

        /** Look up definitions, references, symbols or an outline. Requires {@code symbols.read}. */
        public CompletableFuture<Map<String, Object>> query(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_SYMBOLS_QUERY, context, params);
        }
    }

    /** Workspace run configurations with separate grants per action. */
    public final class Run {
        /**
         * Reuses or creates a local configuration of one of this plugin's own
         * declared {@code runConfigurationTypes}, optionally selecting and starting it.
         */
        public CompletableFuture<Map<String, Object>> ensureConfiguration(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_RUN_ENSURE_CONFIGURATION, context, params);
        }

        /** List existing configurations and readiness. Requires {@code run.configurations.read}. */
        public CompletableFuture<Map<String, Object>> listConfigurations(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_RUN_LIST_CONFIGURATIONS, context, params);
        }

        /** Start a named configuration. Requires {@code run.configurations.execute}. */
        public CompletableFuture<Map<String, Object>> startConfiguration(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_RUN_START_CONFIGURATION, context, params);
        }

        /** Restart a retained run. Requires {@code run.configurations.execute}. */
        public CompletableFuture<Map<String, Object>> restartOperation(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_RUN_RESTART_OPERATION, context, params);
        }

        private Run() {}
    }

    /**
     * Messages in the window. {@code params}: {@code text,
     * actions?}; answers {@code { selectedIndex }}, null on dismissal.
     */
    public final class Window {
        /** Opens target (settings, plugin or marketplace), with optional pluginID for plugin. */
        public CompletableFuture<Map<String, Object>> openSettings(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WINDOW_OPEN_SETTINGS, context, params);
        }

        /** Sets visible for this plugin's viewID, target and optional tab key. */
        public CompletableFuture<Map<String, Object>> setViewBadge(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WINDOW_SET_VIEW_BADGE, context, params);
        }

        /** Choose one or more stable item IDs. Permission window.input. */
        public CompletableFuture<Map<String,Object>> showQuickPick(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_WINDOW_SHOW_QUICK_PICK,context,params);}
        /** Request text or a masked password. Permission window.input. */
        public CompletableFuture<Map<String,Object>> showInputBox(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_WINDOW_SHOW_INPUT_BOX,context,params);}

        /** Opens or raises an application window of this plugin's {@code ui.windows}; see {@link #showView(String, Map)}. */
        public CompletableFuture<Void> showView(String viewID) {
            return showView(viewID, null);
        }

        /**
         * Opens or raises one of this plugin's own windows (plan API-13): a
         * tool window of its manifest in the workspace of {@code context}, or
         * an application window of {@code ui.windows} when it is null.
         * Permission window.show.
         */
        public CompletableFuture<Void> showView(String viewID, Map<String, ?> context) {
            Map<String, Object> message = params("viewID", viewID);
            if (context != null) {
                try {
                    message.put("context", contextReference(context));
                } catch (PluginSdkError error) {
                    return failed(error);
                }
            }
            return channel.request(Protocol.HOST_WINDOW_SHOW_VIEW, message, scope).thenApply(result -> null);
        }

        private Window() {}

        public CompletableFuture<Map<String, Object>> showInformation(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WINDOW_SHOW_INFORMATION, context, params);
        }

        public CompletableFuture<Map<String, Object>> showWarning(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WINDOW_SHOW_WARNING, context, params);
        }

        public CompletableFuture<Map<String, Object>> showError(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_WINDOW_SHOW_ERROR, context, params);
        }
    }

    /**
     * Calls to functions other plugins export, relayed by Core. The plugin's
     * manifest must declare each function it calls. Both methods fail with a
     * {@link HostError} {@code plugin.host.unavailable} when the host did not
     * offer plugin functions, without sending anything, and a malformed
     * argument fails with {@code sdk.functions.invalidCall} (a malformed
     * context with {@code sdk.host.invalidContext}), also without sending
     * anything.
     *
     * <p>A provider's own failure arrives as a {@link HostError} with code
     * {@code plugin.function.failed}; {@link HostError#pluginErrorCode()} is
     * its error code. Other relay failures have their own
     * {@code plugin.function.*} codes, see {@link HostError#CODES}.
     */
    public final class Functions {
        private Functions() {}

        /**
         * {@code { providers: [{ pluginID, version }] }}: the enabled plugins
         * other than this one that export {@code functionId}, sorted by plugin
         * ID. A listed provider's backend need not be running.
         */
        public CompletableFuture<Map<String, Object>> providers(String functionId) {
            if (!Protocol.isFunctionId(functionId)) {
                return failed(invalidCall("A functionID is dot-separated lowerCamelCase segments of at most 128 bytes."));
            }
            return object(Protocol.HOST_FUNCTIONS_PROVIDERS, channel.request(
                    Protocol.HOST_FUNCTIONS_PROVIDERS, params("functionID", functionId), scope));
        }

        /**
         * Calls one provider's exported function in the workspace {@code context}
         * (a reference from {@link CallContext#workspaceContext()}, or a context
         * from {@code workspace().listContexts()}) and answers {@code { value }},
         * the provider's result, where {@code value} may be null. Only the
         * fields listed here are sent. {@code call}:
         * <ul>
         * <li>{@code pluginID}: the provider, a non-empty string; required;</li>
         * <li>{@code functionID}: the exported function; required;</li>
         * <li>{@code params}: an object, omitted when absent;</li>
         * <li>{@code timeoutMilliseconds}: a positive integer; Core defaults to
         * 60 000 and caps it at 600 000;</li>
         * <li>{@code parentOperationID}: a string of 1-128 bytes. When absent
         * and this Host belongs to a function call, that call's wire operation
         * ID is sent, so Core knows the new call belongs to it; otherwise the
         * field is omitted and Core counts the new call as a child of every
         * relayed call this backend is serving.</li>
         * </ul>
         * When the call this Host belongs to is cancelled or ends, the relayed
         * call is cancelled on the wire and the future fails with
         * {@link CancelledException}.
         */
        public CompletableFuture<Map<String, Object>> invoke(Map<String, ?> context, Map<String, ?> call) {
            Map<String, Object> message;
            try {
                message = relayParams(context, call);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return object(Protocol.HOST_FUNCTIONS_INVOKE, channel.request(Protocol.HOST_FUNCTIONS_INVOKE, message, scope));
        }
    }

    /** The wire params of a relayed call: the listed fields of {@code call}, never another one. */
    private Map<String, Object> relayParams(Map<String, ?> context, Map<String, ?> call) {
        if (call == null) {
            throw invalidCall("A call is { pluginID, functionID, params?, timeoutMilliseconds?, parentOperationID? }.");
        }
        Object pluginId = call.get("pluginID");
        if (!(pluginId instanceof String) || ((String) pluginId).isEmpty()) {
            throw invalidCall("A call's pluginID is a non-empty string.");
        }
        Object functionId = call.get("functionID");
        if (!(functionId instanceof String) || !Protocol.isFunctionId((String) functionId)) {
            throw invalidCall("A functionID is dot-separated lowerCamelCase segments of at most 128 bytes.");
        }
        Map<String, Object> message = new LinkedHashMap<>();
        message.put("pluginID", pluginId);
        message.put("functionID", functionId);
        message.put("context", contextReference(context));
        Object params = call.get("params");
        if (params != null) {
            if (!(params instanceof Map)) {
                throw invalidCall("A call's params is an object.");
            }
            message.put("params", params);
        }
        Object timeout = call.get("timeoutMilliseconds");
        if (timeout != null) {
            if (!Protocol.isGeneration(timeout)) {
                throw invalidCall("A call's timeoutMilliseconds is a positive integer.");
            }
            message.put("timeoutMilliseconds", ((Number) timeout).longValue());
        }
        Object parent = call.get("parentOperationID");
        if (parent == null) {
            parent = parentOperationId;
        } else if (!Protocol.isParentOperationId(parent)) {
            throw invalidCall("A call's parentOperationID is a string of 1-128 bytes.");
        }
        if (parent != null) {
            message.put("parentOperationID", parent);
        }
        return message;
    }

    private static PluginSdkError invalidCall(String message) {
        return new PluginSdkError("sdk.functions.invalidCall", message);
    }

    /** A method whose params name a workspace context. */
    private CompletableFuture<Map<String, Object>> scoped(String method, Map<String, ?> context, Map<String, ?> params) {
        Map<String, Object> message;
        try {
            message = withContext(context, params);
        } catch (PluginSdkError error) {
            return failed(error);
        }
        return object(method, channel.request(method, message, scope));
    }

    private static Map<String, Object> withContext(Map<String, ?> context, Map<String, ?> params) {
        Map<String, Object> message = params == null ? new LinkedHashMap<String, Object>() : new LinkedHashMap<String, Object>(params);
        message.put("context", contextReference(context));
        return message;
    }

    /** The result as an object, or null; anything else is a host bug. */
    private static CompletableFuture<Map<String, Object>> object(String method, CompletableFuture<Object> response) {
        return response.thenApply(result -> {
            if (result == null) {
                return null;
            }
            if (!(result instanceof Map)) {
                throw new PluginSdkError("sdk.host.invalidResult", method + " answered with something other than an object.");
            }
            return Json.object(result);
        });
    }

    private static boolean isHostPath(Object value) {
        return value instanceof String && ((String) value).startsWith("/");
    }

    private static boolean distinctRootIds(List<String> rootIds) {
        if (rootIds.isEmpty() || rootIds.size() > Protocol.MAX_HOST_PATH_ROOTS) {
            return false;
        }
        Set<String> seen = new HashSet<>();
        for (String id : rootIds) {
            if (!Protocol.isCredentialKey(id) || !seen.add(id)) {
                return false;
            }
        }
        return true;
    }

    /** {@code [{ rootID, hostPath }]} of a {@code getHostPaths} answer's {@code folders}. */
    private static List<HostFolder> hostFolders(Object result) {
        Object folders = result instanceof Map ? ((Map<?, ?>) result).get("folders") : null;
        if (!(folders instanceof List)) {
            throw invalidHostPaths();
        }
        List<HostFolder> answer = new ArrayList<>();
        for (Object folder : (List<?>) folders) {
            Object rootId = folder instanceof Map ? ((Map<?, ?>) folder).get("rootID") : null;
            Object hostPath = folder instanceof Map ? ((Map<?, ?>) folder).get("hostPath") : null;
            if (!(rootId instanceof String) || !Protocol.isCredentialKey((String) rootId) || !isHostPath(hostPath)) {
                throw invalidHostPaths();
            }
            answer.add(new HostFolder((String) rootId, new HostPath((String) hostPath)));
        }
        return Collections.unmodifiableList(answer);
    }

    private static PluginSdkError invalidHostPaths() {
        return new PluginSdkError("sdk.host.invalidResult",
                "The host answered getHostPaths without folders of a root ID and an absolute host path.");
    }

    /** {@code { capacity, defaultCapacity, entries }} of a list answer. */
    private static RecentProjectsList recentProjectsList(Object result) {
        Map<?, ?> object = result instanceof Map ? (Map<?, ?>) result : null;
        Object capacity = object == null ? null : object.get("capacity");
        Object defaultCapacity = object == null ? null : object.get("defaultCapacity");
        Object entries = object == null ? null : object.get("entries");
        if (!(capacity instanceof Number) || !(defaultCapacity instanceof Number) || !(entries instanceof List)) {
            throw invalidRecentProjects("recentProjects.list without capacity, defaultCapacity and entries.");
        }
        List<RecentProject> parsed = new ArrayList<>();
        for (Object item : (List<?>) entries) {
            Map<?, ?> entry = item instanceof Map ? (Map<?, ?>) item : null;
            Object path = entry == null ? null : entry.get("path");
            if (!(path instanceof String)) {
                throw invalidRecentProjects("recentProjects.list with a malformed entry.");
            }
            Object time = entry.get("lastOpenedAt");
            Object pinned = entry.get("pinned");
            List<String> tags = entry.get("tags") instanceof List ? stringList((List<?>) entry.get("tags"), "recentProjects.list") : Collections.emptyList();
            String remoteName = null;
            if (entry.get("remote") instanceof Map) {
                Object name = ((Map<?, ?>) entry.get("remote")).get("name");
                if (name instanceof String) {
                    remoteName = (String) name;
                }
            }
            parsed.add(new RecentProject((String) path, time instanceof Number ? ((Number) time).longValue() : 0,
                    Boolean.TRUE.equals(pinned), tags, remoteName));
        }
        return new RecentProjectsList(((Number) capacity).intValue(), ((Number) defaultCapacity).intValue(),
                Collections.unmodifiableList(parsed));
    }

    /** {@code { added, removed }} of an edit answer. */
    private static RecentProjectsChange recentProjectsChange(Object result) {
        Map<?, ?> object = result instanceof Map ? (Map<?, ?>) result : null;
        Object added = object == null ? null : object.get("added");
        Object removed = object == null ? null : object.get("removed");
        if (!(added instanceof List) || !(removed instanceof List)) {
            throw invalidRecentProjects("recentProjects.edit without added and removed path lists.");
        }
        return new RecentProjectsChange(stringList((List<?>) added, "recentProjects.edit"), stringList((List<?>) removed, "recentProjects.edit"));
    }

    /** {@code { capacity, removed }} of a setCapacity answer. */
    private static RecentProjectsCapacity recentProjectsCapacity(Object result) {
        Map<?, ?> object = result instanceof Map ? (Map<?, ?>) result : null;
        Object capacity = object == null ? null : object.get("capacity");
        Object removed = object == null ? null : object.get("removed");
        if (!(capacity instanceof Number) || !(removed instanceof List)) {
            throw invalidRecentProjects("recentProjects.setCapacity without capacity and removed.");
        }
        return new RecentProjectsCapacity(((Number) capacity).intValue(), stringList((List<?>) removed, "recentProjects.setCapacity"));
    }

    private static List<String> stringList(List<?> items, String method) {
        List<String> answer = new ArrayList<>(items.size());
        for (Object item : items) {
            if (!(item instanceof String)) {
                throw invalidRecentProjects(method + " with a non-string path.");
            }
            answer.add((String) item);
        }
        return Collections.unmodifiableList(answer);
    }

    private static PluginSdkError invalidRecentProjects(String detail) {
        return new PluginSdkError("sdk.host.invalidResult", "The host answered " + detail);
    }

    /** {@code [{ rootID, path }]} of a {@code local} context's folders. */
    private static List<ProcessRoot> localFolders(Object folders) {
        if (!(folders instanceof List)) {
            throw invalidLocalFolders();
        }
        List<ProcessRoot> roots = new ArrayList<>();
        for (Object folder : (List<?>) folders) {
            Object rootId = folder instanceof Map ? ((Map<?, ?>) folder).get("rootID") : null;
            Object path = folder instanceof Map ? ((Map<?, ?>) folder).get("path") : null;
            if (!(rootId instanceof String) || !Protocol.isCredentialKey((String) rootId) || !(path instanceof String)) {
                throw invalidLocalFolders();
            }
            roots.add(new ProcessRoot((String) rootId, (String) path, null));
        }
        return Collections.unmodifiableList(roots);
    }

    private static PluginSdkError invalidLocalFolders() {
        return new PluginSdkError("sdk.host.invalidContext", "A local context's folders each carry a rootID and a path.");
    }

    private static Map<String, Object> params(String key, Object value) {
        Map<String, Object> params = new LinkedHashMap<>();
        params.put(key, value);
        return params;
    }

    private static PluginSdkError invalidKey() {
        return new PluginSdkError("sdk.credentials.invalidKey",
                "A credential key is 1-128 ASCII letters, digits, \".\", \"_\", \":\" or \"-\".");
    }

    private static <T> CompletableFuture<T> failed(Throwable error) {
        CompletableFuture<T> future = new CompletableFuture<>();
        future.completeExceptionally(error);
        return future;
    }
    /** Native views services. */
    public Views views() {return new Views();}
    public final class Views {
        /** Invalidate a visible owned view instance. Permission views.refresh. */
        public CompletableFuture<Map<String,Object>> refresh(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_VIEWS_REFRESH,context,params);}

        /** Broadcast a bounded topic notification to every open native view of this plugin; see {@link #notify(String, Object, Map)}. */
        public CompletableFuture<Map<String, Object>> notify(String topic) {
            return notify(topic, null, null);
        }

        /** Broadcast a bounded topic notification with an optional payload to every open native view of this plugin; see {@link #notify(String, Object, Map)}. */
        public CompletableFuture<Map<String, Object>> notify(String topic, Object payload) {
            return notify(topic, payload, null);
        }

        /**
         * Broadcast a bounded topic notification to this plugin's open native
         * views (plan API-13). Pass null {@code payload} to omit it, and null
         * {@code context} to notify across all workspaces and settings regions.
         * Permission views.refresh.
         */
        public CompletableFuture<Map<String, Object>> notify(String topic, Object payload, Map<String, ?> context) {
            Map<String, Object> message = params("topic", topic);
            if (payload != null) {
                message.put("payload", payload);
            }
            if (context != null) {
                try {
                    message.put("context", contextReference(context));
                } catch (PluginSdkError error) {
                    return failed(error);
                }
            }
            return object(Protocol.HOST_VIEWS_NOTIFY, channel.request(Protocol.HOST_VIEWS_NOTIFY, message, scope));
        }
    }
    /** Native output services. */
    public Output output() {return new Output();}
    public final class Output {
        /** Create an independent output channel. Permission output.write. */
        public CompletableFuture<Map<String,Object>> create(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_OUTPUT_CREATE,context,params);}
        /** Append bounded output text. Permission output.write. */
        public CompletableFuture<Map<String,Object>> append(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_OUTPUT_APPEND,context,params);}
        /** Clear an output channel. Permission output.write. */
        public CompletableFuture<Map<String,Object>> clear(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_OUTPUT_CLEAR,context,params);}
        /** Show an output channel. Permission output.write. */
        public CompletableFuture<Map<String,Object>> show(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_OUTPUT_SHOW,context,params);}
        /** Release an output channel. Permission output.write. */
        public CompletableFuture<Map<String,Object>> dispose(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_OUTPUT_DISPOSE,context,params);}
    }
    /** Native progress services. */
    public Progress progress() {return new Progress();}
    public final class Progress {
        /** Create cancellable progress. Permission window.progress. */
        public CompletableFuture<Subscription> create(Map<String,?> context,Map<String,?> params,Listener listener) {
            Map<String,Object> message;
            try { message = withContext(context, params); }
            catch (PluginSdkError error) { return failed(error); }
            return channel.subscribe(Protocol.HOST_PROGRESS_CREATE,message,listener,scope);
        }
        /** Update progress text or percentage. Permission window.progress. */
        public CompletableFuture<Map<String,Object>> report(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_PROGRESS_REPORT,context,params);}
        /** Release progress. Permission window.progress. */
        public CompletableFuture<Map<String,Object>> end(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_PROGRESS_END,context,params).thenCompose(result ->
                channel.dispose((String) params.get("progressID")).thenApply(ignored -> result));}
    }
    /** Native statusBar services. */
    public StatusBar statusBar() {return new StatusBar();}
    public final class StatusBar {
        /** Create or replace a status item. Permission statusBar.write. */
        public CompletableFuture<Map<String,Object>> setItem(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_STATUS_BAR_SET_ITEM,context,params);}
        /** Remove an owned status item. Permission statusBar.write. */
        public CompletableFuture<Map<String,Object>> removeItem(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_STATUS_BAR_REMOVE_ITEM,context,params);}
    }
    /** Native clipboard services. */
    public Clipboard clipboard() {return new Clipboard();}
    public final class Clipboard {
        /** Read system clipboard text. Permission clipboard.read. */
        public CompletableFuture<Map<String,Object>> readText(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_CLIPBOARD_READ_TEXT,context,params);}
        /** Write system clipboard text. Permission clipboard.write. */
        public CompletableFuture<Map<String,Object>> writeText(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_CLIPBOARD_WRITE_TEXT,context,params);}
    }
    /** The installation of a tool the host would run. */
    public static final class ResolvedTool {
        private final String executable;
        private final String home;
        private final String version;
        private final Map<String, String> environment;

        ResolvedTool(String executable, String home, String version, Map<String, String> environment) {
            this.executable = executable;
            this.home = home;
            this.version = version;
            this.environment = environment;
        }

        /** Absolute path of the program to start. */
        public String executable() {
            return executable;
        }

        /** The installation's root directory, or null when it has none. */
        public String home() {
            return home;
        }

        /** The version, or null when the host does not know it. */
        public String version() {
            return version;
        }

        /**
         * What the tool needs on top of this backend's own environment. It may
         * replace {@code PATH}.
         */
        public Map<String, String> environment() {
            return environment;
        }
    }

    /** The host's built-in Git, read-only (plan API-42). */
    public Git git() {
        return new Git();
    }

    public final class Git {
        private Git() {}

        /**
         * What the next commit in the workspace of {@code context} contains:
         * {@code { repositories: [{ root, branch?, files }], token }}. A file
         * is {@code { path, originalPath?, changeKind, diff, originalCharacters,
         * truncated }}, or has {@code omitted} ({@code binary} or
         * {@code sensitive}) in place of the last three. Return the token with
         * a commit message, so the host does not put it on other changes.
         * {@code params} may hold {@code maximumCharacters}, 1000 to 120000 for
         * the diffs together. Permission git.staged.read.
         */
        public CompletableFuture<Map<String, Object>> stagedChanges(Map<String, ?> context, Map<String, ?> params) {
            return scoped(Protocol.HOST_GIT_STAGED_CHANGES, context, params);
        }

        /**
         * The repositories the workspace of {@code context} is in, as Git has
         * them now: {@code { repositories: [{ root, branch?, worktrees: [{ root,
         * branch? }] }] }}, empty outside a repository. {@code branch} is absent
         * while HEAD is detached, and the directory of a worktree may be gone.
         * Permission git.repositories.read.
         */
        public CompletableFuture<Map<String, Object>> repositories(Map<String, ?> context) {
            return scoped(Protocol.HOST_GIT_REPOSITORIES, context, null);
        }
    }

    /** The tools the manifest lists in {@code requiresTools} (plan API-23). */
    public Tools tools() {
        return new Tools();
    }

    public final class Tools {
        private Tools() {}

        /** The installation the user chose for this machine; see {@link #resolve(String, Map)}. */
        public CompletableFuture<ResolvedTool> resolve(String tool) {
            return resolve(tool, null);
        }

        /**
         * The installation of a required tool: the one the user chose for the
         * workspace of {@code context}, or for this machine when it is null.
         * Fails with {@code plugin.host.toolUnresolved} when the tool is not
         * installed. The answer holds for one start; resolve again before the
         * next.
         */
        public CompletableFuture<ResolvedTool> resolve(String tool, Map<String, ?> context) {
            Map<String, Object> message = params("tool", tool);
            if (context != null) {
                try {
                    message.put("context", contextReference(context));
                } catch (PluginSdkError error) {
                    return failed(error);
                }
            }
            return channel.request(Protocol.HOST_TOOLS_RESOLVE, message, scope).thenApply(result -> {
                Map<String, Object> answer = result instanceof Map ? Json.object(result) : Collections.<String, Object>emptyMap();
                String executable = Json.string(answer, "executable");
                if (executable == null || executable.isEmpty()) {
                    throw new PluginSdkError("sdk.host.invalidResult",
                            Protocol.HOST_TOOLS_RESOLVE + " answered without an executable.");
                }
                Map<String, String> environment = new LinkedHashMap<>();
                if (answer.get("environment") instanceof Map) {
                    for (Map.Entry<String, Object> entry : Json.object(answer.get("environment")).entrySet()) {
                        if (entry.getValue() instanceof String) {
                            environment.put(entry.getKey(), (String) entry.getValue());
                        }
                    }
                }
                return new ResolvedTool(executable, Json.string(answer, "home"), Json.string(answer, "version"),
                        Collections.unmodifiableMap(environment));
            });
        }
    }

    /** A plugin at the other side of an extension point. */
    public static final class ChannelPeer {
        private final String pluginId;
        private final long version;
        private final Map<String, Object> data;

        ChannelPeer(String pluginId, long version, Map<String, Object> data) {
            this.pluginId = pluginId;
            this.version = version;
            this.data = data;
        }

        public String pluginId() {
            return pluginId;
        }

        /** Version of the point's contract the two plugins share. */
        public long version() {
            return version;
        }

        /**
         * The {@code data} the peer declares for its extension of the point,
         * or null. A plugin that offers the point has none.
         */
        public Map<String, Object> data() {
            return data;
        }
    }

    /**
     * Channels to the plugins that an extension point connects this one with
     * (plan API-35). Needs {@code pluginExtensions} in the manifest.
     */
    public Channels channels() {
        return new Channels();
    }

    public final class Channels {
        private Channels() {}

        /**
         * The enabled plugins at the other side of {@code point}, sorted by
         * plugin ID: its extensions for the plugin that offers it, and the
         * plugins that offer it for an extension. Their backends need not run.
         */
        public CompletableFuture<List<ChannelPeer>> peers(String point) {
            return channel.request(Protocol.HOST_CHANNELS_PEERS, params("point", point), scope).thenApply(result -> {
                Object listed = result instanceof Map ? ((Map<?, ?>) result).get("peers") : null;
                if (!(listed instanceof List)) {
                    throw new PluginSdkError("sdk.host.invalidResult",
                            Protocol.HOST_CHANNELS_PEERS + " answered without its peers.");
                }
                List<ChannelPeer> peers = new ArrayList<>();
                for (Object value : (List<?>) listed) {
                    Map<String, Object> peer = Json.object(value);
                    Object data = peer.get("data");
                    peers.add(new ChannelPeer(Json.string(peer, "pluginID"), contractVersion(peer),
                            data instanceof Map ? Collections.unmodifiableMap(Json.object(data)) : null));
                }
                return Collections.unmodifiableList(peers);
            });
        }

        /**
         * Opens a channel to the backend of {@code pluginId}, which Lithe
         * starts if it does not run. Fails with a {@code plugin.channel.*}
         * code when the point does not connect the two plugins or the backend
         * does not start. The caller closes the channel, which outlives the
         * call it was opened in.
         */
        public CompletableFuture<PluginChannel> open(String pluginId, String point) {
            Function<Object, PluginChannel> claim = result -> {
                Map<String, Object> opened = result instanceof Map ? Json.object(result) : Collections.<String, Object>emptyMap();
                String channelId = Json.string(opened, "channelID");
                if (channelId == null) {
                    throw new PluginSdkError("sdk.host.invalidResult",
                            Protocol.HOST_CHANNELS_OPEN + " answered without a channelID.");
                }
                return channel.channels.claim(channelId, pluginId, point, contractVersion(opened));
            };
            Map<String, Object> message = params("pluginID", pluginId);
            message.put("point", point);
            return channel.requestUnslotted(Protocol.HOST_CHANNELS_OPEN, message, scope,
                    late -> claim.apply(late).close()).thenApply(claim);
        }
    }

    static long contractVersion(Map<String, Object> value) {
        Object version = value.get("version");
        return version instanceof Number ? ((Number) version).longValue() : 0;
    }

    /**
     * Native agent sessions and agent usage totals (plan API-45). Core answers
     * them; {@code write} and {@code report} need {@code agents.native},
     * {@code usage} needs {@code agents.usage.read}.
     */
    public Agents agents() {
        return new Agents();
    }

    public final class Agents {
        /** Hourly usage grouping; each summary key carries its startMs. */
        public static final String USAGE_BY_HOUR = "hour";

        /** Writes 1-256 lines, without line breaks, to the standard input of {@code session}'s CLI. */
        public CompletableFuture<Void> write(String session, List<String> lines) {
            return sessionRequest(Protocol.HOST_AGENTS_WRITE, session, "lines", lines);
        }

        /** Reports 1-256 session events of {@code session}; one refused event refuses them all. */
        public CompletableFuture<Void> report(String session, List<?> events) {
            return sessionRequest(Protocol.HOST_AGENTS_REPORT, session, "events", events);
        }

        /**
         * {@code { sinceMs, untilMs, summaries, speeds, rateLimits }} for
         * {@code { groupBy, sinceMs?, untilMs?, utcOffsetSeconds?, hourAnchorMs? }}.
         */
        public CompletableFuture<Map<String, Object>> usage(Map<String, ?> params) {
            Object message = params == null ? new LinkedHashMap<String, Object>() : params;
            return channel.request(Protocol.HOST_AGENTS_USAGE, message, scope).thenApply(result -> {
                if (!(result instanceof Map)) {
                    throw new PluginSdkError("sdk.host.invalidResult",
                            Protocol.HOST_AGENTS_USAGE + " answered with something other than an object.");
                }
                return Json.object(result);
            });
        }

        private CompletableFuture<Void> sessionRequest(String method, String session, String key, List<?> values) {
            Map<String, Object> message = new LinkedHashMap<>();
            message.put("session", session);
            message.put(key, values);
            return channel.request(method, message, scope).thenApply(result -> null);
        }
    }

    /** Themes made while the backend runs. */
    public Themes themes() {
        return new Themes();
    }

    public final class Themes {
        /**
         * Makes themes selectable as {@code plugin:<plugin ID>:<theme ID>}
         * until the subscription is disposed or the workspace closes. One with
         * the ID of a theme in the manifest stands in for it. Permission
         * themes.register.
         */
        public CompletableFuture<Subscription> register(Map<String, ?> context, List<ThemeContributions.Theme> themes) {
            List<Map<String, Object>> documents = new ArrayList<>();
            for (ThemeContributions.Theme theme : themes) {
                documents.add(theme.toMap());
            }
            Map<String, Object> message;
            try {
                message = withContext(context, Collections.singletonMap("themes", documents));
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_THEMES_REGISTER, message, null, scope);
        }
    }

    /** Native network services. */
    public Network network() {return new Network();}
    public final class Network {
        /** Send a bounded HTTP request with host proxy policy. Permission network.request. */
        public CompletableFuture<Map<String,Object>> request(Map<String,?> context,Map<String,?> params) {return scoped(Protocol.HOST_NETWORK_REQUEST,context,params);}

        /**
         * Writes the answer to a GET request to a file below the context's
         * state directory: {@code url, path, headers?, timeoutMilliseconds?,
         * maximumBytes?, sha256?}. Completes once the download started. Its
         * events have the {@code state} {@code progress}, then one
         * {@code finished} or {@code failed}; disposing the subscription
         * cancels the download. Permission network.request.
         */
        public CompletableFuture<Subscription> download(
                Map<String, ?> context, Map<String, ?> params, Listener listener) {
            Map<String, Object> message;
            try {
                message = withContext(context, params);
            } catch (PluginSdkError error) {
                return failed(error);
            }
            return channel.subscribe(Protocol.HOST_NETWORK_DOWNLOAD, message, listener, scope);
        }
    }
}
