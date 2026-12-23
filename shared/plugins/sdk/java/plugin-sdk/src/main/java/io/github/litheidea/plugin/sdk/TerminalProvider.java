package io.github.litheidea.plugin.sdk;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Authors a ui.terminalProviders entry, not a backend terminal grant. */
public final class TerminalProvider {
    public static final String PERMISSION = "terminal.provide";
    private final String id;
    private final String title;
    private Map<String, Object> icon;
    private final Map<String, Object> nativeView = new LinkedHashMap<>();
    private final List<Map<String, Object>> variants = new ArrayList<>();

    public TerminalProvider(String id, String title, String library, String sha256) {
        this.id = id;
        this.title = title;
        nativeView.put("library", library);
        nativeView.put("sha256", sha256);
    }

    public TerminalProvider maxPending(int limit) {
        nativeView.put("maxPending", limit);
        return this;
    }

    /** A UI icon: {@code host}, or {@code path} with optional {@code darkPath} and {@code mode}. */
    public TerminalProvider icon(Map<String, Object> declaration) {
        icon = new LinkedHashMap<>(declaration);
        return this;
    }

    public TerminalProvider variant(String name, String session, String surface,
                                    List<String> authority, List<String> features) {
        Map<String, Object> row = new LinkedHashMap<>();
        row.put("id", name);
        row.put("session", session);
        row.put("surface", surface);
        row.put("authority", new ArrayList<>(authority));
        row.put("features", new ArrayList<>(features));
        variants.add(row);
        return this;
    }

    public String activationEvent() { return "onTerminalProvider:" + id; }

    public Map<String, Object> toMap() {
        Map<String, Object> entry = new LinkedHashMap<>();
        entry.put("id", id);
        entry.put("title", title);
        if (icon != null) {
            entry.put("icon", new LinkedHashMap<>(icon));
        }
        entry.put("nativeView", new LinkedHashMap<>(nativeView));
        entry.put("variants", new ArrayList<>(variants));
        return entry;
    }
}
