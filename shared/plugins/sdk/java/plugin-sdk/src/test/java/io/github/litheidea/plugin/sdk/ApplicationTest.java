package io.github.litheidea.plugin.sdk;

import static io.github.litheidea.plugin.sdk.Fixtures.map;
import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.Collections;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

final class ApplicationTest {
    @Test
    void applicationRepliesKeepArgumentBoundaries() {
        assertEquals(map("targets", Collections.emptyList()), Application.targets(Collections.emptyList()));
        assertEquals(map("arguments", Collections.emptyList()), Application.launch(Collections.emptyList()));
        List<Map<String, Object>> files = Collections.singletonList(map("name", "args", "contents", "demo.App"));
        List<String> argv = Collections.singletonList("two words");
        assertEquals(map("arguments", argv, "temporaryFiles", files), Application.launch(argv, files));
    }
}
