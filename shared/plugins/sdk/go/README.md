# Lithe plugin backend SDK for Go

[Optional tool downloads](../../contract/v1/README.md#optional-tool-downloads) are declared in `plugin.json`, not an SDK call. Use distinct IDs and archive digests for distributions reporting the same version on the same platform. Do not download these archives or include them in the server resolver response.

The Go module `github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go`,
package `lithe`, is the official way to write a
[plugin backend](../../contract/v1/README.md#plugin-backend) in Go: the one
long-lived process a plugin declares under `backend` in `plugin.json`, which
Lithe starts on demand (a page's first call, a command, workspace open; see
[Backend lifecycle and workspace contexts](../../contract/v1/README.md#backend-lifecycle-and-workspace-contexts)).
The backend is a packaged executable, so a plugin ships one archive per
platform. It speaks the LSP base protocol on stdio and implements, from the
[plugin contract](../../contract/v1/README.md), which lives in this repository
next to the SDK and changes with it:

- **`litheFunctions`**: plugin functions with progress, cancellation, and
  registration at runtime, and the [view functions](#plugin-views) that draw
  a plugin's tool windows and settings regions.
- **Host services**: the plugin's own credentials, kept by the host in the
  platform's secret store, workspace contexts, files, documents, editors,
  preview, the browser, window messages, commands, native terminals, and
  subscriptions, and [calls to the functions other plugins export](#calling-other-plugins),
  relayed by Core, with the `Caller` a function called that way sees.
- **`litheKeymapImport`**: independently negotiated shortcut import providers
  reading only explicitly selected source snapshots.
- **`litheLogging`**: typed diagnostics, required at initialization; see
  [Logging](#logging).

The Go and [Rust](../rust/README.md) SDKs share a Core backend test scenario.
The SDK owns the wire format,
negotiation, cancellation, and error mapping; your code supplies only
handlers. It uses only the Go standard library, runs every call on a
goroutine of its own, and needs Go 1.27.4 or newer.

Go v0.1.0 supports [build providers](#build-providers). For VCS providers,
use Rust or Node.js. For typed toolchain discovery, use Rust.

## Workspace applications

For [an application without a build system](../../contract/v1/README.md#workspace-applications)
declare `runConfigurationTypes` in the manifest. The picker returns `ApplicationTargets`
with suggestions for visible text fields. The planner reads `values` and
optional `debugPort` and returns `ApplicationLaunch` with argument strings and optional
temporary files. The host chooses the tool and appends program arguments.

## Provider run editor

Declare `run[].editor` in a provider run to name its group and label
the existing launch options. When using `optionsTab`, set `configurationTab`
to name the first page and `configurationOptions` to keep specific option IDs
there. Leave at least one option on the second page. Set `hideProgramArguments`
to hide an empty program arguments field. For a field such as
`{"variable":"APP_PROFILES","displayName":"Active profiles"}`,
the `PrepareRun` handler receives the value under `APP_PROFILES` in
`request.LaunchOptions.Environment` when launch options are present.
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

## Build providers

Register one non-empty provider before Listen. A build-only process needs no
litheFunctions offer. The manifest still declares the provider and its permissions.
The highest common litheBuild version is selected (0 or 1); only 1 allows
RunEntrypoints. No common version means no build methods. Unregistered methods
return MethodNotFound. No changes to the wire protocol are required.

```go
backend := lithe.NewBackend("sample")
err := backend.Build(lithe.BuildProvider{
    Model: func(r lithe.BuildRequest, c *lithe.Context) (lithe.BuildModel, error) {
        return lithe.BuildModel{Projects: []lithe.BuildProject{
            {Name: "sample", Path: r.Root},
        }}, c.CheckCancelled()
    },
})
if err != nil { os.Exit(1) }
os.Exit(backend.Listen())
```

Model, Dependencies, DiscoverTests and RunEntrypoints return typed documents;
the SDK stamps their format and version 0. Execute and Test return BuildResult
(exit code and complete output). PrepareRun and PrepareDebug return launch facts,
not running processes. Use BuildContext.Report for bounded build progress and
Cancellation().Context() to stop upstream work. Handlers own subprocess cleanup.
The encoded build result limit is 32 MiB; function results remain limited to 1 MiB.
Core retains workspace containment and domain validation. See the
[build contract](../../contract/v1/README.md#build-providers).

## What the Lithe desktop serves

The Lithe desktop declares `backend` and `pluginFunctions` (version 0) and
`buildProviders` (versions 0 and 1). It does not declare
`keymapImportProviders`: a plugin whose manifest requires it is not offered for
installation there, although the Core end-to-end tests still drive the protocol.
Which host services a session may call is reported at run time; see
[Host services](#host-services).

## A minimal backend

```json
"pluginAPIVersion": 0,
"requires": { "backend": 0, "ui": 0 },
"permissions": ["backend.launch", "credentials.store", "ui.contribute", "ui.web"],
"backend": { "launch": { "kind": "packaged", "path": "bin/backend" }, "arguments": ["--state", "${stateDir}"] }
```

```go
package main

import (
	"encoding/json"
	"os"

	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
)

func main() {
	backend := lithe.NewBackend("example-backend").Version("1.0.0")
	err := backend.Function("connection.test", func(params json.RawMessage, call *lithe.Context) (any, error) {
		call.ProgressPercent("Connecting", 10)
		var input struct {
			Connection string `json:"connection"`
		}
		if json.Unmarshal(params, &input) != nil || input.Connection == "" {
			return nil, lithe.NewPluginError("example.invalidParams", `"connection" must be a string.`)
		}
		_, present, err := call.Credentials().Get("connection:" + input.Connection)
		if err != nil {
			return nil, err
		}
		if err := call.CheckCancelled(); err != nil {
			return nil, err
		}
		return map[string]any{"hasPassword": present}, nil
	})
	if err != nil {
		panic(err)
	}
	os.Exit(backend.Listen())
}
```

The page calls it through the host bridge, without an `instance`:

```js
const { value } = await lithe.request('functions.invoke', { function: 'connection.test', params: { connection: 'main' } });
```

[`examples/sample-backend`](examples/sample-backend) is a complete plugin:
the manifest, a web page, notes kept in `${stateDir}` with progress, a
function registered at runtime, a secret in the credential store,
cancellation, a watch on the page's workspace, a native terminal, a command
answered with a message in its window, and a handler for workspace changes.
From the root of this repository,
`node shared/plugins/scripts/sdk-e2e.mjs` builds it and drives it through a
real Core session with the scenario in
[`sdk/e2e/plugin_sdk/backend.rs`](../e2e/plugin_sdk/backend.rs).

Build one executable per platform, without cgo so it needs nothing installed:

```sh
CGO_ENABLED=0 GOOS=darwin GOARCH=arm64 go build -trimpath -o package/bin/backend .
CGO_ENABLED=0 GOOS=windows GOARCH=amd64 go build -trimpath -o package/bin/backend.exe .
```

## Plugin views

Check `event.AgentPicker` before using the
[native pair and recipient controls](../../contract/v1/README.md#native-agent-picker).
Handle `change` on `agentTarget`, keep private histories separate by
opaque key and pass the selected individual value in `AgentDraft.Recipient`.
A click with `agentPreview` can preview a single matching proposal.
The native sheet still requires user confirmation.

For [bounded paired sessions](../../contract/v1/README.md#bounded-agent-relays),
check `event.AgentRelays` before adding a button field `agentRelay`
(`lithe.AgentRelay`). Require `documents.read`. Bind one saved document by default.
If `event.AgentWorkspaceRelays` is also true, use `lithe.WorkspaceRelay(...)`
for an explicit `scope: "workspace"` proposal without documentID or version.
Keep that scope unchanged after the host asks for consent.
Reply to `agentRelayStart` with the exact authorized first proposal and
to each `agentRelayReply` with at most one consecutive step. Both use
the proposal button ID in `node`. Only the latter includes final text in
`value`. On `agentRelayStop`, `node` names the run ID. Never resume a
grant after close or log its messages. Omit this field on older hosts.

Check `event.AgentDrafts` before offering a tool-window button with
[`agentDraft`](../../contract/v1/README.md#user-directed-agent-drafts)
(`lithe.AgentDraft`). The host opens an editable draft. Only if the user
explicitly shares a reply does the handler receive `lithe.ViewAgentReply`.
Read the original button ID from `node` and the shared text from `value`.
Do not reuse request IDs or log either message.

A backend dedicated to native tool windows can return `lithe.ReleaseBackend()`
from a successful `close` after cleanup. The host may
[release the idle process](../../contract/v1/README.md#idle-view-backends).
Do not request release if any work needs to outlive the last view.

A [Project root](../../contract/v1/README.md#project-tree-roots) is a tool window
with `placement: "project"`. Its usual view handler returns a single `tree`.
Use `hasChildren` with `expand` for lazy branches. A leaf's `contentURI` can
open read-only source through the plugin's own registered content provider.

Use `TerminalProvider` to author a [native terminal provider](../../contract/v1/README.md#native-terminal-providers)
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
`backend.View(id, handler)`. The handler gets a `*lithe.ViewEvent`: `Kind`,
`Instance`, `Surface`, `Language`, the `Effective` and `Draft` setting
values, and the fields of that event (`Node`, `Canvas`, `Value`, `Setting`,
`Item`, `Viewport`, `Width`). Params that are not a view event fail the call
with `sdk.view.invalidEvent` before the handler runs; an optional field that
is `null` counts as absent. The handler answers a `lithe.ViewResult`:

- `lithe.View(nodes...)`: a whole view. The first answer after `ViewOpen`
  must be one.
- `lithe.Patches(patches...)`: edits to the view the host is drawing, built
  with `PatchSet`, `PatchReplace`, `PatchRemove`, and `PatchInsert` (placed
  with `.Under`, `.At`, `.InTree`, or `.InCanvas`).
- `lithe.Unchanged()`: nothing changed. The SDK answers `{}`.

Nodes are any JSON-serializable values shaped as
[`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json) describes.
Core checks every answer, and the host draws nothing that Core refused. Return
view text in `event.Language`. A host that reports the view's width sends it
as `event.Width` on every event; a canvas that follows the window lays itself
out at that width, lists `resize` in its `on`, and answers `ViewResize` with
the scene laid out again ([Canvas](../../contract/v1/README.md#canvas)).

```go
must(backend.View("explorer.draw", func(event *lithe.ViewEvent, _ *lithe.Context) (lithe.ViewResult, error) {
	switch {
	case event.Kind == lithe.ViewOpen:
		return lithe.View(map[string]any{"type": "row", "children": []any{
			map[string]any{"type": "label", "text": "Modules"},
			map[string]any{"type": "button", "id": "refresh", "text": "Refresh"},
		}}), nil
	case event.Kind == lithe.ViewClick && event.Node == "refresh":
		return lithe.Patches(lithe.PatchSet("refresh", map[string]any{"enabled": false})), nil
	}
	return lithe.Unchanged(), nil
}))
```

## Shortcut import providers

Declare `backend.KeymapImportProvider(id, handler)` before listening. The host
negotiates IDs independently of plugin functions; a handler receives a
`KeymapImportRequest` and a call-scoped `*Context`. Use
`request.ListInputs(call.Host())` and `request.ReadChunk(call.Host(), fileID,
offset, maximumBytes)` to read declared files in bounded chunks.
`KeymapSourceFile.Path` is a relative label; the file ID is the authority.
Return `{ "bindings": [...] }` in the normalized contract format. The host
cancels the call on import cancellation and revokes the snapshot when it ends.
Do not convert conditional or multi-stroke rules into global bindings.

## Getting the SDK

The SDK is a Go module in a subdirectory of this repository, so its versions
are tags named `shared/plugins/sdk/go/v<version>`; the Go module proxy and
checksum database serve it, and `go.sum` pins its exact contents:

```sh
go get github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go@v0.1.0
```

The module tag is `shared/plugins/sdk/go/v0.1.0` at `8ee6e70e`.
Fetch the module at build time.
`go mod vendor` keeps a copy in your repository when your build must not
reach the network.

Pushing the usual module tag also triggers **Release Go Plugin SDK**
(`.github/workflows/plugins-release-go-sdk.yml`). It automatically publishes
a GitHub Release for the same tag. For v0.1.0 the assets are the source archive
`lithe-plugin-sdk-go-0.1.0.tar.gz` and its checksum file
`lithe-plugin-sdk-go-0.1.0.tar.gz.sha256`.

To publish a missing Release for an existing tag, open the workflow in
GitHub Actions, choose **Run workflow** on `main`, and enter the full module
tag in `tag`, for example `shared/plugins/sdk/go/v0.1.0`.

## Logging

The SDK requires `experimental.litheLogging` at initialization and refuses a
host that does not offer it.
See [plugin logging](../../guides/plugin-logging.md) for the typed diagnostics
API, host-owned catalog, exact levels, operation correlation and `${logDir}`.
Use `Diagnostics().Degraded` and `.Recovered` for handled fallback or recovery
facts. Function terminal facts are automatic; do not log a failure before
returning it to the SDK. Suppress successful high-frequency reads with
`SuppressSuccessDiagnostics`. There is no free-text log API, no stderr
fallback and no plugin-owned file writer.

## API

| API | Purpose |
| --- | --- |
| `lithe.NewBackend(name).Version(version)` | Creates the backend; `name` and `version` are reported as `serverInfo`. |
| `backend.Function(id, handler)` | Declares a function offered in `initialize`. |
| `backend.View(id, handler)` | Declares a view function; see [Plugin views](#plugin-views). |
| `backend.OnInitialize(hook)` | Runs before the `initialize` answer with an `*Initialize`: the host's `Params()`, `Locale()` (`initialize.locale`, `("", false)` when unset), `FunctionsVersion()` (`0, true` when the host offered `litheFunctions`), `RootPath()` (the plugin's `${stateDir}`), and `Function(id, handler)` to add functions that depend on state found at startup. An error refuses `initialize`. |
| `backend.OnReady(hook)` | Runs once after the successful initialize answer and early diagnostics. Use the host handle here for the first workspace query. Context-change notifications may run concurrently. |
| `backend.OnShutdown(hook)` | Runs on `shutdown`, after running calls were cancelled. |
| `backend.Handle()` | A `*BackendHandle` for other goroutines. |
| `backend.Listen()` | Serves stdio until `exit` or the end of input and returns the exit code: `0` after `shutdown` and `exit`, `1` otherwise. |
| `backend.Serve(input, output)` | The same on other streams, for tests. |
| `handle.RegisterFunction(id, handler)`, `handle.UnregisterFunction(id)` | Adds or withdraws a function after `initialize` and waits until the host accepted it. Withdrawing revokes and cancels running calls; a handler must not withdraw its own function. |
| `handle.FunctionIDs()`, `handle.FunctionsVersion()`, `handle.Locale()` | What the backend serves, `0, true` when the host offered `litheFunctions`, and the committed `initialize.locale` tag (available once ready through shutdown; `("", false)` when unset or invalid). |
| `backend.OnCommand(id, handler)` | Runs `func(commandID string, context *WorkspaceContext) error` when the user runs one of the plugin's commands. |
| `backend.OnContextsChanged(handler)`, `backend.OnHostNotification(method, handler)` | Handle `lithe/host/workspace/didChangeContexts` and any other `lithe/host/*` notification a later host adds. |
| `backend.OnAgentSessions(start)` | Translates the native sessions of the plugin's agents; see [Native agent sessions](#native-agent-sessions). |
| `backend.OnChannel(handler)`, `backend.OnChannelPeersChanged(handler)` | Serve the channels other plugins open, and learn that the plugins at the other side of an extension point changed; see [Channels to other plugins](#channels-to-other-plugins). |
| `handle.Host()`, `call.Host()` | The [host services](#host-services). `handle.Host()` is bound to no call. |
| `handle.Credentials()`, `call.Credentials()` | Shorthand for `Host().Credentials()`. |
| `lithe.NewPluginError(code, message)` | A failure meant for your own UI. |

A handler is `func(params json.RawMessage, call *lithe.Context) (any, error)`;
`params` is `{}` when the host sent none. Its context offers:

| Member | Meaning |
| --- | --- |
| `Cancellation()` | A `*Cancellation`, fired when Lithe cancels the call, its deadline passes, the function is withdrawn, or the session ends: `IsCancelled()`, `Check()`, `Done()`, `Context()` (a `context.Context` to pass to database drivers and HTTP clients), `WaitTimeout(duration)` (use it instead of `time.Sleep`), and `OnCancel(callback)`. |
| `CheckCancelled()` | `lithe.ErrCancelled` once cancelled. |
| `Progress(message)`, `ProgressPercent(message, percentage)` | The message is cut to 1024 bytes and the percentage clamped to 0–100; reports after the call ended are dropped. |
| `Host()` | Host services bound to the call: a request still waiting for the host when the call is cancelled ends at once. `Credentials()` is `Host().Credentials()`. |
| `WorkspaceContext()` | The `*WorkspaceContext` of the window whose page made the call; `nil` when no window made it. |
| `Caller()` | The `*Caller` (`PluginID()`) of the plugin whose backend called this function through Core's relay; `nil` when the host started the call and when the host's `caller` is not exactly `{ pluginID }` with a non-empty string. |
| `Backend()`, `FunctionID()`, `Diagnostics()` | The handle, the function's ID, and typed diagnostics correlated with this call. |

## Host services

A backend may ask the host for services; each is granted by a manifest
permission and refused otherwise. They are available when the host offers
`litheFunctions` in `initialize`; without it, host requests fail locally with
`plugin.host.unavailable` and send nothing. Every method blocks its goroutine
until the host answers and returns an `error` that is a `*lithe.SdkError`;
wrong arguments fail locally and send nothing.

```go
must(backend.Function("query.run", func(params json.RawMessage, call *lithe.Context) (any, error) {
	// Permission credentials.store: the platform's secret store, per plugin.
	password, present, err := call.Host().Credentials().Get("connection.prod:password")
	if err != nil {
		return nil, err
	}
	if !present {
		return nil, lithe.NewPluginError("query.noPassword", "Sign in first.")
	}
	// The window the page runs in.
	var folders json.RawMessage
	if workspace := call.WorkspaceContext(); workspace != nil {
		if ok, err := call.Host().Supports("lithe/host/workspace/getFolders"); err == nil && ok {
			if folders, err = call.Host().Workspace().GetFolders(*workspace); err != nil {
				return nil, err
			}
		}
	}
	return runQuery(params, password, folders)
}))

host := backend.Handle().Host()
must(backend.OnCommand("db.refresh", func(_ string, workspace *lithe.WorkspaceContext) error {
	if workspace == nil {
		return nil
	}
	_, err := host.Window().ShowInformation(*workspace, map[string]any{"text": "Refreshed."})
	return err
}))
```

| `Host` member | Purpose |
| --- | --- |
| `Credentials().Get(key)`, `.Set(key, secret)`, `.Delete(key)` | Secrets in the platform's store; see [Credentials](#credentials). |
| `Capabilities()`, `Supports(method)` | What this session may call, from `lithe/host/getCapabilities` (asked once). |
| `Workspace().ListContexts()`, `.GetContext(context)`, `.GetFolders(context)` | Workspace contexts; only `GetContext` returns, and creates, the context's `stateDirectory`. `trusted` says whether the user trusts the workspace; check it before you start a program that can run the project's code. |
| `Workspace().GetHostPaths(context, rootIDs...)`, `.ProcessRoots(context)` | Root paths on the remote host of a remote context; see [Remote workspaces](#remote-workspaces). |
| `Workspace().ImportRecentProjects(entries)` | Merges dated `RecentProjectEntry` values into the host's recent projects list; answers `RecentProjectsImport` (`Added`, `Removed`). Permission `workspace.recentProjects.import`; see [Recent projects import](../../reference/domains/recent-projects.md). |
| `Workspace().ReadDirectory`, `.Stat`, `.ReadFile`, `.FindFiles`, `.FindText`, `.Watch`, `.RegisterSearchProvider` | Files of a local context, addressed as `{ rootID, path }` from `GetFolders`, and custom Search Everywhere providers. |
| `Documents().List`, `.GetSnapshot`; `Editor().GetActive`, `.GetSelections`, `.ApplyEdits`, `.ReplaceSelections`, `.InsertText`, `.Open`, `.Reveal`, `.RegisterActions` | Live documents and editors. Edits name the `expectedVersion` they were computed against. |
| `Documents().Watch(context, { documentID })` | Follows an open document, whoever changes it: a subscription with a `{ document }` summary for each change and `{ closed: true }` at the end. Permission `documents.read`. A [custom editor](../../contract/v1/README.md#custom-editors) needs it to show an undo or a reload. |
| `Editor().RegisterProviders(context, params)` | [Language features and decorations](../../contract/v1/README.md#editor-language-feature-providers) answered by this backend's functions: `{ id, selector, providers }`. A subscription; disposing it removes them, and registering again makes the host ask for an unchanged document anew. Permission `editor.providers`. |
| `Network().Download(context, params)` | Writes the answer to a GET request to a file below the context's `stateDirectory`: `{ url, path, headers?, timeoutMilliseconds?, maximumBytes?, sha256? }`. A subscription with `progress` events, then one `finished` or `failed`; disposing it cancels the download. Permission `network.request`. |
| `Themes().Register(context, themes)` | Makes themes the backend made selectable until the subscription ends or the workspace closes; see [runtime themes](../../contract/v1/README.md#runtime-themes). Permission `themes.register`. |
| `Editor().OpenView(context, { viewID, title?, key? })` | Opens one of this plugin's declared `ui.toolWindows` views in an editor tab: `{ opened: true }`. A `processView` has a tab for each `key`. Permission `editor.open`; a `viewID` the manifest does not declare fails with `plugin.host.invalidParams`. |
| `AI().Generate(context, { prompt, system? })` | One-shot text generation with the AI provider the user configured: `{ text }`. Permission `ai.generate`; `prompt` is at most 32000 UTF-8 bytes, `system` 16000. The host keeps the provider, model and credential. |
| `Documents().Save`, `.SaveAs`, `.Close`; `Workspace().Create`, `.Rename`, `.Copy`, `.Trash` | Saves, closes, and file changes, with the `documents.save` and `workspace.files.write` permissions. Nothing is overwritten, discarded, or deleted permanently; see [saving documents and changing files](../../contract/v1/README.md#saving-documents-and-changing-files). |
| `Preview().OpenHTML`, `Browser().OpenExternal`, `Window().ShowInformation`, `.ShowWarning`, `.ShowError` | Preview, browser, and messages. |
| `Terminal().Create`, `.Show`, `.Close`, `.Reopen`, `.Dispose`, `.OnExit` | Native terminals; see [Native terminal API](#native-terminal-api). |
| `Agents().Write(session, lines)`, `.Report(session, events)`, `.Usage(params)` | Native agent sessions and usage totals; see [Native agent sessions](#native-agent-sessions). |
| `Functions().Providers(functionID)`, `.Invoke(context, call)` | The plugins that export a function, and a call to one of them; see [Calling other plugins](#calling-other-plugins). |
| `Window().ShowView(viewID, context)` | Opens or raises one of this plugin's own windows: a `ui.toolWindows` entry in the workspace of the context, or a `ui.windows` entry with a nil context. Permission `window.show`. |
| `Views().Notify(topic, payload, context)` | Broadcasts a bounded topic notification (optional non-null JSON `payload` ≤4 KiB) to this plugin's open native views; pass a nil context to notify across all workspaces and settings regions. Permission `views.refresh`. |
| `Git().StagedChanges(context, maximumCharacters)` | What the next commit contains, for a [commit action](../../contract/v1/README.md#staged-changes-and-commit-actions) or a check: repositories with their branch and files, bounded diffs, and a token that names this state. Permission `git.staged.read`. |
| `Git().Repositories(context)` | The repository the workspace is in, with its branch and all its [worktrees](../../contract/v1/README.md#repositories-and-worktrees); empty outside a repository. Permission `git.repositories.read`. |
| `Tools().Resolve(tool, context)` | Where a tool of the manifest's `requiresTools` is installed, for a backend that starts it itself: `Executable`, `Home`, `Version` and the `Environment` it needs. A nil context asks for this machine's choice. Resolve again before each start. |
| `Channels().Peers(point)`, `.Open(pluginID, point)` | The plugins an extension point connects this one with, and a channel to one of them; see [Channels to other plugins](#channels-to-other-plugins). |
| `Request(method, params)`, `Subscribe(method, params)` | Any `lithe/host/*` method, including ones a later host adds. |
| `Subscriptions().Dispose(id)` | Ends a subscription; `Subscription.Dispose()` does the same. |
| `WithCancellation(cancellation)` | The same services, cancelled together with `cancellation`. |
| `Negotiated()` | `true` when the host offered `litheFunctions` in this session; `false` before `initialize`. |

A host registers only the services it implements, and `Capabilities()` lists
exactly those; call `Supports(method)` before depending on one of them. What
the Lithe desktop does not register yet is listed under
[Capability versions](../../reference/capabilities-and-versions.md#capability-versions-requires).

Methods taking a workspace context take a `WorkspaceContext`: one from
`call.WorkspaceContext()`, `lithe.NewWorkspaceContext(id, generation)`, or
`lithe.ParseWorkspaceContext` on a whole context from `ListContexts`. Their
`params` are the contract's, without `context`, and they return the
contract's result as `json.RawMessage`. The full params and results are in
[the contract](../../contract/v1/README.md#public-document-file-and-window-methods).

What the SDK does for you, and what it leaves to you:

- **Refusals keep the host's code.** Get the `*lithe.SdkError` with
  `errors.As` and branch on `Code()`, such as `plugin.host.contextExpired`;
  `RPCCode()` is the JSON-RPC number and `Details()` the host's object, if
  any. A code this SDK does not know is kept as sent. On `versionConflict`
  reread and recompute; on `contextExpired` resolve the original target
  again, never the focused window; retry `busy` and `rateLimited` (after the
  `retryAfterMilliseconds` detail) with a bound; `permissionDenied` and
  `readOnly` need the user, and so does `diskChanged`; on `alreadyExists` pick another target. An unknown param is
  `plugin.host.unsupportedOption` naming it in the `option` detail, so you can
  retry without it. `lithe.HostErrorCodes` lists the codes and numbers the
  contract defines.
- **Cancellation has no rollback.** Cancelling the token given to
  `WithCancellation`, or ending the call whose `call.Host()` sent a request,
  fails it at once with `sdk.call.cancelled`; the SDK also sends
  `$/cancelRequest` so the host stops. An edit or an external open may
  already have taken effect, and the SDK never sends a request again.
- **At most 16 host requests are unanswered.** Further ones wait in the SDK
  for a free slot instead of being refused.
- **Subscriptions route by ID.** `Workspace().Watch`,
  `Editor().RegisterActions`, `Terminal().OnExit`, and `Subscribe` return a
  `*Subscription`; `Recv()` and `RecvTimeout(duration)` give each `Event` in
  order, with `Sequence()`, `Event()`, and `Gap()`, which is true when events
  were missed, so rescan. Events the host sends before its answer are kept.
  No event is delivered after `Dispose()` or the end of the session, not even
  one still queued: `Recv()` returns `false` and `RecvTimeout` returns
  `lithe.ErrSubscriptionDisposed` (`lithe.ErrRecvTimeout` when nothing
  arrived in time).
- **Commands are events.** `OnCommand` runs on a goroutine of its own when
  the user runs one of the plugin's commands, with the window's
  `*WorkspaceContext` when the host sent one. The host waits for no result,
  and a failure is only logged. A stopped backend is started for it only
  when the manifest declares `onCommand:<commandID>`. Host notifications
  without a handler are ignored.

### Credentials

A key is 1–128 ASCII letters, digits, `.`, `_`, `:`, or `-`
(`lithe.IsCredentialKey`); a secret is at most 16 KiB. Credentials are private
to your plugin ID, survive disabling and updating the plugin, and are deleted
when it is uninstalled. They are never written to `${stateDir}` or the
package. `Get` returns `"", false, nil` when nothing is stored.

| Failure (`SdkError.Code()`) | Meaning |
| --- | --- |
| `plugin.host.unavailable` | The host did not offer `litheFunctions`, so it has no host services. Nothing was sent. |
| `plugin.host.permissionDenied` | The plugin lacks the `credentials.store` permission. |
| `plugin.host.invalidParams`, `sdk.credentials.invalidKey`, `sdk.credentials.invalidSecret` | A malformed key or secret. |
| `plugin.host.failed` | The host's secret store failed, for example a locked secret store; the message says why and never contains the secret. |
| `sdk.call.cancelled` | The call was cancelled while waiting; returning it answers as cancelled. |
| `sdk.session.notReady`, `sdk.session.closed` | The session has not finished `initialize`, or it ended while waiting. |

### Remote workspaces

A backend runs on the machine that runs Lithe also when the workspace is on a
remote host. Such a context has `authority.kind` `remote` and
`authority.platform` `{ os, arch }`, and its folders carry no `path`.
`GetHostPaths` gives their paths on the host. It needs the
`workspace.metadata` permission, and only a host that serves it lists it, so
check `Supports("lithe/host/workspace/getHostPaths")` first.

```go
full, err := host.Workspace().GetContext(*workspace)
if err != nil {
	return nil, err
}
roots, err := host.Workspace().ProcessRoots(full)
if err != nil {
	return nil, err
}
for _, root := range roots {
	// A local root has Path; a remote one has HostPath.
	cwd := root.Path
	if cwd == "" {
		cwd = root.HostPath.String()
	}
	// ...
}
```

- `lithe.HostPath` is its own type, so it is not passed to `os`, `filepath`
  or `exec` by mistake: the machine that runs the backend has no file there.
  Give `String()` only to what runs on the host, such as process arguments or
  a debug configuration; it marshals to JSON as that string.
- `ProcessRoots` takes a full context. For a `local` one it reads the folders
  without asking the host; otherwise it calls `GetHostPaths`.
- `GetHostPaths` without root IDs asks for every root; with them it takes
  1–256 distinct root IDs, and others fail locally with
  `sdk.host.invalidParams`. An answer without absolute paths is
  `sdk.host.invalidResult`.
- `plugin.host.remoteDisconnected` means the connection was lost while the
  request ran, so whether it took effect is unknown;
  `plugin.host.platformUnavailable` means the plugin has nothing for the
  host's platform. The
  [remote workspaces guide](../../guides/plugin-backend-remote-workspaces.md)
  says which services serve a remote context.

### Calling other plugins

A backend may call a function another plugin exports; Core relays the call and
the provider's backend never learns more than the call it serves. The
manifest declares both sides: the caller lists `{ id, version }` under
`pluginFunctions.calls`, and the provider lists
`{ id, version, context: "workspace" }` under `pluginFunctions.exports` and
registers the function with `backend.Function(id, handler)`. See
[cross-plugin calls](../../contract/v1/README.md#cross-plugin-calls)
for the manifest, the order of Core's checks, and the call chain.

```go
must(backend.Function("project.options", func(_ json.RawMessage, call *lithe.Context) (any, error) {
	workspace := call.WorkspaceContext()
	if workspace == nil {
		return nil, lithe.NewPluginError("example.noWorkspace", "Open a folder first.")
	}
	host := call.Host()
	if ok, err := host.Supports("lithe/host/functions/invoke"); err != nil || !ok {
		return map[string]any{"options": []any{}}, err
	}
	answer, err := host.Functions().Providers("project.describe")
	if err != nil {
		return nil, err
	}
	var providers struct {
		Providers []struct {
			PluginID string `json:"pluginID"`
		} `json:"providers"`
	}
	if json.Unmarshal(answer, &providers) != nil || len(providers.Providers) == 0 {
		return map[string]any{"options": []any{}}, nil
	}
	described, err := host.Functions().Invoke(*workspace, map[string]any{
		"pluginID":            providers.Providers[0].PluginID,
		"functionID":          "project.describe",
		"params":              map[string]any{"project": "app"},
		"timeoutMilliseconds": 5000,
	})
	if err != nil {
		return nil, err
	}
	return map[string]any{"options": described}, nil
}))

must(backend.Function("project.describe", func(params json.RawMessage, call *lithe.Context) (any, error) {
	// Core wrote the caller from the calling session; it cannot be forged.
	askedBy := ""
	if caller := call.Caller(); caller != nil {
		askedBy = caller.PluginID()
	}
	return map[string]any{"params": params, "askedBy": askedBy}, nil
}))
```

- **Check before calling.** `Supports("lithe/host/functions/invoke")` and
  `Supports("lithe/host/functions/providers")` tell whether this session may
  call. Host services alone are not enough: a plugin that declares no `calls`
  gets `plugin.host.permissionDenied`. When the host did not offer
  `litheFunctions`, `Providers`, `Invoke`, and `Host().Request` with either
  method fail locally with `plugin.host.unavailable` and send nothing.
- **`Providers(functionID)`** answers `{ "providers": [{ "pluginID",
  "version" }] }`: the enabled plugins other than this one that export the
  function, sorted by plugin ID. This plugin must have declared the function,
  or the host answers `plugin.function.notDeclared`. A provider's backend need
  not be running.
- **`Invoke(context, call)`** answers `{ "value": ... }`, where `value` is the
  provider's result and may be `null`. `context` is a `WorkspaceContext` this
  backend learned from the workspace service or `call.WorkspaceContext()`;
  the relay accepts local workspaces only. `call` is an object (a map or a
  struct) with `pluginID` and `functionID`, and optionally `params` (an
  object, `{}` by default), `timeoutMilliseconds` (a positive integer; the
  host defaults it to 60000 and caps it at 600000, and the SDK does not clamp
  it), and `parentOperationID`. Any other key, such as `context` or `caller`,
  is not sent; the host would refuse it as `plugin.host.unsupportedOption`. A
  call that is not an object, lacks `pluginID` or `functionID`, or has a
  field of the wrong type fails locally with `sdk.functions.invalidCall`, and
  a `functionID` that is not a function ID does the same for `Providers`.
- **Limits are the host's.** A chain has at most 4 calls and does not return
  to a plugin already on it (`plugin.function.callCycle`); a caller has at
  most 8 relayed calls running; params and a result are at most 256 KiB. A
  provider that is asked to apply values must not call the plugin that asked
  inside that call.
- **`parentOperationID` is filled in for you inside a handler.** A call made
  with `call.Host().Functions().Invoke(...)` while a function runs names that
  call's `operationID`, so Core makes it a child: cancelling or ending the
  handler's call cancels the relayed call. An explicit `parentOperationID` in
  `call` overrides it (1 to 128 bytes). A `handle.Host()` serves no call and a
  generic `Request` is sent as written, so neither fills it in. An ID that
  names a call this backend is no longer serving fails with
  `plugin.host.cancelled`.
- **A relayed call occupies a request slot.** It counts among the 16
  unanswered host requests until the provider answers, which can take up to
  600 seconds; further requests wait in the SDK. Keep relayed calls bounded
  with `timeoutMilliseconds`.
- **`call.Caller()` names the calling plugin.** It is non-nil only for a call
  Core relayed, and `nil` for a call the host started. The SDK accepts only a
  `caller` that is exactly `{ "pluginID": "<non-empty string>" }`; any other
  shape is read as no caller. It names who called, not what they may do:
  authorize with the plugin's own rules.

| Failure (`SdkError.Code()`) | Meaning |
| --- | --- |
| `sdk.functions.invalidCall` | The `call` or the function ID was malformed. Nothing was sent. |
| `plugin.host.unavailable` | The host did not offer `litheFunctions`. Nothing was sent. |
| `plugin.host.permissionDenied` | The plugin declares no `pluginFunctions.calls`. |
| `plugin.function.notDeclared`, `.providerDisabled`, `.notExported`, `.versionMismatch` | The call is not declared, the provider is missing or disabled, does not export the function now, or exports another version. |
| `plugin.function.callCycle`, `.depthExceeded`, `.tooManyCalls`, `.payloadTooLarge` | The chain, the caller's running calls, or a payload exceeded a limit. |
| `plugin.function.providerUnavailable`, `.invalidResult` | The provider's backend stopped or did not start in time, or answered with no result or one over 1 MiB. |
| `plugin.function.failed` | The provider's function returned an error. The `pluginErrorCode` entry of `Details()` is the provider's own `PluginError` code, and `Message()` is its message. |
| `plugin.host.contextExpired`, `plugin.host.timeout`, `plugin.host.cancelled` | The context was closed or replaced, the deadline passed, or the call (or its parent) was cancelled. A remote workspace's context is relayed like a local one. |
| `sdk.host.invalidResult` | The host answered with something other than an object. |

### Channels to other plugins

An extension point connects two plugins: one offers it in
`pluginExtensions.points` and the other extends it in
`pluginExtensions.extensions`. Their backends can then open channels to each
other, which carry text both ways and in order; the point's contract says what
the text means. No permission is involved. The rules are in the contract,
[Plugin channels](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/contract/v1/README.md#plugin-channels).

```go
// The plugin that offers charts.themes asks one of its extensions.
channels := call.Host().Channels()
peers, err := channels.Peers("charts.themes")
if err != nil || len(peers) == 0 {
	return nil, err
}
channel, err := channels.Open(peers[0].PluginID, "charts.themes")
if err != nil {
	return nil, err
}
defer channel.Close()
if err := channel.Send("list"); err != nil {
	return nil, err
}
themes, err := channel.Receive()

// An extension answers.
backend.OnChannel(func(channel *lithe.PluginChannel) error {
	for {
		if _, err := channel.Receive(); err != nil {
			return nil // The channel ended.
		}
		if err := channel.Send(`["Nord"]`); err != nil {
			return err
		}
	}
})
```

- `Channels().Peers(point)` lists the plugins at the other side with the `data` an extension
  declares, without starting them. `OnChannelPeersChanged` runs when that list changed.
- `Channels().Open(pluginID, point)` starts the other backend when it does not run, and fails with a
  `plugin.channel.*` code when it cannot.
- `OnChannel` serves the channels others open. Each
  runs on a goroutine of its own, and the channel closes when the handler
  returns. The caller of `Open` closes the channel it opened.
- `Send` returns once the other backend's input took the text, so a sender never
  outruns its receiver.
- `Receive` fails once the channel ended and everything sent before that was read,
  with the reason that `Closed()` also returns.

## Results and errors

| Handler outcome | What Lithe sees |
| --- | --- |
| `value, nil` (including `nil`) | `result.value` |
| `nil, *PluginError` (or an error wrapping one) | `plugin.function.failed` with your message and `pluginErrorCode`. The code is for your plugin's own UI; Lithe never branches on it. |
| Any other error, or a panic | `plugin.function.failed` with a generic message, so paths, secrets, and stack traces never reach the UI. Automatic SDK diagnostics record only a fixed failure category. A panic ends only its call. |
| `lithe.ErrCancelled` (or an error wrapping it, such as `sdk.call.cancelled`), or any outcome after cancellation | `requestCancelled` (or Lithe's timeout or revocation outcome) |

A result must serialize to at most 1 MiB of JSON; a `json.RawMessage` is sent
as it is. A function ID is dot-separated lowerCamelCase segments
(`snapshot.refresh`, `lithe.IsFunctionID`), at most 128 bytes, and a session
holds at most 256 functions. A `PluginError` code matches
`[A-Za-z][A-Za-z0-9._-]*`, at most 64 bytes (`lithe.IsPluginErrorCode`);
`NewPluginError` panics on any other code.

## Rules that keep Lithe in charge

1. **stdout belongs to the protocol.** On Unix, `Listen()` moves the protocol
   to a duplicate of the stdout descriptor and points stdout at stderr, so a
   stray `fmt.Println` in your code or a dependency lands in the host's log.
   Elsewhere, never print to stdout.
2. **The package is read-only.** Keep caches and databases under `${stateDir}`,
   which Lithe also passes as the root and working directory. Diagnostics use
   the SDK and host; native log files require an explicitly supplied `${logDir}`.
   Writing to the package breaks code signing and update deltas.
3. **Secrets go to the credentials service.** Never write a password or
   token to `${stateDir}`, to a log line, or to a `PluginError` message.
4. **Work ends with its call.** Check the cancellation in long loops, use
   `WaitTimeout` between retries, and pass `Cancellation().Context()` to
   blocking driver calls. Lithe has already ended the call when it cancels;
   the SDK answers `requestCancelled` whatever the handler returns.
5. **No calls back into Lithe's dispatch.** The SDK never sends
   `lithe/function/invoke` or `lithe/build/*`; Lithe would refuse them as
   `plugin.function.recursiveCall`. `Host.Request` sends only `lithe/host/*`
   and refuses anything else as `sdk.host.method`. To call another plugin,
   use [`Host().Functions()`](#calling-other-plugins), which sends
   `lithe/host/functions/invoke` and lets Core relay it.

## Native terminal API

The SDK includes wrappers for plugin-owned native terminal create/show/close,
reopen with bounded display history, disposal and exit subscriptions. They are
host methods discovered through `Capabilities()`; they require a host that
offers them and the `terminal.create` permission. See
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

```go
type translator struct {
	lithe.AgentSessionBase // empty Cancel and Exited
	session *lithe.AgentSessionHandle
	turn    uint64
}

func (t *translator) Prompt(turn uint64, text string) error {
	t.turn = turn
	line, _ := json.Marshal(map[string]any{"prompt": text})
	return t.session.Write([]string{string(line)})
}

func (t *translator) Output(lines []string) error {
	var events []any
	for _, raw := range lines {
		var line struct{ Type, Text string }
		if json.Unmarshal([]byte(raw), &line) != nil {
			continue
		}
		switch line.Type {
		case "text":
			events = append(events, map[string]any{"kind": "message", "turn": t.turn, "role": "assistant",
				"messageID": fmt.Sprintf("reply-%d", t.turn), "text": line.Text, "delta": true})
		case "done":
			events = append(events, map[string]any{"kind": "turnEnded", "turn": t.turn, "reason": "completed"})
		}
	}
	if len(events) == 0 {
		return nil
	}
	return t.session.Report(events)
}

func (t *translator) DecidePermission(turn uint64, permission, option string) error {
	line, _ := json.Marshal(map[string]any{"permission": permission, "option": option})
	return t.session.Write([]string{string(line)})
}

func main() {
	backend := lithe.NewBackend("example-agent")
	backend.OnAgentSessions(func(start lithe.AgentSessionStart, session *lithe.AgentSessionHandle) (lithe.AgentSession, error) {
		return &translator{session: session}, nil
	})
	os.Exit(backend.Listen())
}
```

`AgentSessionStart` carries `Session`, `AgentID`, `Cwd`, `Resume` (the
CLI's own session ID when the user resumes one, or nil) and `ToolCommands`
(whether Core takes `command` on `execute` tool calls; send it only when
true). Embed
`AgentSessionBase` for empty `Cancel`, `SetConfigOption` and `Exited`. `Host().Agents()` offers
the same `Write` and `Report` for any session ID, and `Usage(params)` for
usage totals.

`AgentSessionStart.ComposerItems` defaults to false on an older host. Only
when true, call `session.ReportComposerItems([]lithe.AgentComposerItem{...})`;
an empty or nil slice clears the entire list. Items have `Kind` (`command`,
`skill`, `mcp`), `ID`, `Name`, optional `Description`, `ArgumentHint` and an
opaque `Source` display label. Implement optional
`AgentReferencePrompter.PromptReferences(turn, text, attachments, references)`
and `AgentReferenceSteerer.SteerReferences(turn, input, text, attachments, references)`
for `[]lithe.AgentReference`; existing interfaces are unchanged and remain
the fallback. Do not log reference IDs/names or prompt text. Bounds (512
candidates, 64 references, UTF-8 byte limits), gating and atomic refusals are
in the [composer contract](../../contract/v1/README.md#composer-items-and-prompt-references).
Existing `HostError` mapping preserves `plugin.host.invalidParams` (`-32602`)
and `plugin.host.limitExceeded` (`-32014`).

A prompt with attachments, the files, folders and images the user picked,
pasted or dropped, reaches `PromptAttachments(turn, text, attachments)` of a
handler that implements `AgentAttachmentPrompter`, in the user's order; `text`
may then be empty. Core describes them the way an ACP client sends prompt
content and sets no size limit. Each `AgentAttachment` has its absolute
`Path`, `Name` and `file:` `URI`; `MimeType` is set when it is an image of a
type the agent declares in `native.imageTypes`, and empty for a link to any
other file or a folder. Hand an image to the CLI in its own form, by path or
by reading the file (scale it down when the CLI's model takes smaller images
instead of failing), and name a file link in the text with `Link()`,
`[@name](file:///…)`, so the CLI reads it with its own tools. A handler without
`PromptAttachments` gets a prompt of file links in `Prompt` as
`lithe.TextWithLinks(text, attachments)` and fails a turn with an image.

Implement optional `AgentSteerer.Steer(turn, input, text, attachments)` and
`AgentQuestionAnswerer.AnswerQuestion(turn, request, []AgentQuestionAnswer, cancelled)`
for running-turn input and question answers; the existing `AgentSession`
interface is unchanged. Report `interactionCapabilities` only for real CLI
support. Steering preserves the active turn and reports `inputResolved` only
after the CLI responds; handler failure delegates its one terminal diagnostic
to Core with a controlled failure code. Return from `AnswerQuestion` only
after CLI delivery: the SDK automatically reports `questionAnswered` (false
on failure). Do not duplicate that report; retain opaque ID mappings until
delivery succeeds. Bounds and retry rules are in the
[contract](../../contract/v1/README.md#native-sessions).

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
  registering one with `OnHostNotification` fails with `sdk.method.reserved`.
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

```go
type Convert struct {
    AgentID  string   `json:"agentID"`
    SourceID string   `json:"sourceID"`
    Paths    []string `json:"paths"`
}
type File struct {
    Name    string `json:"name"`
    Content string `json:"content"`
}

must(backend.Function("example.sessions.convert", func(params json.RawMessage, call *lithe.Context) (any, error) {
    call.SuppressSuccessDiagnostics()
    var input Convert
    if err := json.Unmarshal(params, &input); err != nil {
        return nil, err
    }
    files, err := snapshotReadOnly(input, call)
    if err != nil {
        return nil, err
    }
    if files == nil {
        files = []File{} // Encode [] rather than null.
    }
    return map[string]any{"files": files}, nil
}))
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
`backend.Function(id, handler)` like any other; this SDK has no separate interface for them, so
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
It is an ordinary plugin function too, registered with `backend.Function(id, handler)`,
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

Run these from this directory:

```sh
go test -race ./...
go vet ./...
gofmt -l .
```

and, from the root of this repository, `node shared/plugins/scripts/sdk-e2e.mjs`.
CI runs the first three on the Go release that `go.mod` names.

The unit tests drive a session through in-process pipes with a scripted
host; `lithe/host_services_test.go` checks the host services against the
contract's fixture. The end-to-end check builds the sample, installs it as a
package, and runs it through a real Core session of this checkout. It needs
Go, Rust, Node.js 20.3 or newer, Java (`LITHE_PLUGIN_SDK_JAVA_RUNTIME` or
`java` on `PATH`) and Maven; `LITHE_PLUGIN_SDK_GO_SAMPLE` names an already
built `sample-backend`.

Workflow host methods (quick pick, input, previews, diff, view refresh, output, progress, status, clipboard, reveal and HTTP) are documented in the [plugin workflow guide](../../guides/plugin-workflows.md). Discover each method before calling it; wrappers do not grant permissions.

## Theme declarations (API-27)

Use `lithe.ThemeContributions`, `lithe.NewThemeDefinition` and `lithe.ThemeColor` to build the manifest’s optional `contributes` value at packaging time. Declare `requires.ui: 0` and `ui.contribute`. No backend, permission beyond that, or activation event is needed. Core validates the [manifest contract](../../contract/v1/README.md#theme-contributions). See the [shared example](../../contract/v1/fixtures/manifest/themes.plugin.json) for a palette and a namespaced color.

`ThemeContributions.Snippets` adds [editor snippets](../../contract/v1/README.md#snippet-contributions) to the same value.
