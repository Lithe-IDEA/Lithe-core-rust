package io.github.litheidea.plugin.sdk;

import static io.github.litheidea.plugin.sdk.Fixtures.map;
import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.Map;
import org.junit.jupiter.api.Test;

final class TestProcessTest {
    @Test
    void childBelongsOnlyToTheCurrentTestRun() {
        Map<String, Object> start = map("label", "example", "testRunID", "previous");
        assertEquals(
                map("label", "example", "testRunID", "current"),
                TestProcess.of("current", start));
        assertEquals("previous", start.get("testRunID"));
    }
}
