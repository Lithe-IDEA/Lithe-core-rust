package io.github.litheidea.plugin.sdk;

import java.util.LinkedHashMap;
import java.util.Map;

/** A selected composer token. IDs are opaque and must not be logged. */
public final class AgentReference {
    private final String kind;
    private final String id;
    private final String name;

    /** Kind is command, skill or mcp; string bounds are UTF-8 bytes. */
    public AgentReference(String kind, String id, String name) {
        this.kind = kind;
        this.id = id;
        this.name = name;
    }

    public String kind() { return kind; }
    public String id() { return id; }
    public String name() { return name; }

    Map<String, Object> toMap() {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("kind", kind);
        value.put("id", id);
        value.put("name", name);
        return value;
    }
}
