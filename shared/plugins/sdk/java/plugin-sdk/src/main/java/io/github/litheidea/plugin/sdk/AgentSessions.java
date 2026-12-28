package io.github.litheidea.plugin.sdk;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * Native agent sessions (plan API-45). Core starts an agent's CLI and relays
 * it through the plugin backend: the CLI's standard output arrives as
 * {@code lithe/host/agents/didOutput}, the user's prompts, cancellations,
 * permission decisions and setting changes as {@code didPrompt},
 * {@code didCancel}, {@code didDecidePermission} and
 * {@code didSetConfigOption}, and the backend answers with
 * {@code lithe/host/agents/write} (the CLI's standard input) and
 * {@code lithe/host/agents/report} (session events). A translation is only
 * right when it sees the CLI's lines in order, so every session gets one
 * worker that runs its handler's methods one at a time, in the order Core
 * sent the notifications.
 */
final class AgentSessions {
    static final Set<String> NOTIFICATIONS = Collections.unmodifiableSet(new HashSet<>(Arrays.asList(
            Protocol.HOST_AGENTS_DID_START, Protocol.HOST_AGENTS_DID_OUTPUT, Protocol.HOST_AGENTS_DID_PROMPT,
            Protocol.HOST_AGENTS_DID_ANSWER_QUESTION, Protocol.HOST_AGENTS_DID_CANCEL, Protocol.HOST_AGENTS_DID_DECIDE_PERMISSION,
            Protocol.HOST_AGENTS_DID_SET_CONFIG_OPTION, Protocol.HOST_AGENTS_DID_EXIT)));
    private static final String OPERATION = "notification";

    private final Backend backend;
    private final Map<String, Worker> sessions = new HashMap<>();
    private Backend.AgentSessionStarter starter;

    AgentSessions(Backend backend) {
        this.backend = backend;
    }

    synchronized void starter(Backend.AgentSessionStarter starter) {
        this.starter = starter;
    }

    /**
     * Routes one notification. It runs on the reader thread, so it only
     * queues work and never waits for a handler.
     */
    void route(String method, Map<String, Object> params, Executor executor) {
        String session = string(params, "session");
        boolean start = method.equals(Protocol.HOST_AGENTS_DID_START);
        Backend.AgentSessionStarter registered;
        Worker worker;
        synchronized (this) {
            registered = starter;
            if (start) {
                worker = registered == null ? null : new Worker();
                if (worker != null) {
                    sessions.put(session, worker);
                }
            } else if (method.equals(Protocol.HOST_AGENTS_DID_EXIT)) {
                worker = sessions.remove(session);
            } else {
                worker = sessions.get(session);
            }
        }
        if (start) {
            if (worker == null) {
                backend.diagnostics().failed(OPERATION, "agent_unhandled");
                return;
            }
            Object resume = params.get("resume");
            AgentSessionStart started = new AgentSessionStart(session, string(params, "agentID"),
                    string(params, "cwd"), resume instanceof String ? (String) resume : null,
                    Boolean.TRUE.equals(params.get("toolCommands")), Boolean.TRUE.equals(params.get("composerItems")));
            Worker queue = worker;
            executor.execute(() -> run(registered, started, queue));
            return;
        }
        if (worker == null) {
            if (registered != null) {
                backend.diagnostics().failed(OPERATION, "agent_session_unknown");
            }
            return;
        }
        worker.push(notice(method, params));
        if (method.equals(Protocol.HOST_AGENTS_DID_EXIT)) {
            worker.close();
        }
    }

    /** Ends every open session; its worker stops after the notices already queued. */
    void closeAll() {
        List<Worker> open;
        synchronized (this) {
            open = new ArrayList<>(sessions.values());
            sessions.clear();
        }
        for (Worker worker : open) {
            worker.close();
        }
    }

    /** Starts the session's handler, then runs its notifications in order. */
    private void run(Backend.AgentSessionStarter starter, AgentSessionStart start, Worker worker) {
        AgentSessionHandle handle = new AgentSessionHandle(start.session(), backend.host());
        AgentSession handler = null;
        try {
            handler = starter.start(start, handle);
            if (handler == null) {
                backend.diagnostics().failed(OPERATION, "internal_error");
            }
        } catch (Throwable error) {
            failed(error);
        }
        for (;;) {
            Notice notice;
            try {
                notice = worker.take();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                return;
            }
            if (notice == Notice.CLOSED) {
                return;
            }
            boolean handled = false;
            boolean steering = notice.method.equals(Protocol.HOST_AGENTS_DID_PROMPT) && notice.mode.equals("steer");
            String failureCode = "cancelled";
            if (handler != null) {
                try {
                    deliver(handler, notice);
                    handled = true;
                } catch (Throwable error) {
                    Throwable cause = Backend.unwrap(error);
                    failureCode = cause instanceof CancelledException ? "cancelled"
                            : cause instanceof PluginError ? "plugin_error" : "internal_error";
                    if (!steering) failed(error);
                }
            }
            if (notice.method.equals(Protocol.HOST_AGENTS_DID_ANSWER_QUESTION)) {
                Map<String, Object> event = new LinkedHashMap<>();
                event.put("kind", "questionAnswered"); event.put("turn", notice.turn);
                event.put("request", notice.request); event.put("accepted", handled);
                reportInteraction(handle, event);
            }
            if (!handled && steering) {
                Map<String,Object> event = new LinkedHashMap<>();
                event.put("kind", "inputResolved"); event.put("turn", notice.turn);
                event.put("input", notice.input); event.put("accepted", false);
                event.put("code", failureCode);
                reportInteraction(handle, event);
            }
            if (!handled && notice.method.equals(Protocol.HOST_AGENTS_DID_PROMPT) && !notice.mode.equals("steer")) {
                endTurn(handle, notice.turn);
            }
        }
    }

    private void reportInteraction(AgentSessionHandle handle, Map<String, Object> event) {
        try {
            handle.report(Collections.singletonList(event)).join();
        } catch (RuntimeException error) {
            Throwable cause = Backend.unwrap(error);
            if (cause instanceof PluginSdkError) {
                String code = ((PluginSdkError) cause).code();
                if (code.equals("plugin.host.notFound") || code.equals("plugin.host.preconditionFailed")
                        || code.equals("sdk.session.closed")) return;
            }
            failed(cause);
        }
    }

    private static void deliver(AgentSession handler, Notice notice) throws Exception {
        switch (notice.method) {
            case Protocol.HOST_AGENTS_DID_OUTPUT:
                handler.output(notice.lines);
                return;
            case Protocol.HOST_AGENTS_DID_PROMPT:
                if (notice.mode.equals("steer")) {
                    handler.steerReferences(notice.turn, notice.input, notice.text, notice.attachments, notice.references);
                    return;
                }
                handler.promptReferences(notice.turn, notice.text, notice.attachments, notice.references);
                return;
            case Protocol.HOST_AGENTS_DID_ANSWER_QUESTION:
                handler.answerQuestion(notice.turn, notice.request, notice.answers, notice.cancelled);
                return;
            case Protocol.HOST_AGENTS_DID_CANCEL:
                handler.cancel(notice.turn);
                return;
            case Protocol.HOST_AGENTS_DID_DECIDE_PERMISSION:
                handler.decidePermission(notice.turn, notice.permission, notice.option);
                return;
            case Protocol.HOST_AGENTS_DID_SET_CONFIG_OPTION:
                handler.setConfigOption(notice.option, notice.value);
                return;
            default:
                handler.exited(notice.exitCode);
        }
    }

    /**
     * No handler ran the turn, so it ends here. The handler may have ended it
     * already; Core then refuses the second end, which changes nothing.
     */
    private static void endTurn(AgentSessionHandle handle, long turn) {
        Map<String, Object> event = new LinkedHashMap<>();
        event.put("kind", "turnEnded");
        event.put("turn", turn);
        event.put("reason", "failed");
        try {
            handle.report(Collections.singletonList(event)).join();
        } catch (RuntimeException refused) {
            // Core refused the end or the session closed; the turn is over either way.
        }
    }

    private void failed(Throwable error) {
        if (!(Backend.unwrap(error) instanceof CancelledException)) {
            backend.diagnostics().terminal(OPERATION, error, System.nanoTime());
        }
    }

    private static Notice notice(String method, Map<String, Object> params) {
        List<String> lines = new ArrayList<>();
        Object raw = params.get("lines");
        if (raw instanceof List) {
            for (Object line : (List<?>) raw) {
                lines.add(line instanceof String ? (String) line : "");
            }
        }
        List<AgentAttachment> attachments = new ArrayList<>();
        Object rawAttachments = params.get("attachments");
        if (rawAttachments instanceof List) {
            for (Object attachment : (List<?>) rawAttachments) {
                @SuppressWarnings("unchecked")
                Map<String, Object> fields = attachment instanceof Map
                        ? (Map<String, Object>) attachment
                        : Collections.<String, Object>emptyMap();
                String mimeType = "image".equals(fields.get("type")) ? string(fields, "mimeType") : null;
                attachments.add(new AgentAttachment(mimeType, string(fields, "path"), string(fields, "name"),
                        string(fields, "uri")));
            }
        }
        Object turn = params.get("turn");
        Object exit = params.get("exitCode");
        List<AgentQuestionAnswer> answers = new ArrayList<>();
        Object rawAnswers = params.get("answers");
        if (rawAnswers instanceof List) {
            for (Object rawAnswer : (List<?>)rawAnswers) {
                if (!(rawAnswer instanceof Map)) continue;
                @SuppressWarnings("unchecked") Map<String,Object> fields = (Map<String,Object>)rawAnswer;
                List<String> options = new ArrayList<>();
                if (fields.get("options") instanceof List) {
                    for (Object option : (List<?>)fields.get("options")) if (option instanceof String) options.add((String)option);
                }
                answers.add(new AgentQuestionAnswer(string(fields,"question"), options, string(fields,"text")));
            }
        }
        Notice result = new Notice(method, Collections.unmodifiableList(lines),
                turn instanceof Long && (Long) turn >= 0 ? (Long) turn : 0L,
                string(params, "text"), Collections.unmodifiableList(attachments), string(params, "permission"),
                string(params, "option"), string(params, "value"), exit instanceof Long ? (Long) exit : null);
        List<AgentReference> references = new ArrayList<>();
        if (params.get("references") instanceof List) {
            for (Object rawReference : (List<?>) params.get("references")) {
                if (!(rawReference instanceof Map)) continue;
                @SuppressWarnings("unchecked") Map<String, Object> fields = (Map<String, Object>) rawReference;
                references.add(new AgentReference(string(fields, "kind"), string(fields, "id"), string(fields, "name")));
            }
        }
        result.references = Collections.unmodifiableList(references);
        result.mode = string(params,"mode"); result.input = string(params,"input");
        result.request = string(params,"request"); result.answers = Collections.unmodifiableList(answers);
        result.cancelled = Boolean.TRUE.equals(params.get("cancelled"));
        return result;
    }

    private static String string(Map<String, Object> params, String key) {
        Object value = params.get(key);
        return value instanceof String ? (String) value : "";
    }

    /** One notification for a session's worker. */
    private static final class Notice {
        static final Notice CLOSED = new Notice("", Collections.<String>emptyList(), 0, "",
                Collections.<AgentAttachment>emptyList(), "", "", "", null);

        String mode = "", input = "", request = "";
        List<AgentQuestionAnswer> answers = Collections.emptyList();
        List<AgentReference> references = Collections.emptyList();
        boolean cancelled;
        final String method;
        final List<String> lines;
        final long turn;
        final String text;
        final List<AgentAttachment> attachments;
        final String permission;
        final String option;
        final String value;
        final Long exitCode;

        Notice(String method, List<String> lines, long turn, String text, List<AgentAttachment> attachments,
                String permission, String option, String value, Long exitCode) {
            this.method = method;
            this.lines = lines;
            this.turn = turn;
            this.text = text;
            this.attachments = attachments;
            this.permission = permission;
            this.option = option;
            this.value = value;
            this.exitCode = exitCode;
        }
    }

    /** An unbounded queue of one session's notifications, so the reader never waits for a handler. */
    private static final class Worker {
        private final LinkedBlockingQueue<Notice> queue = new LinkedBlockingQueue<>();

        void push(Notice notice) {
            queue.add(notice);
        }

        void close() {
            queue.add(Notice.CLOSED);
        }

        Notice take() throws InterruptedException {
            return queue.take();
        }
    }
}
