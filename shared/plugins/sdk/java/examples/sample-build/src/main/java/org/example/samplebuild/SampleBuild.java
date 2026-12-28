package org.example.samplebuild;

import io.github.litheidea.plugin.sdk.Application;
import io.github.litheidea.plugin.sdk.Backend;
import io.github.litheidea.plugin.sdk.CallContext;
import io.github.litheidea.plugin.sdk.Host;
import io.github.litheidea.plugin.sdk.Json;
import io.github.litheidea.plugin.sdk.GeneratorOptions;
import io.github.litheidea.plugin.sdk.NewItemRequest;
import io.github.litheidea.plugin.sdk.PluginChannel;
import io.github.litheidea.plugin.sdk.PluginError;
import io.github.litheidea.plugin.sdk.Processes;
import io.github.litheidea.plugin.sdk.StateStore;
import java.io.IOException;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Sample Lithe plugin backend built on the official Java SDK; the Java twin of
 * {@code sdk/node/examples/sample-build}.
 *
 * <p>It is the build provider of the fictional "sample" build system, whose
 * workspace file {@code lithe-sample.json} lists projects:
 *
 * <pre>
 * { "projects": [{ "name": "app", "path": "app",
 *                  "build": ["/usr/bin/make"],
 *                  "dependencies": [{ "name": "left-pad", "version": "1.3.0" }] }] }
 * </pre>
 *
 * <p>It shows the three things a backend does:
 * <ul>
 *   <li>answers Lithe's typed build requests ({@code lithe/build/model},
 *       {@code lithe/build/dependencies}), whose results Lithe itself understands;</li>
 *   <li>offers plugin functions for its own UI: {@code workspace.build} runs a
 *       multi-step build (prepare, run each project's tool, record a snapshot),
 *       and {@code snapshot.read} returns the last snapshot, also after a restart;</li>
 *   <li>registers {@code snapshot.clear} at runtime once there is a snapshot to clear.</li>
 * </ul>
 *
 * <p>A packaged plugin shades the SDK into its own JAR, as this module's POM does.
 */
public final class SampleBuild {
    private final Backend backend = Backend.create("sample-build", "0.1.0");
    private final String stateDirectory;
    private volatile Path workspaceRoot;
    private volatile StateStore store;

    private SampleBuild(String stateDirectory) {
        this.stateDirectory = stateDirectory;
    }

    public static void main(String[] arguments) {
        new SampleBuild(argument(arguments, "--state")).serve();
    }

    private void serve() {
        // Exercised only when the Core end-to-end harness offers this provider.
        backend.keymapImportProvider("fixture", (snapshot, context) -> {
            Backend.KeymapSourceFile file = snapshot.listInputs().get().get(0);
            byte[] bytes = snapshot.readChunk(file.id(), 0, 4).get();
            if (!"data".equals(new String(bytes, StandardCharsets.UTF_8))) throw new IllegalStateException("Unexpected fixture source");
            return object("bindings", java.util.Collections.singletonList(object("commandID", "find-next", "keys",
                    java.util.Collections.singletonList(object("key", "f3", "modifiers", java.util.Collections.emptyList())))));
        });
        if (System.getenv("LITHE_SDK_TEST_READY") != null) {
            backend.onReady(() -> {
                Object listed = backend.host().workspace().listContexts().get();
                backend.registerFunction("fixture.ready", (params, context) -> listed).get();
            });
        }
        if (System.getenv("LITHE_SDK_TEST_NEW_ITEMS") != null) {
            backend.function("starter.options", (params, context) -> {
                String title = Json.string(GeneratorOptions.metadata(Json.object(params)), "title");
                return new GeneratorOptions("2")
                        .selector("2", "Current")
                        .selector("1", "Previous")
                        .item("base", "Basic", null, null)
                        .item("extra", title, "General", "For this release")
                        .availableFor("extra", java.util.Collections.singletonList("2"))
                        .build();
            });
            backend.function("library.draw", (params, context) -> {
                Map<String, Object> event = Json.object(params);
                Map<String, Object> root = new java.util.LinkedHashMap<>();
                root.put("id", "sdk");
                root.put("label", "SDK");
                root.put("icon", "library");
                root.put("hasChildren", true);
                if ("expand".equals(event.get("event")) && Boolean.TRUE.equals(event.get("value"))) {
                    Map<String, Object> leaf = new java.util.LinkedHashMap<>();
                    leaf.put("id", "sample");
                    leaf.put("label", "Example");
                    leaf.put("icon", "class");
                    leaf.put("contentURI", "sample-src://sdk/Example.java");
                    root.put("children", java.util.Collections.singletonList(leaf));
                }
                Map<String, Object> tree = new java.util.LinkedHashMap<>();
                tree.put("type", "tree");
                tree.put("id", "types");
                tree.put("items", java.util.Collections.singletonList(root));
                return java.util.Collections.singletonMap("view", java.util.Collections.singletonList(tree));
            });
            backend.function("application.list", (params, context) ->
                    Application.targets(java.util.Collections.singletonList(
                            Application.target("Main", "app", java.util.Collections.singletonMap("entry", "demo.Main")))));
            backend.function("application.plan", (params, context) -> {
                String entry = Json.string(Json.object(Json.object(params).get("values")), "entry");
                return Application.launch(java.util.Arrays.asList("two words", entry));
            });
            backend.function("source.newItem", (params, context) -> {
                NewItemRequest request = NewItemRequest.from(params);
                if ("!".equals(request.name())) {
                    return NewItemRequest.error(request.language().startsWith("zh") ? "名称无效" : "Invalid name");
                }
                if (request.actionId().endsWith(".package")) {
                    return NewItemRequest.directory(request.name());
                }
                return NewItemRequest.file(request.name() + ".demo", request.variantId() + " " + request.name());
            });
        }
        if (System.getenv("LITHE_SDK_TEST_LOCALE") != null) {
            backend.function("fixture.locale", (params, context) -> object("locale", backend.locale()));
        }
        if (System.getenv("LITHE_SDK_TEST_CHANNELS") != null) {
            backend.onChannel(channel -> {
                for (String text; (text = channel.receive().get()) != null;) {
                    channel.send(channel.pluginId() + ": " + text).get();
                }
            });
            backend.function("fixture.channel", (params, context) -> {
                String point = (String) params.get("point");
                Host.Channels channels = context.host().channels();
                Host.ChannelPeer peer = channels.peers(point).get().get(0);
                PluginChannel channel = channels.open(peer.pluginId(), point).get();
                channel.send((String) params.get("text")).get();
                String reply = channel.receive().get();
                channel.close();
                while (channel.receive().get() != null) {
                    // Read what was on its way.
                }
                return object("peer", peer.pluginId(), "data", peer.data(), "reply", reply,
                        "ended", channel.closed().code());
            });
        }
        backend.onInitialize((params, negotiated) -> {
            // `Paths.get(URI)` accepts the trailing slash a directory URI may carry.
            workspaceRoot = Paths.get(URI.create((String) params.get("rootUri"))).toAbsolutePath().normalize();
            // `--state ${workspaceStateDir}` in plugin.json: the host's writable
            // directory for this workspace. The package itself is read-only.
            store = StateStore.open(Paths.get(stateDirectory));
            if (store.read("snapshot", null) != null) {
                offerClear();
            }
        });

        backend.onModel((params, context) -> {
            List<Object> projects = new ArrayList<>();
            for (Map<String, Object> project : readConfig(Json.string(params, "root"))) {
                projects.add(object("name", project.get("name"), "path", project.get("path")));
            }
            return object("projects", projects);
        });

        backend.onDependencies((params, context) -> {
            Object selected = params.get("project");
            String path = selected instanceof Map ? Json.string(Json.object(selected), "path") : null;
            List<Object> dependencies = new ArrayList<>();
            for (Map<String, Object> project : readConfig(Json.string(params, "root"))) {
                if (path != null && !path.equals(project.get("path"))) {
                    continue;
                }
                Object declared = project.get("dependencies");
                if (declared instanceof List) {
                    for (Object entry : (List<?>) declared) {
                        Map<String, Object> dependency = Json.object(entry);
                        dependencies.add(object("name", dependency.get("name"), "version", dependency.get("version"),
                                "children", new ArrayList<>()));
                    }
                }
            }
            return object("dependencies", dependencies);
        });

        backend.function("workspace.build", this::build);
        backend.function("snapshot.read", (params, context) -> store.read("snapshot", null));
        backend.function("workspace.processRoots", (params, context) -> {
            if (context.workspaceContext() == null) {
                throw new PluginError("sample.noWorkspace", "Open a workspace first.");
            }
            Host.Workspace workspace = context.host().workspace();
            List<Object> folders = new ArrayList<>();
            for (Host.ProcessRoot root : workspace.processRoots(workspace.getContext(context.workspaceContext()).get()).get()) {
                folders.add(root.isRemote()
                        ? object("rootID", root.rootId(), "hostPath", root.hostPath().value())
                        : object("rootID", root.rootId(), "path", root.path()));
            }
            return folders;
        });
        // A generic request supports new provider options without an SDK wrapper.
        backend.function("fixture.colors", (params, context) -> params.containsKey("registration")
                ? context.host().request("lithe/host/editor/registerProviders", params.get("registration")).join()
                : params.get("value"));
        backend.listen();
    }

    private Object build(Map<String, Object> params, CallContext context) throws IOException {
        // Step 1: prepare. Read the workspace file and resolve the selection.
        context.progress("Preparing", 0.0);
        List<Map<String, Object>> projects = selectProjects(readConfig("."), params.get("projects"));

        // Step 2: run each project's tool. `context.run` stops the tool when
        // Lithe cancels the call, so a cancelled build leaves nothing behind.
        List<Object> results = new ArrayList<>();
        for (int index = 0; index < projects.size(); index++) {
            Map<String, Object> project = projects.get(index);
            String name = (String) project.get("name");
            context.progress("Building " + name, 100.0 * index / projects.size());
            List<String> command = new ArrayList<>();
            for (Object part : (List<?>) project.get("build")) {
                command.add((String) part);
            }
            Processes.Result result = context.run(command, new Processes.Options()
                    .directory(inside(workspaceRoot, (String) project.get("path"))));
            results.add(object("name", name, "exitCode", result.exitCode()));
            if (result.exitCode() != 0) {
                record(results, "failed");
                throw new PluginError("sample.buildFailed", name + " failed with exit code " + result.exitCode() + ".");
            }
        }

        // Step 3: record the outcome, so `snapshot.read` returns it after a restart.
        Object snapshot = record(results, "succeeded");
        context.progress("Done", 100.0);
        return snapshot;
    }

    /**
     * Reads the latest snapshot when the build ends, not when it starts: two
     * overlapping builds then get consecutive generations instead of the same
     * one. Handlers run on their own threads, so the read and the write hold
     * one lock.
     */
    private synchronized Object record(List<Object> projects, String status) throws IOException {
        Object previous = store.read("snapshot", null);
        long generation = previous instanceof Map
                ? ((Number) Json.object(previous).get("generation")).longValue() + 1
                : 1;
        Map<String, Object> snapshot = object("generation", generation, "status", status, "projects", projects);
        store.write("snapshot", snapshot);
        offerClear();
        return snapshot;
    }

    private void offerClear() {
        if (backend.functionIds().contains("snapshot.clear")) {
            return;
        }
        backend.registerFunction("snapshot.clear", (params, context) -> {
            store.delete("snapshot");
            return null;
        }).whenComplete((ignored, error) -> {
            if (error != null) {
                backend.diagnostics().degraded("initialize", "registration_failed");
            }
        });
    }

    /** Every project, or exactly the named ones; an unknown name is an error, not an empty build. */
    private static List<Map<String, Object>> selectProjects(List<Map<String, Object>> projects, Object selected) {
        if (selected == null) {
            return projects;
        }
        if (!(selected instanceof List) || ((List<?>) selected).isEmpty()
                || !((List<?>) selected).stream().allMatch(name -> name instanceof String)) {
            throw new PluginError("sample.selection", "\"projects\" must be a non-empty list of project names.");
        }
        List<String> unknown = new ArrayList<>();
        for (Object name : (List<?>) selected) {
            if (projects.stream().noneMatch(project -> name.equals(project.get("name")))) {
                unknown.add((String) name);
            }
        }
        if (!unknown.isEmpty()) {
            throw new PluginError("sample.unknownProject", "Unknown project: " + String.join(", ", unknown) + ".");
        }
        List<Map<String, Object>> chosen = new ArrayList<>();
        for (Map<String, Object> project : projects) {
            if (((List<?>) selected).contains(project.get("name"))) {
                chosen.add(project);
            }
        }
        return chosen;
    }

    private List<Map<String, Object>> readConfig(String root) {
        Object config;
        try {
            Path file = inside(workspaceRoot, root == null ? "." : root).resolve("lithe-sample.json");
            config = Json.parse(new String(Files.readAllBytes(file), StandardCharsets.UTF_8));
        } catch (IOException | RuntimeException error) {
            if (error instanceof PluginError) {
                throw (PluginError) error;
            }
            throw new PluginError("sample.config", "lithe-sample.json is missing or is not valid JSON.");
        }
        Object projects = config instanceof Map ? ((Map<?, ?>) config).get("projects") : null;
        if (!(projects instanceof List)) {
            throw new PluginError("sample.config", "lithe-sample.json needs a \"projects\" list.");
        }
        List<Map<String, Object>> result = new ArrayList<>();
        for (Object project : (List<?>) projects) {
            result.add(Json.object(project));
        }
        return result;
    }

    /** {@code relative} resolved inside {@code base}; workspace files never name paths outside it. */
    private static Path inside(Path base, String relative) {
        Path path = base.resolve(relative).normalize();
        if (Paths.get(relative).isAbsolute() || !path.startsWith(base)) {
            throw new PluginError("sample.path", relative + " is outside the workspace.");
        }
        return path;
    }

    private static Map<String, Object> object(Object... entries) {
        Map<String, Object> map = new LinkedHashMap<>();
        for (int index = 0; index < entries.length; index += 2) {
            map.put((String) entries[index], entries[index + 1]);
        }
        return map;
    }

    private static String argument(String[] arguments, String name) {
        for (int index = 0; index + 1 < arguments.length; index++) {
            if (arguments[index].equals(name)) {
                return arguments[index + 1];
            }
        }
        return null;
    }
}
