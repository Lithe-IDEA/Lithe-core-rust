package io.github.litheidea.plugin.sdk;

import static io.github.litheidea.plugin.sdk.Fixtures.map;
import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

final class RerunTest {
    @Test
    void preservesAnEmptySecondModeOnlyWhenSupplied() {
        assertEquals(
                map("function", "app.run", "data", map("debug", true)),
                Rerun.of("app.run", map("debug", true)));
        assertEquals(
                map("function", "app.run", "data", map("debug", true), "alternateData", map()),
                Rerun.of("app.run", map("debug", true), map()));
    }
}
