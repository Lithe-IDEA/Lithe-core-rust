package io.github.litheidea.plugin.sdk;

import java.util.Map;

/** One CLI-owned candidate. Core validates all bounds before replacing the catalog. */
public final class AgentComposerItem {
    private final AgentReference reference;
    private final String description;
    private final String argumentHint;
    private final String source;

    public AgentComposerItem(String kind, String id, String name) {
        this(kind, id, name, null, null, null);
    }

    /** Source is an opaque display label, not an enum or a trust assertion. */
    public AgentComposerItem(String kind, String id, String name, String description,
            String argumentHint, String source) {
        this.reference = new AgentReference(kind, id, name);
        this.description = description;
        this.argumentHint = argumentHint;
        this.source = source;
    }

    public String kind() { return reference.kind(); }
    public String id() { return reference.id(); }
    public String name() { return reference.name(); }
    public String description() { return description; }
    public String argumentHint() { return argumentHint; }
    public String source() { return source; }

    Map<String, Object> toMap() {
        Map<String, Object> value = reference.toMap();
        if (description != null) value.put("description", description);
        if (argumentHint != null) value.put("argumentHint", argumentHint);
        if (source != null) value.put("source", source);
        return value;
    }
}
