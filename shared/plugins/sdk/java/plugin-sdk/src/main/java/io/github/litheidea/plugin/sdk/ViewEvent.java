package io.github.litheidea.plugin.sdk;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * The params of one call to a view function: the function a tool window or
 * settings region names in {@code view.function}. Declare it with
 * {@link Backend#view}; the SDK reads the params into this event and answers
 * the handler's {@link ViewResult}.
 *
 * <p>Contract: {@code contract/v1/README.md} ("Plugin views"). View and canvas
 * nodes stay plain JSON maps shaped as {@code plugin-ui.schema.json} describes;
 * Core checks every result before the host draws it.
 */
public final class ViewEvent {
    static final String INVALID_EVENT = "sdk.view.invalidEvent";

    /** Why the host called the view function. */
    public enum Kind {
        /** The view became visible; answer a whole view. */
        OPEN("open"),
        /** The view went away. A scoped handler may offer release after cleanup. */
        CLOSE("close"),
        CLICK("click"),
        CHANGE("change"),
        SELECT("select"),
        ACTIVATE("activate"),
        VIEWPORT("viewport"),
        /**
         * The view's width stopped changing, for a view with a canvas whose
         * {@code on} lists {@code resize}; {@link ViewEvent#width()} is the new width.
         */
        RESIZE("resize"),
        /** The effective or draft setting values changed. */
        SETTINGS("settings"),
        REFRESH("refresh"),
        EXPAND("expand"),
        LOAD_MORE("loadMore"),
        /** The user shared a final reply with the originating button. */
        AGENT_REPLY("agentReply"),
        AGENT_RELAY_START("agentRelayStart"),
        AGENT_RELAY_REPLY("agentRelayReply"),
        AGENT_RELAY_STOP("agentRelayStop");

        private final String wireName;

        Kind(String wireName) {
            this.wireName = wireName;
        }

        /** The name the contract uses, such as {@code open}. */
        public String wireName() {
            return wireName;
        }

        static Kind parse(String name) {
            for (Kind kind : values()) {
                if (kind.wireName.equals(name)) {
                    return kind;
                }
            }
            return null;
        }
    }

    /** The visible part of a canvas, in view-box coordinates. */
    public static final class Viewport {
        private final double x;
        private final double y;
        private final double width;
        private final double height;

        Viewport(double x, double y, double width, double height) {
            this.x = x;
            this.y = y;
            this.width = width;
            this.height = height;
        }

        public double x() {
            return x;
        }

        public double y() {
            return y;
        }

        public double width() {
            return width;
        }

        public double height() {
            return height;
        }
    }

    private final Kind kind;
    private final String instance;
    private final String toolWindowId;
    private final String settingRegionId;
    private final String language;
    private final Map<String, Object> effective;
    private final Map<String, Object> draft;
    private final String node;
    private final String canvas;
    private final Object value;
    private final String setting;
    private final String item;
    private final String cursor;
    private final Viewport viewport;
    private final Double width;
    private final boolean agentDrafts;
    private final boolean agentPicker;
    private final boolean agentRelays;
    private final boolean agentWorkspaceRelays;

    private ViewEvent(Map<String, Object> params) {
        kind = Kind.parse(required(params, "event"));
        if (kind == null) {
            throw invalid();
        }
        instance = required(params, "instance");
        Map<String, Object> surface = object(params.get("surface"));
        toolWindowId = optional(surface, "toolWindowID");
        settingRegionId = optional(surface, "settingRegionID");
        if ((toolWindowId == null) == (settingRegionId == null)) {
            throw invalid();
        }
        language = required(params, "language");
        Map<String, Object> settings = object(params.get("settings"));
        effective = Collections.unmodifiableMap(new LinkedHashMap<>(object(settings.get("effective"))));
        draft = Collections.unmodifiableMap(new LinkedHashMap<>(object(settings.get("draft"))));
        node = optional(params, "node");
        canvas = optional(params, "canvas");
        value = params.get("value");
        if (value != null && !(value instanceof String || value instanceof Boolean || value instanceof Number)) {
            throw invalid();
        }
        setting = optional(params, "setting");
        item = optional(params, "item");
        cursor = optional(params, "cursor");
        Object box = params.get("viewport");
        if (box == null) {
            viewport = null;
        } else {
            Map<String, Object> area = object(box);
            viewport = new Viewport(number(area, "x"), number(area, "y"), number(area, "width"), number(area, "height"));
        }
        width = params.get("width") == null ? null : number(params, "width");
        Object flag = params.get("agentDrafts");
        if (flag != null && !(flag instanceof Boolean)) {
            throw invalid();
        }
        agentDrafts = Boolean.TRUE.equals(flag);
        if (agentDrafts && toolWindowId == null) {
            throw invalid();
        }
        Object picker = params.get("agentPicker");
        if (picker != null && !(picker instanceof Boolean)) {
            throw invalid();
        }
        agentPicker = Boolean.TRUE.equals(picker);
        if (agentPicker && !agentDrafts) {
            throw invalid();
        }
        Object relays = params.get("agentRelays");
        if (relays != null && !(relays instanceof Boolean)) {
            throw invalid();
        }
        agentRelays = Boolean.TRUE.equals(relays);
        Object workspace = params.get("agentWorkspaceRelays");
        agentWorkspaceRelays = Boolean.TRUE.equals(workspace);
        if ((workspace != null && !(workspace instanceof Boolean)) || (agentWorkspaceRelays && !agentRelays)) {
            throw invalid();
        }
        if (agentRelays && toolWindowId == null) {
            throw invalid();
        }
        if (kind == Kind.AGENT_RELAY_START || kind == Kind.AGENT_RELAY_STOP || kind == Kind.AGENT_RELAY_REPLY) {
            boolean valid = kind == Kind.AGENT_RELAY_REPLY
                    ? value instanceof String && !((String) value).trim().isEmpty() : value == null;
            if (!agentRelays || node == null || node.isEmpty() || !valid) {
                throw invalid();
            }
        }
        if (kind == Kind.AGENT_REPLY
                && (!agentDrafts || node == null || node.isEmpty() || !(value instanceof String) || ((String) value).isEmpty())) {
            throw invalid();
        }
    }

    /**
     * Reads the params the host sent. An optional field that is null counts
     * as absent.
     *
     * @throws PluginSdkError {@code sdk.view.invalidEvent} when a required field
     *     is missing or a field has the wrong type
     */
    public static ViewEvent parse(Map<String, ?> params) {
        if (params == null) {
            throw invalid();
        }
        @SuppressWarnings("unchecked")
        Map<String, Object> fields = (Map<String, Object>) params;
        return new ViewEvent(fields);
    }

    /** Whether this tool window may offer an agent draft. */
    public boolean agentDrafts() {
        return agentDrafts;
    }

    /** Button field for a draft the user can inspect and edit before sending. */
    public static Map<String, String> agentDraft(String thread, String text) {
        return agentDraft(thread, text, null);
    }

    /** Whether native participant controls and click-to-preview buttons are available. */
    public boolean agentPicker() {
        return agentPicker;
    }

    /** Bind the draft to the opaque value selected in an agentTarget. */
    public static Map<String, String> agentDraft(String thread, String text, String recipient) {
        Map<String, String> draft = new LinkedHashMap<>();
        draft.put("thread", thread);
        draft.put("text", text);
        if (recipient != null) {
            draft.put("recipient", recipient);
        }
        return Collections.unmodifiableMap(draft);
    }

    /** Whether the host offers paired exchanges in this tool window. */
    public boolean agentRelays() {
        return agentRelays;
    }

    /** Whether proposals without a document binding are supported. */
    public boolean agentWorkspaceRelays() {
        return agentWorkspaceRelays;
    }

    /** An inert workspace proposal. The user still has to grant this run. */
    public static Map<String, Object> workspaceRelay(String run, int step, String text) {
        Map<String, Object> proposal = new LinkedHashMap<>();
        proposal.put("run", run);
        proposal.put("step", step);
        proposal.put("scope", "workspace");
        proposal.put("text", text);
        return Collections.unmodifiableMap(proposal);
    }

    /** An inert step. The host owns provider selection and the expiring grant. */
    public static Map<String, Object> agentRelay(String run, int step, String documentID, long version, String text) {
        Map<String, Object> proposal = new LinkedHashMap<>();
        proposal.put("run", run);
        proposal.put("step", step);
        proposal.put("documentID", documentID);
        proposal.put("version", version);
        proposal.put("text", text);
        return Collections.unmodifiableMap(proposal);
    }

    public Kind kind() {
        return kind;
    }

    /** Host-chosen; each {@link Kind#OPEN} starts a new instance. */
    public String instance() {
        return instance;
    }

    /** The tool window being drawn, or null for a settings region. */
    public String toolWindowId() {
        return toolWindowId;
    }

    /** The settings region being drawn, or null for a tool window. */
    public String settingRegionId() {
        return settingRegionId;
    }

    /** Interface language tag, such as {@code en} or {@code zh-Hans}; return view text in it. */
    public String language() {
        return language;
    }

    /** Saved setting values in force, by setting ID; unmodifiable. */
    public Map<String, Object> effective() {
        return effective;
    }

    /** Values changed in the open settings window but not applied; empty in a tool window. Unmodifiable. */
    public Map<String, Object> draft() {
        return draft;
    }

    /** The node acted on: the group inside a canvas, the tree for an item; or null. */
    public String node() {
        return node;
    }

    /** A click inside a canvas, and a viewport event: the canvas ID; or null. */
    public String canvas() {
        return canvas;
    }

    /**
     * A change: a {@code String}, a {@code Boolean} for a toggle, or the bound
     * setting's new draft value typed as the setting stores it; or null.
     */
    public Object value() {
        return value;
    }

    /** A change of a control bound to a setting: the setting ID; or null. */
    public String setting() {
        return setting;
    }

    /** A select or activate event: the tree item ID; or null. */
    /** Opaque tree continuation on loadMore; null otherwise. */
    public String cursor() { return cursor; }

    public String item() {
        return item;
    }

    /** A viewport event: the visible part of the canvas; or null. */
    public Viewport viewport() {
        return viewport;
    }

    /**
     * The width in points the host lays the view out in, on every event from a
     * host that reports it; or null. List {@code resize} in a canvas's
     * {@code on} only when it is present: a host without it may refuse the canvas.
     */
    public Double width() {
        return width;
    }

    private static PluginSdkError invalid() {
        return new PluginSdkError(INVALID_EVENT, "Invalid view event.");
    }

    private static String required(Map<String, Object> object, String key) {
        String text = optional(object, key);
        if (text == null) {
            throw invalid();
        }
        return text;
    }

    private static String optional(Map<String, Object> object, String key) {
        Object value = object.get(key);
        if (value == null) {
            return null;
        }
        if (!(value instanceof String)) {
            throw invalid();
        }
        return (String) value;
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> object(Object value) {
        if (!(value instanceof Map)) {
            throw invalid();
        }
        return (Map<String, Object>) value;
    }

    private static double number(Map<String, Object> object, String key) {
        Object value = object.get(key);
        if (!(value instanceof Number)) {
            throw invalid();
        }
        return ((Number) value).doubleValue();
    }
}
