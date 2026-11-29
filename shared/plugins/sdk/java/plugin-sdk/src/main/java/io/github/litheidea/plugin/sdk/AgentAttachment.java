package io.github.litheidea.plugin.sdk;

import java.util.ArrayList;
import java.util.List;

/**
 * One attachment of a prompt, the way an ACP client sends prompt content: an
 * image of a type the agent declared in {@code native.imageTypes}, or a link
 * to any other file or a directory, like ACP's {@code resource_link}. Core
 * sets no size limit and hands paths, not bytes; the file may change or be
 * gone by the time the backend or the CLI reads it.
 */
public final class AgentAttachment {
    private final String mimeType;
    private final String path;
    private final String name;
    private final String uri;

    AgentAttachment(String mimeType, String path, String name, String uri) {
        this.mimeType = mimeType;
        this.path = path;
        this.name = name;
        this.uri = uri;
    }

    /** Whether Core sent the attachment as an image. */
    public boolean isImage() {
        return mimeType != null;
    }

    /**
     * The image type Core read from the file's first bytes ({@code image/png},
     * {@code image/jpeg}, {@code image/gif} or {@code image/webp}) when the
     * attachment is an image, and null for a file link.
     */
    public String mimeType() {
        return mimeType;
    }

    /** The absolute path of the file or directory. */
    public String path() {
        return path;
    }

    /** The file or directory name. */
    public String name() {
        return name;
    }

    /** The {@code file:} URI of the path; a directory's ends in {@code /}. */
    public String uri() {
        return uri;
    }

    /**
     * The attachment as a link in prompt text, {@code [@name](uri)}, the way
     * ACP agents name a linked file so the CLI reads it with its own tools.
     */
    public String link() {
        return "[@" + name + "](" + uri + ")";
    }

    /**
     * {@code text} followed by the {@link #link} of every attachment, each on
     * its own line, after a blank line when {@code text} is not blank. This is
     * how a prompt whose attachments are all file links reaches
     * {@link AgentSession#prompt} unless the session handles attachments
     * itself.
     */
    public static String textWithLinks(String text, List<AgentAttachment> attachments) {
        List<String> links = new ArrayList<>();
        for (AgentAttachment attachment : attachments) {
            links.add(attachment.link());
        }
        String joined = String.join("\n", links);
        if (text.trim().isEmpty()) {
            return joined;
        }
        return joined.isEmpty() ? text : text + "\n\n" + joined;
    }
}
