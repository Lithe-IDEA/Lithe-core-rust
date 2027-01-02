package io.github.litheidea.plugin.sdk;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Builds the data-only contributes object for a manifest with ui 0 and ui.contribute. */
public final class ThemeContributions {
    private final List<Map<String, Object>> themes = new ArrayList<>();
    private final List<Map<String, Object>> colors = new ArrayList<>();
    private final List<Map<String, Object>> snippets = new ArrayList<>();

    /** A light or dark v1 theme. Unassigned roles inherit. */
    public static final class Theme {
        private final Map<String, Object> document = new LinkedHashMap<>();
        private final Map<String, String> colors = new LinkedHashMap<>();
        private final Map<String, String> syntax = new LinkedHashMap<>();
        private final Map<String, String> palette = new LinkedHashMap<>();
        private final List<Map<String, Object>> scopes = new ArrayList<>();
        private final Map<String, Object> semantic = new LinkedHashMap<>();

        public Theme(String id, String name, String type) {
            document.put("version", 1);
            document.put("id", id);
            document.put("name", name);
            document.put("type", type);
        }

        public Theme inherit(String base) { document.put("extends", base); return this; }
        public Theme color(String id, String color) { colors.put(id, color); return this; }
        public Theme syntax(String role, String color) { syntax.put(role, color); return this; }
        public Theme palette(String name, String color) { palette.put(name, color); return this; }
        public Theme scope(String selector, String foreground, String fontStyle) {
            Map<String, Object> rule = new LinkedHashMap<>();
            rule.put("scope", selector);
            rule.put("settings", style(foreground, fontStyle));
            scopes.add(rule);
            return this;
        }
        public Theme semantic(String selector, String foreground, String fontStyle) {
            semantic.put(selector, style(foreground, fontStyle));
            return this;
        }
        private static Map<String, String> style(String foreground, String fontStyle) {
            Map<String, String> style = new LinkedHashMap<>();
            if (foreground != null) style.put("foreground", foreground);
            if (fontStyle != null) style.put("fontStyle", fontStyle);
            return style;
        }

        /** Values ready for the SDK JSON writer. */
        public Map<String, Object> toMap() {
            Map<String, Object> result = new LinkedHashMap<>(document);
            if (!colors.isEmpty()) result.put("colors", new LinkedHashMap<>(colors));
            if (!syntax.isEmpty()) result.put("syntax", new LinkedHashMap<>(syntax));
            if (!palette.isEmpty()) result.put("palette", new LinkedHashMap<>(palette));
            if (!scopes.isEmpty()) result.put("textMateRules", new ArrayList<>(scopes));
            if (!semantic.isEmpty()) result.put("semanticTokenColors", new LinkedHashMap<>(semantic));
            return result;
        }
    }

    public ThemeContributions add(Theme theme) {
        themes.add(theme.toMap());
        return this;
    }

    /** Adds a local color made available only to this plugin's pages. */
    public ThemeContributions color(String id, String description, String light, String dark) {
        Map<String, Object> entry = new LinkedHashMap<>();
        entry.put("id", id);
        entry.put("description", description);
        entry.put("light", light);
        entry.put("dark", dark);
        colors.add(entry);
        return this;
    }

    /**
     * Adds text in LSP snippet syntax that editor completion offers for
     * {@code prefix} without a running backend. The description may be null.
     */
    public ThemeContributions snippet(String prefix, String body, String description, List<String> languages) {
        Map<String, Object> entry = new LinkedHashMap<>();
        entry.put("prefix", prefix);
        entry.put("body", body);
        if (description != null) entry.put("description", description);
        entry.put("languages", new ArrayList<>(languages));
        snippets.add(entry);
        return this;
    }

    public Map<String, Object> toMap() {
        Map<String, Object> result = new LinkedHashMap<>();
        if (!themes.isEmpty()) result.put("themes", new ArrayList<>(themes));
        if (!colors.isEmpty()) result.put("colors", new ArrayList<>(colors));
        if (!snippets.isEmpty()) result.put("snippets", new ArrayList<>(snippets));
        return result;
    }
}
