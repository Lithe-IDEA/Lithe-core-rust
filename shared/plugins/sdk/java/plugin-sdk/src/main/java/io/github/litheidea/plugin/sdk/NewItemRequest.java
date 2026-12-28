package io.github.litheidea.plugin.sdk;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Request and answers of a project tree {@code ui.newItems} function (API-03, API-33).
 * The host creates a single file or directory under the selected folder.
 */
public final class NewItemRequest {
    private final String action;
    private final String directory;
    private final String sourceRoot;
    private final String variant;
    private final String name;
    private final String language;

    private NewItemRequest(Map<String, Object> values) {
        action = required(values, "actionID");
        directory = required(values, "directory");
        sourceRoot = values.containsKey("sourceRoot") ? required(values, "sourceRoot") : null;
        variant = values.containsKey("variantID") ? required(values, "variantID") : null;
        name = required(values, "name");
        language = required(values, "language");
    }

    private static String required(Map<String, Object> values, String key) {
        String value = Json.string(values, key);
        if (value == null) {
            throw new Json.JsonException("Expected a string for " + key);
        }
        return value;
    }

    /** Decode the parameters passed to the backend function. */
    public static NewItemRequest from(Object params) {
        return new NewItemRequest(Json.object(params));
    }

    public String actionId() { return action; }
    public String directory() { return directory; }

    /** A workspace-relative path, empty for the workspace root or null for inference. */
    public String sourceRoot() { return sourceRoot; }

    /** The chosen variant, or null when none are declared. */
    public String variantId() { return variant; }
    public String name() { return name; }
    public String language() { return language; }

    /** Propose one UTF-8 file relative to the selected directory. */
    public static Map<String, Object> file(String path, String text) {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("path", path);
        result.put("text", text);
        return result;
    }

    /** Propose a new directory relative to the selected directory. */
    public static Map<String, Object> directory(String path) {
        return Collections.singletonMap("path", path);
    }

    /** Leave the name dialog open and show a localized reason. */
    public static Map<String, Object> error(String message) {
        return Collections.singletonMap("error", message);
    }
}
