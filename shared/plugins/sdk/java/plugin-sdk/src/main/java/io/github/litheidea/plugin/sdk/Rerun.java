package io.github.litheidea.plugin.sdk;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;

/** Arguments for the rerun member of an API-23 run/start request. */
public final class Rerun {
    private Rerun() {}

    /** Repeat the original mode only. */
    public static Map<String, Object> of(String function, Map<String, ?> data) {
        return of(function, data, null);
    }

    /**
     * Offer the other mode for the same target. For a debug start, data
     * invokes Debug and alternateData invokes Run. A null alternateData
     * leaves the original single-mode behavior in place.
     */
    public static Map<String, Object> of(
            String function, Map<String, ?> data, Map<String, ?> alternateData) {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("function", Objects.requireNonNull(function));
        result.put("data", Objects.requireNonNull(data));
        if (alternateData != null) {
            result.put("alternateData", alternateData);
        }
        return Collections.unmodifiableMap(result);
    }
}
