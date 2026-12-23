package io.github.litheidea.plugin.sdk;

import static java.util.Arrays.asList;
import static java.util.Collections.singletonMap;
import static org.junit.jupiter.api.Assertions.assertEquals;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.Map;
import org.junit.jupiter.api.Test;

class TerminalProviderTest {
    @Test void writesManifestEntry() throws IOException {
        byte[] data = Files.readAllBytes(Paths.get("../../../contract/v1/fixtures/ui/native-terminal.plugin.json"));
        Map<String, Object> manifest = Json.object(Json.parse(new String(data, StandardCharsets.UTF_8)));
        TerminalProvider provider = new TerminalProvider("dev.lithe.test.terminal.main", "Test Terminal",
            "lib/terminal.dylib", "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
            .variant("A", "managed", "child", asList("local"), asList("interactive"))
            .variant("B", "stream", "canvas", asList("local", "remote"), asList("interactive", "hiddenStart"));
        assertEquals(manifest.get("activationEvents"), asList(provider.activationEvent()));
        assertEquals(manifest.get("permissions"), asList("ui.contribute", TerminalProvider.PERMISSION));
        assertEquals(Json.object(manifest.get("ui")).get("terminalProviders"),
            Json.parse(Json.stringify(asList(provider.toMap()))));
        Map<String, Object> icon = singletonMap("host", "terminal");
        assertEquals(icon, provider.icon(icon).toMap().get("icon"));
    }
}
