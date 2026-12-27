package io.github.litheidea.plugin.sdk;

import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Replies of a workspace application with a target picker and an argument planner. */
public final class Application {
    private Application() {}

    /** Fill a declared text field and any related text fields as one choice. */
    public static Map<String, Object> target(String title, String detail, Map<String, String> values) {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("title", title);
        if (detail != null && !detail.isEmpty()) {
            result.put("detail", detail);
        }
        result.put("values", new LinkedHashMap<>(values));
        return Collections.unmodifiableMap(result);
    }

    /** Build the target-list reply. Each item comes from target(). */
    public static Map<String, Object> targets(List<Map<String, Object>> items) {
        return Collections.singletonMap("targets", new ArrayList<>(items));
    }

    /** Plan an argument prefix for the declared tool. */
    public static Map<String, Object> launch(List<String> arguments) {
        return launch(arguments, Collections.emptyList());
    }

    /** Include run/start temporary files. The host appends user arguments. */
    public static Map<String, Object> launch(List<String> arguments, List<Map<String, Object>> files) {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("arguments", new ArrayList<>(arguments));
        if (!files.isEmpty()) {
            result.put("temporaryFiles", new ArrayList<>(files));
        }
        return Collections.unmodifiableMap(result);
    }
}
