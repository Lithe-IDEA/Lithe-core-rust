package io.github.litheidea.plugin.sdk;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** API-33 optionSource decoder input and ordered display options for a project starter. */
public final class GeneratorOptions {
    private final String defaultValue;
    private final List<Map<String, Object>> selectors = new ArrayList<>();
    private final List<Map<String, Object>> items = new ArrayList<>();
    private final Map<String, List<String>> availableFor = new LinkedHashMap<>();

    /** Public service JSON, passed without a workspace. */
    public static Map<String, Object> metadata(Map<String, Object> params) {
        return Json.object(params.get("metadata"));
    }

    /** Supply a selector value present in the list. */
    public GeneratorOptions(String defaultValue) {
        this.defaultValue = defaultValue;
    }

    public GeneratorOptions selector(String value, String title) {
        selectors.add(option(value, title));
        return this;
    }

    /** Null group and description are omitted. */
    public GeneratorOptions item(String value, String title, String group, String description) {
        Map<String, Object> item = option(value, title);
        if (group != null) {
            item.put("group", group);
        }
        if (description != null) {
            item.put("description", description);
        }
        items.add(item);
        return this;
    }

    /** Restrict an item to these selector IDs. Omit for unrestricted items. */
    public GeneratorOptions availableFor(String item, List<String> values) {
        availableFor.put(item, new ArrayList<>(values));
        return this;
    }

    /** The result to return from the handler. */
    public Map<String, Object> build() {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("default", defaultValue);
        result.put("selectors", new ArrayList<>(selectors));
        result.put("items", new ArrayList<>(items));
        if (!availableFor.isEmpty()) {
            result.put("availableFor", new LinkedHashMap<>(availableFor));
        }
        return result;
    }

    private static Map<String, Object> option(String value, String title) {
        Map<String, Object> option = new LinkedHashMap<>();
        option.put("value", value);
        option.put("title", title);
        return option;
    }
}
