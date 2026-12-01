package io.github.litheidea.plugin.sdk;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/** One validated answer; question and option IDs remain opaque. */
public final class AgentQuestionAnswer {
    private final String question;
    private final List<String> options;
    private final String text;
    public AgentQuestionAnswer(String question, List<String> options, String text) {
        this.question = question;
        this.options = Collections.unmodifiableList(new ArrayList<>(options));
        this.text = text;
    }
    public String question() { return question; }
    public List<String> options() { return options; }
    public String text() { return text; }
}
