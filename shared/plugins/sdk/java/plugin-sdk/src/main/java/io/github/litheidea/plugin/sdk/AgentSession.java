package io.github.litheidea.plugin.sdk;

import java.util.List;

/**
 * The plugin's translation of one native agent session (plan API-45). Core
 * runs the agent's CLI; the SDK calls these methods on the session's own
 * worker, one at a time and in the order Core sent the notifications, so a
 * method may wait for host requests.
 *
 * <p>A failing {@link #prompt} or {@link #promptAttachments} ends its turn: the SDK reports
 * {@code turnEnded} with reason {@code failed}. Other failures are only logged.
 */
public interface AgentSession {
    /** Lines the CLI wrote to standard output, without line breaks. */
    void output(List<String> lines) throws Exception;

    /** The user's prompt for {@code turn}; write what the CLI expects. */
    void prompt(long turn, String text) throws Exception;

    /**
     * The user's prompt for {@code turn} with the files and images the user
     * attached, in the user's order; {@code text} may be empty. Hand each
     * image to the CLI in its own form and name each file link in the text.
     * Unless overridden, a prompt whose attachments are all file links reaches
     * {@link #prompt} as {@link AgentAttachment#textWithLinks}, and a prompt
     * with an image fails the turn.
     */
    default void promptAttachments(long turn, String text, List<AgentAttachment> attachments)
            throws Exception {
        for (AgentAttachment attachment : attachments) {
            if (attachment.isImage()) {
                throw new UnsupportedOperationException("agent_images_unsupported");
            }
        }
        prompt(turn, AgentAttachment.textWithLinks(text, attachments));
    }

    /** Supplements the active turn; report inputResolved after the CLI acknowledges it. */
    default void steer(long turn, String input, String text, List<AgentAttachment> attachments) throws Exception {
        throw new UnsupportedOperationException("agent_steering_unsupported");
    }

    /** Receives selected tokens, preserving the existing prompt fallback by default. */
    default void promptReferences(long turn, String text, List<AgentAttachment> attachments,
            List<AgentReference> references) throws Exception {
        if (attachments.isEmpty()) prompt(turn, text);
        else promptAttachments(turn, text, attachments);
    }

    /** Receives steering references, preserving the existing steer handler by default. */
    default void steerReferences(long turn, String input, String text, List<AgentAttachment> attachments,
            List<AgentReference> references) throws Exception {
        steer(turn, input, text, attachments);
    }
    /** Answers or cancels a structured question reported by this session. */
    default void answerQuestion(long turn, String request, List<AgentQuestionAnswer> answers, boolean cancelled) throws Exception {
        throw new UnsupportedOperationException("agent_questions_unsupported");
    }

    /** The user cancelled {@code turn}. Does nothing unless overridden. */
    default void cancel(long turn) throws Exception {}

    /** The user answered permission request {@code permission} with {@code option}. */
    void decidePermission(long turn, String permission, String option) throws Exception;

    /**
     * The user picked {@code value} for the session setting {@code option},
     * one the backend reported in a {@code configOptions} event. Apply it when
     * the CLI can take it and report the settings again. Does nothing unless
     * overridden.
     */
    default void setConfigOption(String option, String value) throws Exception {}

    /**
     * The CLI ended, with its exit code when it had one; the session gets no
     * further calls. Does nothing unless overridden.
     */
    default void exited(Long exitCode) {}
}
