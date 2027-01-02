# Lithe plugin backend SDK for Java

[Optional tool downloads](../../contract/v1/README.md#optional-tool-downloads) are declared in `plugin.json`, not an SDK call. Use distinct IDs and archive digests for distributions reporting the same version on the same platform. Do not download these archives or include them in the server resolver response.

`lithe-plugin-sdk-java` is the official way to write a plugin backend in Java:
the process a plugin starts through a `runtime` launch
(`{ "kind": "runtime", "tool": "java", "minimumVersion": "8", "entry": "backend/app.jar" }`).
It is the Java twin of the [Node.js SDK](../node/README.md). Both implement the
following protocols from the
[plugin contract](../../contract/v1/README.md), which lives in this repository
next to the SDK and changes with it, with the same rules and error mapping:

- **`litheBuild`**: typed `lithe/build/*` requests, for a build system whose
  `model` or `dependencies` source is `provider`: models and dependency trees,
  bounded task execution, tests, run and debug preparation, and read-only
  model inputs.
- **`litheFunctions`**: plugin functions, which are plugin-private actions
  that Lithe invokes for the same plugin, with progress, cancellation, and
  registration at runtime; [host services](#host-services) such as
  credentials, workspace contexts, capability discovery, host notifications,
  and the public document, file, editor, and window methods; and
  [calls to other plugins' functions](#calling-other-plugins), which Core
  relays. A function also learns which plugin called it. The
  [view functions](#plugin-views) that draw a plugin's tool windows and
  settings regions are plugin functions too.
- **`litheKeymapImport`**: independently negotiated shortcut import
  providers reading only explicitly selected source snapshots.
- **`litheLogging`**: typed diagnostics, required in every session.

For VCS providers, use Rust or Node.js. The Java SDK
requires Java 8 or newer and has no runtime dependencies. JSON values are plain
`Map<String, Object>`, `List<Object>`, `String`, `Long`, `Double`, `Boolean`,
and `null` (see `Json`).

## What the Lithe desktop serves

The Lithe desktop declares `backend`, `pluginFunctions` and `buildSystems`
(version 0) and `buildProviders` (versions 0 and 1), so the function,
host-service and build protocols below run there. It does not declare `keymapImportProviders` or
`buildModelInputs`: a plugin whose manifest requires one of them is not offered
for installation there. The Core end-to-end tests still drive those protocols.
Which host services a session may call is reported at run time; see
[Host services](#host-services).

## Shortcut import providers

Declare `backend.keymapImportProvider(id, handler)` before listening. Its
handler receives a `KeymapSnapshot` with `providerId()`, `snapshotId()`,
`listInputs()` and `readChunk(fileId, offset, maximumBytes)`, plus the normal
call context. Paths returned by `listInputs` are relative labels; reads use
opaque file IDs. Return a normalized `{ bindings: [...] }` map and observe
the call's cancellation. The host revokes the snapshot when the call ends.
Do not turn conditional or multi-stroke rules into global bindings.

## A minimal backend

```java
Backend backend = Backend.create("example-backend", "1.0.0");

backend.onModel((params, context) -> {
    Map<String, Object> project = new LinkedHashMap<>();
    project.put("name", "app");
    project.put("path", Json.string(params, "root"));
    Map<String, Object> model = new LinkedHashMap<>();
    model.put("projects", Collections.singletonList(project));
    return model;
});

backend.function("snapshot.refresh", (params, context) -> {
    context.progress("Refreshing", 10.0);
    Processes.Result result = context.run(Arrays.asList("example-tool", "refresh"));
    if (result.exitCode() != 0) {
        throw new PluginError("example.refreshFailed", "The refresh failed.");
    }
    return Collections.singletonMap("refreshedAt", System.currentTimeMillis());
});

backend.listen();
```

[`examples/sample-build`](examples/sample-build) is a complete plugin. It has
a build provider, functions, persistent state, a function registered at
runtime, and cancellation. From the root of this repository,
`node shared/plugins/scripts/sdk-e2e.mjs` drives it through a real Core session
with the scenario in [`sdk/e2e`](../e2e/plugin_sdk/mod.rs), the same one the
Node.js sample answers.

## Plugin views

Check `event.agentPicker()` before using the
[native pair and recipient controls](../../contract/v1/README.md#native-agent-picker).
Handle `change` on `agentTarget`, keep private histories separate by
opaque key and pass the selected individual value in `ViewEvent.agentDraft(thread, text, recipient)`.
A click with `agentPreview` can preview a single matching proposal.
The native sheet still requires user confirmation.

For [bounded paired sessions](../../contract/v1/README.md#bounded-agent-relays),
check `event.agentRelays()` before adding a button field `agentRelay`
(`ViewEvent.agentRelay(...)`). Require `documents.read`. Bind one saved document by default.
If `event.agentWorkspaceRelays()` is also true, use `ViewEvent.workspaceRelay(...)`
for an explicit `scope: "workspace"` proposal without documentID or version.
Keep that scope unchanged after the host asks for consent.
Reply to `agentRelayStart` with the exact authorized first proposal and
to each `agentRelayReply` with at most one consecutive step. Both use
the proposal button ID in `node`. Only the latter includes final text in
`value`. On `agentRelayStop`, `node` names the run ID. Never resume a
grant after close or log its messages. Omit this field on older hosts.

Check `event.agentDrafts()` before offering a tool-window button with
[`agentDraft`](../../contract/v1/README.md#user-directed-agent-drafts)
(`ViewEvent.agentDraft(thread, text)`). The host opens an editable draft. Only if the user
explicitly shares a reply does the handler receive `ViewEvent.Kind.AGENT_REPLY`.

A backend dedicated to native tool windows can return `ViewResult.releaseBackend()`
from a successful `close` after cleanup. The host may
[release the idle process](../../contract/v1/README.md#idle-view-backends).
Do not request release if any work needs to outlive the last view.
Read the original button ID from `node` and the shared text from `value`.
Do not reuse request IDs or log either message.

A [Project root](../../contract/v1/README.md#project-tree-roots) is a tool window
with `placement: "project"`. Its usual view handler returns a single `tree`.
Use `hasChildren` with `expand` for lazy branches. A leaf's `contentURI` can
open read-only source through the plugin's own registered content provider.

Use `TerminalProvider.toMap()` to author a [native terminal provider](../../contract/v1/README.md#native-terminal-providers)
(`ui.terminalProviders[]`). The [fixture](../../contract/v1/fixtures/ui/native-terminal.plugin.json)
shows `nativeUI: 0`, `ui: 0`, `ui.contribute`, `terminal.provide` and
`onTerminalProvider:<id>`. Core validates the manifest. The host owns consent,
binding and `terminalProvider/open` diagnostics. This grants no `terminal.create`
methods and adds no SDK process protocol or binary ABI.

A [native library view](../../contract/v1/README.md#native-library-views)
uses `nativeView: {library, sha256, maxPending?, dependencies?}` **instead of** `view` in the manifest.
It requires `nativeUI: 0`, `ui: 0` and `ui.contribute` (also `settings: 0` for
regions). The desktop host verifies and opens the library with consent, not
this backend SDK. Do not register a view handler for it. An optional backend
can still register ordinary plugin functions; their protocol is unchanged.

A tool window or settings region whose manifest entry has
`view: { function }` is drawn by that backend function
([Plugin views](../../contract/v1/README.md#plugin-views)). Declare it with
`backend.view(id, handler)`. The handler gets a `ViewEvent`: `kind()`,
`instance()`, `toolWindowId()` or `settingRegionId()`, `language()`, the
`effective()` and `draft()` setting values, and the fields of that event.
Params that are not a view event fail the call with `sdk.view.invalidEvent`
before the handler runs; an optional field that is `null` counts as absent. The
handler answers a `ViewResult`:

- `ViewResult.view(nodes)`: a whole view. The first answer after `OPEN` must
  be one.
- `ViewResult.patches(patches)`: edits to the view the host is drawing, built
  with `ViewPatch`.
- `ViewResult.unchanged()` or `null`: nothing changed. The SDK answers `{}`.

Nodes are plain JSON maps shaped as
[`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json) describes.
Core checks every answer, and the host draws nothing that Core refused. Return
view text in `event.language()`. A host that reports the view's width sends
it as `event.width()` on every event; a canvas that follows the window lays
itself out at that width, lists `resize` in its `on`, and answers
`Kind.RESIZE` with the scene laid out again
([Canvas](../../contract/v1/README.md#canvas)).

```java
backend.view("explorer.draw", (event, context) -> {
    if (event.kind() == ViewEvent.Kind.OPEN) {
        Map<String, Object> label = new LinkedHashMap<>();
        label.put("type", "label");
        label.put("text", "Modules");
        Map<String, Object> refresh = new LinkedHashMap<>();
        refresh.put("type", "button");
        refresh.put("id", "refresh");
        refresh.put("text", "Refresh");
        Map<String, Object> row = new LinkedHashMap<>();
        row.put("type", "row");
        row.put("children", Arrays.asList(label, refresh));
        return ViewResult.view(Collections.singletonList(row));
    }
    if (event.kind() == ViewEvent.Kind.CLICK && "refresh".equals(event.node())) {
        return ViewResult.patches(Collections.singletonList(
                ViewPatch.set("refresh", Collections.singletonMap("enabled", false))));
    }
    return null;
});
```

## Getting the SDK

Download `lithe-plugin-sdk-java-0.5.0.jar` and its `.sha256` file from
[Java SDK 0.5.0](https://github.com/Lithe-IDEA/Lithe-core-rust/releases/tag/sdk-java-v0.5.0).
Pin and verify the SHA-256 at build time. Put the JAR on the compile and
runtime classpaths or shade it into the backend JAR. Include the SDK license.
The SDK is not published to a Maven repository.

Alternatively, vendor the sources from the release commit
`8ee6e70eb6200a9906c0f3dff11e36b2bbbec998`.

1. Check out the reviewed **full Core commit SHA**, rather than a moving
   branch such as `main`. Copy the production sources from
   [`plugin-sdk/src/main/java`](plugin-sdk/src/main/java) into
   `vendor/lithe-plugin-sdk-java/src/main/java` in your plugin. Copy
   [`shared/plugins/LICENSE`](../../LICENSE) to `vendor/LICENSE` as well.
2. Record the inputs in `sdk.lock.json`: `schemaVersion: 1`,
   `source.repository: "https://github.com/Lithe-IDEA/Lithe-core-rust"`,
   `source.revision` containing that full commit SHA, and a `files` array
   containing every copied file, including the license. Each entry records its
   `upstream` path in Core, its `path` in your plugin, and the `sha256` of
   the exact file bytes. Commit the sources, license, and lock together.
3. Before compiling, verify every vendored file against the lock. Fail the
   build on missing, changed, duplicate, or unpinned files. Normal builds
   check the recorded hashes; they must not regenerate them. An SDK upgrade
   deliberately updates the reviewed commit, copied files, and lock together,
   removing files that the new revision no longer supplies.
4. Compile the vendored sources together with your backend, targeting Java 8
   (for example, `javac --release 8` with a newer JDK), and package all the
   classes in the backend JAR. Include the SDK license in your plugin package.
   If your build compiles the SDK as a separate local JAR, shade it into the
   backend as [`examples/sample-build/pom.xml`](examples/sample-build/pom.xml)
   does.

The [Maven plugin's lock](https://github.com/Lithe-IDEA/lithe-plugin-maven/blob/d94e862198deca36e51eb3cbdfe4a2133ee887ae/sdk.lock.json)
and [hash verifier](https://github.com/Lithe-IDEA/lithe-plugin-maven/blob/d94e862198deca36e51eb3cbdfe4a2133ee887ae/scripts/sdk/verify-sdk.mjs)
show the lock format and build-time check. The
[Tomcat plugin's packaging script](https://github.com/Lithe-IDEA/lithe-plugin-tomcat/blob/36c5b7ece9c6ec185f3ba16ac543e132bb4f0cf1/scripts/package.mjs)
shows how to compile the vendored sources and include the SDK license.

A plugin package is installed read-only and must run offline, so the backend
JAR it starts must hold everything it loads.

## Logging

The SDK requires `experimental.litheLogging` at initialization and refuses a
host that does not offer it.
See [plugin logging](../../guides/plugin-logging.md) for the typed diagnostics
API, host-owned catalog, exact levels, operation correlation and `${logDir}`.
Use `diagnostics().degraded/recovered` for handled fallback or recovery facts.
Function and build terminal facts are automatic; do not log a failure before
returning it to the SDK. Suppress successful high-frequency reads with
`suppressSuccessDiagnostics(operation)`. There is no free-text `log` API, no
stderr fallback and no plugin-owned file writer.

## API

| API | Purpose |
| --- | --- |
| `Backend.create(name, version[, capabilities])` | Creates the backend. `capabilities` are standard LSP server capabilities; the SDK negotiates its experimental protocols. |
| `onModel(handler)`, `onDependencies(handler)` | Implement the typed build requests. The SDK stamps `format` and `version`. Core validates the document. `litheBuild` is answered only when a handler exists. |
| `onExecute(handler)` | A bounded provider-owned task, returning `{ exitCode, output }`. |
| `onTest(handler)`, `onDiscoverTests(handler)` | Exact test execution and runnable selectors; the discovery format and version are stamped. |
| `onPrepareRun(handler)`, `onPrepareDebug(handler)` | Prepare a portable run or debug plan; the host owns the application. |
| `negotiated().build()` | Whether the host offered `litheBuild` and the backend declared a build handler; build methods are refused before their handler runs when it is false. |
| `function(id, handler)` | Declares a function offered in `initialize`. |
| `view(id, handler)` | Declares a view function; see [Plugin views](#plugin-views). |
| `registerFunction(id, handler)`, `unregisterFunction(id)` | Add or withdraw a function. Called before the `initialize` answer (for example from `onInitialize`), they change the initial list. Later calls send `lithe/function/register` or `lithe/function/unregister`, in order. Both return a `CompletableFuture`. Withdrawing a function revokes its running calls. |
| `negotiated().functions()` | Whether the host offered plugin functions. `host().negotiated()` reports the same. |
| `locale()` | The committed `initialize.locale` string once ready (preserved in `onShutdown`), or `null` when unset or invalid. Inside `onInitialize`, read `params.get("locale")` directly. |
| `host()` | [Host services](#host-services) for work outside a call, such as a command handler. Its calls to other plugins name no parent call. |
| `onCommand(commandId, handler)` | Runs `handler.handle(commandId, workspaceContext)` when the user runs one of the plugin's commands. |
| `onContextsChanged(handler)` | `lithe/host/workspace/didChangeContexts` with its `{ revision }`. |
| `onHostNotification(method, handler)` | A `lithe/host/*` notification a later host adds. The three this SDK routes itself are reserved. |
| `onAgentSessions(start)` | Translates the native sessions of the plugin's agents; see [Native agent sessions](#native-agent-sessions). |
| `onChannel(handler)`, `onChannelPeersChanged(handler)` | Serve the channels other plugins open, and learn that the plugins at the other side of an extension point changed; see [Channels to other plugins](#channels-to-other-plugins). |
| `onReady(hook)` | Runs once after the successful initialize answer and early diagnostics. Use the host handle here for the first workspace query. Context-change notifications may run concurrently. |
| `onInitialize(hook)`, `onShutdown(hook)` | Lifecycle hooks. `onInitialize` receives the `initialize` params and what was negotiated. |
| `onRequest(method, handler)`, `onNotification(method, handler)` | Ordinary LSP methods. Lifecycle and `lithe/*` methods are reserved. |
| `sendRequest`, `sendNotification` | Ordinary LSP messages to the host. `lithe/*` methods are reserved. |
| `diagnostics().degraded(operation, code[, count])`, `.recovered(...)` | Typed handled fallback/recovery; no payload text. |
| `listen()` | Serves stdio until `exit` or the end of input, then exits the JVM with the protocol's exit code. `listen(in, out, err)` serves other streams and returns the code instead. |
| `PluginError(code, message)` | A failure meant for your own UI. |
| `Processes.run(command[, options])` | Runs a process without a shell. Its stdin is closed. `Options` set the directory, environment, output limits, a cancellation, and output callbacks. |
| `StateStore.open(directory)` | A small atomic JSON store in a host-provided directory. |

Handlers run on their own threads. Every handler receives a `CallContext`:

| Member | Meaning |
| --- | --- |
| `cancellation()`, `isCancelled()` | Cancelled when any of these happens: Lithe cancels the call, its deadline passes, the function is withdrawn, the session ends, or the handler finishes. Finishing the handler stops the work it left running. |
| `throwIfCancelled()` | Throws `CancelledException` once the call is cancelled. |
| `run(command[, options])` | `Processes.run` bound to the call: cancelling or ending the call stops the process. |
| `diagnostics()` | Typed diagnostics correlated with this call. |
| `functionId()` | Functions only. |
| `host()` | [Host services](#host-services) bound to the call: ending the call cancels the requests it left unanswered. Its calls to other plugins name this call as their parent. |
| `workspaceContext()` | Functions: the `{ contextID, generation }` of the window that invoked the call, or null. |
| `caller()`, `callerPluginId()` | Functions: the plugin that called this function through the relay, as an unmodifiable `{ pluginID }` map and as its ID. Null when the host started the call. |
| `operationId()` | Opaque wire identity for functions and bounded build/test/run-preparation calls; null for other requests. It falls back to the JSON-RPC request ID, so never use it as a `parentOperationID`. |
| `progress(message, percentage[, output])` | Functions use 1024-byte messages. Build/test/run preparation use 4096-byte messages and optional output up to 64 KiB. Percentages are clamped to 0–100. Cancelled or settled calls cannot report. Model/dependency/discovery reports are ignored. |

The typed handlers for task execution, tests, and run and debug preparation
require the corresponding host capabilities (`buildProviders`); the manifest
requirement and runtime negotiation are both checked, and registering a handler
never bypasses either boundary. See [native build workflows](../../guides/native-build-workflows.md)
and the [no-page Java sample](examples/sample-native-build/src/main/java/org/example/samplenativebuild/SampleNativeBuild.java).
Build tool failure is an exit-code result; throwing an error aborts preparation.

Private function results and errors map exactly as in the Node.js SDK; typed
build operations follow their domain contract:

- A returned value becomes `result.value`.
- `PluginError` becomes `plugin.function.failed` with your message and
  `pluginErrorCode`.
- Any other exception is reported with a generic message; automatic diagnostics
  keep a fixed failure category without its message, cause or stack.
- `CancelledException` ends the call as cancelled.
- A result larger than 1 MiB of JSON fails like an unexpected error.

## Host services

A backend may ask the host for services when the host offers plugin
functions (`litheFunctions`); each is granted by a manifest permission and
refused otherwise. When the host did not offer them, every host request fails
locally with `HostError` `plugin.host.unavailable` (-32601), the answer Core
would give, and nothing is sent. Every method returns a `CompletableFuture`;
wrong arguments fail it rather than throwing.

```java
backend.function("query.run", (params, context) -> {
    // Permission credentials.store: the platform's secret store, per plugin.
    String password = context.host().credentials().get("connection.prod:password").get();
    if (password == null) {
        throw new PluginError("query.noPassword", "Sign in first.");
    }
    // The window the page runs in.
    Map<String, Object> workspace = context.workspaceContext();
    if (workspace != null && context.host().supports("lithe/host/workspace/getFolders").get()) {
        Object folders = context.host().workspace().getFolders(workspace).get().get("folders");
        // ...
    }
    return runQuery(params, password);
});

backend.onCommand("db.refresh", (commandId, workspaceContext) -> {
    if (workspaceContext != null) {
        backend.host().window().showInformation(workspaceContext, Collections.singletonMap("text", "Refreshed."));
    }
});
```

Build plugins may call `host.build().getOptions(context, systemId, root)`
for their effective options, and `host.build().watchConfiguration(context,
files, listener)` for invalidation of those options and named local files.
Probe each method with `host.supports(Protocol.HOST_BUILD_GET_OPTIONS)` or
`host.supports(Protocol.HOST_BUILD_WATCH_CONFIGURATION)`. Use the
backend's long-lived host for a subscription that should outlast a function
call. See the [build configuration contract](../../contract/v1/README.md#build-configuration-host-service).


| `Host` member | Purpose |
| --- | --- |
| `negotiated()` | Whether the host offered plugin functions. When false, every other member fails or reports false locally. |
| `credentials().get(key)`, `.set(key, secret)`, `.delete(key)` | Secrets in the platform's store. `get` completes with null when nothing is stored. A key is 1–128 of `[A-Za-z0-9._:-]`, a secret at most 16 KiB; others fail locally. |
| `capabilities()`, `supports(method)` | What this session may call, from `lithe/host/getCapabilities` (asked once). `supports` is false when the host offered no plugin functions. |
| `window().showView(viewID)`, `.showView(viewID, context)` | Opens or raises one of this plugin's own windows: a `ui.toolWindows` entry in the workspace of the context, or a `ui.windows` entry without one. Permission `window.show`. |
| `views().notify(topic)`, `.notify(topic, payload)`, `.notify(topic, payload, context)` | Broadcasts a bounded topic notification (optional non-null JSON `payload` ≤4 KiB) to this plugin's open native views; omit `context` (or pass `null`) to notify across all workspaces and settings regions. Permission `views.refresh`. |
| `git().stagedChanges(context, { maximumCharacters? })` | What the next commit contains, for a [commit action](../../contract/v1/README.md#staged-changes-and-commit-actions) or a check: repositories with their branch and files, bounded diffs, and a token that names this state. Permission `git.staged.read`. |
| `git().repositories(context)` | The repository the workspace is in, with its branch and all its [worktrees](../../contract/v1/README.md#repositories-and-worktrees); empty outside a repository. Permission `git.repositories.read`. |
| `tools().resolve(tool)`, `.resolve(tool, context)` | Where a tool of the manifest's `requiresTools` is installed, for a backend that starts it itself: `executable()`, `home()`, `version()` and the `environment()` it needs. Without a context, this machine's choice. Resolve again before each start. |
| `workspace().listContexts()`, `.getContext(context)`, `.getFolders(context)` | Workspace contexts; only `getContext` returns, and creates, the context's `stateDirectory`. `trusted` says whether the user trusts the workspace; check it before you start a program that can run the project's code. |
| `workspace().readDirectory`, `.stat`, `.readFile`, `.findFiles`, `.findText`, `.watch`, `.registerSearchProvider` | Files of a local context, addressed as `{ rootID, path }` from `getFolders`, and custom Search Everywhere providers. |
| `workspace().getHostPaths(context, rootIds)`, `.processRoots(fullContext)` | Root paths on the remote host of a remote context; see [Remote workspaces](#remote-workspaces). |
| `workspace().importRecentProjects(entries)` | Merges dated `RecentProjectEntry` values into the host's recent projects list; answers `RecentProjectsImport` (`added()`, `removed()`). Permission `workspace.recentProjects.import`; see [Recent projects import](../../reference/domains/recent-projects.md). |
| `documents().list`, `.getSnapshot`; `editor().getActive`, `.getSelections`, `.applyEdits`, `.replaceSelections`, `.insertText`, `.open`, `.reveal`, `.registerActions` | Live documents and editors. Edits name the `expectedVersion` they were computed against. |
| `documents().watch(context, { documentID }, listener)` | Follows an open document, whoever changes it: a subscription with a `{ document }` summary for each change and `{ closed: true }` at the end. Permission `documents.read`. A [custom editor](../../contract/v1/README.md#custom-editors) needs it to show an undo or a reload. |
| `editor().registerProviders(context, params)` | [Language features and decorations](../../contract/v1/README.md#editor-language-feature-providers) answered by this backend's functions: `{ id, selector, providers }`. A subscription; disposing it removes them, and registering again makes the host ask for an unchanged document anew. Permission `editor.providers`. |
| `network().download(context, params, listener)` | Writes the answer to a GET request to a file below the context's `stateDirectory`: `{ url, path, headers?, timeoutMilliseconds?, maximumBytes?, sha256? }`. A subscription with `progress` events, then one `finished` or `failed`; disposing it cancels the download. Permission `network.request`. |
| `themes().register(context, themes)` | Makes themes the backend made selectable until the subscription ends or the workspace closes; see [runtime themes](../../contract/v1/README.md#runtime-themes). Permission `themes.register`. |
| `editor().openView(context, { viewID, title?, key? })` | Opens one of this plugin's declared `ui.toolWindows` views in an editor tab: `{ opened: true }`. A `processView` has a tab for each `key`. Permission `editor.open`; a `viewID` the manifest does not declare fails with `plugin.host.invalidParams`. |
| `ai().generate(context, { prompt, system? })` | One-shot text generation with the AI provider the user configured: `{ text }`. Permission `ai.generate`; `prompt` is at most 32000 UTF-8 bytes, `system` 16000. The host keeps the provider, model and credential. |
| `documents().save`, `.saveAs`, `.close`; `workspace().create`, `.rename`, `.copy`, `.trash` | Saves, closes, and file changes, with the `documents.save` and `workspace.files.write` permissions. Nothing is overwritten, discarded, or deleted permanently; see [saving documents and changing files](../../contract/v1/README.md#saving-documents-and-changing-files). |
| `preview().openHtml`, `browser().openExternal`, `window().showInformation`, `.showWarning`, `.showError` | Preview, browser, and messages. |
| `functions().providers(functionId)`, `.invoke(context, call)` | [Calls to other plugins' functions](#calling-other-plugins), relayed by Core. |
| `agents().write(session, lines)`, `.report(session, events)`, `.usage(params)` | Native agent sessions and usage totals, as `CompletableFuture`s; see [Native agent sessions](#native-agent-sessions). |
| `request(method, params)`, `subscribe(method, params, listener)` | Any `lithe/host/*` method, including ones a later host adds. |
| `subscriptions().dispose(id)` | Ends a subscription; `Subscription.dispose()` does the same. |
| `withCancellation(cancellation)` | The same services, cancelled together with `cancellation`. |

A host registers only the services it implements, and `capabilities()` lists
exactly those; call `supports(method)` before depending on one of them. What
the Lithe desktop does not register yet is listed under
[Capability versions](../../reference/capabilities-and-versions.md#capability-versions-requires).

Methods taking a workspace context accept `{ contextID, generation }` or a
whole context from `listContexts`; their `params` are the contract's, without
`context`. The full params and results are in
[the contract](../../contract/v1/README.md#public-document-file-and-window-methods).

What the SDK does for you, and what it leaves to you:

- **Refusals are `HostError`.** Branch on `code()`, such as
  `plugin.host.contextExpired`; a code this SDK does not know is still a
  `HostError`, and `details()` holds the host's object. On `versionConflict`
  reread and recompute; on `contextExpired` resolve the original target
  again, never the focused window; retry `busy` and `rateLimited` (after
  `details().get("retryAfterMilliseconds")`) with a bound; `permissionDenied`
  and `readOnly` need the user, and so does `diskChanged`; on `alreadyExists` pick another target. An unknown param is
  `plugin.host.unsupportedOption` naming it in `details().get("option")`, so
  you can retry without it.
- **Cancellation has no rollback.** Cancelling the token given to
  `withCancellation`, or ending the call that sent a request, fails it at
  once with `CancelledException`, and the SDK also sends `$/cancelRequest` so
  the host stops. An edit or an external open may already have taken effect,
  and the SDK never sends a request again. Cancelling the returned future
  itself does not reach the host.
- **At most 16 host requests are unanswered.** Further ones wait in the SDK
  for a free slot instead of being refused.
- **Subscriptions route by ID.** `workspace().watch` and `subscribe` call
  the `Listener` with each `Host.Event` in order, one at a time; `gap()` is
  true when events were missed, so rescan. Nothing arrives after `dispose()`
  or the end of the session.
- **Commands are events.** `onCommand` runs when the user runs one of the
  plugin's commands; the host waits for no result. A stopped backend is
  started for it only when the manifest declares `onCommand:<commandID>`.

## Remote workspaces

A backend runs on the machine that runs Lithe also when the workspace is on a
remote host. Such a context has `authority.kind` `remote` and
`authority.platform` `{ os, arch }`, and its folders carry no `path`.
`getHostPaths` gives their paths on the host. It needs the
`workspace.metadata` permission, and only a host that serves it lists it, so
check `supports("lithe/host/workspace/getHostPaths")` first.

```java
Map<String, Object> full = context.host().workspace().getContext(workspace).get();
for (Host.ProcessRoot root : context.host().workspace().processRoots(full).get()) {
    if (root.isRemote()) {
        Host.HostPath hostPath = root.hostPath(); // a path on the remote host
    } else {
        String path = root.path(); // a path on this machine
    }
}
```

- `Host.HostPath` is its own type, not a `String`, so it is not passed to
  `java.io.File`, `java.nio.file.Paths` or `ProcessBuilder` by mistake: the
  machine that runs the backend has no file there. Give `value()` only to
  what runs on the host, such as process arguments or a debug configuration;
  the SDK writes it into JSON as that string. `HostPath.of` takes only an
  absolute POSIX path.
- `processRoots` takes a full context. For a `local` one it reads the
  folders without asking the host; otherwise it calls `getHostPaths`.
- `getHostPaths(context)` asks for every root; `getHostPaths(context,
  rootIds)` takes 1–256 distinct root IDs, and others fail locally with
  `sdk.host.invalidParams`. An answer without absolute paths is
  `sdk.host.invalidResult`.
- `plugin.host.remoteDisconnected` means the connection was lost while the
  request ran, so whether it took effect is unknown;
  `plugin.host.platformUnavailable` means the plugin has nothing for the
  host's platform. The
  [remote workspaces guide](../../guides/plugin-backend-remote-workspaces.md)
  says which services serve a remote context.

## Calling other plugins

A backend may call a function that another plugin exports. The plugin must
declare the call in its manifest, and Core relays it: the backend never talks
to the other plugin. A plugin that declares no call gets
`plugin.host.permissionDenied`. The exports, the declaration and the checks
Core makes are in the
[contract](../../contract/v1/README.md#cross-plugin-calls).

```java
backend.function("project.sync", (params, context) -> {
    Host.Functions functions = context.host().functions();
    Object providers = functions.providers("languageImport.settings").get().get("providers");
    // ... choose a provider ...
    Map<String, Object> call = new LinkedHashMap<>();
    call.put("pluginID", "dev.example.go");
    call.put("functionID", "languageImport.settings");
    call.put("params", Collections.singletonMap("project", "app"));
    call.put("timeoutMilliseconds", 5000L);
    // Core decides who may be called for which workspace; use the one the user's call ran in.
    Object settings = functions.invoke(context.workspaceContext(), call).get().get("value");
    return Collections.singletonMap("settings", settings);
});
```

| Member | Purpose |
| --- | --- |
| `functions().providers(functionId)` | Completes with `{ providers: [{ pluginID, version }] }`: the enabled plugins other than yours that export the function, sorted by plugin ID. You must have declared the function. |
| `functions().invoke(context, call)` | Completes with `{ value }`, the provider's result (`value` may be null). `context` is a workspace context, `{ contextID, generation }` or a whole one from `listContexts`; the call runs for that workspace. `call` is a map with `pluginID` and `functionID`, and optionally `params` (a map, default `{}`), `timeoutMilliseconds` (a positive integer; Core defaults it to 60 000 and caps it at 600 000) and `parentOperationID`. |
| `CallContext.caller()`, `.callerPluginId()` | On the providing side: the plugin that called this function, as `{ pluginID }` and as its ID. Core writes it from the calling session. Null when the host started the call. |
| `HostError.pluginErrorCode()` | For `plugin.function.failed`, the provider's own error code (from `details.pluginErrorCode`); null otherwise. |

What the SDK does for you, and what it leaves to you:

- **The relay needs plugin functions.** When the host did not offer
  `litheFunctions`, `providers`, `invoke`, and a `request` for either method
  fail at once with `HostError` `plugin.host.unavailable` (-32601), the answer
  Core would give, and nothing is sent. Check `negotiated().functions()` or
  `supports(method)` first.
- **The parent call is filled in for you.** Inside a function, `context.host()`
  sets `parentOperationID` to the wire `operationID` of the function call it
  belongs to, so Core knows which call the new one is a child of. The ID is
  used only when it is a string of 1 to 128 bytes; otherwise the field is
  omitted. The SDK never uses `operationId()` for this, because it falls back
  to the JSON-RPC request ID. A `parentOperationID` you put in `call` wins.
  `withCancellation` keeps the parent. `Backend.host()`, which belongs to no
  call, names none. Without a parent Core treats the new call as a child of
  every relayed call the backend is serving.
- **Wrong arguments fail locally.** A malformed call completes the future
  with `PluginSdkError` `sdk.functions.invalidCall` (a missing or wrong
  workspace context is `sdk.host.invalidContext`) and sends nothing: a
  `functionID` that is not a function ID, an empty `pluginID`, `params` that
  is not a map, a `timeoutMilliseconds` that is not a positive integer, or a
  `parentOperationID` that is not 1 to 128 bytes of text. A null optional
  field counts as absent. Only the fields above are sent; any other key,
  `caller` included, is dropped, because Core refuses a caller-chosen
  `caller`. The SDK does not cap `timeoutMilliseconds`; Core does.
- **Refusals are `HostError`.** Besides the host codes, the relay adds
  `plugin.function.notDeclared`, `.notExported`, `.providerDisabled`,
  `.versionMismatch`, `.callCycle`, `.depthExceeded`, `.tooManyCalls`,
  `.payloadTooLarge`, `.providerUnavailable`, `.failed` and `.invalidResult`.
  `plugin.function.failed` carries the provider's own code in
  `pluginErrorCode()`. A call to a context the host closed fails with
  `plugin.host.contextExpired`, and a deadline with `plugin.host.timeout`; a
  remote workspace's context is relayed like a local one.
  Core never retries a call, and neither does the SDK.
- **Calls end with their caller.** Ending or cancelling the function call that
  made a relayed call, or cancelling the token given to `withCancellation`,
  fails the future with `CancelledException` and sends `$/cancelRequest`, so
  Core cancels the provider's operation and the calls it made.
- **Limits are Core's.** A chain has at most 4 calls, and a plugin already on
  it, the caller included, cannot be called (`callCycle`): a provider asked to
  apply values must not call the asker back inside that call. A caller has at
  most 8 relayed calls running; params and results are at most 256 KiB. Only
  local workspaces are supported. A relayed call holds one of the 16
  unanswered host-request slots until it ends, which may be 600 seconds, so a
  backend that starts many long calls delays its other host requests.
- **Decide by `caller()`, never by params.** A plugin ID in `params` is data
  the caller wrote; `context.caller()` is the identity of the calling session.

## Channels to other plugins

An extension point connects two plugins: one offers it in
`pluginExtensions.points` and the other extends it in
`pluginExtensions.extensions`. Their backends can then open channels to each
other, which carry text both ways and in order; the point's contract says what
the text means. No permission is involved. The rules are in the contract,
[Plugin channels](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/contract/v1/README.md#plugin-channels).

```java
// The plugin that offers charts.themes asks each of its extensions.
backend.function("themes.load", (params, context) -> {
    Host.Channels channels = context.host().channels();
    List<String> themes = new ArrayList<>();
    for (Host.ChannelPeer peer : channels.peers("charts.themes").get()) {
        PluginChannel channel = channels.open(peer.pluginId(), "charts.themes").get();
        channel.send("list").get();
        themes.add(channel.receive().get());
        channel.close();
    }
    return themes;
});

// An extension answers.
backend.onChannel(channel -> {
    while (channel.receive().get() != null) {
        channel.send("[\"Nord\"]").get();
    }
});
```

- `channels().peers(point)` lists the plugins at the other side with the `data` an extension
  declares, without starting them. `onChannelPeersChanged` runs when that list changed.
- `channels().open(pluginId, point)` starts the other backend when it does not run, and fails with a
  `plugin.channel.*` code when it cannot.
- `onChannel` serves the channels others open. Each
  runs on a thread of its own, and the channel closes when the handler returns.
  The caller of `open` closes the channel it opened.
- The future of `send` completes once the other backend's input took the text;
  wait for it, and a sender never outruns its receiver.
- `receive` completes with null once the channel ended and everything sent before
  that was read; `closed()` then says why.

## Rules that keep Lithe in charge

These are the [Node.js SDK's rules](../node/README.md#rules-that-keep-lithe-in-charge).
In Java:

1. **Domain capabilities stay typed.** Build models and dependency trees go
   through `onModel` and `onDependencies`, never through a function.
2. **No calls back into Lithe's dispatch.** `sendRequest` and
   `sendNotification` refuse any `lithe/*` method. Host services go through
   `host()`, which sends only `lithe/host/*`.
3. **stdout belongs to the protocol.** `listen()` keeps the real stdout for
   protocol frames and points `System.out` at stderr. Never write to
   `FileDescriptor.out`.
4. **The package is read-only.** Keep state under the directories Lithe
   passes through launch templates (`${stateDir}`, `${workspaceStateDir}`).
   `StateStore.open` refuses a directory inside the plugin package. It finds
   the package by walking up from the SDK's own JAR to `plugin.json`.
   Diagnostics use the SDK and host; native log files require an explicitly
   supplied `${logDir}`.
5. **Work ends with its call.** Start processes with `context.run`, and check
   `isCancelled()` in long loops. On cancellation the SDK first asks the
   process to stop, then stops it forcibly after a grace period.
   - **macOS and Linux, every Java version:** each tool leads its own process
     group, as in the Node SDK. The SDK starts it through the system `perl`,
     which calls `setpgrp` and then becomes the tool. A stop reaches the whole
     group, and when the tool exits on its own, whatever it left running in
     its group is killed.
   - **Windows, or no `perl`:** on Java 9 or newer the SDK stops the
     descendants still attached to the tool; Java 8 stops only the direct
     child.

   Lithe ends a descendant that the fallback cannot reach together with the
   backend. One that starts a session of its own (`setsid`) survives.
   A cancellation listener that throws is logged and does not keep the other
   listeners or the reply from running.

   On `shutdown`, `exit`, or the end of input the SDK ends every process it
   started.
6. **Errors stay presentable.** Throw `PluginError` for failures the user
   should see; every other exception is reported generically.

## Workspace applications

For [an application without a build system](../../contract/v1/README.md#workspace-applications)
declare `runConfigurationTypes` in the manifest. The picker returns `Application.targets`
with suggestions for visible text fields. The planner reads `values` and
optional `debugPort` and returns `Application.launch` with argument strings and optional
temporary files. The host chooses the tool and appends program arguments.

## Provider run editor

Declare `run[].editor` in a provider run to name its group and label
the existing launch options. When using `optionsTab`, set `configurationTab`
to name the first page and `configurationOptions` to keep specific option IDs
there. Leave at least one option on the second page. Set `hideProgramArguments`
to hide an empty program arguments field. For a field such as
`{"variable":"APP_PROFILES","displayName":"Active profiles"}`,
the `onPrepareRun` handler receives the value under `APP_PROFILES` in
`Json.object(Json.object(params.get("launchOptions")).get("environment"))` when launch options are present.
Pass that environment to the application plan without printing values,
joining arguments or duplicating the key. The host can omit launch
options entirely. See [Provider run editor](../../contract/v1/README.md#provider-run-editor).

## Commands for a packaged build provider

If the provider launches with `kind: "packaged"`, declare its helpers in
[commandInstallers](../../contract/v1/README.md#packaged-build-provider-commands)
with `requires.commandInstallers: 1`, `commands.install` and `buildProvider: true`.
The host checks each command and appends its managed directory to the provider's
`PATH`. Inherit that environment when starting helpers. This manifest option
adds no SDK call and does not apply to a `runtime` or shared server launch.

## Read-only build model inputs

The build protocol accepts the host's optional `params.modelInputs` snapshot.
A consumer declares exact `modelInputs` producer slots and requires
`buildProviders: 0` plus `buildModelInputs: 0`. A producer opts into
`modelSharing` and selects any ordinary build option values it wants to share.
The host supplies normalized projects, targets and content roots; tasks, run
plans, settings and unselected option values are excluded.

Treat `revision` as an opaque workspace snapshot identity. Recompute cached
work when it changes. A slot can be unavailable, and an instance can be loading,
stale or failed; only ready instances carry facts. Do not invoke another plugin
or install/activate a missing producer. Input sharing grants no process or
private-function authority. Producers cannot consume and re-export
inputs. Core validates the shape and the host revokes in-flight work when its
producer changes.

The two native workflow samples demonstrate independent producer and consumer
backends in the Core end-to-end tests. Their engine is fictional. The Lithe
desktop does not declare `buildModelInputs`.

## Native terminal API

The SDK includes wrappers for plugin-owned native terminal create/show/close,
reopen with bounded display history, disposal and exit subscriptions. They
require `terminal.create`. See
[the native terminal guide](../../guides/native-terminals.md).

## Native agent sessions

A plugin whose [agent](../../contract/v1/README.md#agents) declares `native`
(plan API-45) translates between the agent CLI's own protocol and Lithe's
[session events](../../contract/v1/README.md#native-sessions). Core starts the
CLI with the command line the `native` function answered; the backend only
reads the lines the CLI writes, reports events, and writes the CLI's standard
input. It never sees the CLI's environment or credentials.

The example below is for a fictional CLI that writes JSON lines
`{"type":"text","text":…}` and `{"type":"done"}` and reads `{"prompt":…}`.

```java
backend.onAgentSessions((start, session) -> new AgentSession() {
    private long turn;

    @Override
    public void prompt(long next, String text) throws Exception {
        turn = next;
        session.write(Collections.singletonList(Json.stringify(map("prompt", text)))).join();
    }

    @Override
    public void output(List<String> lines) throws Exception {
        List<Object> events = new ArrayList<>();
        for (String raw : lines) {
            Map<String, Object> line;
            try {
                line = Json.object(Json.parse(raw));
            } catch (Json.JsonException notJson) {
                continue;
            }
            if ("text".equals(line.get("type"))) {
                events.add(map("kind", "message", "turn", turn, "role", "assistant",
                        "messageID", "reply-" + turn, "text", line.get("text"), "delta", true));
            } else if ("done".equals(line.get("type"))) {
                events.add(map("kind", "turnEnded", "turn", turn, "reason", "completed"));
            }
        }
        if (!events.isEmpty()) {
            session.report(events).join();
        }
    }

    @Override
    public void decidePermission(long turn, String permission, String option) throws Exception {
        session.write(Collections.singletonList(Json.stringify(map("permission", permission, "option", option))))
                .join();
    }
});
```

`map` stands for a helper that builds a `LinkedHashMap` from key-value pairs.
`AgentSessionStart` carries `session()`, `agentId()`, `cwd()`, `resume()`
(the CLI's own session ID when the user resumes one, or null) and
`toolCommands()` (whether Core takes `command` on `execute` tool calls; send
it only when true). `cancel`,
`setConfigOption` and `exited` have empty defaults. `host().agents()` offers the same `write` and
`report` for any session ID, and `usage(params)` for usage totals.

`start.composerItems()` defaults to false on an older host. Only when true,
call `session.reportComposerItems(List<AgentComposerItem>)`; an empty list
clears all candidates. Items have kind (`command`, `skill`, `mcp`), ID, name,
optional description, argument hint and an opaque source display label.
Override default `promptReferences(turn, text, attachments, List<AgentReference>)`
and `steerReferences(turn, input, text, attachments, List<AgentReference>)`
to translate selections for the CLI. Defaults delegate to existing prompt,
attachment and steer handlers. Never log reference IDs/names or prompt text.
Bounds (512 candidates, 64 references, UTF-8 byte limits), gating and atomic
refusals are in the [composer contract](../../contract/v1/README.md#composer-items-and-prompt-references).
Existing `HostError` mapping preserves `plugin.host.invalidParams` (`-32602`)
and `plugin.host.limitExceeded` (`-32014`) through the returned future.

A prompt with attachments, the files, folders and images the user picked,
pasted or dropped, reaches `promptAttachments(turn, text, attachments)`
instead of `prompt`, in the user's order; `text` may then be empty. Core
describes them the way an ACP client sends prompt content and sets no size
limit. Each `AgentAttachment` has its absolute `path()`, `name()` and `file:`
`uri()`; `mimeType()` is set when `isImage()`, an image of a type the agent
declares in `native.imageTypes`, and null for a link to any other file or a
folder. Hand an image to the CLI in its own form, by path or by reading the
file (scale it down when the CLI's model takes smaller images instead of
failing), and name a file link in the text with `link()`, `[@name](file:///…)`, so
the CLI reads it with its own tools. The default passes a prompt of file
links to `prompt` as `AgentAttachment.textWithLinks(text, attachments)` and
fails a turn with an image.

Override default `steer(turn, input, text, List<AgentAttachment>)` and
`answerQuestion(turn, request, List<AgentQuestionAnswer>, cancelled)` for
running-turn input and question answers. Defaults throw unsupported errors.
Report `interactionCapabilities` only for real CLI support. Steering preserves
the active turn and reports `inputResolved` after the CLI responds; handler
failure delegates the one terminal diagnostic to Core using a controlled
failure code. Return from `answerQuestion` only after CLI delivery: the SDK
automatically reports `questionAnswered` (false on failure). Do not duplicate
it; retain opaque ID mappings until delivery succeeds. Bounds and retries are
in the [contract](../../contract/v1/README.md#native-sessions).

- Each session has its own worker. `didStart` makes the session's handler;
  the session's `didOutput`, `didPrompt`, `didCancel`, `didDecidePermission`,
  `didAnswerQuestion`, `didSetConfigOption` and `didExit` then reach it one at a time, in the order
  Core sent them, so
  a handler may wait for host requests. Other sessions keep running.
- When making the handler fails, or a prompt fails, the SDK reports
  `turnEnded` with reason `failed` for the turn and logs the failure. Other
  failures are logged except steering, diagnosed by Core through
  `inputResolved`; question failure also releases its reservation through
  `questionAnswered`. A cancellation is not logged.
- A notification for a session that never started, or one that already
  exited, is logged as `agent_session_unknown`. A started session without a
  registration is logged as `agent_unhandled`.
- The `lithe/host/agents/did*` notifications reach only this API;
  registering one with `onHostNotification` fails with `sdk.method.reserved`.
- `write` and `report` need `agents.native` and act only on the plugin's own
  sessions. `usage` needs `agents.usage.read` and answers
  `{sinceMs, untilMs, summaries, speeds, rateLimits}`: numbers and model names only,
  never conversation text, titles, session IDs or directories.

### Session source conversion

Register the optional [`sessionSources[].convert`](../../contract/v1/README.md#session-records)
as an ordinary function. No SDK upgrade or new host method is needed. Core calls
it on every authorized sync with all matching absolute file paths, even when
mtimes are unchanged. No matches skip the call and clear the snapshot.

For [`paged: true`](../../contract/v1/README.md#paged-conversion), register the
same function. Keep `agentID`, `sourceID` and `paths` on every call. Branch on
presence of `known` (even `{}`) for the first page or `cursor` for continuations.
Use [these request and result shapes](../../contract/v1/fixtures/agents/record-convert.json):
return `unchanged: true` only for a matching known digest, `more: true` only
for consecutive LF-terminated fragments needing continuation, and `nextCursor`
only before the final page. Enumerate one consistent, complete snapshot.

The example below uses the single-call default (`paged` omitted or false).

```java
backend.function("example.sessions.convert", (params, context) -> {
    context.suppressSuccessDiagnostics();
    String agent = Json.string(params, "agentID");
    String source = Json.string(params, "sourceID");
    List<?> paths = (List<?>) params.get("paths");
    List<Map<String, String>> files = snapshotReadOnly(agent, source, paths, context);
    return Collections.singletonMap("files", files);
});
```

Your `snapshotReadOnly` reads only the supplied inputs, honors cancellation and
returns the complete bounded list of [files](../../contract/v1/fixtures/agents/record-convert.json):
unique safe single-component `.jsonl` names and UTF-8 content ending in LF.
Return an empty list only for an empty snapshot. Propagate failures without
logging paths or contents. Core owns the isolated cache for `scan` and `read`;
never modify or delete the originals.

### Agent configuration functions

An agent that declares
[`configuration`](../../contract/v1/README.md#agent-configuration) names a
`read` function and, when the library may change its files, an `edit`
function. Both are ordinary plugin functions: register them with
`backend.function(id, handler)` like any other; this SDK has no separate interface for them, so
every SDK version can serve them. Core calls them only for the agent library
and gives each call 10 seconds.

- `read` receives `{agentID, files: [{id, path, exists}]}` and answers the
  `litheAgentConfiguration` snapshot: the MCP servers, hooks, hook events,
  environment variables and self-installed skills the files hold, and which
  declared file takes the changes of each category. For the server fields
  the agent declares in
  [`configuration.mcpServers`](../../contract/v1/README.md#mcp-servers)
  report what the files hold, the values of environment variables and
  headers included, and report the value of each
  [environment variable](../../contract/v1/README.md#environment-variables);
  never log a value or put one in an error.
- An agent that declares `configuration.subagents`, `commands` or `rules`
  also gets `documents: [{category, file, path}]` in `read`, one per file
  Core listed in those directories, and answers what each file holds as one
  document `{file, name, description?, origin: "user"}` of its category,
  leaving out a file it cannot read as one; with `content: true` it also
  gives the document's `body` and `fields`. Only the backend reads the CLI's
  format (Markdown with front matter, TOML, ...); Core lists the directories
  and removes files itself (see
  [Subagents, commands and rules](../../contract/v1/README.md#subagents-commands-and-rules)).
- `edit` receives `{agentID, file: {id, staging, exists}, change}`, or
  `{agentID, document: {category, file, staging, exists}, change}` for a
  document file, changes only the file at `staging` in the CLI's own format,
  keeps everything else the file holds (a server `put` carries only the
  declared fields, values included; a document `put` only the fields the
  agent keeps), and answers
  `{format: "litheAgentConfigurationEdit", version: 0, changed}`. Core checks
  the staged copy and moves it into place; the backend never writes the real
  file. With `changed: false`, Core reads the file as it is and the change
  must already be there.
- Hooks stay in the CLI's own terms: `read` reports each hook under the
  CLI's event and matcher, and a hook `put` or `remove` arrives under them,
  never with the hook's library name or description. The manifest's
  [`configuration.hooks`](../../contract/v1/README.md#hooks) maps the
  portable events the library offers to those names; the backend translates
  nothing.
- Both need `agents.configuration`. `read` reads the declared files at the
  paths Core passes, which may be staged copies, and may also read what the
  CLI installed itself, such as its plugins, to report it with
  `origin: "agent"`; it never opens credential files. `edit` writes only
  the file at `staging`.

An agent may also declare
[`configuration.providers`](../../contract/v1/README.md#models-and-providers)
with a `read` function, an optional `edit` function and the `operations`
`edit` makes, and an optional `probe` function with the `probes` it answers.
They are ordinary plugin functions too, registered the same way, under the
same `agents.configuration` permission, `read` and `edit` with the same 10
seconds:

- `providers.read` receives `{agentID, files: [{id, path, exists}]}` and
  answers `{format: "litheAgentProviders", version: 0, ...}`: the model,
  provider and profile in use, the providers, profiles, account label, other
  environment variable names and the file `targets` of each kind of change.
  It may list the models the agent offers (`models`, each with the efforts and
  speeds it takes and its context window), the `efforts` and `speeds` the CLI
  offers, the `effort` and `speed` in use and the CLI's own model menu
  (`modelMenu`); Core checks a pick against them before calling `edit`.
  It may also list `presets`, the providers the user can add (each with an
  optional `wire` in `chatCompletions`, `responses`, `anthropicMessages`,
  `geminiGenerateContent` so Core can match global providers from
  `aiProviders.*` to this agent), declare agent-specific `settings` (`toggle`,
  `select` or `text`, changed through `setSetting` when listed in
  `operations`), and report a provider's `headers` as
  `{name, valueSet?, variable?}` in place of `headerNames`.
- `providers.edit` receives `{agentID, file: {id, staging, exists}, change}`,
  where `change.op` is one of the declared `operations`, changes only the
  file at `staging` and answers
  `{format: "litheAgentProvidersEdit", version: 0, changed}`; with
  `changed: false` the change must already be in the file.
- `setModel` may carry `effort` and `speed`, beside `setEffort` and
  `setSpeed`. Core also puts them in itself when the effort or speed in
  use is one the new model does not list: it carries the new model's
  `defaultEffort` or `defaultSpeed`. Without a listed default such a model
  change is refused. A plugin that declares `setModelMenu` receives
  `{op: "setModelMenu", models}` from Core, never from the host, with the
  listed models Lithe shows, and writes them into the CLI's own menu.
  Declare `setProviderModels` with `addProvider` to reflect activated models
  through the same JSON functions. Report each entry's IDs in `read` as `models`.
  With `listKeptBy: "cli"`, write `{op: "setProviderModels", id, models}`
  (items `{id, name?, contextWindow?}`) to `targets.modelCatalog` if supplied,
  otherwise `targets.providers`. Keep other entries and preserve lists on add
  or update. For a separate catalog, handle repeated `setProvider` to bind it
  and catalog refresh after switching, editing only the supplied staged file.
  With `listKeptBy: "lithe"`, instead accept optional `provider.models` (IDs)
  on provider edits and switches. Apply it to the active endpoint (empty clears,
  absent preserves), keep the live model on list-only updates and report the
  exact ID set. See [Global models](../../contract/v1/README.md#global-models).
- Keys are write-only: a `change` may carry a `key` (or `clearKey`) for
  `edit` to write, and `read` reports only `keySet`, never the value; no
  answer, error or log carries a key. Headers are reported by name, with
  whether a value is set, and query parameters by name only; a `baseUrl`
  has no user, password, query or fragment. Neither function opens a CLI's credential files (such as
  `auth.json` or `.credentials.json`) or the system keychain. Core refuses
  any answer that breaks these rules.
- With `listKeptBy: "lithe"`, Lithe keeps the saved providers and the
  plugin keeps their keys with `lithe/host/credentials/*` under the
  `credentials.store` permission; see the contract for the extra `change`
  fields.
- A plugin whose `edit` saves request headers declares `editsHeaders: true`
  (with `listKeptBy: "cli"`). `addProvider` and `updateProvider` then may
  carry `headers: [{name, value?}]`, the provider's whole list: `edit`
  writes each value given, keeps the value it has for a header without one,
  and removes the headers left out. Values are write-only like keys.
- The `probe` function runs only when the user asks to list a provider's
  models (`fetchModels`) or test the connection (`testConnection`). It
  receives `{agentID, files, probe, provider, existing,
  timeoutMilliseconds, maximumResponseBytes, key?, headers?}`, makes the
  request with the plugin's own HTTP client, and answers
  `{format: "litheAgentProvidersProbe", version: 0, result: {category,
  status?, code?, durationMs, model?}, models?}` within 30 seconds. It
  reaches only the endpoint's scheme, host and port, follows no redirect,
  stays within the time and answer size it is given, and never puts a key,
  a header value or a server's message in its answer, an error or a log;
  see the contract's [Probes](../../contract/v1/README.md#probes) for the
  categories.

An agent may also declare
[`latestVersion`](../../contract/v1/README.md#cli-versions-and-installation),
a function that looks up the newest published version of the agent's CLI.
It is an ordinary plugin function too, registered with `backend.function(id, handler)`,
under `agents.run`; Core calls it only when the host asks
`agents.cliVersions` and waits 30 seconds:

- It receives `{agentID, installedVersion?, toolPath?, timeoutMilliseconds,
  maximumResponseBytes}` and answers
  `{format: "litheAgentLatestVersion", version: 0, latest, publishedAtMs?,
  releaseNotesUrl?}`. `latest` is 1–64 bytes of ASCII letters, digits, `.`,
  `-`, `_` and `+`; `releaseNotesUrl` is an `https` page without user,
  password or fragment. Core refuses any other field.
- It asks where the CLI is published, chosen from `toolPath` and
  `installedVersion` (how the CLI was installed), within
  `timeoutMilliseconds` for the whole exchange, reading at most
  `maximumResponseBytes`, with the proxy and certificates the CLI itself
  would use. It only reads: it never runs the update, and it reaches the
  network for nothing else.

## Testing

Run these from the root of this repository:

```bash
mvn -B -ntp -f shared/plugins/sdk/java/pom.xml verify

# End to end: the sample backends of all four SDKs against this checkout's Core.
node shared/plugins/scripts/sdk-e2e.mjs
```

This builds the SDK and the sample for Java 8 with any newer JDK, then runs
the JUnit tests. Add `-Djvm=/path/to/java8/bin/java` to run the tests on a
Java 8 runtime, as CI does.

The end-to-end script needs Rust, Node.js 20.3 or newer, Go 1.27.4 or newer, Java
(`LITHE_PLUGIN_SDK_JAVA_RUNTIME` or `java` on `PATH`) and Maven;
`LITHE_PLUGIN_SDK_JAVA_SAMPLE` and `LITHE_PLUGIN_SDK_JAVA_NATIVE_SAMPLE` name
already built sample JARs.

Workflow host methods (quick pick, input, previews, diff, view refresh, output, progress, status, clipboard, reveal and HTTP) are documented in the [plugin workflow guide](../../guides/plugin-workflows.md). Discover each method before calling it; wrappers do not grant permissions.

## Theme declarations (API-27)

Use `ThemeContributions.add(new ThemeContributions.Theme(id, name, type))`, `.color(...)` and `.toMap()` to build the manifest’s optional `contributes` value at packaging time. Declare `requires.ui: 0` and `ui.contribute`. No backend, permission beyond that, or activation event is needed. Core validates the [manifest contract](../../contract/v1/README.md#theme-contributions). See the [shared example](../../contract/v1/fixtures/manifest/themes.plugin.json) for a palette and a namespaced color.

`ThemeContributions.snippet(...)` adds [editor snippets](../../contract/v1/README.md#snippet-contributions) to the same value.
