package io.github.litheidea.plugin.sdk;

/** What {@code lithe/host/agents/didStart} says about a session Core started. */
public final class AgentSessionStart {
    private final String session;
    private final String agentId;
    private final String cwd;
    private final String resume;
    private final boolean toolCommands;
    private final boolean composerItems;

    AgentSessionStart(String session, String agentId, String cwd, String resume, boolean toolCommands, boolean composerItems) {
        this.session = session;
        this.agentId = agentId;
        this.cwd = cwd;
        this.resume = resume;
        this.toolCommands = toolCommands;
        this.composerItems = composerItems;
    }

    /** Core's ID of the session, such as {@code agent-1}. */
    public String session() {
        return session;
    }

    /** The {@code agents[].id} from the manifest. */
    public String agentId() {
        return agentId;
    }

    /** The working directory the CLI runs in. */
    public String cwd() {
        return cwd;
    }

    /** The CLI's own session ID to resume when the user resumes one, or null. */
    public String resume() {
        return resume;
    }

    /**
     * Whether Core takes a {@code command} on {@code execute} tool calls. A backend sends
     * {@code command} (and a {@code title} saying what the command is for) only when this is
     * true; older hosts reject the field.
     */
    public boolean toolCommands() {
        return toolCommands;
    }

    /** The host accepts composerItems reports and forwards prompt references. */
    public boolean composerItems() {
        return composerItems;
    }
}
