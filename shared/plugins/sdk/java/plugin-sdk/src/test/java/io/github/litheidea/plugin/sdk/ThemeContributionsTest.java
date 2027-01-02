package io.github.litheidea.plugin.sdk;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.Collections;
import org.junit.jupiter.api.Test;

class ThemeContributionsTest {
    @Test void writesTheManifestFixture() throws IOException {
        byte[] bytes = Files.readAllBytes(Paths.get("../../../contract/v1/fixtures/manifest/themes.plugin.json"));
        Object expected = Json.object(Json.parse(new String(bytes, StandardCharsets.UTF_8))).get("contributes");
        ThemeContributions data = new ThemeContributions()
            .add(new ThemeContributions.Theme("dusk", "Dusk", "dark")
                .color("ui.primary", "#AADDEE")
                .color("plugin.dev.lithe.test.themes.badge", "#FC0")
                .syntax("keyword", "#ABC")
                .inherit("default-dark")
                .palette("warm", "#FFB955")
                .scope("entity.name.function", "@warm", "italic")
                .semantic("method.declaration", "#ACF", "bold"))
            .color("badge", "Status badge background", "#234", "#ABC");
        assertEquals(expected, Json.parse(Json.stringify(data.toMap())));
    }

    @Test void writesTheSnippetFixture() throws IOException {
        byte[] bytes = Files.readAllBytes(Paths.get("../../../contract/v1/fixtures/manifest/snippets.plugin.json"));
        Object expected = Json.object(Json.parse(new String(bytes, StandardCharsets.UTF_8))).get("contributes");
        ThemeContributions data = new ThemeContributions().snippet(
            "forr", "for ${1:item} in ${2:items} {\n\t$0\n}", "Loop over a list", Collections.singletonList("sample"));
        assertEquals(expected, Json.parse(Json.stringify(data.toMap())));
    }
}
