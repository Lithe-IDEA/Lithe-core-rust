package io.github.litheidea.plugin.sdk;

import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.regex.Pattern;

/**
 * Wire constants and validation shared with Lithe's Rust Core
 * ({@code rust/crates/plugin-rpc/src/} in the Lithe
 * repository) and the Node.js
 * SDK. The SDK checks the same rules locally so a plugin author sees a mistake
 * when registering a handler instead of as a refused session at runtime.
 */
public final class Protocol {
    /** The version of each protocol this SDK speaks; the host offers it in {@code initialize}. */
    public static final int FUNCTIONS_VERSION = 0;
    /**
     * The newest build protocol version ({@code buildProviders} 1 adds
     * {@code lithe/build/runEntrypoints}). The SDK also speaks every earlier
     * version and answers the newest one the host offers.
     */
    public static final int BUILD_VERSION = 1;
    public static final int LOGGING_VERSION = 0;
    public static final int KEYMAP_IMPORT_VERSION = 0;

    public static final String INITIALIZE = "initialize";
    public static final String INITIALIZED = "initialized";
    public static final String SHUTDOWN = "shutdown";
    public static final String EXIT = "exit";
    public static final String CANCEL_REQUEST = "$/cancelRequest";
    public static final String FUNCTION_INVOKE = "lithe/function/invoke";
    public static final String FUNCTION_REGISTER = "lithe/function/register";
    public static final String FUNCTION_UNREGISTER = "lithe/function/unregister";
    public static final String FUNCTION_PROGRESS = "lithe/function/progress";
    public static final String BUILD_MODEL = "lithe/build/model";
    public static final String BUILD_DEPENDENCIES = "lithe/build/dependencies";
    public static final String BUILD_EXECUTE = "lithe/build/execute";
    public static final String BUILD_TEST = "lithe/build/test";
    public static final String BUILD_DISCOVER_TESTS = "lithe/build/discoverTests";
    public static final String BUILD_PREPARE_DEBUG = "lithe/build/prepareDebug";
    public static final String BUILD_PREPARE_RUN = "lithe/build/prepareRun";
    public static final String BUILD_RUN_ENTRYPOINTS = "lithe/build/runEntrypoints";
    public static final String BUILD_PROGRESS = "lithe/build/progress";

    /**
     * Backend-to-host requests. The host may add methods;
     * {@link Host#request} sends any {@code lithe/host/*} method, and
     * {@code getCapabilities} says which ones the session may call.
     */
    public static final String HOST_TERMINAL_CREATE = "lithe/host/terminal/create";
    public static final String HOST_TERMINAL_SHOW = "lithe/host/terminal/show";
    public static final String HOST_TERMINAL_CLOSE = "lithe/host/terminal/close";
    public static final String HOST_TERMINAL_REOPEN = "lithe/host/terminal/reopen";
    public static final String HOST_TERMINAL_DISPOSE = "lithe/host/terminal/dispose";
    public static final String HOST_TERMINAL_ON_EXIT = "lithe/host/terminal/onExit";
    public static final String HOST_PREFIX = "lithe/host/";
    public static final String HOST_CREDENTIALS_GET = "lithe/host/credentials/get";
    public static final String HOST_CREDENTIALS_SET = "lithe/host/credentials/set";
    public static final String HOST_CREDENTIALS_DELETE = "lithe/host/credentials/delete";
    public static final String HOST_GET_CAPABILITIES = "lithe/host/getCapabilities";
    public static final String HOST_SUBSCRIPTIONS_DISPOSE = "lithe/host/subscriptions/dispose";
    public static final String HOST_BUILD_GET_OPTIONS = "lithe/host/build/getOptions";
    public static final String HOST_BUILD_WATCH_CONFIGURATION = "lithe/host/build/watchConfiguration";
    public static final String HOST_WORKSPACE_LIST_CONTEXTS = "lithe/host/workspace/listContexts";
    public static final String HOST_WORKSPACE_GET_CONTEXT = "lithe/host/workspace/getContext";
    public static final String HOST_WORKSPACE_GET_FOLDERS = "lithe/host/workspace/getFolders";
    public static final String HOST_WORKSPACE_GET_HOST_PATHS = "lithe/host/workspace/getHostPaths";
    public static final String HOST_WORKSPACE_RETAIN = "lithe/host/workspace/retain";
    public static final String HOST_WORKSPACE_RECENT_PROJECTS_LIST = "lithe/host/workspace/recentProjects.list";
    public static final String HOST_WORKSPACE_RECENT_PROJECTS_EDIT = "lithe/host/workspace/recentProjects.edit";
    public static final String HOST_WORKSPACE_RECENT_PROJECTS_SET_CAPACITY = "lithe/host/workspace/recentProjects.setCapacity";
    public static final String HOST_WORKSPACE_READ_DIRECTORY = "lithe/host/workspace/readDirectory";
    public static final String HOST_WORKSPACE_STAT = "lithe/host/workspace/stat";
    public static final String HOST_WORKSPACE_READ_FILE = "lithe/host/workspace/readFile";
    public static final String HOST_WORKSPACE_WATCH = "lithe/host/workspace/watch";
    public static final String HOST_WORKSPACE_FIND_FILES = "lithe/host/workspace/findFiles";
    public static final String HOST_WORKSPACE_FIND_TEXT = "lithe/host/workspace/findText";
    public static final String HOST_WORKSPACE_CREATE = "lithe/host/workspace/create";
    public static final String HOST_WORKSPACE_RENAME = "lithe/host/workspace/rename";
    public static final String HOST_WORKSPACE_COPY = "lithe/host/workspace/copy";
    public static final String HOST_WORKSPACE_TRASH = "lithe/host/workspace/trash";
    public static final String HOST_DOCUMENTS_LIST = "lithe/host/documents/list";
    public static final String HOST_DOCUMENTS_GET_SNAPSHOT = "lithe/host/documents/getSnapshot";
    public static final String HOST_DOCUMENTS_WATCH = "lithe/host/documents/watch";
    public static final String HOST_DOCUMENTS_SAVE = "lithe/host/documents/save";
    public static final String HOST_DOCUMENTS_SAVE_AS = "lithe/host/documents/saveAs";
    public static final String HOST_DOCUMENTS_CLOSE = "lithe/host/documents/close";
    public static final String HOST_EDITOR_REGISTER_ACTIONS = "lithe/host/editor/registerActions";
    public static final String HOST_EDITOR_REGISTER_PROVIDERS = "lithe/host/editor/registerProviders";
    public static final String HOST_EDITOR_GET_ACTIVE = "lithe/host/editor/getActive";
    public static final String HOST_EDITOR_GET_SELECTIONS = "lithe/host/editor/getSelections";
    public static final String HOST_EDITOR_APPLY_EDITS = "lithe/host/editor/applyEdits";
    public static final String HOST_EDITOR_REPLACE_SELECTIONS = "lithe/host/editor/replaceSelections";
    public static final String HOST_EDITOR_INSERT_TEXT = "lithe/host/editor/insertText";
    public static final String HOST_EDITOR_OPEN = "lithe/host/editor/open";
    public static final String HOST_EDITOR_REVEAL = "lithe/host/editor/reveal";
    public static final String HOST_TESTS_START = "lithe/host/tests/start";
    public static final String HOST_TESTS_RESULTS = "lithe/host/tests/results";
    public static final String HOST_OPERATIONS_READ_OUTPUT = "lithe/host/operations/readOutput";
    public static final String HOST_OPERATIONS_LIST = "lithe/host/operations/list";
    public static final String HOST_OPERATIONS_STOP = "lithe/host/operations/stop";
    public static final String HOST_DIAGNOSTICS_READ = "lithe/host/diagnostics/read";
    public static final String HOST_DIAGNOSTICS_CHECK_DOCUMENT = "lithe/host/diagnostics/checkDocument";
    public static final String HOST_SYMBOLS_QUERY = "lithe/host/symbols/query";
    public static final String HOST_BUILD_INSPECT = "lithe/host/build/inspect";
    public static final String HOST_BUILD_RELOAD = "lithe/host/build/reload";
    public static final String HOST_BUILD_SET_OPTION = "lithe/host/build/setOption";
    public static final String HOST_BUILD_EXECUTE = "lithe/host/build/execute";
    public static final String HOST_RUN_LIST_CONFIGURATIONS = "lithe/host/run/listConfigurations";
    public static final String HOST_RUN_START_CONFIGURATION = "lithe/host/run/startConfiguration";
    public static final String HOST_RUN_RESTART_OPERATION = "lithe/host/run/restartOperation";
    public static final String HOST_RUN_ENSURE_CONFIGURATION = "lithe/host/run/ensureConfiguration";
    public static final String HOST_WINDOW_SHOW_QUICK_PICK = "lithe/host/window/showQuickPick";
    public static final String HOST_WINDOW_SHOW_INPUT_BOX = "lithe/host/window/showInputBox";
    public static final String HOST_WORKSPACE_REQUEST_TRUST = "lithe/host/workspace/requestTrust";
    public static final String HOST_WORKSPACE_OPEN_FOLDER = "lithe/host/workspace/openFolder";
    public static final String HOST_WINDOW_OPEN_SETTINGS = "lithe/host/window/openSettings";
    public static final String HOST_WINDOW_SET_VIEW_BADGE = "lithe/host/window/setViewBadge";
    public static final String HOST_EDITOR_SHOW_WORKSPACE_CHANGES = "lithe/host/editor/showWorkspaceChanges";
    public static final String HOST_SETTINGS_WATCH = "lithe/host/settings/watch";
    public static final String HOST_SETTINGS_DID_CHANGE = "lithe/host/settings/didChange";
    public static final String HOST_WINDOW_SHOW_VIEW = "lithe/host/window/showView";
    public static final String HOST_PREVIEW_OPEN_MARKDOWN = "lithe/host/preview/openMarkdown";
    public static final String HOST_EDITOR_SHOW_DIFF = "lithe/host/editor/showDiff";
    public static final String HOST_EDITOR_OPEN_VIEW = "lithe/host/editor/openView";
    public static final String HOST_AI_GENERATE = "lithe/host/ai/generate";
    public static final String HOST_VIEWS_REFRESH = "lithe/host/views/refresh";
    public static final String HOST_VIEWS_NOTIFY = "lithe/host/views/notify";
    public static final String HOST_OUTPUT_CREATE = "lithe/host/output/create";
    public static final String HOST_OUTPUT_APPEND = "lithe/host/output/append";
    public static final String HOST_OUTPUT_CLEAR = "lithe/host/output/clear";
    public static final String HOST_OUTPUT_SHOW = "lithe/host/output/show";
    public static final String HOST_OUTPUT_DISPOSE = "lithe/host/output/dispose";
    public static final String HOST_PROGRESS_CREATE = "lithe/host/progress/create";
    public static final String HOST_PROGRESS_REPORT = "lithe/host/progress/report";
    public static final String HOST_PROGRESS_END = "lithe/host/progress/end";
    public static final String HOST_STATUS_BAR_SET_ITEM = "lithe/host/statusBar/setItem";
    public static final String HOST_STATUS_BAR_REMOVE_ITEM = "lithe/host/statusBar/removeItem";
    public static final String HOST_CLIPBOARD_READ_TEXT = "lithe/host/clipboard/readText";
    public static final String HOST_CLIPBOARD_WRITE_TEXT = "lithe/host/clipboard/writeText";
    public static final String HOST_WORKSPACE_REVEAL = "lithe/host/workspace/reveal";
    public static final String HOST_WORKSPACE_SET_DIRECTORY_TYPES = "lithe/host/workspace/setDirectoryTypes";
    public static final String HOST_WORKSPACE_SET_DIRECTORY_MARKS = "lithe/host/workspace/setDirectoryMarks";
    public static final String HOST_WORKSPACE_REGISTER_SEARCH_PROVIDER = "lithe/host/workspace/registerSearchProvider";
    public static final String HOST_NETWORK_REQUEST = "lithe/host/network/request";
    public static final String HOST_NETWORK_DOWNLOAD = "lithe/host/network/download";
    public static final String HOST_THEMES_REGISTER = "lithe/host/themes/register";
    public static final String HOST_PREVIEW_OPEN_HTML = "lithe/host/preview/openHTML";
    public static final String HOST_BROWSER_OPEN_EXTERNAL = "lithe/host/browser/openExternal";
    public static final String HOST_WINDOW_SHOW_INFORMATION = "lithe/host/window/showInformation";
    public static final String HOST_WINDOW_SHOW_WARNING = "lithe/host/window/showWarning";
    public static final String HOST_WINDOW_SHOW_ERROR = "lithe/host/window/showError";

    /** Cross-plugin calls Core relays. */
    public static final String HOST_FUNCTIONS_PROVIDERS = "lithe/host/functions/providers";
    public static final String HOST_FUNCTIONS_INVOKE = "lithe/host/functions/invoke";

    /** Channels to other plugins (plan API-35), which Core answers. */
    public static final String HOST_GIT_STAGED_CHANGES = "lithe/host/git/stagedChanges";
    public static final String HOST_GIT_REPOSITORIES = "lithe/host/git/repositories";
    public static final String HOST_TOOLS_RESOLVE = "lithe/host/tools/resolve";
    public static final String HOST_CHANNELS_PEERS = "lithe/host/channels/peers";
    public static final String HOST_CHANNELS_OPEN = "lithe/host/channels/open";
    public static final String HOST_CHANNELS_SEND = "lithe/host/channels/send";
    public static final String HOST_CHANNELS_CLOSE = "lithe/host/channels/close";
    public static final String HOST_CHANNELS_DID_OPEN = "lithe/host/channels/didOpen";
    public static final String HOST_CHANNELS_DID_RECEIVE = "lithe/host/channels/didReceive";
    public static final String HOST_CHANNELS_DID_CLOSE = "lithe/host/channels/didClose";
    public static final String HOST_CHANNELS_DID_CHANGE_PEERS = "lithe/host/channels/didChangePeers";

    /** Native agent sessions and agent usage totals (plan API-45), which Core answers. */
    public static final String HOST_AGENTS_WRITE = "lithe/host/agents/write";
    public static final String HOST_AGENTS_REPORT = "lithe/host/agents/report";
    public static final String HOST_AGENTS_USAGE = "lithe/host/agents/usage";

    /** Host-to-backend notifications. */
    public static final String HOST_DID_CHANGE_CONTEXTS = "lithe/host/workspace/didChangeContexts";
    public static final String HOST_SUBSCRIPTION_NOTIFY = "lithe/host/subscriptions/notify";
    public static final String HOST_COMMAND_DID_RUN = "lithe/host/commands/didRun";
    public static final String HOST_AGENTS_DID_START = "lithe/host/agents/didStart";
    public static final String HOST_AGENTS_DID_OUTPUT = "lithe/host/agents/didOutput";
    public static final String HOST_AGENTS_DID_PROMPT = "lithe/host/agents/didPrompt";
    public static final String HOST_AGENTS_DID_ANSWER_QUESTION = "lithe/host/agents/didAnswerQuestion";
    public static final String HOST_AGENTS_DID_CANCEL = "lithe/host/agents/didCancel";
    public static final String HOST_AGENTS_DID_DECIDE_PERMISSION = "lithe/host/agents/didDecidePermission";
    public static final String HOST_AGENTS_DID_SET_CONFIG_OPTION = "lithe/host/agents/didSetConfigOption";
    public static final String HOST_AGENTS_DID_EXIT = "lithe/host/agents/didExit";

    /** JSON-RPC and LSP error codes the SDK answers with. */
    public static final int PARSE_ERROR = -32700;
    public static final int INVALID_REQUEST = -32600;
    public static final int METHOD_NOT_FOUND = -32601;
    public static final int INVALID_PARAMS = -32602;
    public static final int INTERNAL_ERROR = -32603;
    public static final int SERVER_NOT_INITIALIZED = -32002;
    public static final int REQUEST_FAILED = -32000;
    public static final int REQUEST_CANCELLED = -32800;

    public static final int MAX_FUNCTIONS = 256;
    public static final int MAX_FUNCTION_ID_BYTES = 128;
    public static final int MAX_PLUGIN_ERROR_CODE_BYTES = 64;
    public static final int MAX_MESSAGE_BYTES = 1024;
    public static final int MAX_RESULT_BYTES = 1 << 20;
    public static final int MAX_BUILD_RESULT_BYTES = 32 * 1024 * 1024;
    public static final int MAX_BUILD_MESSAGE_BYTES = 4096;
    public static final int MAX_BUILD_OUTPUT_BYTES = 65536;
    /** Unanswered host requests Core allows a session; the SDK queues the rest. */
    public static final int MAX_PENDING_HOST_REQUESTS = 16;
    public static final int MAX_CREDENTIAL_SECRET_BYTES = 16 * 1024;
    /** The most root IDs one {@code getHostPaths} request names. */
    public static final int MAX_HOST_PATH_ROOTS = 256;
    /** Timeout Core gives a relayed call that names none. */
    public static final int RELAY_DEFAULT_TIMEOUT_MILLISECONDS = 60000;
    /** Longest timeout of a relayed call; the SDK sends a longer one unchanged and leaves the cap to Core. */
    public static final int RELAY_MAX_TIMEOUT_MILLISECONDS = 600000;
    public static final int MAX_PARENT_OPERATION_ID_BYTES = 128;

    static boolean buildProgress(String method) {
        return BUILD_EXECUTE.equals(method) || BUILD_TEST.equals(method) || BUILD_PREPARE_RUN.equals(method) || BUILD_PREPARE_DEBUG.equals(method);
    }

    private static final Pattern FUNCTION_SEGMENT = Pattern.compile("[a-z][A-Za-z0-9]*");
    private static final Pattern PLUGIN_ERROR_CODE = Pattern.compile("[A-Za-z][A-Za-z0-9._-]*");
    private static final Pattern KEY = Pattern.compile("[A-Za-z0-9._:-]{1,128}");
    private static final Pattern COMMAND_ID = Pattern.compile("[a-z0-9.-]{1,128}");
    private static final long MAX_SAFE_INTEGER = 9007199254740991L;

    private Protocol() {}

    /** Dot-separated lowerCamelCase segments, for example {@code snapshot.refresh}. */
    public static boolean isFunctionId(String value) {
        if (value == null || value.isEmpty() || utf8Length(value) > MAX_FUNCTION_ID_BYTES) {
            return false;
        }
        for (String segment : value.split("\\.", -1)) {
            if (!FUNCTION_SEGMENT.matcher(segment).matches()) {
                return false;
            }
        }
        return true;
    }

    /** The plugin error code alphabet Core forwards as {@code pluginErrorCode}. */
    public static boolean isPluginErrorCode(String value) {
        return value != null
                && utf8Length(value) <= MAX_PLUGIN_ERROR_CODE_BYTES
                && PLUGIN_ERROR_CODE.matcher(value).matches();
    }

    /**
     * The key alphabet of host services: 1-128 ASCII letters, digits,
     * {@code .}, {@code _}, {@code :}, or {@code -}. Credential keys, context
     * IDs, and subscription IDs use it.
     */
    public static boolean isCredentialKey(String value) {
        return value != null && KEY.matcher(value).matches();
    }

    /** {@code { contextID, generation }}, exactly, naming one generation of one workspace context. */
    public static boolean isContextReference(Object value) {
        if (!(value instanceof Map) || ((Map<?, ?>) value).size() != 2) {
            return false;
        }
        Map<?, ?> reference = (Map<?, ?>) value;
        Object id = reference.get("contextID");
        return id instanceof String && isCredentialKey((String) id) && isGeneration(reference.get("generation"));
    }

    /** A {@code parentOperationID}: a string of 1-128 UTF-8 bytes. */
    static boolean isParentOperationId(Object value) {
        if (!(value instanceof String)) {
            return false;
        }
        int bytes = utf8Length((String) value);
        return bytes >= 1 && bytes <= MAX_PARENT_OPERATION_ID_BYTES;
    }

    /** A command ID from the plugin's manifest: 1-128 of {@code [a-z0-9.-]}. */
    public static boolean isCommandId(String value) {
        return value != null && COMMAND_ID.matcher(value).matches();
    }

    /** A positive integer JSON can carry exactly. */
    static boolean isGeneration(Object value) {
        if (value instanceof Long || value instanceof Integer || value instanceof Short || value instanceof Byte) {
            long number = ((Number) value).longValue();
            return number >= 1 && number <= MAX_SAFE_INTEGER;
        }
        if (value instanceof Double || value instanceof Float) {
            double number = ((Number) value).doubleValue();
            return number >= 1 && number <= MAX_SAFE_INTEGER && number == Math.rint(number);
        }
        return false;
    }

    /** Cuts {@code value} to {@link #MAX_MESSAGE_BYTES} UTF-8 bytes without splitting a character. */
    public static String boundedText(String value) {
        return boundedText(value, MAX_MESSAGE_BYTES);
    }

    /** Cuts {@code value} to {@code limit} UTF-8 bytes without splitting a character. */
    public static String boundedText(String value, int limit) {
        String text = value == null ? "" : value;
        int used = 0;
        int index = 0;
        while (index < text.length()) {
            int codePoint = text.codePointAt(index);
            int size = codePoint < 0x80 ? 1 : codePoint < 0x800 ? 2 : codePoint < 0x10000 ? 3 : 4;
            if (used + size > limit) {
                return text.substring(0, index);
            }
            used += size;
            index += Character.charCount(codePoint);
        }
        return text;
    }

    /**
     * Methods reserved for the SDK. A plugin cannot install its own handler for
     * these, or send them to the host: the lifecycle belongs to the host's
     * session management, and {@code lithe/*} belongs to Lithe's typed contracts.
     */
    public static boolean isReservedMethod(String method) {
        return method.equals(INITIALIZE)
                || method.equals(INITIALIZED)
                || method.equals(SHUTDOWN)
                || method.equals(EXIT)
                || method.equals(CANCEL_REQUEST)
                || method.startsWith("lithe/");
    }

    static int utf8Length(String value) {
        return value.getBytes(StandardCharsets.UTF_8).length;
    }
}
