# Lithe plugin backend SDK for Rust

[Optional tool downloads](../../contract/v1/README.md#optional-tool-downloads) are declared in `plugin.json`, not an SDK call. Use distinct IDs and archive digests for distributions reporting the same version on the same platform. Do not download these archives or include them in the server resolver response.

`lithe-plugin-sdk` is the official way to write a
[plugin backend](../../contract/v1/README.md#plugin-backend) in Rust: the one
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
  platform's secret store, workspace contexts, files,
  documents, editors, preview, the browser, window messages, commands, and
  subscriptions, and [calls to the functions other plugins export](#calling-other-plugins),
  relayed by Core, with the `Caller` a function called that way sees.
- **`litheKeymapImport`**: independently negotiated shortcut import providers
  reading only explicitly selected source snapshots.
- **`litheBuild`**: [typed build provider requests](#build-providers) for a
  build system whose model, dependencies, tasks, tests, or run and debug
  preparation come from the plugin's own process.
- **`litheToolchains`**: [typed toolchain discovery providers](#toolchain-providers).
- **`litheVcs`**: [typed `lithe/vcs/*` requests](#vcs-providers) for a
  plugin's `vcsProviders` entry, from the
  [VCS provider contract](../../../../rust/contracts/vcs-provider-v1.md).
- **`litheLogging`**: typed diagnostics, required at initialization; see
  [Logging](#logging).

The SDK owns the wire format, negotiation, cancellation, and error mapping.
Your code supplies only handlers. It depends on `serde`, `serde_json` and `base64`, runs
every call on a thread of its own, and needs Rust 1.87 or newer.

## What the Lithe desktop serves

The Lithe desktop declares `backend`, `pluginFunctions` and `vcsProviders`
(all version 0) and `buildProviders` (versions 0 and 1), so the function,
host-service, build and VCS provider protocols below run there. It does not declare
`keymapImportProviders`: a plugin whose manifest requires it is not offered for
installation there, although the Core end-to-end tests still drive the protocol.
Which host services a session may call is reported at run time; see
[Host services](#host-services).

## Workspace applications

For [an application without a build system](../../contract/v1/README.md#workspace-applications)
declare `runConfigurationTypes` in the manifest. The picker returns `application_targets`
with suggestions for visible text fields. The planner reads `values` and
optional `debugPort` and returns `application_launch` with argument strings and optional
temporary files. The host chooses the tool and appends program arguments.

## Provider run editor

Declare `run[].editor` in a provider run to name its group and label
the existing launch options. When using `optionsTab`, set `configurationTab`
to name the first page and `configurationOptions` to keep specific option IDs
there. Leave at least one option on the second page. Set `hideProgramArguments`
to hide an empty program arguments field. For a field such as
`{"variable":"APP_PROFILES","displayName":"Active profiles"}`,
the `build_prepare_run` handler receives the value under `APP_PROFILES` in
`params["launchOptions"]["environment"]` when launch options are present.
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

A build system whose `model` or `dependencies` source is `provider` names a
[build provider](../../contract/v1/README.md#build-providers). Written with
this SDK, it is a packaged executable with a process of its own: the
language-server process fields plus `executesProjectCode` and `mayUseNetwork`,
under the `languageServer.launch` permission (and `process.build`, which every
build system needs). The host starts one process per
plugin, build system and workspace, and offers `litheBuild` at initialization.
The SDK answers the newest offered version it speaks (`0` or `1`) when at least
one build handler is declared, and does not answer `litheBuild` otherwise:

```json
"requires": { "buildSystems": 0, "buildProviders": 0 },
"permissions": ["languageServer.launch", "process.build"],
"buildSystems": [{
  "id": "example", "displayName": "Example",
  "detection": { "markers": ["example.toml"] },
  "invocation": { "executables": [{ "kind": "command", "command": "example" }] },
  "model": { "source": "provider" },
  "provider": {
    "launch": { "kind": "packaged", "path": "bin/example-build" },
    "executesProjectCode": true, "mayUseNetwork": false
  }
}]
```

```rust
use lithe_plugin_sdk::{Backend, PluginError};
use serde_json::json;

fn main() {
    let mut backend = Backend::new("example-build").version(env!("CARGO_PKG_VERSION"));
    backend
        .build_model(|params, context| {
            context.check_cancelled()?;
            let root = params["root"].as_str().unwrap_or(".");
            Ok(json!({ "buildSystemID": "example", "root": root, "projects": [] }))
        })
        .build_prepare_debug(|params, context| {
            context.progress("Building", None);
            // Build the target and stream the tool's output with context.output(…);
            // stop the tool once context.cancellation() fires.
            let target = params["target"]["name"].as_str().ok_or_else(|| {
                PluginError::new("example.noTarget", "Select a target to debug.")
            })?;
            Ok(json!({ "program": format!("out/{target}"), "arguments": [],
                "workingDirectory": ".", "environment": {} }))
        });
    std::process::exit(backend.listen());
}
```

| API | Request |
| --- | --- |
| `build_model(handler)`, `build_dependencies(handler)` | `lithe/build/model`, `lithe/build/dependencies` |
| `build_execute(handler)`, `build_test(handler)` | `lithe/build/execute`, `lithe/build/test`: `{ exitCode, output }` |
| `build_discover_tests(handler)` | `lithe/build/discoverTests` |
| `build_run_entrypoints(handler)` | `lithe/build/runEntrypoints`, routed only when the host negotiated `litheBuild` `1` |
| `build_prepare_run(handler)`, `build_prepare_debug(handler)` | `lithe/build/prepareRun` (a launch plan), `lithe/build/prepareDebug` (exactly `program`, `arguments`, `workingDirectory`, `environment`) |
| `handle.build_version()`, `Initialize::build_version()` | The negotiated `litheBuild` version, or `None` |

A handler is `Fn(Value, &BuildContext) -> Result<Value, FunctionError>` and
runs on a thread of its own. The SDK stamps `format` and `version` on the
model, dependency, test discovery and run entrypoint documents, so a handler
may return the plain document; a document that names another format or
version, or a result of another shape, fails as an internal error before Core
sees it. Core still validates the document's content and workspace
containment. A result must serialize to at most 32 MiB of JSON.
`execute`, `test`, `prepareRun` and `prepareDebug` need the wire `operationID`
Core gives them; a request without it is refused before its handler runs. Only
they report progress: `progress(message, percentage)` cuts the message to
4 KiB and the percentage to 100, and `output(text)` streams the tool's output
in reports of at most 64 KiB, split at character boundaries. The result's
`output` still carries the complete text. Reports from the other requests,
after the request ended, or after cancellation are dropped. A build tool
failure is a result with its exit code. An `Err` fails the request, and for run
and debug preparation starts nothing: a `PluginError` answers a JSON-RPC error
with its message and code, which Core reports in the build's own error category
without forwarding a `pluginErrorCode`; any other error or a panic answers a
generic internal error, and a cancelled request answers `requestCancelled`.
Terminal diagnostics are automatic, as for functions. The SDK has no process runner: stop the build
tool's whole process tree when `cancellation()` fires. `host()` works only when
the host also negotiated plugin functions with the process.

## VCS providers

A version control system other than Git is a `vcsProviders` entry whose
launch is a packaged executable written with this SDK, so users need no
Node.js runtime. A plugin ships one archive per platform; a macOS archive may
carry a universal binary:

```json
"requires": { "vcsProviders": 0 },
"vcsProviders": [{
  "id": "example", "displayName": "Example",
  "launch": { "kind": "packaged", "path": "bin/example-vcs" }
}]
```

```rust
use lithe_plugin_sdk::{vcs_codes, Backend, PluginError, RunOptions, VcsOperation, VcsProvider};
use serde_json::json;

fn main() {
    let mut backend = Backend::new("example-vcs").version(env!("CARGO_PKG_VERSION"));
    backend
        .vcs(
            VcsProvider::new("example")
                .on(VcsOperation::Status, |params, context| {
                    context.suppress_success_diagnostics();
                    let Some(tool) = params["tool"]["executable"].as_str() else {
                        return Err(PluginError::new(
                            vcs_codes::TOOL_UNAVAILABLE,
                            "The example client was not found.",
                        )
                        .into());
                    };
                    let root = params["root"]["path"].as_str().unwrap_or(".");
                    let output = context.run(tool, ["status", "--json"], RunOptions::new().cwd(root))?;
                    let status: serde_json::Value = serde_json::from_slice(&output.stdout)?;
                    Ok(json!({ "changes": status["changes"] }))
                })
                .on(VcsOperation::BaseContent, |_, _| Ok(json!({ "content": null, "binary": false })))
                .on(VcsOperation::Checkin, |_, _| Ok(json!({ "revision": "2" })))
                .on(VcsOperation::Rollback, |_, _| Ok(json!({}))),
        )
        .expect("a valid VCS provider");
    std::process::exit(backend.listen());
}
```

`backend.vcs(provider)` declares the one VCS of the manifest entry, before
`listen()`. `Status`, `BaseContent`, `Checkin`, and `Rollback` are required;
`History`, `FileHistory`, `Annotate`, `Update`, `FileOperation`, `Resolve`,
and `Cleanup` are optional. Each handler you declare negotiates its
capability (`FileOperation` is `fileOperations`, `Resolve` is `conflicts`), so
the host offers only what you implement. `.push(true)` says a check-in is
local and publishing is a separate step; `.staging(true)` says changes have a
staged dimension. The SDK answers `litheVcs` only when the host offers
version 0, and otherwise records a `degraded` `vcs_unavailable` fact and
routes no `lithe/vcs/*` request. Declaration fails with
`sdk.vcs.lateDeclaration`, `sdk.vcs.duplicate`, `sdk.vcs.invalidID`
(lowercase letters, digits, and `-`, starting with a letter, at most 32
bytes), `sdk.vcs.reserved` (`git` is Lithe's), or `sdk.vcs.missingOperation`.

A handler receives the operation's arguments plus `root: { path }` and
`tool: { executable } | null` (the client the host resolved), and returns the
reply of the contract; `Value::Null` answers `{}`, and any other non-object
fails the request as an internal error. Core validates every reply, sorts
paths, and refuses one that leaves the root. Return a `PluginError` with a
`vcs_codes` code (`CONFLICT`, `OUT_OF_DATE`, `AUTHENTICATION_FAILED`,
`WORKING_COPY_LOCKED`, `WORKING_COPY_UNSUPPORTED`, `TOOL_UNAVAILABLE`) so the
host can explain the failure; other codes reach it as `vcs.provider.failed`.

The handler's `VcsContext` offers `method()`, `cancellation()`,
`check_cancelled()`, `diagnostics()`, `suppress_success_diagnostics()`,
`host()`, `backend()`, and:

| Member | Meaning |
| --- | --- |
| `run(command, arguments, options)` | Runs the client without a shell, stdin closed, in a process group of its own on macOS and Linux and without a console window on Windows. Cancelling the request stops the whole process tree (on Windows with `taskkill /T`); members a finished leader left in its group are ended too. Returns `ProcessOutput { exit_code, stdout, stderr, truncated }`; a non-zero exit is not an error. `RunError::Cancelled` and `RunError::Start(io::Error)` convert into `FunctionError` with `?`. Unless `options.report(false)`, each finished command is reported as `lithe/vcs/execution` (command line, exit code, duration, at most 16 KiB of stderr) for the project console; a command that could not start is reported with no exit code. Arguments are reported as given, so never put a credential in them. |
| `report_execution(command, exit_code, duration, stderr)` | Reports a command the provider ran some other way. |

`RunOptions` sets `cwd(path)`, `env(key, value)` and `env_remove(key)` on top
of the inherited environment (which keeps the host's process markers),
`max_output_bytes(limit)` per stream (default 1 MiB, the rest is dropped and
`truncated` set), `kill_grace(duration)` between the polite and the forced
stop (default 2 seconds), and `report(bool)`. Lithe does not accept
`lithe/vcs/authenticate` yet, so run the client non-interactively.

## Toolchain providers

Declare the same provider ID in the manifest's
[`toolchainProviders`](../../contract/v1/toolchains/README.md#provider-backend-negotiation)
and via `Backend::toolchain_provider`. The host offers the IDs it recognizes at
initialization. The SDK selects registered IDs in the offer and routes each
query to that handler. Existing code defaults to version 0. To use
`requires.toolchainProviders: 1`, explicitly select the same version before
listening; upgrading the SDK alone never changes a provider's protocol:

```rust
use lithe_plugin_sdk::{
    toolchains::{ToolchainProviderVersion, ToolchainQueryResult}, Backend,
};

let mut backend = Backend::new("version-manager")
    .toolchain_provider_version(ToolchainProviderVersion::V1);
backend.toolchain_provider("manager", |_query, cancellation| {
    cancellation.check()?;
    // Read this manager's own data for query.tools and query.workspace.
    Ok(ToolchainQueryResult::default())
}).expect("valid provider ID");
```

The SDK negotiates only the configured version: version 1 does not silently
fall back to version 0 on an older host. Version 1 encodes `PermissionDenied`
as `-32082` and `AuthorityUnsupported` as `-32083`; version 0 retains `-32070`
and `-32071`. All stable string codes and other error numbers are unchanged.

Handlers return installations, version statements and watch paths. An empty
result is valid. Set a statement's `installation` to `None` for an unmet
requirement. Use `ToolchainQueryError` for a query failure and check the
cancellation token during potentially long scans. The host observes native
filesystem facts, and Core validates the returned candidates with those facts.
The desktop declares version 0 only; version 1 is not yet declared. The Rust SDK
end-to-end test runs the protocol through Core.

## Shortcut import providers

Declare `keymap_import_provider(id, handler)` before listening. The host
negotiates IDs independently of plugin functions; a handler receives a
`KeymapImportRequest` and a call-scoped `Context`. Use
`request.list_inputs(context.host())` and `request.read_chunk(context.host(),
file_id, offset, maximum_bytes)` to read declared files in bounded chunks.
`KeymapSourceFile.path` is a relative label; the file ID is the authority.
Return `{ "bindings": [...] }` in the normalized contract format. The host
cancels the call on import cancellation and revokes the snapshot when it ends.
Do not convert conditional or multi-stroke rules into global bindings.

## A minimal backend

```json
"pluginAPIVersion": 0,
"requires": { "backend": 0, "ui": 0 },
"permissions": ["backend.launch", "credentials.store", "ui.contribute", "ui.web"],
"backend": { "launch": { "kind": "packaged", "path": "bin/backend" }, "arguments": ["--state", "${stateDir}"] }
```

```rust
use lithe_plugin_sdk::{Backend, PluginError};
use serde_json::json;

fn main() {
    let mut backend = Backend::new("example-backend").version(env!("CARGO_PKG_VERSION"));
    backend
        .function("connection.test", |params, context| {
            context.progress("Connecting", Some(10));
            let key = params["connection"].as_str().ok_or_else(|| {
                PluginError::new("example.invalidParams", "\"connection\" must be a string.")
            })?;
            let password = context.credentials().get(&format!("connection:{key}"))?;
            context.check_cancelled()?;
            Ok(json!({ "hasPassword": password.is_some() }))
        })
        .expect("a valid function ID");
    std::process::exit(backend.listen());
}
```

The page calls it through the host bridge, without an `instance`:

```js
const { value } = await lithe.request('functions.invoke', { function: 'connection.test', params: { connection: 'main' } });
```

[`examples/sample-backend`](examples/sample-backend) is a complete plugin:
the manifest, a web page, notes kept in `${stateDir}` with progress, a
function registered at runtime, a secret in the credential store,
cancellation, a watch on the page's workspace, a command answered with a
message in its window, and a handler for workspace changes.
From the root of this repository,
`node shared/plugins/scripts/sdk-e2e.mjs` drives it through a real Core session
with the scenario in
[`sdk/e2e/plugin_sdk/backend.rs`](../e2e/plugin_sdk/backend.rs).

## Plugin views

Check `event.agent_picker` before using the
[native pair and recipient controls](../../contract/v1/README.md#native-agent-picker).
Handle `change` on `agentTarget`, keep private histories separate by
opaque key and pass the selected individual value in `AgentDraft.recipient`.
A click with `agentPreview` can preview a single matching proposal.
The native sheet still requires user confirmation.

For [bounded paired sessions](../../contract/v1/README.md#bounded-agent-relays),
check `event.agent_relays` before adding a button field `agentRelay`
(`view::AgentRelay`). Require `documents.read`. Bind one saved document by default.
If `event.agent_workspace_relays` is also true, use `view::WorkspaceRelay`
for an explicit `scope: "workspace"` proposal without documentID or version.
Keep that scope unchanged after the host asks for consent.
Reply to `agentRelayStart` with the exact authorized first proposal and
to each `agentRelayReply` with at most one consecutive step. Both use
the proposal button ID in `node`. Only the latter includes final text in
`value`. On `agentRelayStop`, `node` names the run ID. Never resume a
grant after close or log its messages. Omit this field on older hosts.

Check `event.agent_drafts` before offering a tool-window button with
[`agentDraft`](../../contract/v1/README.md#user-directed-agent-drafts)
(`view::AgentDraft`). The host opens an editable draft. Only if the user
explicitly shares a reply does the handler receive `ViewEventKind::AgentReply`.
Read the original button ID from `node` and the shared text from `value`.
Do not reuse request IDs or log either message.

For a process dedicated to its visible native tool windows, register with
`Backend::scoped_view`. Return `view::ScopedViewResult::Keep(result)` to forward
an ordinary `ViewResult`, including `ViewResult::Unchanged` when work must
outlive this close. Only return `view::ScopedViewResult::ReleaseBackend` after
cleanup on a tool-window close. The SDK ignores this [release hint](../../contract/v1/README.md#idle-view-backends)
on other events and surfaces. The host may keep the backend running.

A [Project root](../../contract/v1/README.md#project-tree-roots) is a tool window
with `placement: "project"`. Its usual view handler returns a single `tree`.
Use `hasChildren` with `expand` for lazy branches. A leaf's `contentURI` can
open read-only source through the plugin's own registered content provider.

Use `terminal_provider::TerminalProvider` to author a [native terminal provider](../../contract/v1/README.md#native-terminal-providers)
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
`backend.view(id, handler)`. The handler gets a `view::ViewEvent`: `kind`,
`instance`, `surface`, `language`, the `effective` and `draft` setting
values, and the fields of that event. Params that are not a view event fail
the call with `sdk.view.invalidEvent` before the handler runs; an optional
field that is `null` counts as absent. The handler answers a
`view::ViewResult`:

- `View(nodes)`: a whole view. The first answer after `Open` must be one.
- `Patches(patches)`: edits to the view the host is drawing, built with
  `view::Patch`.
- `Unchanged`: nothing changed. The SDK answers `{}`.

Nodes stay `serde_json` values shaped as
[`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json) describes.
Core checks every answer, and the host draws nothing that Core refused. Return
view text in `event.language`. A host that reports the view's width sends
it as `event.width` on every event; a canvas that follows the window lays
itself out at that width, lists `resize` in its `on`, and answers
`ViewEventKind::Resize` with the scene laid out again
([Canvas](../../contract/v1/README.md#canvas)).

```rust
use lithe_plugin_sdk::view::{Patch, ViewEventKind, ViewResult};

backend.view("explorer.draw", |event, _context| {
    Ok(match (event.kind, event.node.as_deref()) {
        (ViewEventKind::Open, _) => ViewResult::View(vec![json!({ "type": "row", "children": [
            { "type": "label", "text": "Modules" },
            { "type": "button", "id": "refresh", "text": "Refresh" },
        ] })]),
        (ViewEventKind::Click, Some("refresh")) => {
            ViewResult::Patches(vec![Patch::set("refresh", json!({ "enabled": false }))])
        }
        _ => ViewResult::Unchanged,
    })
})?;
```

## Getting the SDK

The SDK is released from this repository, tagged `sdk-rust-v<version>`; the
current release is
[0.4.0](https://github.com/Lithe-IDEA/Lithe-core-rust/releases/tag/sdk-rust-v0.4.0).
This release (`8ee6e70e`) includes [build providers](#build-providers),
[VCS providers](#vcs-providers) and [toolchain discovery](#toolchain-providers).
The SDK is not published to crates.io. Either way below fetches it at build
time, never at runtime, and pins its exact contents:

- **Git dependency.** Name the tag; `Cargo.lock` records the commit, and
  `cargo build --locked` refuses anything else:

  ```toml
  [dependencies]
  lithe-plugin-sdk = { git = "https://github.com/Lithe-IDEA/Lithe-core-rust", tag = "sdk-rust-v0.4.0" }
  ```

- **Vendored archive.** A release ships `lithe-plugin-sdk-rust-<version>.crate`
  (a gzipped tarball, as `cargo package` makes it) and a `.sha256` file.
  Check the archive against the SHA-256 you pinned, unpack it into your
  repository, and use it as a `path` dependency.

## Logging

The SDK requires `experimental.litheLogging` at initialization and refuses a
host that does not offer it.
See [plugin logging](../../guides/plugin-logging.md) for the typed diagnostics
API, host-owned catalog, exact levels, operation correlation and `${logDir}`.
Use `diagnostics().degraded/recovered` for handled fallback or recovery facts.
Function terminal facts are automatic; do not log a failure before returning
it to the SDK. Suppress successful high-frequency reads with
`suppress_success_diagnostics`. There is no free-text `log` API, no stderr
fallback and no plugin-owned file writer.

## API

| API | Purpose |
| --- | --- |
| `Backend::new(name).version(version)` | Creates the backend; `name` and `version` are reported as `serverInfo`, and `name` prefixes log lines. |
| `backend.function(id, handler)` | Declares a function offered in `initialize`. |
| `backend.view(id, handler)` | Declares a view function; see [Plugin views](#plugin-views). |
| `backend.on_initialize(hook)` | Runs before the `initialize` answer with an `Initialize`: the host's `params()`, `locale()` (`initialize.locale`, `None` when unset), `functions_version()` (`Some(0)` when the host offered `litheFunctions`, otherwise `None`), `root_path()` (the plugin's `${stateDir}`), and `function(id, handler)` to add functions that depend on state found at startup. An error refuses `initialize`. |
| `backend.on_ready(hook)` | Runs once after the successful initialize answer and early diagnostics. Use the host handle here for the first workspace query. Context-change notifications may run concurrently. |
| `backend.on_shutdown(hook)` | Runs on `shutdown`, after running calls were cancelled. |
| `backend.handle()` | A clonable `BackendHandle` for other threads. |
| `backend.listen()` | Serves stdio until `exit` or the end of input and returns the exit code: `0` after `shutdown` and `exit`, `1` otherwise. |
| `backend.serve(input, output)` | The same on other streams, for tests. |
| `handle.register_function(id, handler)`, `handle.unregister_function(id)` | Adds or withdraws a function after `initialize` and waits until the host accepted it. Withdrawing revokes and cancels running calls; a handler must not withdraw its own function. |
| `handle.function_ids()`, `handle.functions_version()`, `handle.locale()` | What the backend serves, `Some(0)` when the host offered `litheFunctions` (otherwise `None`), and the committed `initialize.locale` tag (available once ready through shutdown; `None` when unset or invalid). |
| `backend.on_command(id, handler)` | Runs `Fn(&str, Option<WorkspaceContext>)` when the user runs one of the plugin's commands. |
| `backend.on_contexts_changed(handler)`, `backend.on_host_notification(method, handler)` | Handle `lithe/host/workspace/didChangeContexts` and any other `lithe/host/*` notification a later host adds. |
| `backend.on_agent_sessions(start)` | Translates the native sessions of the plugin's agents; see [Native agent sessions](#native-agent-sessions). |
| `backend.on_channel(handler)`, `backend.on_channel_peers_changed(handler)` | Serve the channels other plugins open, and learn that the plugins at the other side of an extension point changed; see [Channels to other plugins](#channels-to-other-plugins). |
| `handle.host()`, `context.host()` | The [host services](#host-services). `handle.host()` is bound to no call. |
| `handle.credentials()`, `context.credentials()` | Shorthand for `host().credentials()`. |
| `backend.build_model(handler)` and the other `build_*` methods | Declare the typed build requests; see [Build providers](#build-providers). |
| `backend.vcs(provider)` | Declares the VCS provider; see [VCS providers](#vcs-providers). |
| `PluginError::new(code, message)` | A failure meant for your own UI. |

A handler is `Fn(Value, &Context) -> Result<Value, FunctionError>`. Its
context offers:

| Member | Meaning |
| --- | --- |
| `cancellation()` | A `Cancellation`, fired when Lithe cancels the call, its deadline passes, the function is withdrawn, or the session ends: `is_cancelled()`, `check()`, `wait_timeout(duration)` (use it instead of `thread::sleep`), and `on_cancel(callback)`, for example to cancel a running database query from the driver. |
| `check_cancelled()` | `Err(Cancelled)` once cancelled, for `?`. |
| `progress(message, percentage)` | The message is cut to 1024 bytes and the percentage to 100; reports after the call ended are dropped. |
| `host()` | Host services bound to the call: a request still waiting for the host when the call is cancelled ends at once. `credentials()` is `host().credentials()`. |
| `workspace_context()` | The `WorkspaceContext` of the window whose page made the call; `None` when no window made it. |
| `caller()` | The `Caller` (`plugin_id()`) of the plugin whose backend called this function through Core's relay; `None` when the host started the call and when the host's `caller` is not exactly `{ pluginID }` with a non-empty string. |
| `backend()`, `function_id()`, `diagnostics()` | The handle, the function's ID, and typed diagnostics correlated with this call. |

## Host services

A backend may ask the host for services; each is granted by a manifest
permission and refused otherwise. They are available when the host offers
`litheFunctions` in `initialize`; without it, host requests fail locally with
`plugin.host.unavailable` and send nothing. Every method blocks its thread
until the host answers and returns `Result<_, SdkError>`; wrong arguments fail
locally and send nothing.

```rust
backend
    .function("query.run", |params, context| {
        // Permission credentials.store: the platform's secret store, per plugin.
        let password = context
            .host()
            .credentials()
            .get("connection.prod:password")?
            .ok_or_else(|| PluginError::new("query.noPassword", "Sign in first."))?;
        // The window the page runs in.
        let mut folders = None;
        if let Some(workspace) = context.workspace_context() {
            if context.host().supports("lithe/host/workspace/getFolders")? {
                folders = Some(context.host().workspace().get_folders(workspace)?);
            }
        }
        run_query(&params, &password, folders)
    })
    .expect("a valid function ID");

let host = backend.handle().host();
backend
    .on_command("db.refresh", move |_command_id, workspace| {
        if let Some(workspace) = workspace {
            host.window()
                .show_information(&workspace, json!({ "text": "Refreshed." }))?;
        }
        Ok(())
    })
    .expect("a valid command ID");
```

| `Host` member | Purpose |
| --- | --- |
| `credentials().get(key)`, `.set(key, secret)`, `.delete(key)` | Secrets in the platform's store; see [Credentials](#credentials). |
| `agents().write(session, lines)`, `.report(session, events)`, `.usage(params)` | Native agent sessions and usage totals; see [Native agent sessions](#native-agent-sessions). |
| `capabilities()`, `supports(method)` | What this session may call, from `lithe/host/getCapabilities` (asked once). |
| `workspace().list_contexts()`, `.get_context(&context)`, `.get_folders(&context)` | Workspace contexts; only `get_context` returns, and creates, the context's `stateDirectory`. `trusted` says whether the user trusts the workspace; check it before you start a program that can run the project's code. |
| `workspace().read_directory`, `.stat`, `.read_file`, `.find_files`, `.find_text`, `.watch`, `.register_search_provider` | Files of a local context, addressed as `{ rootID, path }` from `get_folders`, and custom Search Everywhere providers. |
| `workspace().get_host_paths(&context, root_ids)`, `.process_roots(&full_context)` | Root paths on the remote host of a remote context; see [Remote workspaces](#remote-workspaces). |
| `workspace().import_recent_projects(&entries)` | Merges dated `RecentProjectEntry` values into the host's recent projects list; answers `RecentProjectsImport` (`added`, `removed`). Permission `workspace.recentProjects.import`; see [Recent projects import](../../reference/domains/recent-projects.md). |
| `documents().list`, `.get_snapshot`; `editor().get_active`, `.get_selections`, `.apply_edits`, `.replace_selections`, `.insert_text`, `.open`, `.reveal`, `.register_actions` | Live documents and editors. Edits name the `expectedVersion` they were computed against. |
| `documents().watch(context, { documentID })` | Follows an open document, whoever changes it: a subscription with a `{ document }` summary for each change and `{ closed: true }` at the end. Permission `documents.read`. A [custom editor](../../contract/v1/README.md#custom-editors) needs it to show an undo or a reload. |
| `editor().register_providers(context, params)` | [Language features and decorations](../../contract/v1/README.md#editor-language-feature-providers) answered by this backend's functions: `{ id, selector, providers }`. A subscription; disposing it removes them, and registering again makes the host ask for an unchanged document anew. Permission `editor.providers`. |
| `network().download(context, params)` | Writes the answer to a GET request to a file below the context's `stateDirectory`: `{ url, path, headers?, timeoutMilliseconds?, maximumBytes?, sha256? }`. A subscription with `progress` events, then one `finished` or `failed`; disposing it cancels the download. Permission `network.request`. |
| `themes().register(context, &themes)` | Makes themes the backend made selectable until the subscription ends or the workspace closes; see [runtime themes](../../contract/v1/README.md#runtime-themes). Permission `themes.register`. |
| `editor().open_view(context, { viewID, title?, key? })` | Opens one of this plugin's declared `ui.toolWindows` views in an editor tab: `{ opened: true }`. A `processView` has a tab for each `key`. Permission `editor.open`; a `viewID` the manifest does not declare fails with `plugin.host.invalidParams`. |
| `ai().generate(context, { prompt, system? })` | One-shot text generation with the AI provider the user configured: `{ text }`. Permission `ai.generate`; `prompt` is at most 32000 UTF-8 bytes, `system` 16000. The host keeps the provider, model and credential. |
| `documents().save`, `.save_as`, `.close`; `workspace().create`, `.rename`, `.copy`, `.trash` | Saves, closes, and file changes, with the `documents.save` and `workspace.files.write` permissions. Nothing is overwritten, discarded, or deleted permanently; see [saving documents and changing files](../../contract/v1/README.md#saving-documents-and-changing-files). |
| `preview().open_html`, `browser().open_external`, `window().show_information`, `.show_warning`, `.show_error` | Preview, browser, and messages. |
| `window().show_view(view_id, context)` | Opens or raises one of this plugin's own windows: a `ui.toolWindows` entry in the workspace of the context, or a `ui.windows` entry without one. Permission `window.show`. |
| `views().notify(topic, payload, context)` | Broadcasts a bounded topic notification (optional non-null JSON `payload` ≤4 KiB) to this plugin's open native views; pass `None` for `context` to notify across all workspaces and settings regions. Permission `views.refresh`. |
| `git().staged_changes(&context, maximum_characters)` | What the next commit contains, for a [commit action](../../contract/v1/README.md#staged-changes-and-commit-actions) or a check: repositories with their branch and files, bounded diffs, and a token that names this state. Permission `git.staged.read`. |
| `git().repositories(&context)` | The repository the workspace is in, with its branch and all its [worktrees](../../contract/v1/README.md#repositories-and-worktrees); empty outside a repository. Permission `git.repositories.read`. |
| `tools().resolve(tool, context)` | Where a tool of the manifest's `requiresTools` is installed, for a backend that starts it itself: `executable`, `home`, `version` and the `environment` it needs. Without a context, this machine's choice. Resolve again before each start. |
| `functions().providers(function_id)`, `.invoke(&context, call)` | The plugins that export a function, and a call to one of them; see [Calling other plugins](#calling-other-plugins). |
| `request(method, params)`, `subscribe(method, params)` | Any `lithe/host/*` method, including ones a later host adds. |
| `subscriptions().dispose(id)` | Ends a subscription; `Subscription::dispose()` does the same. |
| `with_cancellation(&cancellation)` | The same services, cancelled together with `cancellation`. |
| `negotiated()` | `true` when the host offered `litheFunctions` in this session; `false` before `initialize`. |

A host registers only the services it implements, and `capabilities()` lists
exactly those; call `supports(method)` before depending on one of them. What
the Lithe desktop does not register yet is listed under
[Capability versions](../../reference/capabilities-and-versions.md#capability-versions-requires).

Methods taking a workspace context take a `&WorkspaceContext`: one from
`context.workspace_context()`, `WorkspaceContext::new(id, generation)`, or
`WorkspaceContext::from_value` on a whole context from `list_contexts`. Their
`params` are the contract's, without `context`, and they return the
contract's result as a `Value`. The full params and results are in
[the contract](../../contract/v1/README.md#public-document-file-and-window-methods).

What the SDK does for you, and what it leaves to you:

- **Refusals keep the host's code.** Branch on `code()`, such as
  `plugin.host.contextExpired`; `rpc_code()` is the JSON-RPC number and
  `details()` the host's object, if any. A code this SDK does not know is
  kept as sent. On `versionConflict` reread and recompute; on
  `contextExpired` resolve the original target again, never the focused
  window; retry `busy` and `rateLimited` (after the `retryAfterMilliseconds` detail) with a
  bound; `permissionDenied` and `readOnly` need the user, and so does `diskChanged`; on `alreadyExists` pick another target. An unknown param is
  `plugin.host.unsupportedOption` naming it in the `option` detail, so you can
  retry without it.
- **Cancellation has no rollback.** Cancelling the token given to
  `with_cancellation`, or ending the call whose `context.host()` sent a
  request, fails it at once with `sdk.call.cancelled`; the SDK also sends
  `$/cancelRequest` so the host stops. An edit or an external open may
  already have taken effect, and the SDK never sends a request again.
- **At most 16 host requests are unanswered.** Further ones wait in the SDK
  for a free slot instead of being refused.
- **Subscriptions route by ID.** `workspace().watch`,
  `editor().register_actions`, and `subscribe` return a `Subscription`;
  `recv()` and `recv_timeout(duration)` give each `Event` in order, with
  `sequence()`, `event()`, and `gap()`, which is true when events were
  missed, so rescan. Events the host sends before its answer are kept. No
  event is delivered after `dispose()` or the end of the session; once the
  queued ones are read, `recv()` returns `None`.
- **Commands are events.** `on_command` runs on a thread of its own when the
  user runs one of the plugin's commands, with the window's
  `WorkspaceContext` when the host sent one. The host waits for no result,
  and a failure is only logged. A stopped backend is started for it only
  when the manifest declares `onCommand:<commandID>`. Host notifications
  without a handler are ignored.

### Credentials

A key is 1–128 ASCII letters, digits, `.`, `_`, `:`, or `-`; a secret is at
most 16 KiB. Credentials are private to your plugin ID, survive disabling and
updating the plugin, and are deleted when it is uninstalled. They are never
written to `${stateDir}` or the package. `get` returns `Ok(None)` when
nothing is stored.

| Failure (`SdkError::code()`) | Meaning |
| --- | --- |
| `plugin.host.unavailable` | The host did not offer `litheFunctions`, so it has no host services. Nothing was sent. |
| `plugin.host.permissionDenied` | The plugin lacks the `credentials.store` permission. |
| `plugin.host.invalidParams`, `sdk.credentials.invalidKey`, `sdk.credentials.invalidSecret` | A malformed key or secret. |
| `plugin.host.failed` | The host's secret store failed, for example a locked secret store; the message says why and never contains the secret. |
| `sdk.call.cancelled` | The call was cancelled while waiting; `?` answers as cancelled. |
| `sdk.session.notReady`, `sdk.session.closed` | The session has not finished `initialize`, or it ended while waiting. |

### Remote workspaces

A backend runs on the machine that runs Lithe also when the workspace is on a
remote host. Such a context has `authority.kind` `remote` and
`authority.platform` `{ os, arch }`, and its folders carry no `path`.
`get_host_paths` gives their paths on the host. It needs the
`workspace.metadata` permission, and only a host that serves it lists it, so
check `supports("lithe/host/workspace/getHostPaths")` first.

```rust
use lithe_plugin_sdk::ProcessRoot;

let full = host.workspace().get_context(&workspace)?;
for root in host.workspace().process_roots(&full)? {
    match root {
        ProcessRoot::Local { root_id, path } => { /* a path on this machine */ }
        ProcessRoot::Remote { root_id, host_path } => { /* a path on the remote host */ }
    }
}
```

- `HostPath` is its own type and converts to no `Path`, so it is not
  passed to `std::fs` or `std::process` by mistake: the machine that runs
  the backend has no file there. Give `as_str()` only to what runs on the
  host, such as process arguments or a debug configuration; it serializes as
  that string.
- `process_roots` takes a full context. For a `local` one it reads the
  folders without asking the host; otherwise it calls `get_host_paths`.
- `get_host_paths(&context, None)` asks for every root; `Some(ids)` takes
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
registers the function with `backend.function(id, handler)`. See
[cross-plugin calls](../../contract/v1/README.md#cross-plugin-calls)
for the manifest, the order of Core's checks, and the call chain.

```rust
backend
    .function("project.options", |_params, context| {
        let workspace = context
            .workspace_context()
            .ok_or_else(|| PluginError::new("example.noWorkspace", "Open a folder first."))?;
        let host = context.host();
        if !host.supports("lithe/host/functions/invoke")? {
            return Ok(json!({ "options": [] }));
        }
        let providers = host.functions().providers("project.describe")?;
        let Some(provider) = providers["providers"][0]["pluginID"].as_str() else {
            return Ok(json!({ "options": [] }));
        };
        let answer = host.functions().invoke(
            workspace,
            json!({
                "pluginID": provider,
                "functionID": "project.describe",
                "params": { "project": "app" },
                "timeoutMilliseconds": 5000,
            }),
        )?;
        Ok(json!({ "options": answer["value"] }))
    })
    .expect("a valid function ID");

backend
    .function("project.describe", |params, context| {
        // Core wrote the caller from the calling session; it cannot be forged.
        let caller = context.caller().map(|caller| caller.plugin_id());
        Ok(json!({ "project": params["project"], "askedBy": caller }))
    })
    .expect("a valid function ID");
```

- **Check before calling.** `supports("lithe/host/functions/invoke")` and
  `supports("lithe/host/functions/providers")` tell whether this session may
  call. Host services alone are not enough: a plugin that declares no `calls`
  gets `plugin.host.permissionDenied`. When the host did not offer
  `litheFunctions`, `providers`, `invoke`, and `host().request` with either
  method fail locally with `plugin.host.unavailable` and send nothing.
- **`providers(function_id)`** answers `{ "providers": [{ "pluginID",
  "version" }] }`: the enabled plugins other than this one that export the
  function, sorted by plugin ID. This plugin must have declared the function,
  or the host answers `plugin.function.notDeclared`. A provider's backend need
  not be running.
- **`invoke(&context, call)`** answers `{ "value": ... }`, where `value` is the
  provider's result and may be `null`. `context` is a `WorkspaceContext` this
  backend learned from the workspace service or `context.workspace_context()`;
  the relay accepts local workspaces only. `call` is an object with
  `pluginID` and `functionID`, and optionally `params` (an object, `{}` by
  default), `timeoutMilliseconds` (a positive integer; the host defaults it to
  60000 and caps it at 600000, and the SDK does not clamp it), and
  `parentOperationID`. Any other key, such as `context` or `caller`, is not
  sent; the host would refuse it as `plugin.host.unsupportedOption`. A call
  that is not an object, lacks `pluginID` or `functionID`, or has a field of
  the wrong type fails locally with `sdk.functions.invalidCall`, and a
  `function_id` that is not a function ID does the same for `providers`.
- **Limits are the host's.** A chain has at most 4 calls and does not return
  to a plugin already on it (`plugin.function.callCycle`); a caller has at
  most 8 relayed calls running; params and a result are at most 256 KiB. A
  provider that is asked to apply values must not call the plugin that asked
  inside that call.
- **`parentOperationID` is filled in for you inside a handler.** A call made
  with `context.host().functions().invoke(...)` while a function runs names
  that call's `operationID`, so Core makes it a child: cancelling or ending
  the handler's call cancels the relayed call. An explicit
  `parentOperationID` in `call` overrides it (1 to 128 bytes). A
  `handle.host()` serves no call and a generic `request` is sent as written,
  so neither fills it in. An ID that names a call this backend is no longer
  serving fails with `plugin.host.cancelled`.
- **A relayed call occupies a request slot.** It counts among the 16
  unanswered host requests until the provider answers, which can take up to
  600 seconds; further requests wait in the SDK. Keep relayed calls bounded
  with `timeoutMilliseconds`.
- **`context.caller()` names the calling plugin.** It is `Some(Caller)` only
  for a call Core relayed, and `None` for a call the host started. The SDK
  accepts only a `caller` that is exactly
  `{ "pluginID": "<non-empty string>" }`; any other shape is read as no
  caller. It names who called, not what they may do: authorize with the
  plugin's own rules.

| Failure (`SdkError::code()`) | Meaning |
| --- | --- |
| `sdk.functions.invalidCall` | The `call` or the function ID was malformed. Nothing was sent. |
| `plugin.host.unavailable` | The host did not offer `litheFunctions`. Nothing was sent. |
| `plugin.host.permissionDenied` | The plugin declares no `pluginFunctions.calls`. |
| `plugin.function.notDeclared`, `.providerDisabled`, `.notExported`, `.versionMismatch` | The call is not declared, the provider is missing or disabled, does not export the function now, or exports another version. |
| `plugin.function.callCycle`, `.depthExceeded`, `.tooManyCalls`, `.payloadTooLarge` | The chain, the caller's running calls, or a payload exceeded a limit. |
| `plugin.function.providerUnavailable`, `.invalidResult` | The provider's backend stopped or did not start in time, or answered with no result or one over 1 MiB. |
| `plugin.function.failed` | The provider's function returned an error. The `pluginErrorCode` entry of `details()` is the provider's own `PluginError` code, and `message()` is its message. |
| `plugin.host.contextExpired`, `plugin.host.timeout`, `plugin.host.cancelled` | The context was closed or replaced, the deadline passed, or the call (or its parent) was cancelled. A remote workspace's context is relayed like a local one. |
| `sdk.host.invalidResult` | The host answered with something other than an object. |

### Channels to other plugins

An extension point connects two plugins: one offers it in
`pluginExtensions.points` and the other extends it in
`pluginExtensions.extensions`. Their backends can then open channels to each
other, which carry text both ways and in order; the point's contract says what
the text means. No permission is involved. The rules are in the contract,
[Plugin channels](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/contract/v1/README.md#plugin-channels).

```rust
// The plugin that offers `charts.themes` asks each of its extensions.
backend.function("themes.load", |_params, context| {
    let channels = context.host().channels();
    let mut themes = Vec::new();
    for peer in channels.peers("charts.themes")? {
        let channel = channels.open(peer.plugin_id(), "charts.themes")?;
        channel.send("list")?;
        themes.extend(channel.recv());
    }
    Ok(json!(themes))
})?;

// An extension answers.
backend.on_channel(|channel| {
    while let Some(_request) = channel.recv() {
        channel.send("[\"Nord\"]")?;
    }
    Ok(())
});
```

- `channels().peers(point)` lists the plugins at the other side with the `data` an extension
  declares, without starting them. `on_channel_peers_changed` runs when that list changed.
- `channels().open(plugin_id, point)` starts the other backend when it does not run, and fails with a
  `plugin.channel.*` code when it cannot.
- `on_channel` serves the channels others open. Each
  runs on a thread of its own. A channel closes when its last clone is dropped,
  so a handler that returns has closed it unless it kept a clone.
- `send` returns once the other backend's input took the text, so a sender never
  outruns its receiver.
- `recv` returns `None` once the channel ended and everything sent before that was
  read; `closed()` then says why.

## Results and errors

| Handler outcome | What Lithe sees |
| --- | --- |
| `Ok(value)` (including `Value::Null`) | `result.value` |
| `Err(PluginError)` | `plugin.function.failed` with your message and `pluginErrorCode`. The code is for your plugin's own UI; Lithe never branches on it. |
| Any other error, or a panic | `plugin.function.failed` with a generic message, so paths, secrets, and stack traces never reach the UI. Automatic SDK diagnostics record only a fixed failure category. A panic ends only its call; SDK catch boundaries suppress raw payload printing. |
| `Err(Cancelled)`, or any outcome after cancellation | `requestCancelled` (or Lithe's timeout or revocation outcome) |

`?` converts `PluginError`, `Cancelled`, `SdkError`, `std::io::Error`, and
`serde_json::Error` into `FunctionError`; `FunctionError::internal(details)`
wraps anything else. A result must serialize to at most 1 MiB of JSON. A
function ID is dot-separated lowerCamelCase segments (`snapshot.refresh`), at
most 128 bytes, and a session holds at most 256 functions. A `PluginError`
code matches `[A-Za-z][A-Za-z0-9._-]*`, at most 64 bytes; `PluginError::new`
panics on any other code.

## Rules that keep Lithe in charge

1. **stdout belongs to the protocol.** On Unix, `listen()` moves the
   protocol to a duplicate of the stdout descriptor and points stdout at
   stderr, so a stray `println!` in your code or a dependency lands in the
   host's log. Elsewhere, never print to stdout.
2. **The package is read-only.** Keep caches and databases under `${stateDir}`,
   which Lithe also passes as the root and working directory. Diagnostics use
   the SDK and host; native log files require an explicitly supplied `${logDir}`.
   Writing to the package breaks code signing and update deltas.
3. **Secrets go to the credentials service.** Never write a password or
   token to `${stateDir}`, to a log line, or to a `PluginError` message.
4. **Work ends with its call.** Check the cancellation in long loops, use
   `wait_timeout` between retries, and register an `on_cancel` callback for
   blocking driver calls. Lithe has already ended the call when it cancels;
   the SDK answers `requestCancelled` whatever the handler returns.
5. **No calls back into Lithe's dispatch.** The SDK never sends
   `lithe/function/invoke` or a `lithe/build/*` request (it sends only the
   `lithe/build/progress` notification); Lithe would refuse them as
   `plugin.function.recursiveCall`. `Host::request` sends only
   `lithe/host/*` and refuses anything else as `sdk.host.method`. To call
   another plugin, use [`host().functions()`](#calling-other-plugins), which
   sends `lithe/host/functions/invoke` and lets Core relay it.

## Native terminal API

The SDK includes wrappers for plugin-owned native terminal create/show/close,
reopen with bounded display history, disposal and exit subscriptions. They are
host methods discovered through `capabilities()`; they require a host that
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

```rust
use lithe_plugin_sdk::{AgentSession, AgentSessionHandle, Backend, FunctionError};
use serde_json::{json, Value};

struct Translator {
    session: AgentSessionHandle,
    turn: u64,
}

impl AgentSession for Translator {
    fn prompt(&mut self, turn: u64, text: String) -> Result<(), FunctionError> {
        self.turn = turn;
        self.session.write(&[json!({ "prompt": text }).to_string()])?;
        Ok(())
    }

    fn output(&mut self, lines: Vec<String>) -> Result<(), FunctionError> {
        let mut events = Vec::new();
        for line in lines {
            let Ok(line) = serde_json::from_str::<Value>(&line) else { continue };
            match line["type"].as_str() {
                Some("text") => events.push(json!({
                    "kind": "message", "turn": self.turn, "role": "assistant",
                    "messageID": format!("reply-{}", self.turn), "text": line["text"], "delta": true,
                })),
                Some("done") => events.push(json!({ "kind": "turnEnded", "turn": self.turn, "reason": "completed" })),
                _ => {}
            }
        }
        if !events.is_empty() {
            self.session.report(&events)?;
        }
        Ok(())
    }

    fn decide_permission(&mut self, _turn: u64, permission: String, option: String) -> Result<(), FunctionError> {
        self.session.write(&[json!({ "permission": permission, "option": option }).to_string()])?;
        Ok(())
    }
}

fn main() {
    let mut backend = Backend::new("example-agent");
    backend.on_agent_sessions(|_start, session| Ok(Box::new(Translator { session, turn: 0 })));
    std::process::exit(backend.listen());
}
```

`AgentSessionStart` carries `session`, `agent_id`, `cwd`, `resume` (the
CLI's own session ID when the user resumes one) and `tool_commands` (whether
Core takes `command` on `execute` tool calls; send it only when true). `cancel`,
`set_config_option` and `exited` have empty defaults. `handle.host().agents()` offers the same `write` and `report`
for any session ID, and `usage(params)` for usage totals.

`AgentSessionStart.composer_items` defaults to false on an older host. Only
when true, call `session.report_composer_items(&[AgentComposerItem { ... }])`;
an empty slice clears the session's entire candidate list. Items use
`AgentComposerKind::{Command, Skill, Mcp}` and optional description,
argument hint and opaque source label. Override
`prompt_references(turn, text, attachments, Vec<AgentReference>)` and
`steer_references(turn, input, text, attachments, Vec<AgentReference>)` to
translate tracked selections into the CLI's own protocol. Defaults delegate
to the existing prompt/attachment and steer handlers. References retain kind,
opaque ID and name; do not log them or prompt text. Bounds (512 candidates,
64 references, UTF-8 byte limits), capability gating and atomic rejections
are in the [composer contract](../../contract/v1/README.md#composer-items-and-prompt-references).
Report errors preserve `plugin.host.invalidParams` (`-32602`) or
`plugin.host.limitExceeded` (`-32014`) through the existing `HostError` mapping.

A prompt with attachments, the files, folders and images the user picked,
pasted or dropped, reaches `prompt_attachments(turn, text, attachments)`
instead of `prompt`, in the user's order; `text` may then be empty. Core
describes them the way an ACP client sends prompt content and sets no size
limit. Each `AgentAttachment` has its absolute `path`, `name` and `file:`
`uri`; `mime_type` is set when it is an image of a type the agent declares in
`native.imageTypes`, and unset for a link to any other file or a folder. Hand
an image to the CLI in its own form, by path or by reading the file (scale it
down when the CLI's model takes smaller images instead of failing), and name
a file link in the text with `link()`, `[@name](file:///…)`, so the CLI reads it
with its own tools. The default passes a prompt of file links to `prompt` as
`text_with_links(text, attachments)` and fails a turn with an image.

Running-turn input reaches `steer(turn, input, text, attachments)`; question
answers reach `answer_question(turn, request, Vec<AgentQuestionAnswer>, cancelled)`.
Their defaults return unsupported errors. Report `interactionCapabilities`
with `steering` / `questions` only when the CLI supports them. A steering
handler must preserve the active turn and report `inputResolved` after the
CLI responds, even if it finishes asynchronously. Handler failure is reported
with a controlled failure code and diagnosed once by Core. Answer handlers
return success only after delivery to the CLI; the SDK automatically reports
`questionAnswered` (false on failure), so do not report it yourself. IDs remain
opaque; keep CLI request mappings until successful delivery. See the
[contract](../../contract/v1/README.md#native-sessions) for bounds and retry rules.

- Each session has its own worker. `didStart` makes the session's handler;
  the session's `didOutput`, `didPrompt`, `didCancel`, `didDecidePermission`,
  `didAnswerQuestion`, `didSetConfigOption` and `didExit` then reach it one at a time, in the order
  Core sent them, so
  a handler may wait for host requests. Other sessions keep running.
- When making the handler fails, or a prompt fails, the SDK reports
  `turnEnded` with reason `failed` for the turn and logs the failure. Other
  failures are logged except steering, whose terminal diagnostic belongs to
  Core through `inputResolved`; question failures also release their reservation
  through `questionAnswered`. A cancellation is not logged.
- A notification for a session that never started, or one that already
  exited, is logged as `agent_session_unknown`. A started session without a
  registration is logged as `agent_unhandled`.
- The `lithe/host/agents/did*` notifications reach only this API;
  registering one with `on_host_notification` fails with `sdk.method.reserved`.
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

```rust
#[derive(serde::Deserialize)]
struct Convert {
    #[serde(rename = "agentID")]
    agent_id: String,
    #[serde(rename = "sourceID")]
    source_id: String,
    paths: Vec<String>,
}

backend.function("example.sessions.convert", |params, context| {
    context.suppress_success_diagnostics();
    let input: Convert = serde_json::from_value(params)
        .map_err(|_| PluginError::new("example.invalidParams", "Invalid source."))?;
    let files = snapshot_read_only(input, context)?;
    Ok(serde_json::json!({"files": files}))
})?;
```

Your `snapshot_read_only` reads only the supplied inputs, honors cancellation and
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

```sh
cargo test --locked --manifest-path shared/plugins/sdk/rust/Cargo.toml
cargo fmt --manifest-path shared/plugins/sdk/rust/Cargo.toml --all -- --check
cargo clippy --locked --manifest-path shared/plugins/sdk/rust/Cargo.toml --all-targets -- -D warnings
node shared/plugins/scripts/sdk-e2e.mjs
```

The unit tests drive a session through in-process pipes with a scripted
host; `plugin-sdk/tests/host_services.rs` checks the host services against the
contract's fixture. The end-to-end check builds the sample, installs it as a
package, and runs it through a real Core session of this checkout. It needs
Rust, Node.js 20.3 or newer, Go 1.27.4 or newer, Java
(`LITHE_PLUGIN_SDK_JAVA_RUNTIME` or `java` on `PATH`) and Maven; `LITHE_PLUGIN_SDK_RUST_SAMPLE` names an already built
`sample-backend`.

Workflow host methods (quick pick, input, previews, diff, view refresh, output, progress, status, clipboard, reveal and HTTP) are documented in the [plugin workflow guide](../../guides/plugin-workflows.md). Discover each method before calling it; wrappers do not grant permissions.

## Theme declarations (API-27)

Use `theme::Contributions`, `theme::Theme::new` and `theme::Color` to build the manifest’s optional `contributes` value at packaging time. Declare `requires.ui: 0` and `ui.contribute`. No backend, permission beyond that, or activation event is needed. Core validates the [manifest contract](../../contract/v1/README.md#theme-contributions). See the [shared example](../../contract/v1/fixtures/manifest/themes.plugin.json) for a palette and a namespaced color.

`Contributions::snippets` adds [editor snippets](../../contract/v1/README.md#snippet-contributions) to the same value.
