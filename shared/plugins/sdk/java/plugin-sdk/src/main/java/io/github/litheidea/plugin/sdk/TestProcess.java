package io.github.litheidea.plugin.sdk;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Objects;

/** A host-owned child process of a standalone test runner. */
public final class TestProcess {
    private TestProcess() {}

    /** Copy the run/start request and bind it to the current invocation's runID. */
    public static Map<String, Object> of(String runID, Map<String, ?> start) {
        Map<String, Object> result = new LinkedHashMap<>(start);
        result.put("testRunID", Objects.requireNonNull(runID));
        return Collections.unmodifiableMap(result);
    }
}
