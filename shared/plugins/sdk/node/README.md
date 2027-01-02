# Lithe plugin backend SDK for Node.js

[Optional tool downloads](../../contract/v1/README.md#optional-tool-downloads) are declared in `plugin.json`, not an SDK call. Use distinct IDs and archive digests for distributions reporting the same version on the same platform. Do not download these archives or include them in the server resolver response.

> This page follows `main`. [Node.js 0.5.0](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/sdk-node-v0.5.0/shared/plugins/sdk/node/README.md)
> ships the code at `f7b93972`, including build and VCS providers. Later APIs
> such as `backend.onReady`, `backend.locale`, `workspace.importRecentProjects`
> and `workspace.registerSearchProvider` are absent from that package.

`@lithe/plugin-sdk` is the official way to write a plugin backend in
JavaScript: the process a plugin starts through a `runtime` launch
(`{ "kind": "runtime", "tool": "node", … }`). It speaks the LSP base protocol
on stdio and implements Lithe's backend protocols from the
[plugin contract](../../contract/v1/README.md), which lives in this
repository next to the SDK and changes with it:

- **`litheBuild`**: typed `lithe/build/*` requests, for a build system
  whose `model` or `dependencies` source is `provider`: models and dependency
  trees, bounded task execution, tests, run and debug preparation, and
  read-only model inputs.
- **`litheFunctions`**: plugin functions, which are plugin-private actions
  that Lithe invokes for the same plugin, with progress, cancellation, and
  registration at runtime; host services such as credentials; workspace
  contexts, capability discovery, host notifications, and the public
  document, file, editor, and window methods; calls between plugins,
  relayed by Core; and the view functions that draw a plugin's tool windows
  and settings regions. See [Host services](#host-services),
  [Calling other plugins](#calling-other-plugins), and
  [Plugin views](#plugin-views).
- **`litheVcs`**: typed `lithe/vcs/*` requests, for a plugin's
  `vcsProviders` entry, from the
  [VCS provider contract](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/vcs-provider-v1.md).
- **`litheKeymapImport`**: independently negotiated shortcut import
  providers reading only explicitly selected source snapshots.
- **`litheLogging`**: typed diagnostics, required in every session.

The SDK owns the wire format, negotiation, cancellation, process cleanup, and
error mapping. Your code supplies only handlers. Node 20.3 or newer is
required; declare it as the runtime's `minimumVersion`.

## What the Lithe desktop serves

The Lithe desktop declares `backend`, `pluginFunctions`, `buildSystems` and
`vcsProviders` (version 0) and `buildProviders` (versions 0 and 1), so the
function, host-service, build and VCS protocols below run there. It does not
declare `keymapImportProviders` or `buildModelInputs`: a plugin whose manifest
requires one of them is not offered for installation there. The Core end-to-end tests
still drive those protocols. Which host services a session may call is reported
at run time; see [Host services](#host-services).

## Shortcut import providers

Declare `backend.keymapImportProvider(id, handler)` before listening. Its
handler receives a snapshot with `providerID`, `snapshotID`, `listInputs()`
and `readChunk(fileID, offset, maximumBytes)`, plus the normal call context.
Paths returned by `listInputs` are relative labels; reads use opaque file IDs.
Return `{ bindings: [...] }` in the normalized contract format and observe the
call's cancellation signal. The host revokes the snapshot when the call ends.
Do not turn conditional or multi-stroke rules into global bindings.

## A minimal backend

```js
import { createBackend, PluginError } from './vendor/lithe-plugin-sdk/src/index.mjs';

const backend = createBackend({ name: 'example-backend', version: '1.0.0' });

backend.build.model(async ({ root }) => ({
  buildSystemID: 'example',
  root,
  projects: [{ name: 'app', path: root }],
}));

backend.function('snapshot.refresh', async (params, context) => {
  context.progress({ message: 'Refreshing', percentage: 10 });
  const result = await context.run('example-tool', ['refresh'], { cwd: params.root });
  if (result.exitCode !== 0) throw new PluginError('example.refreshFailed', 'The refresh failed.');
  return { refreshedAt: Date.now() };
});

backend.listen();
```

[`examples/sample-build`](examples/sample-build) is a complete plugin with a
build provider, functions, persistent state, a function registered at runtime,
and cancellation. From the root of this repository,
`node shared/plugins/scripts/sdk-e2e.mjs` drives it through a real Core
session with the scenario in [`sdk/e2e`](../e2e/plugin_sdk/mod.rs).

## A VCS provider

```js
import { createBackend, PluginError, VCS_ERRORS } from './vendor/lithe-plugin-sdk/src/index.mjs';

createBackend({ name: 'example-vcs', version: '1.0.0' })
  .vcs('example', {
    status: async ({ root, tool }, context) => {
      if (!tool) throw new PluginError(VCS_ERRORS.toolUnavailable, 'The example client was not found.');
      const result = await context.run(tool.executable, ['status', '--json'], { cwd: root.path });
      return { changes: JSON.parse(result.stdout).changes };
    },
    baseContent: ({ path }) => ({ content: readBase(path), binary: false }),
    checkin: ({ paths, message }) => ({ revision: commit(paths, message) }),
    rollback: ({ paths }) => revert(paths),
  })
  .listen();
```

`backend.vcs(id, handlers, traits?)` names the VCS of the manifest's
`vcsProviders` entry and its handlers, keyed by operation: `status`,
`baseContent`, `checkin`, and `rollback` are required; `history`,
`fileHistory`, `annotate`, `update`, `fileOperation`, `resolve`, and
`cleanup` are optional. Each handler you declare negotiates its capability,
so the host offers only what you implement. `traits` describes the VCS
itself: `{ push: true }` when a check-in is local and publishing is a
separate step, `{ staging: true }` when changes have a staged dimension.
`git` is reserved for Lithe.

A handler receives the operation's arguments plus `root: { path }` and
`tool: { executable } | null` (the client the host resolved), and returns the
reply of the contract; returning nothing answers `{}`. Core validates every
reply, sorts paths, and refuses one that leaves the root. Throw
`PluginError` with a `VCS_ERRORS` code (`conflict`, `outOfDate`,
`authenticationFailed`, `workingCopyLocked`, `workingCopyUnsupported`,
`toolUnavailable`) so the host can explain the failure; other codes reach it
as `vcs.provider.failed`. A VCS handler's `context.run` also reports each
finished command (command line, exit code, duration, and at most 16 KiB of
stderr) as `lithe/vcs/execution` for the project console; pass
`{ report: false }` to skip one. Arguments are reported as given, so never
put a credential in them.

[`examples/sample-vcs`](examples/sample-vcs) is a complete provider for a
toy VCS that keeps revisions in a JSON file.
[`sdk/e2e/plugin_sdk_node.rs`](../e2e/plugin_sdk_node.rs) drives every
operation through a real Core session.

## Plugin views

Check `event.agentPicker` before using the
[native pair and recipient controls](../../contract/v1/README.md#native-agent-picker).
Handle `change` on `agentTarget`, keep private histories separate by
opaque key and pass the selected individual value in `agentDraft.recipient`.
A click with `agentPreview` can preview a single matching proposal.
The native sheet still requires user confirmation.

For [bounded paired sessions](../../contract/v1/README.md#bounded-agent-relays),
check `event.agentRelays` before adding a button field `agentRelay`
(`ViewNode.agentRelay`). Require `documents.read`. Bind one saved document by default.
If `event.agentWorkspaceRelays` is also true, use `ViewNode.agentRelay`
for an explicit `scope: "workspace"` proposal without documentID or version.
Keep that scope unchanged after the host asks for consent.
Reply to `agentRelayStart` with the exact authorized first proposal and
to each `agentRelayReply` with at most one consecutive step. Both use
the proposal button ID in `node`. Only the latter includes final text in
`value`. On `agentRelayStop`, `node` names the run ID. Never resume a
grant after close or log its messages. Omit this field on older hosts.

Check `event.agentDrafts` before offering a tool-window button with
[`agentDraft`](../../contract/v1/README.md#user-directed-agent-drafts)
(`ViewButton.agentDraft`). The host opens an editable draft. Only if the user
explicitly shares a reply does the handler receive `agentReply`.

A backend dedicated to native tool windows can return `{ releaseBackend: true }`
from a successful `close` after cleanup. The host may
[release the idle process](../../contract/v1/README.md#idle-view-backends).
Do not request release if any work needs to outlive the last view.
Read the original button ID from `node` and the shared text from `value`.
Do not reuse request IDs or log either message.

A [Project root](../../contract/v1/README.md#project-tree-roots) is a tool window
with `placement: "project"`. Its usual view handler returns a single `tree`.
Use `hasChildren` with `expand` for lazy branches. A leaf's `contentURI` can
open read-only source through the plugin's own registered content provider.

Use `terminalProvider` to author a [native terminal provider](../../contract/v1/README.md#native-terminal-providers)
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
`backend.view(id, handler)`. The handler gets the view event (`event`,
`instance`, `surface`, `language`, `settings`, and the fields of that event).
Params that are not a view event fail the call with `sdk.view.invalidEvent`
before the handler runs; an optional field that is `null` counts as absent.
The handler returns one of three answers:

- `{ view }`: a whole view. The first answer after `open` must be one.
- `{ patches }`: edits to the view the host is drawing.
- nothing, when nothing changed. The SDK then answers `{}`.

Nodes are plain objects shaped as
[`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json) describes;
`index.d.ts` types them as `ViewNode`, `CanvasNode` and `ViewPatch`. Core
checks every answer, and the host draws nothing that Core refused. Return view
text in `event.language`. A host that reports the view's width sends it as
`event.width` on every event; a canvas that follows the window lays itself
out at that width, lists `resize` in its `on`, and answers the `resize` event
with the scene laid out again
([Canvas](../../contract/v1/README.md#canvas)).

```js
backend.view('explorer.draw', (event) => {
  if (event.event === 'open') {
    return { view: [{ type: 'row', children: [
      { type: 'label', text: 'Modules' },
      { type: 'button', id: 'refresh', text: 'Refresh' },
    ] }] };
  }
  if (event.event === 'click' && event.node === 'refresh') {
    return { patches: [{ op: 'set', id: 'refresh', fields: { enabled: false } }] };
  }
});
```

## Getting the SDK

The SDK is released from this repository, tagged `sdk-node-v<version>`; the
current release is
[0.5.0](https://github.com/Lithe-IDEA/Lithe-core-rust/releases/tag/sdk-node-v0.5.0).
A release ships `lithe-plugin-sdk-node-<version>.tgz` and a `.sha256` file
holding the archive's SHA-256. The SDK is not published to the npm registry.
Use it like this:

1. Download the archive during your plugin's build, never at runtime.
2. Check the archive against the SHA-256 you pinned in your repository.
3. Unpack it and copy its `package/` directory into your plugin package, for
   example as `backend/vendor/lithe-plugin-sdk/`, then import
   `src/index.mjs` from there by relative path.

A plugin package is installed read-only, has no `node_modules` install step,
and must run offline, so everything the backend imports has to be inside the
package. The SDK has no dependencies.

## Logging

The SDK requires `experimental.litheLogging` at initialization and refuses a
host that does not offer it.
See [plugin logging](../../guides/plugin-logging.md) for the typed diagnostics
API, host-owned catalog, exact levels, operation correlation and `${logDir}`.
Use `diagnostics.degraded/recovered` (Rust: `diagnostics().degraded/recovered`)
for handled fallback or recovery facts. Function and build/VCS terminal facts
are automatic; do not log a failure before returning it to the SDK. Suppress
successful high-frequency reads with `suppressSuccessDiagnostics(operation)`
(Rust: `suppress_success_diagnostics`). There is no free-text `log` API, no
stderr fallback and no plugin-owned file writer.

## API

| API | Purpose |
| --- | --- |
| `createBackend({ name?, version?, capabilities? })` | Creates the backend. `capabilities` are standard LSP server capabilities; the SDK negotiates its experimental protocols. |
| `backend.build.model(handler)`, `backend.build.dependencies(handler)` | Implements the typed build requests. The SDK stamps `format` and `version`; a handler returning another format or version fails. Core validates the document. `litheBuild` is answered only when a handler exists. |
| `backend.build.execute(handler)` | Provider-owned bounded task, returning `{ exitCode, output }`. |
| `backend.build.test(handler)`, `backend.build.discoverTests(handler)` | Exact test execution and runnable selectors; discovery gets `format: "litheTestDiscovery"`, `version: 0`. |
| `backend.build.prepareRun(handler)`, `backend.build.prepareDebug(handler)` | Return a portable launch plan after upstream synchronization/build; the host owns the application process. |
| `backend.buildVersion` | `0` when the host offered `litheBuild` and a build handler exists, otherwise `null`; build methods are refused before their handler runs when it is `null`. |
| `backend.functionsVersion` | `0` when the host offered `litheFunctions`, otherwise `null`. |
| `backend.locale` | The committed `initialize.locale` string once ready (preserved in `onShutdown`), or `null` when unset, non-string, or invalid. Read `params.locale` inside `onInitialize`. |
| `backend.host` | [Host services](#host-services) (`lithe/host/*`), usable once the session is ready. |
| `backend.onCommand(commandID, handler)` | One of the plugin's commands ran; the handler gets `{ commandID, workspaceContext }`. |
| `backend.onContextsChanged(handler)` | Workspace contexts opened, closed, or changed; the handler gets `{ revision }`. |
| `backend.onHostNotification(method, handler)` | A `lithe/host/*` notification a later host adds. Unknown ones are ignored. |
| `backend.onAgentSessions(start)` | Translates the native sessions of the plugin's agents; see [Native agent sessions](#native-agent-sessions). |
| `backend.onChannel(handler)`, `backend.onChannelPeersChanged(handler)` | Serve the channels other plugins open, and learn that the plugins at the other side of an extension point changed; see [Channels to other plugins](#channels-to-other-plugins). |
| `backend.vcs(id, handlers, traits?)` | Implements the typed VCS requests; see [A VCS provider](#a-vcs-provider). `litheVcs` is answered only when the host offers it. |
| `backend.function(id, handler)` | Declares a function offered in `initialize`. |
| `backend.view(id, handler)` | Declares a view function; see [Plugin views](#plugin-views). |
| `backend.registerFunction(id, handler)`, `backend.unregisterFunction(id)` | Adds or withdraws a function. Called before the `initialize` answer (for example from `onInitialize`), they change the initial list; later they send `lithe/function/register` / `unregister`. Withdrawing revokes running calls. |
| `backend.onReady(hook)` | Runs once after the successful initialize answer and early diagnostics. Use the host handle here for the first workspace query. Context-change notifications may run concurrently. |
| `backend.onInitialize(hook)`, `backend.onShutdown(hook)` | Lifecycle hooks. `onInitialize` receives the `initialize` params and what was negotiated. |
| `backend.onRequest(method, handler)`, `backend.onNotification(method, handler)` | Ordinary LSP methods, such as `textDocument/hover` for a language server. Lifecycle and `lithe/*` methods are reserved. |
| `backend.sendRequest`, `backend.sendNotification` | Ordinary LSP messages to the host; `lithe/*` methods are reserved. |
| `backend.diagnostics.degraded(operation, code, count?)`, `.recovered(...)` | Typed handled fallback/recovery; no payload text. |
| `backend.listen()` | Serves stdio until `exit` or the end of input. |
| `PluginError(code, message)` | A failure meant for your own UI, or with a `VCS_ERRORS` code, for the host's. |
| `HostError` | The host refused or failed a host request: `code` (`error.data.code`), `rpcCode`, and `details`. `HOST_ERRORS` maps each code, including the `plugin.function.*` codes of the relay, to its number. |
| `runProcess(command, args, options)` | Runs a process without a shell, as one cancellable process tree. |
| `openStateStore(directory)` | A small atomic JSON store in a host-provided directory. |

Every handler receives a context:

| Member | Meaning |
| --- | --- |
| `signal` | Aborted when Lithe cancels the call, its deadline passes, the function is withdrawn, or the session ends; also once the handler has settled, so work it left running stops. |
| `throwIfCancelled()` | Throws the cancellation if `signal` is aborted. |
| `run(command, args, options)` | `runProcess` bound to the call: cancelling or ending the call ends the whole process tree. In VCS handlers it also reports the finished command unless `options.report` is `false`. |
| `diagnostics` | Typed diagnostics correlated with this call. |
| `host` | `backend.host` bound to the call: host requests it left unanswered are cancelled when the call ends. |
| `functionID` | Functions only. |
| `workspaceContext` | Functions only: `{ contextID, generation }` of the page's window, or `null`. |
| `caller` | Functions only: `{ pluginID }` of the plugin whose relayed call this is, or `null` for a call Lithe started or when the field is not exactly `{ pluginID }`. Core writes it; it is read-only. |
| `operationID` | Functions and bounded build/test/run-preparation calls. Opaque wire identity chosen by Core; never derive anything from it. |
| `progress({ message?, percentage?, output? })` | Functions use messages up to 1024 UTF-8 bytes. Build/test/run preparation use messages up to 4096 bytes and output up to 64 KiB per report. Percentages are clamped to 0–100; cancelled or settled build calls cannot report. Model/dependency/discovery contexts have no progress. |

## Workspace applications

For [an application without a build system](../../contract/v1/README.md#workspace-applications)
declare `runConfigurationTypes` in the manifest. The picker returns `applicationTargets`
with suggestions for visible text fields. The planner reads `values` and
optional `debugPort` and returns `applicationLaunch` with argument strings and optional
temporary files. The host chooses the tool and appends program arguments.

## Provider run editor

Declare `run[].editor` in a provider run to name its group and label
the existing launch options. When using `optionsTab`, set `configurationTab`
to name the first page and `configurationOptions` to keep specific option IDs
there. Leave at least one option on the second page. Set `hideProgramArguments`
to hide an empty program arguments field. For a field such as
`{"variable":"APP_PROFILES","displayName":"Active profiles"}`,
the `prepareRun` handler receives the value under `APP_PROFILES` in
`params.launchOptions?.environment` when launch options are present.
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

## Native build workflows

The typed handlers for task execution, tests, run and debug preparation require
the corresponding host capabilities (`buildProviders`); the manifest
requirement and runtime negotiation are both checked.

See [the native workflow guide](../../guides/native-build-workflows.md) and the
[no-page sample](examples/sample-native-build/backend/main.mjs). Core validates
workspace containment and upstream selections; the SDK does not implement a
second build engine. Build tool failures return their exit code, while a thrown
error fails preparation and cannot start an application.

## Host services

A backend may ask the host for services; each is granted by a manifest
permission and refused otherwise. They are available when the host offers
`litheFunctions` in `initialize`; without it, host requests fail locally with
`HostError` `plugin.host.unavailable` and send nothing.

```js
backend.function('query.run', async (params, context) => {
  // Permission credentials.store: the platform's secret store, per plugin.
  const password = await context.host.credentials.get('connection.prod:password');
  if (password === null) throw new PluginError('query.noPassword', 'Sign in first.');

  // The window the page runs in.
  const workspace = context.workspaceContext;
  if (workspace && await context.host.supports('lithe/host/workspace/getFolders')) {
    const { folders } = await context.host.workspace.getFolders(workspace);
    // ...
  }
  return runQuery(params, password);
});

backend.onCommand('db.refresh', async ({ workspaceContext }) => {
  if (!workspaceContext) return;
  await backend.host.window.showInformation(workspaceContext, { text: 'Refreshed.' });
});
```

| `backend.host` member | Purpose |
| --- | --- |
| `credentials.get(key)`, `.set(key, secret)`, `.delete(key)` | Secrets in the platform's store. `get` returns `null` when nothing is stored. A key is 1–128 of `[A-Za-z0-9._:-]`, a secret at most 16 KiB; others fail locally. |
| `capabilities()`, `supports(method)` | What this session may call, from `lithe/host/getCapabilities` (asked once). |
| `workspace.listContexts()`, `.getContext(context)`, `.getFolders(context)` | Workspace contexts; only `getContext` returns, and creates, the context's `stateDirectory`. `trusted` says whether the user trusts the workspace; check it before you start a program that can run the project's code. |
| `workspace.getHostPaths(context, { rootIDs? })`, `.processRoots(context)` | The root folders of a remote context on the remote host, as `HostPath` values; `processRoots` gives the path a process uses for either authority. See [Remote workspaces](#remote-workspaces). |
| `workspace.importRecentProjects(entries)` | Merges dated `{ path, lastOpenedAt }` entries into the host's recent projects list; answers `{ added, removed }`. Permission `workspace.recentProjects.import`; see [Recent projects import](../../reference/domains/recent-projects.md). |
| `workspace.readDirectory`, `.stat`, `.readFile`, `.findFiles`, `.findText`, `.watch`, `.registerSearchProvider` | Files of a local context, addressed as `{ rootID, path }` from `getFolders`, and custom Search Everywhere providers. |
| `documents.list`, `.getSnapshot`; `editor.getActive`, `.getSelections`, `.applyEdits`, `.replaceSelections`, `.insertText`, `.open`, `.reveal`, `.registerActions` | Live documents and editors. Edits name the `expectedVersion` they were computed against. |
| `documents.watch(context, { documentID }, onEvent)` | Follows an open document, whoever changes it: a subscription with a `{ document }` summary for each change and `{ closed: true }` at the end. Permission `documents.read`. A [custom editor](../../contract/v1/README.md#custom-editors) needs it to show an undo or a reload. |
| `editor.registerProviders(context, params)` | [Language features and decorations](../../contract/v1/README.md#editor-language-feature-providers) answered by this backend's functions: `{ id, selector, providers }`. A subscription; disposing it removes them, and registering again makes the host ask for an unchanged document anew. Permission `editor.providers`. |
| `network.download(context, params, onEvent)` | Writes the answer to a GET request to a file below the context's `stateDirectory`: `{ url, path, headers?, timeoutMilliseconds?, maximumBytes?, sha256? }`. A subscription with `progress` events, then one `finished` or `failed`; disposing it cancels the download. Permission `network.request`. |
| `themes.register(context, { themes })` | Makes themes the backend made selectable until the subscription ends or the workspace closes; see [runtime themes](../../contract/v1/README.md#runtime-themes). Permission `themes.register`. |
| `editor.openView(context, { viewID, title?, key? })` | Opens one of this plugin's declared `ui.toolWindows` views in an editor tab: `{ opened: true }`. A `processView` has a tab for each `key`. Permission `editor.open`; a `viewID` the manifest does not declare fails with `plugin.host.invalidParams`. |
| `ai.generate(context, { prompt, system? })` | One-shot text generation with the AI provider the user configured: `{ text }`. Permission `ai.generate`; `prompt` is at most 32000 UTF-8 bytes, `system` 16000. The host keeps the provider, model and credential. |
| `documents.save`, `.saveAs`, `.close`; `workspace.create`, `.rename`, `.copy`, `.trash` | Saves, closes, and file changes, with the `documents.save` and `workspace.files.write` permissions. Nothing is overwritten, discarded, or deleted permanently; see [saving documents and changing files](../../contract/v1/README.md#saving-documents-and-changing-files). |
| `preview.openHTML`, `browser.openExternal`, `window.showInformation`, `.showWarning`, `.showError` | Preview, browser, and messages. |
| `functions.providers(functionID)` | The enabled plugins that export a function: `{ providers: [{ pluginID, version }] }`. See [Calling other plugins](#calling-other-plugins). |
| `agents.write(session, lines)`, `.report(session, events)`, `.usage(params)` | Native agent sessions and usage totals; see [Native agent sessions](#native-agent-sessions). |
| `functions.invoke(context, call)` | Calls one provider's exported function in a workspace context: `{ value }`. `call` is `{ pluginID, functionID, params?, timeoutMilliseconds?, parentOperationID? }`. |
| `window.showView(viewID, context?)` | Opens or raises one of this plugin's own windows: a `ui.toolWindows` entry in the workspace of the context, or a `ui.windows` entry without one. Permission `window.show`. |
| `views.notify(topic, payload?, context?)` | Broadcasts a bounded topic notification (optional non-null JSON `payload` ≤4 KiB) to this plugin's open native views; omit `context` to notify across all workspaces and settings regions. Permission `views.refresh`. |
| `git.stagedChanges(context, { maximumCharacters? })` | What the next commit contains, for a [commit action](../../contract/v1/README.md#staged-changes-and-commit-actions) or a check: repositories with their branch and files, bounded diffs, and a token that names this state. Permission `git.staged.read`. |
| `git.repositories(context)` | The repository the workspace is in, with its branch and all its [worktrees](../../contract/v1/README.md#repositories-and-worktrees); empty outside a repository. Permission `git.repositories.read`. |
| `tools.resolve(tool, context?)` | Where a tool of the manifest's `requiresTools` is installed, for a backend that starts it itself: `{ executable, home?, version?, environment }`. Without a context, this machine's choice. Resolve again before each start. |
| `channels.peers(point)`, `channels.open(pluginID, point)` | The plugins an extension point connects this one with, and a channel to one of them; see [Channels to other plugins](#channels-to-other-plugins). |
| `request(method, params?)`, `subscribe(method, params, onEvent?)` | Any `lithe/host/*` method, including ones a later host adds. |
| `subscriptions.dispose(id)` | Ends a subscription; `Subscription.dispose()` does the same. |
| `negotiated` | `true` when the host offered `litheFunctions` in this session. |

A host registers only the services it implements, and `capabilities()` lists
exactly those; call `supports(method)` before depending on one of them. What
the Lithe desktop does not register yet is listed under
[Capability versions](../../reference/capabilities-and-versions.md#capability-versions-requires).

Methods taking a workspace context accept `{ contextID, generation }` or a
whole context from `listContexts`; their params are the contract's, without
`context`. Every method takes `{ signal }` as its last argument. The full
params and results are in
[the contract](../../contract/v1/README.md#public-document-file-and-window-methods)
and in `src/index.d.ts`.

What the SDK does for you, and what it leaves to you:

- **Refusals are `HostError`.** Branch on `error.code`, such as
  `plugin.host.contextExpired`; a code this SDK does not know is still a
  `HostError`. On `versionConflict` reread and recompute; on `contextExpired`
  resolve the original target again, never the focused window; retry `busy`
  and `rateLimited` (after `details.retryAfterMilliseconds`) with a bound;
  `permissionDenied` and `readOnly` need the user, and so does `diskChanged`; on `alreadyExists` pick another target. An unknown param is
  `plugin.host.unsupportedOption` naming it in `details.option`, so you can
  retry without it.
- **Cancellation has no rollback.** Aborting a request's signal, or ending
  the call that sent it, rejects it at once; the SDK also sends
  `$/cancelRequest` so the host stops. An edit or an external open may
  already have taken effect, and the SDK never sends a request again.
- **At most 16 host requests are unanswered.** Further ones wait in the SDK
  for a free slot instead of being refused.
- **Subscriptions route by ID.** `workspace.watch` and `subscribe` call
  `onEvent(event, { subscriptionID, sequence, gap })` in order; `gap` is
  true when events were missed, so rescan. Nothing arrives after `dispose()`
  or the end of the session.
- **Commands are events.** `onCommand` runs when the user runs one of the
  plugin's commands; the host waits for no result. A stopped backend is
  started for it only when the manifest declares `onCommand:<commandID>`.

### Remote workspaces

A backend runs on the machine that runs Lithe also when the workspace is on a
remote host. Such a context has `authority.kind` `remote` and
`authority.platform` `{ os, arch }`, and its folders carry no `path`.
`getHostPaths` gives their paths on the host. It needs the
`workspace.metadata` permission, and only a host that serves it lists it, so
check `supports('lithe/host/workspace/getHostPaths')` first.

```js
const full = await context.host.workspace.getContext(workspace);
const { folders } = await context.host.workspace.processRoots(full);
for (const root of folders) {
  // A local root has `path`; a remote one has `hostPath`, a HostPath.
  const cwd = root.path ?? root.hostPath.value;
  // ...
}
```

- `HostPath` is not a string, so `fs` and `path` refuse it: the machine that
  runs the backend has no file there. Pass `value` only to what runs on the
  host, such as process arguments or a debug configuration; `JSON.stringify`
  writes it as that string.
- `processRoots` takes a full context. For a `local` one it reads the
  folders without asking the host; otherwise it calls `getHostPaths`.
- `rootIDs` names 1–256 distinct root IDs; others fail locally with
  `sdk.host.invalidParams`. An answer without absolute paths is
  `sdk.host.invalidResult`.
- `plugin.host.remoteDisconnected` means the connection was lost while the
  request ran, so whether it took effect is unknown;
  `plugin.host.platformUnavailable` means the plugin has nothing for the
  host's platform. The
  [remote workspaces guide](../../guides/plugin-backend-remote-workspaces.md)
  says which services serve a remote context.

### Calling other plugins

A plugin can call a function another enabled plugin exports. Core relays
every call: your backend never reaches the provider's process, and the
provider learns only the call it serves. The rules of the relay are in
[the contract](../../contract/v1/README.md#cross-plugin-calls).

- **Declare the call in the manifest.** The caller lists
  `pluginFunctions.calls` (`{ id, version }`, the function and the contract
  version it was written against) and `requires.pluginFunctions: 0`, with
  `backend: 0`. The provider lists `pluginFunctions.exports` and registers
  the function with `backend.function`. The calls are the consent; there is
  no permission.
- **Check `supports()` first.** `await backend.host.supports('lithe/host/functions/invoke')`
  is true only in a session of a plugin that declares a call. Otherwise
  `functions.providers`, `functions.invoke`, and the same methods through
  `host.request` fail at once with `HostError` `plugin.host.unavailable`
  (-32601) and send nothing.

```js
backend.function('report.build', async (params, context) => {
  const workspace = context.workspaceContext;
  if (!workspace || !(await context.host.supports('lithe/host/functions/invoke'))) {
    throw new PluginError('report.noRelay', 'This Lithe cannot call other plugins.');
  }
  const { providers } = await context.host.functions.providers('project.describe');
  if (providers.length === 0) throw new PluginError('report.noProvider', 'Install a plugin that describes projects.');
  const { value } = await context.host.functions.invoke(workspace, {
    pluginID: providers[0].pluginID,
    functionID: 'project.describe',
    params: { project: params.project },
    timeoutMilliseconds: 10000,
  });
  return summarize(value);
});
```

- **Results are raw.** `providers` returns `{ providers: [{ pluginID, version }] }`
  and `invoke` returns `{ value }`, where `null` is a result. A call is
  `{ pluginID, functionID, params?, timeoutMilliseconds?, parentOperationID? }`;
  `params` is a JSON object, not sent when omitted (Core reads `{}`).
  `timeoutMilliseconds` is a positive integer. Core defaults it to 60000
  and caps it at 600000 (`LIMITS.relayDefaultTimeoutMilliseconds`,
  `LIMITS.relayMaxTimeoutMilliseconds`); the SDK passes it on as given.
- **Mistakes fail locally, with no frame sent.** A `call` that is not an
  object, or a bad `pluginID`, `functionID`, `params`, `timeoutMilliseconds`
  or `parentOperationID`, rejects with `PluginSdkError`
  `sdk.functions.invalidCall`; a bad workspace context rejects with
  `sdk.host.invalidContext`, as for every other host method. The SDK sends only
  the fields above and drops any other, such as `caller`, which Core writes
  itself and refuses in a request.
- **`parentOperationID` is filled in inside a function.** In a function
  handler, `context.host` sets it to the `operationID` of the call being
  served (when that is a string of 1–128 bytes), so Core knows which call the
  new one belongs to and can cancel it with its parent, detect cycles, and
  bound the chain at 4 calls. An explicit `parentOperationID` wins. Everything
  else has no parent: `backend.host`, host notification callbacks
  (`onCommand`, `onContextsChanged`, `onHostNotification`), build, VCS, and
  shortcut import handlers, plain `onRequest` handlers, and async work left
  running after a call ended. Without a parent Core treats the call as a
  child of every relayed call the backend is serving at that moment. Never
  pass the `operationID` of a call that has finished: Core refuses it with
  `plugin.host.cancelled`.
- **A relayed call fills a host request slot.** It counts among the 16
  unanswered host requests until Core answers, which can take the whole
  timeout, and a caller has at most 8 relayed calls running. Start calls
  together only when they are independent.
- **Read the caller from `context.caller`.** In a provider's function,
  `context.caller.pluginID` is the plugin that called, written by Core and
  impossible to forge; `null` means the host started the call. Never decide by
  a plugin ID in `params`, which any caller can write. Do not accept an
  executable path, command line, or script from a caller and run it: take a
  request you interpret, and choose the executable yourself.

A failed relayed call rejects with a `HostError` whose `code` is one of these
(the `HOST_ERRORS` keys):

| Code | Number | Meaning |
| --- | --- | --- |
| `plugin.function.notDeclared` | -32027 | The manifest does not declare this call. |
| `plugin.function.notExported` | -32028 | The provider does not export the function, or its backend has not registered it. |
| `plugin.function.providerDisabled` | -32029 | The provider is not installed or enabled. |
| `plugin.function.versionMismatch` | -32030 | The declared and exported contract versions differ. |
| `plugin.function.callCycle` | -32065 | The provider is already on the call chain. |
| `plugin.function.depthExceeded` | -32066 | The call chain is longer than 4 calls. |
| `plugin.function.tooManyCalls` | -32067 | The caller already has 8 relayed calls running. |
| `plugin.function.payloadTooLarge` | -32068 | The params, or a result, exceeds 256 KiB. |
| `plugin.function.providerUnavailable` | -32069 | The provider's backend exited, withdrew the function, or did not start in time. |
| `plugin.function.failed` | -32070 | The provider's function answered with an error. |
| `plugin.function.invalidResult` | -32071 | The provider answered without a result, or with one over 1 MiB. |

The host codes `plugin.host.timeout`, `plugin.host.cancelled`,
`plugin.host.contextExpired`, `plugin.host.permissionDenied` and
`plugin.host.invalidParams` also occur; a remote workspace's context is
relayed like a local one. On
`plugin.function.failed`, `error.message` is the provider's message and
`error.details.pluginErrorCode` is the code the provider's function threw;
only branch on a code its provider documents.

### Channels to other plugins

An extension point connects two plugins: one offers it in
`pluginExtensions.points` and the other extends it in
`pluginExtensions.extensions`. Their backends can then open channels to each
other, which carry text both ways and in order; the point's contract says what
the text means. No permission is involved. The rules are in the contract,
[Plugin channels](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/contract/v1/README.md#plugin-channels).

```js
// The plugin that offers charts.themes asks each of its extensions.
backend.function('themes.load', async (_params, { host }) => {
  const themes = [];
  for (const { pluginID } of await host.channels.peers('charts.themes')) {
    const channel = await host.channels.open(pluginID, 'charts.themes');
    await channel.send('list');
    themes.push(await channel.receive());
    channel.close();
  }
  return themes;
});

// An extension answers.
backend.onChannel(async (channel) => {
  for await (const _request of channel) await channel.send('["Nord"]');
});
```

- `host.channels.peers(point)` lists the plugins at the other side with the `data` an extension
  declares, without starting them. `onChannelPeersChanged` runs when that list changed.
- `host.channels.open(pluginID, point)` starts the other backend when it does not run, and fails with a
  `plugin.channel.*` code when it cannot.
- `onChannel` serves the channels others open. A
  channel closes when the promise of its handler settles. The caller of `open`
  closes the channel it opened.
- `send` resolves once the other backend's input took the text; await it, and a
  sender never outruns its receiver.
- `receive` resolves with `null`, and a `for await` loop ends, once the channel
  ended and everything sent before that was read; `closed` then says why.

## Results and errors

The following mapping describes private functions. Typed build operations use
their domain result/error contract; see the native workflow guide above.

| Handler outcome | What Lithe sees |
| --- | --- |
| Returns a value (including `null`) | `result.value` |
| Throws `PluginError(code, message)` | `plugin.function.failed` with your `message` and `pluginErrorCode`. The code is for your plugin's own UI; Lithe never branches on it. |
| Throws anything else | `plugin.function.failed` with a generic message, so paths and stack traces never reach the UI. Automatic diagnostics record only a fixed failure category. |
| Ends because of `signal` | `requestCancelled` (or Lithe's timeout/revocation outcome) |

A result must serialize to at most 1 MiB of JSON. A value JSON cannot encode
(a `BigInt`, a cycle) or a larger one fails like any other unexpected error and
emits one typed failure fact; the session keeps running. A function ID is dot-separated
lowerCamelCase segments (`snapshot.refresh`), at most 128 bytes, and a session
holds at most 256 functions. A `PluginError` code matches
`[A-Za-z][A-Za-z0-9._-]*`, at most 64 bytes.

## Rules that keep Lithe in charge

The SDK leaves your plugin free to define its own functions, params, results,
UI, and state, but these rules keep Lithe's workflows, permissions, and
lifecycle unified. The SDK enforces the ones it can.

1. **Domain capabilities stay typed.** Build models and dependency trees go
   through `backend.build.*`, and version control through `backend.vcs`,
   never through a function, so every host and IDE workflow reads one
   contract. Functions are for actions only your plugin understands.
2. **No calls back into Lithe's dispatch.** A backend never sends
   `lithe/function/invoke` or `lithe/build/*`; Lithe would route it back to the
   same process, which would then wait for itself. Lithe refuses these with
   `plugin.function.recursiveCall`, and `sendRequest` refuses every `lithe/*`
   method. Host services go through `backend.host`, which sends only
   `lithe/host/*`. The only `lithe/vcs/*` message a provider sends is the
   execution report, which `context.run` writes for you.
3. **stdout belongs to the protocol.** When serving stdio, the SDK moves
   `console.log`, `console.info`, and `console.debug` to stderr. Never write to
   `process.stdout` yourself.
4. **The package is read-only.** Keep caches and snapshots under the
   directories Lithe passes through launch templates (`${stateDir}`,
   `${workspaceStateDir}`). `openStateStore` refuses any directory inside the
   plugin package. Diagnostics use the SDK and host; native log files require
   an explicitly supplied `${logDir}`. Writing to the package breaks code
   signing and update deltas.
5. **Work ends with its call.** Start processes with `context.run`, and check
   `signal` in long loops. On cancellation the SDK stops the process tree
   politely, then forcibly. When the handler returns or throws, tools of that
   call still running (an unawaited `context.run`, the siblings of a failed
   `Promise.all`) are stopped the same way. A tool that exits on its own takes
   the workers it left in its process group with it. On `shutdown`, `exit`, or
   the end of input the SDK ends every process it started. If the backend
   itself is killed, no JavaScript runs, and Lithe ends what it left; only a
   program that started a session of its own (`setsid`) survives.
6. **Errors stay presentable.** Throw `PluginError` for failures the user
   should see; every other exception is reported generically.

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

```js
backend.onAgentSessions((start, session) => {
  let turn = 0;
  return {
    async prompt(next, text) {
      turn = next;
      await session.write([JSON.stringify({ prompt: text })]);
    },
    async output(lines) {
      const events = [];
      for (const raw of lines) {
        let line;
        try { line = JSON.parse(raw); } catch { continue; }
        if (line.type === 'text') {
          events.push({ kind: 'message', turn, role: 'assistant', messageID: `reply-${turn}`, text: line.text, delta: true });
        } else if (line.type === 'done') {
          events.push({ kind: 'turnEnded', turn, reason: 'completed' });
        }
      }
      if (events.length > 0) await session.report(events);
    },
    async decidePermission(_turn, permission, option) {
      await session.write([JSON.stringify({ permission, option })]);
    },
  };
});
```

`start` carries `session`, `agentID`, `cwd`, `resume` (the CLI's own
session ID when the user resumes one) and `toolCommands` (whether Core takes
`command` on `execute` tool calls; send it only when true). `cancel`, `setConfigOption` and
`exited` are optional.
`backend.host.agents` offers the same `write` and `report` for any session
ID, and `usage(params)` for usage totals.

`start.composerItems` defaults to false on an older host. Only when true,
call `await session.reportComposerItems(items)`; `[]` clears the entire list.
`AgentComposerItem` has `kind` (`command`, `skill`, `mcp`), `id`, `name`,
optional `description`, `argumentHint` and an opaque `source` display label.
Optional `promptReferences(turn, text, attachments, references)` and
`steerReferences(turn, input, text, attachments, references)` receive typed
`AgentReference[]`; without them the SDK delegates to the existing prompt,
attachment and steer handlers. Never log reference IDs/names or prompt text.
Bounds (512 candidates, 64 references, UTF-8 byte limits), gating and atomic
refusals are in the [composer contract](../../contract/v1/README.md#composer-items-and-prompt-references).
Existing `HostError` mapping preserves `plugin.host.invalidParams` (`-32602`)
and `plugin.host.limitExceeded` (`-32014`).

A prompt with attachments, the files, folders and images the user picked,
pasted or dropped, reaches the optional `promptAttachments(turn, text,
attachments)` instead of `prompt`, in the user's order; `text` may then be
empty. Core describes them the way an ACP client sends prompt content and
sets no size limit. Each attachment is `{ type, path, name, uri }`, with
`mimeType` when `type` is `image`, an image of a type the agent declares in
`native.imageTypes`; `type` is `file` for a link to any other file or a
folder. Hand an image to the CLI in its own form, by path or by reading the
file (scale it down when the CLI's model takes smaller images instead of
failing), and name a file link in the text with `attachmentLink(attachment)`,
`[@name](file:///…)`, so the CLI reads it with its own tools. A handler without
`promptAttachments` gets a prompt of file links in `prompt` as
`textWithLinks(text, attachments)` and fails a turn with an image.

Optional `steer(turn, input, text, attachments)` and
`answerQuestion(turn, request, answers, cancelled)` handle running-turn input
and question answers. Each answer is `{question, options, text}`. Report
`interactionCapabilities` only for real CLI support. Steering preserves the
active turn and reports `inputResolved` after the CLI responds; a handler
failure reports a controlled failure code and delegates the one terminal
diagnostic to Core. Resolve `answerQuestion` only after CLI delivery: the SDK
automatically reports `questionAnswered` (false on failure). Do not duplicate
it; retain opaque ID mappings until delivery succeeds. See the
[contract](../../contract/v1/README.md#native-sessions) for bounds and retries.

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

```ts
type Convert = { agentID: string; sourceID: string; paths: string[] };
type Snapshot = { files: { name: string; content: string }[] };

backend.function('example.sessions.convert', async (params, context): Promise<Snapshot> => {
  const { agentID, sourceID, paths } = params as Convert;
  const files = await snapshotReadOnly({ agentID, sourceID, paths }, context);
  return { files };
}).suppressSuccessDiagnostics('example.sessions.convert');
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
node --test shared/plugins/sdk/node/test/*.test.mjs

# Development-only TypeScript compiler; no production dependencies are added.
npm ci --prefix shared/plugins/sdk/node --ignore-scripts
npm run --prefix shared/plugins/sdk/node test:types

# End to end: the sample backends of all four SDKs against this checkout's Core.
node shared/plugins/scripts/sdk-e2e.mjs
```

The tests use a bounded in-memory host (`test/harness.mjs`), which plugin
authors can copy to test their own backends without starting Lithe. The
end-to-end script needs Rust, Node.js 20.3 or newer, Go 1.27.4 or newer, Java
(`LITHE_PLUGIN_SDK_JAVA_RUNTIME` or `java` on `PATH`) and Maven.

Workflow host methods (quick pick, input, previews, diff, view refresh, output, progress, status, clipboard, reveal and HTTP) are documented in the [plugin workflow guide](../../guides/plugin-workflows.md). Discover each method before calling it; wrappers do not grant permissions.

## Theme declarations (API-27)

Use `themeContributions(themes, colors)` and `themeDefinition(id, name, type, styles)` to build the manifest’s optional `contributes` value at packaging time. Declare `requires.ui: 0` and `ui.contribute`. No backend, permission beyond that, or activation event is needed. Core validates the [manifest contract](../../contract/v1/README.md#theme-contributions). See the [shared example](../../contract/v1/fixtures/manifest/themes.plugin.json) for a palette and a namespaced color.

`themeContributions(themes, colors, snippets)` adds [editor snippets](../../contract/v1/README.md#snippet-contributions) to the same value.
